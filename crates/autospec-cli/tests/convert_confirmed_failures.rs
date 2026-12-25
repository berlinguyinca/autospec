//! A failing test counts against a patch only when it fails alone too, and not on the
//! base (#3517, #3727, #4178). Drives the real `convert --apply` with the real cargo.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// `under_load` fails in the full suite once `BUSY` is set, and passes when run alone.
const BASE: &str = r#"pub const BUSY: bool = false;

pub fn one() -> u32 {
    1
}

#[test]
fn counts() {
    assert_eq!(one(), 1);
}

#[test]
fn under_load() {
    assert!(!BUSY || std::env::args().any(|a| a == "--exact"));
}
"#;

const MISSING_TOOL: &str = "\n#[test]\nfn needs_a_tool() {\n    panic!(\"not installed\");\n}\n";

struct Work(PathBuf);

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn command(program: &str, dir: &Path) -> Command {
    let mut command = Command::new(program);
    command.current_dir(dir);
    for role in ["AUTHOR", "COMMITTER"] {
        command
            .env(format!("GIT_{role}_NAME"), "test")
            .env(format!("GIT_{role}_EMAIL"), "test@example.com");
    }
    command
}

fn git(dir: &Path, args: &[&str]) -> String {
    let output = command("git", dir).args(args).output().expect("git runs");
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// Convert a patch that turns `base` into `patched`; the pass's stdout and stderr.
fn convert(name: &str, base: &str, patched: &str) -> String {
    let work =
        Work(std::env::temp_dir().join(format!("autospec-confirm-{name}-{}", std::process::id())));
    let _ = fs::remove_dir_all(&work.0);
    let repo = work.0.join("repo");
    let patches = work.0.join("llm/node-a/out/issue-3727");
    let bin = work.0.join("bin");
    // The pass keeps its worktree here, named after the issue: a shared one would make
    // tests that run at the same time skip the issue as already being converted.
    let temp = work.0.join("tmp");
    for directory in [&repo.join("src"), &repo.join("data"), &patches, &bin, &temp] {
        fs::create_dir_all(directory).expect("fixture directory");
    }
    fs::write(bin.join("gh"), "#!/bin/sh\nexit 0\n").expect("gh");
    fs::set_permissions(bin.join("gh"), fs::Permissions::from_mode(0o755)).expect("gh mode");
    fs::write(
        repo.join("Cargo.toml"),
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )
    .expect("manifest");
    fs::write(
        repo.join("data/convert-gate-registry.json"),
        r#"{"schema":1,"repos":{"test/fake":{"base_ref":"main","stages":[["test","--no-fail-fast","@scope"]]}}}"#,
    )
    .expect("registry");
    let source = repo.join("src/lib.rs");
    fs::write(&source, base).expect("base source");
    let origin = work.0.join("origin.git");
    let origin = origin.to_str().expect("path");
    git(&work.0, &["init", "-q", "--bare", origin]);
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "base"]);
    git(&repo, &["remote", "add", "origin", origin]);
    git(&repo, &["push", "-q", "origin", "main"]);
    fs::write(&source, patched).expect("patched source");
    fs::write(patches.join("changes.patch"), git(&repo, &["diff"])).expect("patch");
    git(&repo, &["checkout", "-q", "--", "src/lib.rs"]);

    let path = std::env::var("PATH").unwrap_or_default();
    let output = command(env!("CARGO_BIN_EXE_autospec"), &repo)
        .args([
            "convert",
            "--apply",
            "--base",
            "main",
            "--repo",
            "test/fake",
            "--llm-root",
        ])
        .arg(work.0.join("llm"))
        .env("TMPDIR", &temp)
        .env("LLM", "/nonexistent-llm-for-this-test")
        .env("PATH", format!("{}:{path}", bin.display()))
        .env("AUTOSPEC_CONVERT_TARGET_DIR", work.0.join("target"))
        .output()
        .expect("autospec runs");
    let ledger = git(&repo, &["ls-remote", "origin"]);
    format!(
        "{}{}{ledger}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[test]
fn a_failure_that_passes_alone_does_not_hold_the_patch() {
    let busy = BASE.replace("BUSY: bool = false", "BUSY: bool = true");
    let log = convert("load", BASE, &busy);
    assert!(
        log.contains("held=0") && log.contains("converted=1"),
        "{log}"
    );
    assert!(
        log.contains("under_load (unconfirmed: passes in isolation"),
        "{log}"
    );
}

#[test]
fn a_failure_the_patch_causes_is_held_and_says_it_was_confirmed() {
    let broken = BASE.replace("    1\n", "    2\n");
    let log = convert("broken", BASE, &broken);
    assert!(log.contains("held=1"), "{log}");
    assert!(
        log.contains("counts (confirmed: fails 3/3 in isolation)"),
        "{log}"
    );
}

#[test]
fn a_red_base_excuses_only_the_tests_that_fail_there() {
    let base = format!("{BASE}{MISSING_TOOL}");
    let log = convert("red", &base, &base.replace("    1\n", "    2\n"));
    assert!(log.contains("held=1"), "{log}");
    assert!(
        log.contains("counts (confirmed: fails 3/3 in isolation)"),
        "{log}"
    );
    assert!(!log.contains("; new test failure -- needs_a_tool"), "{log}");

    let harmless = base.replace("pub fn one", "/// One.\npub fn one");
    let log = convert("red-harmless", &base, &harmless);
    assert!(log.contains("held=0") && log.contains("skipped=1"), "{log}");
    assert!(
        log.contains("BASELINE-NOT-GREEN: 1 test(s) fail on the base: needs_a_tool"),
        "{log}"
    );
}

#[test]
fn a_test_the_patch_adds_must_pass_in_the_full_suite() {
    let own = format!(
        "{BASE}\n#[test]\nfn brand_new() {{\n    assert!(std::env::args().any(|a| a == \"--exact\"));\n}}\n"
    );
    let log = convert("own", BASE, &own);
    assert!(log.contains("held=1"), "{log}");
    assert!(
        log.contains("fails its own newly-added test(s): brand_new"),
        "{log}"
    );
}
