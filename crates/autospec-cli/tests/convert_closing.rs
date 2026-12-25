//! What a converted PR says about its issue (#4295). Drives the real
//! `convert --apply` and reads the PR body it hands to `gh`.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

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

/// The body of the PR opened for issue 4295, whose run left `report`.
fn pr_body(name: &str, report: Option<&str>) -> String {
    let work =
        Work(std::env::temp_dir().join(format!("autospec-closing-{name}-{}", std::process::id())));
    let _ = fs::remove_dir_all(&work.0);
    let repo = work.0.join("repo");
    let run = work.0.join("llm/node-a/out/issue-4295");
    let bin = work.0.join("bin");
    let temp = work.0.join("tmp");
    for directory in [&repo.join("src"), &repo.join("data"), &run, &bin, &temp] {
        fs::create_dir_all(directory).expect("fixture directory");
    }
    fs::write(
        bin.join("gh"),
        r#"#!/bin/sh
case "$1 $2" in
  "issue view") printf '## Acceptance criteria\n- [ ] one is two\n- [ ] it is documented\n' ;;
  "pr create") while [ "$1" != --body ]; do shift; done; printf '%s' "$2" > "$(dirname "$0")/body" ;;
esac
"#,
    )
    .expect("gh");
    fs::set_permissions(bin.join("gh"), fs::Permissions::from_mode(0o755)).expect("gh mode");
    fs::write(
        repo.join("Cargo.toml"),
        format!("[package]\nname = \"closing-{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n"),
    )
    .expect("manifest");
    fs::write(
        repo.join("data/convert-gate-registry.json"),
        r#"{"schema":1,"repos":{"test/fake":{"base_ref":"main","stages":[["test","--no-fail-fast","@scope"]]}}}"#,
    )
    .expect("registry");
    let source = repo.join("src/lib.rs");
    let base =
        "pub fn one() -> u32 {\n    1\n}\n\n#[test]\nfn counts() {\n    assert!(one() > 0);\n}\n";
    fs::write(&source, base).expect("base source");
    let origin = work.0.join("origin.git");
    let origin = origin.to_str().expect("path");
    git(&work.0, &["init", "-q", "--bare", origin]);
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "base"]);
    git(&repo, &["remote", "add", "origin", origin]);
    git(&repo, &["push", "-q", "origin", "main"]);
    fs::write(&source, base.replace("    1\n", "    2\n")).expect("patched source");
    fs::write(run.join("changes.patch"), git(&repo, &["diff"])).expect("patch");
    if let Some(report) = report {
        fs::write(run.join("acceptance.txt"), report).expect("report");
    }
    git(&repo, &["checkout", "-q", "--", "src/lib.rs"]);

    let path = std::env::var("PATH").unwrap_or_default();
    let output = command(env!("CARGO_BIN_EXE_autospec"), &repo)
        .args(["convert", "--apply", "--base", "main"])
        .args(["--repo", "test/fake", "--llm-root"])
        .arg(work.0.join("llm"))
        .env("TMPDIR", &temp)
        .env("LLM", "/nonexistent-llm-for-this-test")
        .env("PATH", format!("{}:{path}", bin.display()))
        .env("AUTOSPEC_CONVERT_TARGET_DIR", work.0.join("target"))
        .output()
        .expect("autospec runs");
    fs::read_to_string(bin.join("body")).unwrap_or_else(|_| panic!("no PR opened: {output:?}"))
}

#[test]
fn it_closes_the_issue_when_every_criterion_was_checked() {
    let body = pr_body(
        "complete",
        Some("1: met | src/lib.rs:2\n2: met | README.md:1\n"),
    );
    assert!(body.ends_with("\n\nCloses #4295"), "{body}");
    assert!(
        body.contains("- [x] `one is two` (met: `src/lib.rs:2`)"),
        "{body}"
    );
}

#[test]
fn it_only_refers_to_the_issue_when_the_run_left_no_report() {
    let body = pr_body("silent", None);
    assert!(!body.contains("Closes"), "{body}");
    assert!(
        body.contains("- [ ] `it is documented` (not checked)"),
        "{body}"
    );
    assert!(
        body.contains("\n\nRefs #4295 (NOT closing: held for"),
        "{body}"
    );
}
