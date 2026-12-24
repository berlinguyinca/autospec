//! `autospec lint reachability` reports capability nothing calls (#4092).
//!
//! Two findings were closed on modules with zero callers, so the symptoms they
//! were filed for went unchanged. These tests drive the real binary over a
//! throwaway workspace: an uncalled public module is reported with
//! `reachability: none`, gaining a caller clears it, and a patch that adds an
//! uncalled module is reported on its own.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

#[path = "support/temp_directory.rs"]
mod temp_directory;

/// A workspace with one library crate (`heartbeat`, `closure`) and one binary
/// crate that calls only `closure`. Removed on drop.
struct Workspace(PathBuf);

impl Workspace {
    fn new(tag: &str) -> Self {
        let workspace = Self(temp_directory::unique(tag));
        workspace.write("crates/demo/src/lib.rs", "pub mod closure;\npub mod heartbeat;\n");
        workspace.write("crates/demo/src/closure.rs", "pub fn close() {}\n");
        workspace.write("crates/demo/src/heartbeat.rs", "pub fn beat() {}\n");
        workspace.write("crates/demo/tests/heartbeat.rs", "use demo::heartbeat::beat;\n");
        workspace.write("crates/cli/src/main.rs", "fn main() { demo::closure::close(); }\n");
        workspace
    }

    fn write(&self, relative: &str, text: &str) -> PathBuf {
        let path = self.0.join(relative);
        fs::create_dir_all(path.parent().expect("parent")).expect("create dir");
        fs::write(&path, text).expect("write file");
        path
    }

    fn lint(&self, extra: &[&str]) -> Output {
        run(&self.0, extra)
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run(root: &Path, extra: &[&str]) -> Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_autospec"))
        .args(["lint", "reachability", "--root"])
        .arg(root)
        .args(extra)
        .output()
        .expect("autospec runs")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn an_uncalled_public_module_is_reported_and_the_total_is_printed() {
    let workspace = Workspace::new("lint-reachability-none");
    let output = workspace.lint(&[]);
    let out = stdout(&output);

    assert_eq!(output.status.code(), Some(0), "report-only: {out}");
    assert!(out.contains("reachability: none — crates/demo::heartbeat"), "{out}");
    assert!(!out.contains("crates/demo::closure"), "a called module is not listed: {out}");
    assert!(out.contains("2 public module(s), 1 with no caller"), "{out}");
}

#[test]
fn a_module_gaining_a_caller_clears_the_report() {
    let workspace = Workspace::new("lint-reachability-cleared");
    workspace.write("crates/cli/src/topup.rs", "pub fn tick() { demo::heartbeat::beat(); }\n");
    let out = stdout(&workspace.lint(&[]));

    assert!(!out.contains("reachability: none"), "{out}");
    assert!(out.contains("2 public module(s), 0 with no caller"), "the zero is printed: {out}");
}

#[test]
fn a_patch_adding_an_uncalled_public_module_is_reported() {
    let workspace = Workspace::new("lint-reachability-patch");
    let diff = workspace.write(
        "added.diff",
        "--- a/crates/demo/src/lib.rs\n+++ b/crates/demo/src/lib.rs\n@@ -1 +1,2 @@\n pub mod closure;\n+pub mod heartbeat;\n",
    );
    let output = workspace.lint(&["--json", "--diff-file", diff.to_str().expect("UTF-8 path")]);
    let report: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("the report is JSON");

    assert_eq!(report["public_modules"], 1, "only the module the patch adds");
    assert_eq!(report["unreachable"], 1);
    assert_eq!(report["modules"][0]["module"], "heartbeat");
    assert_eq!(report["modules"][0]["callers"], 0);
}

#[test]
fn a_root_with_nothing_to_survey_is_an_error_not_a_clean_report() {
    let empty = Workspace(temp_directory::unique("lint-reachability-empty"));
    let output = empty.lint(&[]);
    assert_eq!(output.status.code(), Some(2), "{}", stdout(&output));
    assert!(String::from_utf8_lossy(&output.stderr).contains("nothing was surveyed"));
}

/// The command surveys this repository: it has public modules, and the total
/// is a number a periodic run can watch.
#[test]
fn the_repository_itself_is_surveyed() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = run(&root, &[]);
    let out = stdout(&output);
    assert_eq!(output.status.code(), Some(0), "{out}");
    let summary = out.lines().last().unwrap_or_default();
    assert!(summary.starts_with("module reachability: "), "{out}");
    assert!(!summary.starts_with("module reachability: 0 "), "{summary}");
}
