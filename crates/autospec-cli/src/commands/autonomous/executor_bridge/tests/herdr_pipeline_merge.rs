// executor_bridge tests: the merge site and a repository enrolled in the herdr pipeline.
//
// The stand-in forge serves `.herdr/pipeline.yaml` for the default branch. At `mode: on` CI is
// the only merger, so the executor must ask for native auto-merge and must not report the
// pull request merged while its required checks are still running.

use super::support_quorum::quorum_case_with_forge;
use crate::commands::autonomous::executor_bridge as bridge;

const OPT_OUT: &str = "review_quorum:\n  required: false\n";

/// `gh api` for a readable repository whose default branch carries `pipeline` (or no file).
fn forge(pipeline: Option<&str>) -> String {
    let file = match pipeline {
        Some(text) => format!("printf '%s\\n' '{text}'; exit 0"),
        None => "echo 'gh: Not Found (HTTP 404)' >&2; exit 1".to_string(),
    };
    format!(
        "case \"$*\" in *contents/.herdr/pipeline.yaml*) {file};; *contents/*) echo 'gh: Not Found (HTTP 404)' >&2; exit 1;; *) echo '{{}}'; exit 0;; esac"
    )
}

#[cfg(unix)]
#[test]
fn executor_merge_at_pipeline_mode_on_arms_auto_merge_and_waits_for_ci() {
    let (result, _merged, phase, asked) =
        quorum_case_with_forge("herdr-on", None, Some(OPT_OUT), &forge(Some("mode: on")));
    let asked = asked.unwrap_or_else(|| panic!("the merge was never requested: {result:?}"));
    assert!(
        asked.contains("--auto"),
        "auto-merge was not requested: {asked}"
    );
    assert!(asked.contains("--match-head-commit"), "{asked}");
    assert!(
        !asked
            .split_whitespace()
            .any(|arg| arg != "--auto" && arg.starts_with("--a")),
        "an enrolled repository must not be merged with administrator rights: {asked}"
    );
    // The stand-in pull request stays OPEN, as a real one does until its checks finish.
    let failure = result.expect_err("an armed pull request is not merged yet");
    assert_eq!(
        failure.kind,
        bridge::BridgeFailureKind::Transient,
        "armed and waiting is retried, not escalated to a human: {failure:?}"
    );
    assert_ne!(phase, bridge::BridgePhase::Merged);
}

#[cfg(unix)]
#[test]
fn executor_merge_without_enrolment_does_not_ask_for_auto_merge() {
    for (name, pipeline) in [
        ("herdr-absent", None),
        ("herdr-shadow", Some("mode: shadow")),
    ] {
        let (result, _merged, _phase, asked) =
            quorum_case_with_forge(name, None, Some(OPT_OUT), &forge(pipeline));
        let asked =
            asked.unwrap_or_else(|| panic!("{name}: the merge was never requested: {result:?}"));
        assert!(!asked.contains("--auto"), "{name}: {asked}");
        assert!(asked.contains("--match-head-commit"), "{name}: {asked}");
    }
}

#[cfg(unix)]
#[test]
fn executor_merge_refuses_a_pipeline_file_it_cannot_understand() {
    let (result, _merged, _phase, asked) = quorum_case_with_forge(
        "herdr-malformed",
        None,
        Some(OPT_OUT),
        &forge(Some("mode: sometimes")),
    );
    let failure = result.expect_err("a malformed pipeline file must not merge");
    assert_eq!(failure.kind, bridge::BridgeFailureKind::InvariantNeedsHuman);
    assert_eq!(asked, None, "nothing may be merged or armed");
}
