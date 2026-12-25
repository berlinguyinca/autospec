//! An issue filed by hand names no scope, and the commit hook must neither refuse the
//! whole diff for it nor skip the check in silence (#3364).
#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const NOT_CHECKED: &str = "INFO:OUT_OF_SCOPE:-:-: not checked: the issue has neither ## Implementation outline nor ## Files touched";

fn scripts() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts")
}

fn fixture(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("autospec-unscoped-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("fixture directory");
    dir
}

/// `lint-implementation.sh` over a one-line change to `src/changed.rs` for issue `body`.
fn lint(dir: &Path, body: &str) -> Output {
    let (issue, diff) = (dir.join("issue.md"), dir.join("change.diff"));
    fs::write(&issue, body).expect("issue body");
    fs::write(
        &diff,
        concat!(
            "diff ",
            "--git a/src/changed.rs b/src/changed.rs\n--- a/src/changed.rs\n",
            "+++ b/src/changed.rs\n@@ -1 +1 @@\n-old\n+new\n"
        ),
    )
    .expect("diff");
    Command::new("bash")
        .arg(scripts().join("lint-implementation.sh"))
        .args(["--issue", "42", "--diff-file"])
        .arg(&diff)
        .env("AUTOSPEC_BIN", env!("CARGO_BIN_EXE_autospec"))
        .env("AUTOSPEC_LINT_ISSUE_BODY_FILE", &issue)
        .output()
        .expect("lint runs")
}

#[test]
fn an_issue_without_a_scope_is_reported_and_one_with_an_empty_scope_is_refused() {
    let dir = fixture("lint");

    let bare = lint(&dir, "## Defect\n\nThe sweep drops the last entry.\n");
    let said = String::from_utf8_lossy(&bare.stdout);
    assert_eq!(bare.status.code(), Some(0), "{said}");
    assert_eq!(said.trim_end(), NOT_CHECKED);

    let evidence = "## Tests required\n\n- integration: real CLI regression\n";
    let bare = lint(&dir, evidence);
    let said = String::from_utf8_lossy(&bare.stdout);
    assert_eq!(bare.status.code(), Some(1), "{said}");
    assert!(said.contains("MISSING_TEST:tests/integration/"), "{said}");

    for heading in ["## Files touched", "### Files touched:"] {
        let empty = lint(&dir, &format!("{heading}\n"));
        let said = String::from_utf8_lossy(&empty.stdout);
        assert_eq!(empty.status.code(), Some(1), "{heading}: {said}");
        assert!(
            said.starts_with("OUT_OF_SCOPE:src/changed.rs:-: "),
            "{said}"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

/// The hook discards the linter's output when a commit passes, except for this line.
#[test]
fn the_commit_hook_shows_that_the_scope_was_not_checked() {
    let dir = fixture("hook");
    let (repo, linter) = (dir.join("repo"), dir.join("linter"));
    fs::create_dir_all(&linter).expect("linter directory");
    fs::write(
        linter.join("lint-implementation.sh"),
        format!("echo '{NOT_CHECKED}'\necho 'INFO:COMPLEXITY:a:1: advisory'\n"),
    )
    .expect("stand-in linter");
    let run = |program: &str, args: &[&str]| {
        let output = Command::new(program)
            .args(args)
            .env("AUTOSPEC_SCRIPTS_DIR", &linter)
            .output()
            .expect("command runs");
        let said = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(output.status.success(), "{program} {args:?}: {said}");
        said
    };
    let repo = repo.to_str().expect("UTF-8 path");
    let installer = scripts().join("install-implementer-precommit.sh");
    run("git", &["init", "-q", repo]);
    run("bash", &[installer.to_str().expect("UTF-8 path"), repo]);
    fs::write(Path::new(repo).join("a"), "a\n").expect("file");
    run("git", &["-C", repo, "add", "a"]);

    let said = run(
        "git",
        &[
            "-C",
            repo,
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "commit",
            "-qm",
            "x",
        ],
    );

    assert!(said.contains(NOT_CHECKED), "{said}");
    assert!(!said.contains("COMPLEXITY"), "{said}");
    let _ = fs::remove_dir_all(&dir);
}
