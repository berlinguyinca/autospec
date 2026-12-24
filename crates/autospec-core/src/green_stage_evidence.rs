//! What a *green* test stage still has to prove before the gate may pass
//! (issue #4105).
//!
//! A failure count cannot detect a failure to produce failures. "Zero failing
//! tests" has three causes -- everything passed, nothing ran, nothing compiled
//! -- and a count collapses all three into zero. The conversion gate already
//! decides on the stage's exit status first; this module is the companion
//! assertion for the exit-0 case: the stage must have *run something*. A scope
//! that executed no test is not a clean run, it is a gate that measured
//! nothing, and `0 of 0` is not a passing grade.
//!
//! The unchanged-count contradiction (#4532) is decided here as well so the
//! caller asks one question of a green stage and gets one HELD reason back.

use crate::conversion_gate::test_count_contradiction;
use crate::verification::parse_test_run;

/// The HELD reason for a test stage that exited 0, or `None` when its output
/// is evidence of a pass.
///
/// `output` is the stage's combined stdout and stderr, `scope` the cargo scope
/// tokens the gate ran at, `tests_added` the test functions the patch adds and
/// `baseline` the test count measured at the base (`Some` exactly when the
/// patch adds test functions).
pub fn green_stage_hold(
    output: &str,
    scope: &[String],
    tests_added: usize,
    baseline: Option<u64>,
) -> Option<String> {
    let aggregate = parse_test_run(output);
    let ran = aggregate.passed.saturating_add(aggregate.failed);
    if ran == 0 {
        return Some(format!(
            "gate failed: the test stage exited 0 but its scope ran no test ({}) — 0 of 0 is \
             not a pass; the scope did not measure the change (gate scope: {})",
            aggregate.evidence(),
            scope.join(" ")
        ));
    }
    let contradiction = test_count_contradiction(tests_added, baseline?, ran)?;
    Some(format!(
        "gate failed: {contradiction} (gate scope: {})",
        scope.join(" ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope() -> Vec<String> {
        vec!["-p".to_string(), "autospec-cli".to_string()]
    }

    const PASSING: &str = "\
running 3 tests
test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s
";

    #[test]
    fn a_green_stage_with_no_result_line_is_held() {
        // The incident's shape: nothing compiled, nothing ran, nothing failed.
        let reason = green_stage_hold("    Finished `test` profile\n", &scope(), 0, None)
            .expect("no results is not a pass");
        assert!(reason.contains("0 of 0 is not a pass"), "{reason}");
        assert!(reason.contains("across 0 targets"), "{reason}");
        assert!(reason.contains("gate scope: -p autospec-cli"), "{reason}");
    }

    #[test]
    fn a_green_stage_whose_targets_ran_zero_tests_is_held() {
        let output = "\
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 4 filtered out; finished in 0.00s
";
        let reason = green_stage_hold(output, &scope(), 0, None).expect("zero ran");
        assert!(reason.contains("0 passed; 0 failed across 2 targets"), "{reason}");
    }

    #[test]
    fn real_passing_tests_are_a_pass() {
        assert_eq!(green_stage_hold(PASSING, &scope(), 0, None), None);
        // A patch that adds a test and moves the count is a pass as well.
        assert_eq!(green_stage_hold(PASSING, &scope(), 1, Some(2)), None);
    }

    #[test]
    fn the_unchanged_count_contradiction_is_still_reported() {
        let reason = green_stage_hold(PASSING, &scope(), 2, Some(3)).expect("unchanged count");
        assert!(reason.starts_with("gate failed: gate contradiction:"), "{reason}");
        assert!(reason.ends_with("(gate scope: -p autospec-cli)"), "{reason}");
    }
}
