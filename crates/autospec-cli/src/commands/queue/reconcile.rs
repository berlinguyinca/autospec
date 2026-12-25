//! `autospec queue reconcile`: open issues whose work is already merged.
//!
//! A merged pull request that does not close its issue leaves the decision to
//! somebody. This lists the issues waiting for one, so that finished work does
//! not pile up in the tracker (issues #4184 and #4295). It only reads.

use std::collections::{BTreeMap, BTreeSet};

use autospec_core::execution::backlog::{issue_number_from_trailer, PrRecord, PrState};
use autospec_core::execution::closure::{
    merged_but_open, TrackerDiscrepancy, TrackerDiscrepancyKind,
};
use serde::Deserialize;
use serde_json::json;

use super::super::autonomous::gh_read::run_gh_read_with_retry;
use super::{infer_repo, next_value, CommandFailure};

const PAGE_SIZE: usize = 100;

#[derive(Deserialize)]
struct Issue {
    number: u64,
    title: String,
    pull_request: bool,
}

#[derive(Deserialize)]
struct Pull {
    number: u64,
    branch: String,
    body: String,
    merged: bool,
}

struct Finding {
    pull: u64,
    found: TrackerDiscrepancy,
}

/// The order of the report: what needs the least work to close comes first.
const SECTIONS: [(TrackerDiscrepancyKind, &str, &str); 4] = [
    (
        TrackerDiscrepancyKind::DeliveredButOpen,
        "delivered",
        "Merged with a closing keyword, but still open (reopened, or never closed)",
    ),
    (
        TrackerDiscrepancyKind::HeldForReview,
        "held_for_review",
        "Merged, waiting for someone to verify the acceptance criteria",
    ),
    (
        TrackerDiscrepancyKind::PartialFix,
        "partial_fix",
        "Partly merged, the remainder is open",
    ),
    (
        TrackerDiscrepancyKind::NoClosureDecision,
        "no_decision",
        "Mentioned by a merged pull request that does not say whether it finishes the issue",
    ),
];

pub(super) fn run(args: &[String]) -> Result<(), CommandFailure> {
    let mut repo = None;
    let mut as_json = false;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--repo" => repo = Some(next_value(args, &mut index, "--repo")?),
            "--json" => as_json = true,
            "--help" | "-h" if args.len() == 1 => {
                println!("autospec queue reconcile [--repo OWNER/REPO] [--json]\n\nList open issues whose work a merged pull request already carries. Read-only.");
                return Ok(());
            }
            option => {
                return Err(CommandFailure::diagnostic(format!(
                    "unknown autospec queue reconcile option: {option}"
                )))
            }
        }
        index += 1;
    }
    let repo = repo.map_or_else(infer_repo, Ok)?;
    let titles = open_issues(&repo)?;
    let findings = findings(&repo, &titles)?;
    if as_json {
        println!("{}", render_json(&repo, &titles, &findings));
    } else {
        print!("{}", render_text(&repo, &titles, &findings));
    }
    Ok(())
}

fn open_issues(repo: &str) -> Result<BTreeMap<u64, String>, CommandFailure> {
    const FIELDS: &str =
        "[.[] | {number, title:(.title // \"\"), pull_request:(.pull_request != null)}]";
    let mut titles = BTreeMap::new();
    for page in 1.. {
        let endpoint = format!("repos/{repo}/issues?state=open&per_page={PAGE_SIZE}&page={page}");
        let issues: Vec<Issue> = read_page(&endpoint, FIELDS)?;
        let last = issues.len() < PAGE_SIZE;
        titles.extend(
            issues
                .into_iter()
                .filter(|issue| !issue.pull_request)
                .map(|issue| (issue.number, issue.title)),
        );
        if last {
            break;
        }
    }
    Ok(titles)
}

