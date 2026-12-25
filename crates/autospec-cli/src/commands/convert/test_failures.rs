//! Whose failure is a failing test? (#3517, #3727, #4178)
//!
//! One suite run cannot tell a test the patch broke from one that fails now and then
//! under load. So a failing test is run again alone, and counts against the patch only
//! when it fails every time and does not fail on the base as well.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Output;

use autospec_core::conversion_own_tests::added_test_names;
use autospec_core::execution::test_diff::{
    diff_test_failures, isolation_reverify_args, resolve_reverification, FlakyQuarantine,
    ReverificationOutcome, ReverificationResolution, ISOLATION_RUNS,
};
use autospec_core::failure_attribution::attribute;
use autospec_core::verification::parse_test_run;

use super::gate::{
    classify_stage_failure, restore_base, run_cargo, stage_name, timeout_secs_from, GateResult,
};
use super::git::run_capture_in;

/// With more failures than this, running each alone costs more than it can save.
const MAX_ISOLATED: usize = 10;

/// The verdict on a test stage that failed, or `None` when no failure holds up alone:
/// the stage then counts as passed. Leaves the patch applied only in that case.
pub(super) fn judge(worktree: &Path, stage: &[String], text: String) -> Option<GateResult> {
    let as_before = |text| Some(classify_stage_failure(worktree, stage, text));
    let Some(failing) = named_failures(&text) else {
        return as_before(text);
    };
    if failing.is_empty() || failing.len() > MAX_ISOLATED {
        return as_before(text);
    }
    let own = own_failures(worktree, &failing);
    let Some(runs) = run_alone(worktree, stage, &failing) else {
        return as_before(text);
    };
    let alone = compare(&[], &failing, &runs);
    for line in alone.held_lines() {
        eprintln!("gate: {}", line.trim_start_matches("HELD: "));
    }
    // A test the patch adds has no history to excuse it: it failed, so it is not done.
    if own {
        return Some(charged(text, &alone));
    }
    if alone.outcome == ReverificationOutcome::Unconfirmed {
        return None;
    }

    if let Err(error) = restore_base(worktree) {
        return Some(unverifiable(stage, error));
    }
    let Some(base) = run_cargo(worktree, stage) else {
        return Some(unverifiable(
            stage,
            format!("cargo {stage:?} failed to spawn at the base"),
        ));
    };
    if base.status.code() == Some(0) {
        return Some(charged(text, &alone));
    }
    let base_text = combined(&base);
    let Some(base_failing) = named_failures(&base_text) else {
        return Some(unverifiable(
            stage,
            super::gate::first_lines(&base_text, 12),
        ));
    };
    let against_base = compare(&base_failing, &failing, &runs);
    Some(match against_base.outcome {
        ReverificationOutcome::Regression { .. } => charged(text, &against_base),
        ReverificationOutcome::Unconfirmed => unverifiable(
            stage,
            format!(
                "BASELINE-NOT-GREEN: {} test(s) fail on the base: {}",
                base_failing.len(),
                base_failing.join(", ")
            ),
        ),
    })
}

/// The failing-test set from the authoritative `failures:` block (behavior
/// 2), cross-checked against each suite's declared count. A shortfall — the
/// run declares failures the block cannot name — is a loud HELD reason, never
/// a short, silently-tolerated set. What running a test alone showed follows it.
pub(super) fn failing_tests_note(output: &str) -> String {
    let report = attribute(output);
    if !report.harness_ran {
        return "no test result line; the gate failed before any suite ran".to_string();
    }
    let findings = report.findings();
    let names = report.names();
    let base = format!(
        "gate failed: {} failing test(s) attributed from {} declared",
        names.len(),
        report.declared
    );
    let note = if findings.is_empty() {
        format!("{base}: {}", names.join(", "))
    } else {
        format!("{base} — {}", findings.join("; "))
    };
    let alone: Vec<&str> = output
        .lines()
        .filter_map(|line| line.strip_prefix("HELD: "))
        .collect();
    if alone.is_empty() {
        note
    } else {
        format!("{note} — {}", alone.join("; "))
    }
}

