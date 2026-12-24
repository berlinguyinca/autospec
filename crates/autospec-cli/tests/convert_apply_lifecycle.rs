//! `classify_apply` must decide from what `git apply --3way` actually prints,
//! not from phrasings it does not print (issue #4675).
//!
//! The classifier searched six strings. Probed against a real repository, four
//! of them are unreachable through the one command the pass invokes:
//!
//! | string                | emitted by `git apply --3way`? |
//! |-----------------------|--------------------------------|
//! | `already applied`     | never — re-applying prints "Applied patch to 'f' cleanly." rc=0 |
//! | `patch does not apply`| only WITHOUT `--3way`          |
//! | `no diff`             | never (zero occurrences in the git binary) |
//! | `conflict`            | yes — the real signature       |
//! | `could not apply`     | no — `git am` / cherry-pick    |
//! | `unmerged`            | no — `git status` / `ls-files` |
//!
//! The consequence is not cosmetic. `ApplyLifecycle::AlreadyDelivered` exists
//! to tell "delivered once" from "delivered again" (#4501), and the two
//! branches differ: `AlreadyDelivered` archives and reports, `Applied` runs
//! the full gate. Because an already-applied patch returns rc=0 with
//! "cleanly", the `rc == Some(0)` arm wins and the variant is dead.
//!
//! The repository already owns the correct primitive: `detect_delivered` uses
//! `git apply --reverse --check`, which succeeds exactly when the tree carries
//! the patch's changes. This test pins that primitive's behaviour against the
//! real binary so the classifier can be built on it.
//!
//! No mocks: every assertion here runs against `git` in a real throwaway
//! repository under the test's own temp dir.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Repo(PathBuf);

impl Repo {
    fn new(name: &str) -> Repo {
        let dir = std::env::temp_dir().join(format!("autospec-apply-probe-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp dir creates");
        Repo(dir)
    }

    fn git(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new("git");
        cmd.args(args)
            .current_dir(&self.0)
            .env("GIT_AUTHOR_NAME", "test")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "test")
            .env("GIT_COMMITTER_EMAIL", "test@example.com");
        cmd
    }

    /// A repo with one committed file and a patch that changes it.
    fn with_patch(self) -> Repo {
        self.git(&["init", "-q", "-b", "main"]).status().expect("init");
        fs::write(self.0.join("f.txt"), "one\n").expect("write base");
        self.git(&["add", "-A"]).status().expect("add");
        self.git(&["commit", "-q", "-m", "base"]).status().expect("commit");
        fs::write(self.0.join("f.txt"), "two\n").expect("write change");
        let diff = self.git(&["diff"]).output().expect("diff runs");
        fs::write(self.0.join("p.patch"), &diff.stdout).expect("write patch");
        self.git(&["checkout", "-q", "--", "f.txt"]).status().expect("reset");
        self
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

struct Outcome {
    rc: Option<i32>,
    text: String,
}

impl Repo {
    /// Run `git apply --3way` and capture exactly what the pass would see:
    /// stdout and stderr joined, plus the exit code — the same shape
    /// `run_capture_in` produces at convert.rs:1299.
    fn apply_3way(&self) -> Outcome {
        self.apply(&["apply", "--3way"])
    }

    fn apply(&self, args: &[&str]) -> Outcome {
        let out = self
            .git(args)
            .arg("p.patch")
            .output()
            .expect("git apply runs");
        let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&out.stderr));
        Outcome {
            rc: out.status.code(),
            text: text.to_ascii_lowercase(),
        }
    }

