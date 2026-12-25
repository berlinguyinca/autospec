//! The per-criterion acceptance report, and what a converted PR may close
//! on the strength of it (issue #4295).
//!
//! [`acceptance_gate`](super::acceptance_gate) decides what a list of
//! statuses means. This module supplies the list, with the citation each
//! status rests on, and renders both into the PR so a reviewer sees what was
//! checked and not just that something was.
//!
//! The report is [`REPORT_FILE`], next to the run's `changes.patch`, one line
//! per criterion:
//!
//! ```text
//! 1: met | crates/api/tests/login.rs::rejects_a_bad_password
//! 2: partial | the endpoint exists; the UI does not call it yet
//! ```
//!
//! The failure direction is fixed: **a converted PR refers to its issue, and
//! closes it only when every criterion is recorded as met with a citation.**
//! An issue without a criteria list, an issue that could not be read, a
//! missing report, a malformed one, and a `met` that cites nothing all leave
//! the issue open for review.

use std::collections::BTreeMap;

use super::acceptance_gate::{
    assess, closure_body, parse_acceptance_criteria, verdict_line, CriterionStatus, Verdict,
};
use super::closure::held_for_review_pr_body;

/// The report's file name, in the same directory as `changes.patch`.
pub const REPORT_FILE: &str = "acceptance.txt";

/// Longest criterion or citation quoted in a PR body, in characters.
const QUOTE_LIMIT: usize = 300;

/// One criterion's recorded result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CriterionResult {
    pub status: CriterionStatus,
    /// What the status rests on: a test, a `file:line`, a command and its
    /// output. Empty when the report cites nothing.
    pub citation: String,
}

/// Parse a report into results keyed by 1-based criterion number.
///
/// Strict, like the `status.txt` readers: a line that cannot be read, or a
/// criterion recorded twice, fails the whole report rather than dropping a
/// result nobody would miss.
pub fn parse_report(text: &str) -> Result<BTreeMap<usize, CriterionResult>, String> {
    let mut results = BTreeMap::new();
    for (index, raw) in text.lines().enumerate() {
        let line_number = index + 1;
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (number, rest) = line
            .split_once(':')
            .ok_or_else(|| format!("line {line_number}: not 'N: status | citation'"))?;
        let number = number
            .trim()
            .parse::<usize>()
            .ok()
            .filter(|number| *number > 0)
            .ok_or_else(|| format!("line {line_number}: criterion number is not 1 or more"))?;
        let (status, citation) = rest.split_once('|').unwrap_or((rest, ""));
        let status = CriterionStatus::parse(status.trim())
            .map_err(|error| format!("line {line_number}: {error}"))?;
        let result = CriterionResult {
            status,
            citation: citation.trim().to_string(),
        };
        if results.insert(number, result).is_some() {
            return Err(format!(
                "line {line_number}: criterion {number} is recorded twice"
            ));
        }
    }
    Ok(results)
}

/// The verdict on a report: a `met` that cites nothing was asserted, not
/// checked, so it counts as unassessed.
pub fn assess_results(
    criteria: &[String],
    results: &BTreeMap<usize, CriterionResult>,
) -> Result<Verdict, String> {
    if let Some(extra) = results.keys().find(|number| **number > criteria.len()) {
        return Err(format!(
            "criterion {extra} is recorded but the issue lists {}",
            criteria.len()
        ));
    }
    let checked = |number: usize| {
        results
            .get(&number)
            .filter(|result| result.status != CriterionStatus::Met || !result.citation.is_empty())
    };
    let missing: Vec<usize> = (1..=criteria.len())
        .filter(|number| checked(*number).is_none())
        .collect();
    if !missing.is_empty() {
        return Ok(Verdict::Unassessed { missing });
    }
    let statuses: Vec<CriterionStatus> = results.values().map(|result| result.status).collect();
    Ok(assess(criteria, &statuses))
}

/// The body of a converted PR: `summary`, the result of every criterion, and
/// the trailer the verdict authorizes.
///
/// `issue_body` is `None` when the issue could not be read, `report` is
/// `None` when the run left no report.
pub fn converted_pr_body(
    issue: u64,
    summary: &str,
    issue_body: Option<&str>,
    report: Option<&str>,
) -> String {
    let held = |note: &str| {
        held_for_review_pr_body(
            issue,
            &format!("{summary}\n\n## Acceptance criteria\n\n{note}"),
        )
    };
    let Some(issue_body) = issue_body else {
        return held("Not checked: the issue could not be read.");
    };
    let criteria = parse_acceptance_criteria(issue_body);
    if criteria.is_empty() {
        return held("Not checked: the issue lists no acceptance criteria.");
    }
    let parsed = parse_report(report.unwrap_or_default())
        .and_then(|results| Ok((assess_results(&criteria, &results)?, results)));
    let (verdict, results, note) = match parsed {
        Ok((verdict, results)) => {
            let note = verdict_line(&verdict, criteria.len());
            (verdict, results, note)
        }
        Err(error) => (
            Verdict::Unassessed {
                missing: (1..=criteria.len()).collect(),
            },
            BTreeMap::new(),
            format!(
                "The run's {REPORT_FILE} could not be used: {}",
                quote(&error)
            ),
        ),
    };
    let mut section = format!("{summary}\n\n## Acceptance criteria\n\n");
    for (index, criterion) in criteria.iter().enumerate() {
        section.push_str(&result_line(criterion, results.get(&(index + 1))));
    }
    section.push('\n');
    section.push_str(&note);
    closure_body(&verdict, issue, &section).unwrap_or_else(|_| held(&note))
}