/// Read closed pull requests newest first, down to the oldest open issue:
/// issues and pull requests share one number sequence, so an older one cannot
/// carry the work of any open issue.
fn findings(repo: &str, titles: &BTreeMap<u64, String>) -> Result<Vec<Finding>, CommandFailure> {
    const FIELDS: &str = "[.[] | {number, branch:(.head.ref // \"\"), body:(.body // \"\"), merged:(.merged_at != null)}]";
    let open: BTreeSet<u64> = titles.keys().copied().collect();
    let mut found = Vec::new();
    let Some(oldest) = open.first().copied() else {
        return Ok(found);
    };
    for page in 1.. {
        let endpoint = format!(
            "repos/{repo}/pulls?state=closed&sort=created&direction=desc&per_page={PAGE_SIZE}&page={page}"
        );
        let pulls: Vec<Pull> = read_page(&endpoint, FIELDS)?;
        let last = pulls.len() < PAGE_SIZE || pulls.iter().any(|pull| pull.number < oldest);
        for pull in pulls.iter().filter(|pull| pull.merged) {
            found.extend(
                merged_but_open(&open, &records(pull))
                    .into_iter()
                    .map(|found| Finding {
                        pull: pull.number,
                        found,
                    }),
            );
        }
        if last {
            break;
        }
    }
    found.sort_by_key(|finding| (finding.found.issue, finding.pull));
    Ok(found)
}

/// One record per issue the body's trailers name: a pull request may close
/// one issue and refer to two more.
fn records(pull: &Pull) -> Vec<PrRecord> {
    pull.body
        .lines()
        .filter_map(issue_number_from_trailer)
        .collect::<BTreeSet<u64>>()
        .into_iter()
        .map(|issue| PrRecord {
            head_branch: pull.branch.clone(),
            linked_issue: Some(issue),
            description: pull.body.clone(),
            state: PrState::Merged,
        })
        .collect()
}

fn read_page<T: serde::de::DeserializeOwned>(
    endpoint: &str,
    fields: &str,
) -> Result<Vec<T>, CommandFailure> {
    let output = run_gh_read_with_retry(
        &["api", "--method", "GET", endpoint, "--jq", fields],
        "queue reconcile read",
    )?;
    serde_json::from_slice(&output.stdout).map_err(|error| {
        CommandFailure::diagnostic(format!("could not parse GitHub page {endpoint}: {error}"))
    })
}

fn render_json(repo: &str, titles: &BTreeMap<u64, String>, findings: &[Finding]) -> String {
    let items: Vec<_> = findings
        .iter()
        .map(|finding| {
            let kind = SECTIONS
                .iter()
                .find(|(kind, _, _)| *kind == finding.found.kind)
                .map(|(_, name, _)| *name);
            json!({
                "issue": finding.found.issue,
                "title": titles.get(&finding.found.issue),
                "pull_request": finding.pull,
                "branch": finding.found.pr_branch,
                "kind": kind,
            })
        })
        .collect();
    json!({"repo": repo, "open_issues": titles.len(), "merged_but_open": items}).to_string()
}

fn render_text(repo: &str, titles: &BTreeMap<u64, String>, findings: &[Finding]) -> String {
    let issues: BTreeSet<u64> = findings.iter().map(|finding| finding.found.issue).collect();
    let mut text = format!(
        "{repo}: {} of {} open issues have merged work\n",
        issues.len(),
        titles.len()
    );
    for (kind, _, heading) in SECTIONS {
        let mut pulls: BTreeMap<u64, Vec<String>> = BTreeMap::new();
        for finding in findings.iter().filter(|finding| finding.found.kind == kind) {
            pulls
                .entry(finding.found.issue)
                .or_default()
                .push(format!("#{}", finding.pull));
        }
        if pulls.is_empty() {
            continue;
        }
        text.push_str(&format!("\n{heading}: {}\n", pulls.len()));
        for (issue, pulls) in pulls {
            let title = titles.get(&issue).map_or("", String::as_str);
            text.push_str(&format!(
                "  #{issue} {title} (merged: {})\n",
                pulls.join(", ")
            ));
        }
    }
    text
}