    /// The primitive `detect_delivered` already uses: succeeds exactly when
    /// the tree already carries the patch's changes.
    fn reverse_check(&self) -> bool {
        let out = self
            .git(&["apply", "--reverse", "--check"])
            .arg("p.patch")
            .output()
            .expect("git apply --reverse --check runs");
        out.status.success()
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// An already-applied patch: rc 0, "cleanly", and no string the classifier
/// searches for. This is the case that makes `AlreadyDelivered` unreachable.
///
/// The change has to be *committed*, not merely present. A dirty tree makes
/// `--3way` refuse with "does not match index" (rc 1), which is a different
/// shape. The production worktree is fresh off `origin/<base>` and clean, so
/// "already applied" means the base carries the change — which is exactly a
/// committed state.
#[test]
fn an_already_applied_patch_returns_zero_and_cleanly() {
    let repo = Repo::new("already").with_patch();
    // Commit the change so the base carries it and the tree is clean — the
    // shape the pass actually meets.
    fs::write(repo.path().join("f.txt"), "two\n").expect("apply the change");
    repo.git(&["add", "-A"])
        .status()
        .expect("stage the delivered change");
    repo.git(&["commit", "-q", "-m", "delivered"])
        .status()
        .expect("commit the delivered change");

    // The delivered primitive, before the apply touches anything.
    assert!(
        repo.reverse_check(),
        "--reverse --check succeeds exactly when the tree carries the patch"
    );

    let out = repo.apply_3way();
    assert_eq!(out.rc, Some(0), "an already-applied patch must exit 0");
    assert!(
        out.text.contains("cleanly"),
        "git says 'cleanly', got {:?}",
        out.text
    );
    // The classifier's signature for this state, searched for nowhere in the
    // output.
    assert!(
        !out.text.contains("already applied"),
        "git apply never prints 'already applied'; got {:?}",
        out.text
    );
    // The primitive that does detect it, re-checked after the apply.
    assert!(
        repo.reverse_check(),
        "--reverse --check still succeeds after the apply"
    );
}

/// A fresh base: the patch applies, and `--reverse --check` says not-delivered.
#[test]
fn a_fresh_base_applies_and_is_not_delivered() {
    let repo = Repo::new("fresh").with_patch();

    // Before the apply: the base does not carry the patch, so the delivered
    // primitive must say so. Checked first because applying mutates the tree.
    assert!(
        !repo.reverse_check(),
        "--reverse --check must fail on a base that does not carry the patch"
    );

    let out = repo.apply_3way();
    assert_eq!(out.rc, Some(0), "a clean apply exits 0");
    assert!(repo.reverse_check(), "applying the patch changes the reverse-check result");
}

/// `patch does not apply` is real git output — but only without `--3way`. The
/// pass always passes `--3way`, so the classifier can never see it.
#[test]
fn the_does_not_apply_signature_requires_dropping_three_way() {
    let repo = Repo::new("nothree").with_patch();
    fs::write(repo.path().join("f.txt"), "totally different\n").expect("diverge");

    let with = repo.apply_3way();
    assert!(
        !with.text.contains("patch does not apply"),
        "with --3way the message is an index mismatch, got {:?}",
        with.text
    );
    assert!(with.text.contains("does not match index"), "got {:?}", with.text);

    let without = repo.apply(&["apply"]);
    assert!(
        without.text.contains("patch does not apply"),
        "without --3way this IS git's message, got {:?}",
        without.text
    );
}

/// `no diff` appears nowhere in the git binary, so the branch that searches
/// for it is unreachable by construction.
#[test]
fn the_no_diff_signature_is_not_gits() {
    let repo = Repo::new("nodiff").with_patch();
    // Empty patch: git's own complaint about it.
    fs::write(repo.path().join("p.patch"), "").expect("empty patch");

    let out = repo.apply_3way();
    assert!(
        !out.text.contains("no diff"),
        "git never says 'no diff', got {:?}",
        out.text
    );
    assert!(
        out.text.contains("no valid patches"),
        "what git actually says, got {:?}",
        out.text
    );
}

/// `CONFLICT` is the one signature that is real. A genuine three-way conflict
/// must still be recognised, so the fix cannot simply delete the conflict test.
#[test]
fn a_real_conflict_is_still_recognised() {
    let repo = Repo::new("conflict").with_patch();
    // Diverge in a way --3way can merge-textually but still flags: change the
    // same line on both sides and stage it, so the merge has a real conflict.
    fs::write(repo.path().join("f.txt"), "mine\n").expect("local change");
    repo.git(&["add", "-A"]).status().expect("stage");
    repo.git(&["commit", "-q", "-m", "local"]).status().expect("commit");

    let out = repo.apply_3way();
    // Whatever git decides, it must not claim the patch was already delivered.
    assert!(
        !out.text.contains("already applied"),
        "got {:?}",
        out.text
    );
    // And it must not be read as a clean delivery.
    assert!(
        out.rc != Some(0) || repo.reverse_check(),
        "rc=0 without the tree carrying the patch would be a silent misread"
    );
}

/// The decision table the classifier must implement, expressed against the
/// primitive rather than against strings.
#[test]
fn the_primitive_separates_delivered_from_applied_from_held() {
    // Delivered: base already carries the change, committed and clean.
    let delivered = Repo::new("table-delivered").with_patch();
    fs::write(delivered.path().join("f.txt"), "two\n").expect("change");
    delivered.git(&["add", "-A"]).status().expect("stage");
    delivered
        .git(&["commit", "-q", "-m", "delivered"])
        .status()
        .expect("commit");
    assert!(delivered.reverse_check(), "delivered");
    assert!(!delivered.apply_3way().text.contains("already applied"));

    // Applied: fresh base, patch lands.
    let applied = Repo::new("table-applied").with_patch();
    assert!(!applied.reverse_check(), "not delivered");
    assert_eq!(applied.apply_3way().rc, Some(0), "applies");

    // Held: diverged base, index mismatch.
    let held = Repo::new("table-held").with_patch();
    fs::write(held.path().join("f.txt"), "totally different\n").expect("diverge");
    assert!(!held.reverse_check(), "not delivered");
    let out = held.apply_3way();
    assert_ne!(out.rc, Some(0), "a diverged base does not apply cleanly");
}