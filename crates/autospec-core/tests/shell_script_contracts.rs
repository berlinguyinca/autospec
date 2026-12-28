//! Behaviour of repository scripts that a text match cannot prove.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fixture(label: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("autospec-script-{label}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).expect("fixture");
    root
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// Issue #4658: an issue `queue ready` will not admit is counted, and one that
/// already has a pull request is in neither count.
#[test]
fn the_queue_refresh_counts_the_dispatchable_issues_nobody_reviewed() {
    let work = fixture("refresh");
    let gh = work.join("gh");
    fs::write(
        &gh,
        r#"#!/bin/sh
case "$2" in
  *page=[2-9]*) echo '[]' ;;
  *pulls*) echo '[{"head":{"ref":"fix/issue-1"},"body":""},{"head":{"ref":"fix/issue-2"},"body":""}]' ;;
  *issues\?*) echo '[{"number":1,"labels":[{"name":"safety:reviewed"}]},{"number":2,"labels":[]},
    {"number":3,"labels":[{"name":"safety:reviewed"}]},{"number":4,"labels":[{"name":"auto-implement"}]},
    {"number":5},{"number":6,"labels":[],"pull_request":{}}]' ;;
  *issues/*) echo '{"number":0,"body":"spec"}' ;;
  *) echo '{"full_name":"me/repo","name":"auto-implement"}' ;;
esac
"#,
    )
    .expect("gh");
    assert!(Command::new("chmod")
        .args(["+x", gh.to_str().unwrap()])
        .status()
        .expect("chmod")
        .success());
    let path = format!("{}:{}", work.display(), std::env::var("PATH").unwrap());
    let output = Command::new("bash")
        .arg(repo_root().join("scripts/refresh-queue.sh"))
        .args(["--repo", "me/repo", "--out"])
        .arg(work.join("queue.json"))
        .arg("--spec-dir")
        .arg(work.join("specs"))
        .env("PATH", path)
        .output()
        .expect("refresh-queue");

    let report = text(&output);
    assert!(output.status.success(), "{report}");
    assert!(report.contains("queue: 0 -> 3,"), "{report}");
    assert!(report.contains("\nunreviewed: 2, "), "{report}");
    let _ = fs::remove_dir_all(&work);
}

/// Issue #4295: work that merged without closing its issue is not queued again,
/// neither by the refresh nor by the check right before a dispatch.
#[test]
fn an_issue_whose_conversion_merged_without_closing_it_is_not_dispatched_again() {
    let work = fixture("merged-hold");
    let stub = |name: &str, script: &str| {
        let path = work.join(name);
        fs::write(&path, script).expect(name);
        assert!(Command::new("chmod")
            .args(["+x", path.to_str().unwrap()])
            .status()
            .expect("chmod")
            .success());
    };
    stub(
        "gh",
        r##"#!/bin/sh
case "$2" in
  *page=[2-9]*) echo '[]' ;;
  *head=me:conv-1\&*) echo '[{"number":90,"head":{"ref":"conv-1"},"merged_at":"2026-01-01T00:00:00Z","body":"Refs #1 (NOT closing: held for supervisor review; x)"}]' ;;
  *head=me:conv-2\&*) echo '[{"number":91,"head":{"ref":"conv-2"},"merged_at":null,"body":"Refs #2 (does not close it)"}]' ;;
  *pulls*) echo '[]' ;;
  *issues\?*) echo '[{"number":1,"labels":[]},{"number":2,"labels":[]},{"number":3,"labels":[]}]' ;;
  *issues/*) echo '{"number":0,"body":"spec"}' ;;
  *) echo '{"full_name":"me/repo","name":"auto-implement"}' ;;
esac
"##,
    );
    stub(
        "autospec",
        r#"#!/bin/sh
echo '{"merged_but_open":[{"issue":1,"branch":"conv-1","kind":"held_for_review"},{"issue":3,"branch":"someone/else","kind":"partial_fix"}]}'
"#,
    );
    let refresh = |args: &[&str]| {
        Command::new("bash")
            .arg(repo_root().join("scripts/refresh-queue.sh"))
            .args(["--repo", "me/repo", "--out"])
            .arg(work.join("queue.json"))
            .arg("--spec-dir")
            .arg(work.join("specs"))
            .args(args)
            .env(
                "PATH",
                format!("{}:{}", work.display(), std::env::var("PATH").unwrap()),
            )
            .env("AUTOSPEC_QUEUE_BIN", work.join("autospec"))
            .output()
            .expect("refresh-queue")
    };

    let report = text(&refresh(&[]));
    assert!(report.contains("held 1 issues"), "{report}");
    let queue = fs::read_to_string(work.join("queue.json")).expect("queue");
    assert!(!queue.contains("\"number\":1"), "{queue}");
    assert!(
        queue.contains("\"number\":2") && queue.contains("\"number\":3"),
        "{queue}"
    );

    let refused = refresh(&["--check", "1"]);
    assert_eq!(refused.status.code(), Some(2), "{}", text(&refused));
    assert!(text(&refused).contains("already has a merged PR: #90"));
    // A pull request that was closed unmerged delivered nothing.
    assert_eq!(refresh(&["--check", "2"]).status.code(), Some(0));
    let _ = fs::remove_dir_all(&work);
}

/// Issue #3333: the confidence the verifier reports is the detector's.
#[test]
fn the_verifier_reports_the_confidence_the_stack_detector_wrote() {
    let work = fixture("verifier");
    let reports = work.join(".autospec/reports");
    fs::create_dir_all(&reports).expect("reports");
    fs::write(
        work.join("package.json"),
        r#"{"dependencies":{"@vitejs/plugin-react":"1","react":"1","typescript":"1"},"devDependencies":{"vite":"1"}}"#,
    )
    .expect("package.json");
    fs::write(
        reports.join("worker-recipe-execution.json"),
        r#"{"schema":1,"issue":"1","recipe_id":"settings-page-scaffold","capability":"settings_scaffold","status":"refused"}"#,
    )
    .expect("execution");
    let run = |script: &str, args: &[&str]| {
        Command::new("bash")
            .arg(repo_root().join("scripts").join(script))
            .args(["--repo-root", work.to_str().unwrap()])
            .args(args)
            .output()
            .expect(script)
    };
    let detected = run("autospec-detect-stack-profile.sh", &[]);
    assert!(detected.status.success(), "{}", text(&detected));
    // Its exit code is the review's verdict, which is not what is tested here.
    let verified = run(
        "autospec-verify-worker-pr.sh",
        &["--dry-run", "--issue", "1"],
    );

    let read = |path: PathBuf| -> serde_json::Value {
        let body = fs::read(&path).unwrap_or_else(|_| panic!("{}", text(&verified)));
        serde_json::from_slice(&body).expect("json")
    };
    let profile = read(work.join(".autospec/state/stack-profile.json"));
    let written = profile["primary_profile"]["confidence"]
        .as_f64()
        .expect("confidence");
    assert!(written > 0.0);
    let report = read(reports.join("verifier-report.json"));
    let review = report["dimensions"]
        .as_array()
        .and_then(|all| {
            all.iter()
                .find(|one| one["dimension"] == "stack_profile_review")
        })
        .expect("stack_profile_review");
    let evidence = review["evidence"].to_string();
    assert!(
        evidence.contains(&format!("confidence={written:.2}")),
        "{evidence}"
    );
    let _ = fs::remove_dir_all(&work);
}

/// Issue #2755: one kill implementation, sourced by every caller.
#[test]
fn every_kill_tree_caller_sources_the_shared_helper_and_defines_none() {
    let scripts = repo_root().join("scripts");
    let mut callers = Vec::new();
    for entry in fs::read_dir(&scripts).expect("scripts").flatten() {
        let path = entry.path();
        let body = fs::read_to_string(&path).unwrap_or_default();
        let code: Vec<&str> = body
            .lines()
            .map(str::trim)
            .filter(|line| !line.starts_with('#'))
            .collect();
        if !code.iter().any(|line| line.contains("autospec_kill_")) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        assert!(
            code.iter()
                .any(|line| line.contains("lib/autospec-process-tree.sh")),
            "{name} does not source the helper"
        );
        assert!(
            !code
                .iter()
                .any(|line| line.contains("kill_tree()") || line.contains("_pt_")),
            "{name} has its own kill function or uses the helper's internals"
        );
        callers.push(name);
    }
    callers.sort();
    assert_eq!(
        callers,
        [
            "autospec-autonomous-explore-drain.sh",
            "autospec-autonomous-run-drain.sh",
            "autospec-autonomous-verify-drain.sh",
            "autospec-explore.sh"
        ]
    );
}

/// Issue #2755: a child in its own group dies with its orphans; a child in the
/// caller's group dies without taking the caller along.
#[test]
fn killing_a_child_tree_never_signals_the_callers_own_group() {
    let helper = repo_root().join("scripts/lib/autospec-process-tree.sh");
    for launcher in ["", "setsid"] {
        let script = format!(
            r#"source '{}'
            {launcher} bash -c 'sleep 60 & echo $!; wait' > "$1" &
            child=$!
            until [ -s "$1" ]; do sleep 0.05; done
            grandchild=$(cat "$1")
            autospec_kill_child_tree "$child"
            wait "$child" 2>/dev/null
            sleep 0.2
            for pid in "$child" "$grandchild"; do
                case "$(ps -o stat= -p "$pid" 2>/dev/null)" in ''|Z*) ;; *) echo "alive $pid" ;; esac
            done
            echo survived"#,
            helper.display()
        );
        let work = fixture("kill");
        let output = Command::new("bash")
            .args(["-c", &script, "test"])
            .arg(work.join("pid"))
            .output()
            .expect("bash");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).trim(),
            "survived",
            "launcher {launcher:?}: {}",
            text(&output)
        );
        let _ = fs::remove_dir_all(&work);
    }
}
