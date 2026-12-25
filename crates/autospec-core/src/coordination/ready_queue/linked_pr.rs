//! Which pull request, if any, already covers an issue.

use super::PullRequestEvidence;
use crate::execution::closure::{has_held_for_review_marker, has_partial_fix_marker};

pub(super) enum LinkedPr {
    None,
    Open(u64),
    /// Merged without closing the issue: the work is on the base and somebody
    /// has to verify it. Dispatching the issue again would redo it.
    MergedUndecided(u64),
    Unavailable,
}

/// The pull request that holds `issue` back from dispatch, if any.
///
/// The evidence lists open pull requests and merged conversions; one that was
/// closed unmerged holds nothing and is never listed.
pub(super) fn linked_pr_with_nonterminal_checks(
    evidence: &PullRequestEvidence,
    issue: u64,
) -> LinkedPr {
    let PullRequestEvidence::Available(pull_requests) = evidence else {
        return LinkedPr::Unavailable;
    };
    let mut matching = pull_requests
        .iter()
        .filter(|pull_request| {
            pull_request.open
                && (references_issue(&pull_request.body, issue)
                    || leaves_open(&pull_request.body, issue))
                && (pull_request.checks.is_empty()
                    || pull_request.checks.iter().any(|check| {
                        !check.status.eq_ignore_ascii_case("COMPLETED")
                            || check.conclusion.is_none()
                    }))
        })
        .map(|pull_request| pull_request.number)
        .collect::<Vec<_>>();
    matching.sort_unstable();
    if let Some(number) = matching.first() {
        return LinkedPr::Open(*number);
    }
    pull_requests
        .iter()
        .filter(|pull_request| !pull_request.open && leaves_open(&pull_request.body, issue))
        .map(|pull_request| pull_request.number)
        .max()
        .map_or(LinkedPr::None, LinkedPr::MergedUndecided)
}

/// Whether the body delivers work for `issue` and says it does not close it.
fn leaves_open(body: &str, issue: u64) -> bool {
    has_held_for_review_marker(body, issue) || has_partial_fix_marker(body, issue)
}

fn references_issue(body: &str, issue: u64) -> bool {
    let lower = body.to_ascii_lowercase();
    let issue = issue.to_string();
    [
        "close", "closed", "closes", "fix", "fixed", "fixes", "resolve", "resolved", "resolves",
    ]
    .iter()
    .any(|verb| contains_issue_reference(&lower, verb, &issue))
}

fn contains_issue_reference(text: &str, verb: &str, issue: &str) -> bool {
    let mut start = 0;
    while let Some(offset) = text[start..].find(verb) {
        let index = start + offset;
        let before = text[..index].chars().next_back();
        let mut reference_start = index + verb.len();
        while text
            .as_bytes()
            .get(reference_start)
            .is_some_and(u8::is_ascii_whitespace)
        {
            reference_start += 1;
        }
        let has_whitespace = reference_start > index + verb.len();
        let issue_start = reference_start + 1;
        let has_issue = text.as_bytes().get(reference_start) == Some(&b'#')
            && text[issue_start..].starts_with(issue);
        let after = has_issue
            .then_some(issue_start + issue.len())
            .and_then(|end| text[end..].chars().next());
        if has_whitespace
            && has_issue
            && before.is_none_or(|character| !character.is_ascii_alphanumeric())
            && after.is_none_or(|character| !character.is_ascii_digit())
        {
            return true;
        }
        start = index + verb.len();
    }
    false
}
