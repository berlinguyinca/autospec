//! Integration tests for the `autospec resilience state-check` subcommand.
//!
//! These tests verify that compat_lifecycle::task_state_from_work is wired
//! into a non-test caller reachable from the public CLI entry point.

use std::process::{Command, Stdio};

fn autospec() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_autospec"));
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());
    cmd
}

#[test]
fn state_check_maps_merged_to_verified() {
    let output = autospec()
        .args(["resilience", "state-check", "--state", "MERGED", "--json"])
        .output()
        .expect("run state-check");

    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    let json: serde_json::Value = serde_json::from_str(&stdout).expect("valid JSON");

    assert_eq!(json["work_state"], "MERGED");
    assert_eq!(json["task_state"], "Verified");
    assert!(json["non_happy"].is_null());
}

#[test]
fn state_check_maps_created_to_defined() {
    let output = autospec()
        .args(["resilience", "state-check", "--state", "CREATED"])
        .output()
        .expect("run state-check");

    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);

    assert!(stdout.contains("work_state: CREATED"));
    assert!(stdout.contains("task_state: Defined"));
}

#[test]
fn state_check_applies_non_happy_overlay() {
    let output = autospec()
        .args([
            "resilience",
            "state-check",
            "--state",
            "RUNNING",
            "--non-happy",
            "BLOCKED",
            "--json",
        ])
        .output()
        .expect("run state-check");

    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    let json: serde_json::Value = serde_json::from_str(&stdout).expect("valid JSON");

    assert_eq!(json["work_state"], "RUNNING");
    assert_eq!(json["non_happy"], "Blocked");
    assert_eq!(json["task_state"], "Blocked");
}

#[test]
fn state_check_maps_claimed_to_leased_demonstrating_lossy_round_trip() {
    let output = autospec()
        .args(["resilience", "state-check", "--state", "CLAIMED", "--json"])
        .output()
        .expect("run state-check");

    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    let json: serde_json::Value = serde_json::from_str(&stdout).expect("valid JSON");

    assert_eq!(json["work_state"], "CLAIMED");
    assert_eq!(json["task_state"], "Leased");
    // Claimed does not round-trip exactly: it collapses onto Leased,
    // which work_state_from_task maps back to Delivered, not Claimed.
}

#[test]
fn state_check_maps_reviewed_to_awaiting_review() {
    let output = autospec()
        .args(["resilience", "state-check", "--state", "REVIEWED", "--json"])
        .output()
        .expect("run state-check");

    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    let json: serde_json::Value = serde_json::from_str(&stdout).expect("valid JSON");

    assert_eq!(json["work_state"], "REVIEWED");
    assert_eq!(json["task_state"], "AwaitingReview");
    // Reviewed does not round-trip exactly: it collapses onto AwaitingReview,
    // which work_state_from_task maps back to Validated, not Reviewed.
}

#[test]
fn state_check_rejects_unknown_state() {
    let output = autospec()
        .args(["resilience", "state-check", "--state", "INVALID"])
        .output()
        .expect("run state-check");

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("--state <STATE> is required"));
}

#[test]
fn state_check_rejects_unknown_non_happy() {
    let output = autospec()
        .args([
            "resilience",
            "state-check",
            "--state",
            "RUNNING",
            "--non-happy",
            "INVALID",
        ])
        .output()
        .expect("run state-check");

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("unknown --non-happy: INVALID"));
}

#[test]
fn state_check_all_happy_states_are_reachable() {
    let states = [
        "CREATED",
        "ASSIGNED",
        "DELIVERED",
        "CLAIMED",
        "RUNNING",
        "COMPLETED",
        "VALIDATED",
        "REVIEWED",
        "MERGED",
    ];

    for state in states {
        let output = autospec()
            .args(["resilience", "state-check", "--state", state, "--json"])
            .output()
            .expect("run state-check");

        assert!(
            output.status.success(),
            "state {state} must succeed: stderr={}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        let json: serde_json::Value =
            serde_json::from_str(&stdout).unwrap_or_else(|_| panic!("state {state}: invalid JSON"));
        assert!(
            json["task_state"].is_string(),
            "state {state} must map to a TaskState"
        );
    }
}