fn result_line(criterion: &str, result: Option<&CriterionResult>) -> String {
    let (mark, outcome) = match result {
        None => (' ', "not checked".to_string()),
        Some(result) if result.citation.is_empty() => (
            ' ',
            format!("{}, but nothing is cited", result.status.as_str()),
        ),
        Some(result) => (
            if result.status == CriterionStatus::Met {
                'x'
            } else {
                ' '
            },
            format!("{}: {}", result.status.as_str(), quote(&result.citation)),
        ),
    };
    format!("- [{mark}] {} ({outcome})\n", quote(criterion))
}

/// Quote text written by an issue author or an agent as inert code.
///
/// GitHub reads closing keywords and mentions anywhere in a PR body outside
/// code, so a criterion saying "Closes #12" would close issue 12 on merge.
/// The `#` goes as well, because this repository's own closing-keyword
/// readers do not know about code spans.
fn quote(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut inert: String = flat
        .chars()
        .filter(|character| !matches!(character, '`' | '#'))
        .take(QUOTE_LIMIT)
        .collect();
    if flat.chars().count() > QUOTE_LIMIT {
        inert.push('…');
    }
    format!("`{}`", inert.trim())
}

/// The staged-spec section that asks the run for the report, opening with a
/// blank line, or an empty string for an issue that lists no criteria.
pub fn report_request(issue_body: &str) -> String {
    let count = parse_acceptance_criteria(issue_body).len();
    if count == 0 {
        return String::new();
    }
    format!(
        "\n## Acceptance report\n\
         Write `{REPORT_FILE}` next to `changes.patch` in the run's output directory (not in \
         the repository), one line for each of the {count} acceptance criteria, in order:\n\n\
         `N: met | citation`, `N: partial | what is missing` or `N: deferred | why`\n\n\
         Cite the test, `file:line` or command output that shows the criterion is met. \
         The issue is closed on merge only when every criterion is met and cited.\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evidence_fidelity::closure_authorized;
    use crate::execution::closure::{has_held_for_review_marker, has_partial_fix_marker};

    const ISSUE: &str =
        "## Goal\nx\n\n## Acceptance criteria\n- [ ] login works\n- [ ] logout works\n";

    fn body(issue: Option<&str>, report: Option<&str>) -> String {
        converted_pr_body(77, "Converted.", issue, report)
    }

    fn closes(body: &str) -> bool {
        closure_authorized(body, 77).is_authorized()
    }

    #[test]
    fn every_criterion_met_and_cited_closes_the_issue() {
        let body = body(
            Some(ISSUE),
            Some("1: met | t.rs::login\n2: met | t.rs::logout\n"),
        );
        assert!(closes(&body), "{body}");
        assert!(body.ends_with("Closes #77"), "{body}");
        assert!(
            body.contains("- [x] `login works` (met: `t.rs::login`)"),
            "{body}"
        );
    }

    #[test]
    fn an_unmet_criterion_refers_and_names_what_is_missing() {
        let body = body(
            Some(ISSUE),
            Some("1: met | t.rs::login\n2: partial | no button\n"),
        );
        assert!(!closes(&body), "{body}");
        assert!(has_partial_fix_marker(&body, 77), "{body}");
        assert!(
            body.contains("- [ ] `logout works` (partial: `no button`)"),
            "{body}"
        );
    }

    #[test]
    fn whatever_was_not_checked_is_held_for_review() {
        let cases: [(Option<&str>, Option<&str>); 9] = [
            (None, Some("1: met | a\n2: met | b\n")),
            (Some("no list here"), Some("1: met | a\n")),
            (Some(ISSUE), None),
            (Some(ISSUE), Some("")),
            (Some(ISSUE), Some("1: met | a\n")),
            (Some(ISSUE), Some("1: met | a\n2: met\n")),
            (Some(ISSUE), Some("1: met | a\n2: done | b\n")),
            (Some(ISSUE), Some("1: met | a\n2: met | b\n3: met | c\n")),
            (Some(ISSUE), Some("1: met | a\n1: met | b\n2: met | c\n")),
        ];
        for (issue, report) in cases {
            let body = body(issue, report);
            assert!(!closes(&body), "{report:?}: {body}");
            assert!(has_held_for_review_marker(&body, 77), "{report:?}: {body}");
        }
    }

    #[test]
    fn quoted_text_can_neither_close_an_issue_nor_leave_its_code_span() {
        let issue = "## Acceptance criteria\n- [ ] a merge says `Closes #77` @someone\n";
        let body = body(Some(issue), Some("1: partial | Fixes #12 `x`\n"));
        assert!(!closes(&body), "{body}");
        assert!(!closure_authorized(&body, 12).is_authorized(), "{body}");
        assert!(
            body.contains("`a merge says Closes 77 @someone` (partial: `Fixes 12 x`)"),
            "{body}"
        );
    }

    #[test]
    fn the_request_names_the_file_only_for_an_issue_with_criteria() {
        assert!(report_request(ISSUE).contains("each of the 2 acceptance criteria"));
        assert_eq!(report_request("no list"), "");
    }
}