/// The failing tests of a run, or `None` when the run does not name all of them: a
/// target that crashed, did not compile or was stopped says nothing about its tests.
fn named_failures(text: &str) -> Option<Vec<String>> {
    let count = |prefix: &str| text.lines().filter(|l| l.starts_with(prefix)).count();
    let failed_targets =
        count("error: test failed, to rerun") + count("error: doctest failed, to rerun");
    let report = attribute(text);
    (timeout_secs_from(text).is_none()
        && report.complete()
        && failed_targets == count("test result: FAILED"))
    .then(|| report.names())
}

/// Whether one of the failing tests is one the patch itself adds.
fn own_failures(worktree: &Path, failing: &[String]) -> bool {
    let patch = run_capture_in(worktree, &["diff", "HEAD"]);
    let added = added_test_names(&patch.map(|p| combined(&p)).unwrap_or_default());
    failing.iter().any(|name| {
        let function = name.rsplit("::").next().unwrap_or(name);
        added.iter().any(|added| added == function)
    })
}

/// Whether each test failed in each of its runs alone, or `None` when one did not run.
fn run_alone(
    worktree: &Path,
    stage: &[String],
    failing: &[String],
) -> Option<BTreeMap<String, Vec<bool>>> {
    let command: Vec<String> = stage.iter().take_while(|a| *a != "--").cloned().collect();
    let mut runs = BTreeMap::new();
    for name in failing {
        let mut arguments = command.clone();
        arguments.extend(isolation_reverify_args(name));
        let mut failed = Vec::new();
        for _ in 0..ISOLATION_RUNS {
            let output = run_cargo(worktree, &arguments)?;
            let text = combined(&output);
            let names = named_failures(&text)?;
            let passed = output.status.code() == Some(0) && parse_test_run(&text).passed > 0;
            if !passed && !names.contains(name) {
                return None;
            }
            failed.push(!passed);
        }
        runs.insert(name.clone(), failed);
    }
    Some(runs)
}

/// Which of the patch's failures are new against `base` and hold up alone. Tests that
/// fail only on the base are left out: they were not run alone and charge nobody.
fn compare(
    base: &[String],
    failing: &[String],
    runs: &BTreeMap<String, Vec<bool>>,
) -> ReverificationResolution {
    let shared = base.iter().filter(|name| failing.contains(name));
    let diff = diff_test_failures(shared, failing, &FlakyQuarantine::new());
    resolve_reverification(&diff, runs).expect("every failing test was run alone")
}

fn charged(text: String, resolution: &ReverificationResolution) -> GateResult {
    GateResult::Fail(format!("{text}\n{}\n", resolution.held_lines().join("\n")))
}

fn unverifiable(stage: &[String], detail: String) -> GateResult {
    GateResult::BaseUnverifiable {
        stage: stage_name(stage),
        detail,
    }
}

fn combined(output: &Output) -> String {
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAILED: &str = "running 1 test\ntest bad ... FAILED\n\nfailures:\n\n---- bad stdout ----\n\nfailures:\n    bad\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n\nerror: test failed, to rerun pass `--lib`\n";

    #[test]
    fn a_crashed_target_leaves_the_failures_unnamed() {
        assert_eq!(named_failures(FAILED), Some(vec!["bad".to_string()]));
        let crashed = format!(
            "{FAILED}running 1 test\nerror: test failed, to rerun pass `--test a`\n\nCaused by:\n  process didn't exit successfully: `a` (signal: 6, SIGABRT: process abort signal)\n"
        );
        assert_eq!(named_failures(&crashed), None);
        assert_eq!(named_failures("error: could not compile `fixture`\n"), None);
    }

    #[test]
    fn the_hold_says_what_running_the_test_alone_showed() {
        let failing = vec!["bad".to_string()];
        let runs = BTreeMap::from([("bad".to_string(), vec![true; 3])]);
        let GateResult::Fail(text) = charged(FAILED.to_string(), &compare(&[], &failing, &runs))
        else {
            panic!("a confirmed failure is the patch's");
        };
        let note = failing_tests_note(&text);
        assert!(
            note.ends_with("new test failure -- bad (confirmed: fails 3/3 in isolation)"),
            "{note}"
        );
    }
}
