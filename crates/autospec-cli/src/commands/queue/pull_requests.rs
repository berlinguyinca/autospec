//! The pull-request evidence the ready plan is computed from.

use autospec_core::coordination::{
    parse_remote_pull_request_page_json, PullRequestEvidence, RemoteIssue, RemotePullRequest,
};

use super::super::autonomous::gh_read::run_gh_read_with_retry;
use super::super::convert::DEFAULT_BRANCH_PREFIX;

/// The open pull requests, and the merged conversions of `candidates`.
///
/// A conversion merged without closing its issue leaves that issue open and
/// labelled. Without the second read the queue would hand out work that is
/// already on the base. Either read failing makes the evidence unavailable,
/// which holds every issue back.
pub(super) fn pull_request_evidence(repo: &str, candidates: &[RemoteIssue]) -> PullRequestEvidence {
    let open = match list_open(repo) {
        PullRequestEvidence::Available(open) => open,
        unavailable => return unavailable,
    };
    match merged_conversions(repo, candidates) {
        Ok(merged) => PullRequestEvidence::Available(open.into_iter().chain(merged).collect()),
        Err(error) => PullRequestEvidence::Unavailable(error),
    }
}

/// Merged pull requests from the converter's branches for `candidates`, asked
/// for by branch name so the answer does not depend on how old the merge is.
fn merged_conversions(
    repo: &str,
    candidates: &[RemoteIssue],
) -> Result<Vec<RemotePullRequest>, String> {
    const ISSUES_PER_QUERY: usize = 50;
    const FIELDS: &str = "{items:[.data.repository[].nodes[] | {number, state:(.state // \"\"), body:(.body // \"\")}], page_info:{has_next_page:false, end_cursor:null}}";

    let (owner, name) = repo.split_once('/').unwrap_or((repo, ""));
    let mut merged = Vec::new();
    for issues in candidates.chunks(ISSUES_PER_QUERY) {
        let output = run_gh_read_with_retry(
            &[
                "api",
                "graphql",
                "-f",
                &format!("query={}", merged_query(issues)),
                "-f",
                &format!("owner={owner}"),
                "-f",
                &format!("name={name}"),
                "--jq",
                FIELDS,
            ],
            "read merged conversions",
        )
        .map_err(|error| error.message)?;
        let page = parse_remote_pull_request_page_json(&String::from_utf8_lossy(&output.stdout))
            .map_err(|error| format!("could not parse merged conversions: {error}"))?;
        merged.extend(page.pull_requests.into_iter().filter(|pull| !pull.open));
    }
    Ok(merged)
}

fn merged_query(issues: &[RemoteIssue]) -> String {
    let fields: String = issues
        .iter()
        .map(|issue| {
            let number = issue.number;
            format!(
                "i{number}:pullRequests(headRefName:\"{DEFAULT_BRANCH_PREFIX}{number}\",states:MERGED,last:5){{nodes{{number state body}}}} "
            )
        })
        .collect();
    format!(
        "query($owner:String!,$name:String!){{repository(owner:$owner,name:$name){{{fields}}}}}"
    )
}

fn list_open(repo: &str) -> PullRequestEvidence {
    const PULL_REQUEST_QUERY: &str = "query($owner:String!,$name:String!,$endCursor:String){repository(owner:$owner,name:$name){pullRequests(first:100,after:$endCursor,states:OPEN){nodes{number state body statusCheckRollup{contexts(first:100){totalCount nodes{__typename ... on CheckRun{name status conclusion} ... on StatusContext{context state}}}}} pageInfo{hasNextPage endCursor}}}}";
    const PULL_REQUEST_FIELDS: &str = "{items:[.data.repository.pullRequests.nodes[] | {number, state:(.state // \"OPEN\"), body:(.body // \"\"), statusCheckRollup:([(.statusCheckRollup.contexts.nodes // [])[] | if .__typename == \"CheckRun\" then {name:(.name // \"\"), status:(.status // \"\"), conclusion} else {name:(.context // \"\"), status:(if (.state == \"PENDING\" or .state == \"EXPECTED\") then \"IN_PROGRESS\" else \"COMPLETED\" end), conclusion:(if (.state == \"PENDING\" or .state == \"EXPECTED\") then null else .state end)} end] + if ((.statusCheckRollup.contexts.totalCount // 0) > ((.statusCheckRollup.contexts.nodes // []) | length)) then [{name:\"incomplete check evidence\",status:\"IN_PROGRESS\",conclusion:null}] else [] end)}], page_info:{has_next_page:.data.repository.pullRequests.pageInfo.hasNextPage, end_cursor:.data.repository.pullRequests.pageInfo.endCursor}}";

    let Some((owner, name)) = repo.split_once('/') else {
        return PullRequestEvidence::Unavailable(format!(
            "GitHub repository must use OWNER/REPO form: {repo}"
        ));
    };
    if owner.is_empty() || name.is_empty() || name.contains('/') {
        return PullRequestEvidence::Unavailable(format!(
            "GitHub repository must use OWNER/REPO form: {repo}"
        ));
    }

    let mut pull_requests = Vec::new();
    let mut cursor = None;
    loop {
        let mut arguments = vec![
            "api".to_string(),
            "graphql".to_string(),
            "-f".to_string(),
            format!("query={PULL_REQUEST_QUERY}"),
            "-f".to_string(),
            format!("owner={owner}"),
            "-f".to_string(),
            format!("name={name}"),
            "--jq".to_string(),
            PULL_REQUEST_FIELDS.to_string(),
        ];
        if let Some(cursor) = &cursor {
            arguments.push("-f".to_string());
            arguments.push(format!("endCursor={cursor}"));
        }
        let argument_refs = arguments.iter().map(String::as_str).collect::<Vec<_>>();
        let output = match run_gh_read_with_retry(&argument_refs, "read pull request page") {
            Ok(output) => output,
            Err(error) => return PullRequestEvidence::Unavailable(error.message),
        };
        let pull_request_page =
            match parse_remote_pull_request_page_json(&String::from_utf8_lossy(&output.stdout)) {
                Ok(page) => page,
                Err(error) => {
                    return PullRequestEvidence::Unavailable(format!(
                        "could not parse GitHub pull request page: {error}"
                    ));
                }
            };
        pull_requests.extend(pull_request_page.pull_requests);
        if !pull_request_page.has_next_page {
            return PullRequestEvidence::Available(pull_requests);
        }
        cursor = pull_request_page.end_cursor;
    }
}
