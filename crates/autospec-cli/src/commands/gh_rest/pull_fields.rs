//! REST objects as the `--json` fields of `gh pr`.

use serde_json::{json, Value};

use super::api::Api;
use super::repo::Repo;
use super::{checks, fields, Outcome};

/// Fields that only the single pull request endpoint answers, not the list.
const DETAIL: &[&str] = &[
    "additions",
    "deletions",
    "changedFiles",
    "mergeable",
    "mergeStateStatus",
    "mergedBy",
];

pub(super) fn needs_detail(names: &[String]) -> bool {
    names.iter().any(|name| DETAIL.contains(&name.as_str()))
}

pub(super) fn state(raw: &Value) -> &'static str {
    if !raw["merged_at"].is_null() {
        "MERGED"
    } else if raw["state"] == "closed" {
        "CLOSED"
    } else {
        "OPEN"
    }
}

fn mergeable(raw: &Value) -> &'static str {
    match raw["mergeable"].as_bool() {
        Some(true) => "MERGEABLE",
        Some(false) => "CONFLICTING",
        None => "UNKNOWN",
    }
}

fn merge_commit(raw: &Value) -> Value {
    // For an open pull request the API names a trial merge here, which `gh` does not show.
    if raw["merged_at"].is_null() {
        Value::Null
    } else {
        json!({"oid": raw["merge_commit_sha"]})
    }
}

fn branch(raw: &Value, name: &str) -> Option<Value> {
    let (head, base) = (&raw["head"], &raw["base"]);
    Some(match name {
        "headRefName" => head["ref"].clone(),
        "headRefOid" => head["sha"].clone(),
        "baseRefName" => base["ref"].clone(),
        "baseRefOid" => base["sha"].clone(),
        "headRepository" => json!({"id": head["repo"]["node_id"], "name": head["repo"]["name"]}),
        "headRepositoryOwner" => json!({"login": head["user"]["login"]}),
        "isCrossRepository" => json!(head["repo"]["full_name"] != base["repo"]["full_name"]),
        _ => return None,
    })
}

fn related(api: &Api, repo: &Repo, raw: &Value, name: &str) -> Outcome<Option<Value>> {
    let (tail, map): (&str, fn(&Value) -> Value) = match name {
        "files" => (
            "files",
            |file| json!({"path": file["filename"], "additions": file["additions"], "deletions": file["deletions"]}),
        ),
        "commits" => ("commits", |entry| {
            let message = entry["commit"]["message"].as_str().unwrap_or_default();
            let (headline, body) = message.split_once('\n').unwrap_or((message, ""));
            json!({"oid": entry["sha"], "messageHeadline": headline, "messageBody": body.trim_start(),
                "committedDate": entry["commit"]["committer"]["date"]})
        }),
        "reviews" => ("reviews", |review| {
            json!({"id": review["node_id"], "author": fields::user(&review["user"]),
                "state": review["state"], "body": review["body"],
                "submittedAt": review["submitted_at"], "commit": {"oid": review["commit_id"]}})
        }),
        _ => return Ok(None),
    };
    let path = repo.path(&format!("pulls/{}/{tail}", raw["number"]));
    let found = api.pages(&path, None, usize::MAX, |_| true)?;
    Ok(Some(found.iter().map(map).collect()))
}

pub(super) fn pull(api: &Api, repo: &Repo, raw: &Value, name: &str) -> Outcome<Option<Value>> {
    if let Some(value) = branch(raw, name) {
        return Ok(Some(value));
    }
    Ok(Some(match name {
        "state" => json!(state(raw)),
        "isDraft" => raw["draft"].clone(),
        "mergedAt" => raw["merged_at"].clone(),
        "mergedBy" => fields::user(&raw["merged_by"]),
        "mergeCommit" => merge_commit(raw),
        "mergeable" => json!(mergeable(raw)),
        "mergeStateStatus" => json!(fields::upper(&raw["mergeable_state"])),
        "additions" | "deletions" => raw[name].clone(),
        "changedFiles" => raw["changed_files"].clone(),
        "statusCheckRollup" => checks::rollup(api, repo, &raw["head"]["sha"])?,
        "closingIssuesReferences" => closing(repo, raw["body"].as_str().unwrap_or_default()),
        _ => match related(api, repo, raw, name)? {
            Some(value) => value,
            None => return fields::common(api, repo, raw, name),
        },
    }))
}

fn closing_target(repo: &Repo, word: &str) -> Option<(Repo, u64)> {
    let word = word.trim_end_matches(|c: char| !c.is_ascii_alphanumeric());
    if let Some((prefix, number)) = word.split_once('#') {
        let named = if prefix.is_empty() {
            Some(repo.clone())
        } else {
            Repo::parse(prefix)
        };
        return Some((named?, number.parse().ok()?));
    }
    let (address, number) = word
        .strip_prefix("https://github.com/")?
        .split_once("/issues/")?;
    Some((Repo::parse(address)?, number.parse().ok()?))
}

/// GraphQL alone knows the linked issues, so read GitHub's closing keywords from the text.
fn closing(repo: &Repo, body: &str) -> Value {
    const KEYWORDS: &[&str] = &[
        "close", "closes", "closed", "fix", "fixes", "fixed", "resolve", "resolves", "resolved",
    ];
    let words = body.split_whitespace().collect::<Vec<_>>();
    let mut found: Vec<Value> = Vec::new();
    for pair in words.windows(2) {
        let keyword = pair[0].trim_start_matches(|c: char| !c.is_ascii_alphanumeric());
        let keyword = keyword.trim_end_matches(':').to_lowercase();
        if !KEYWORDS.contains(&keyword.as_str()) {
            continue;
        }
        let Some((owner, number)) = closing_target(repo, pair[1]) else {
            continue;
        };
        let entry = json!({
            "number": number, "url": format!("https://github.com/{owner}/issues/{number}"),
            "repository": {"name": owner.name, "owner": {"login": owner.owner}},
        });
        if !found.contains(&entry) {
            found.push(entry);
        }
    }
    Value::Array(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_linked_issues_as_github_does() {
        let repo = Repo::parse("acme/app").unwrap();
        let body =
            "Closes #12.\n- fixes: other/lib#3, Resolves https://github.com/acme/app/issues/9\n\
                    closes #12\nSee #44, discloses #5 and fix the bug";
        let numbers = closing(&repo, body);
        let numbers = numbers.as_array().unwrap().iter();
        let numbers = numbers.map(|entry| entry["number"].as_u64().unwrap());
        assert_eq!(numbers.collect::<Vec<_>>(), [12, 3, 9]);
    }

    #[test]
    fn a_closed_pull_request_is_merged_only_with_a_merge_time() {
        assert_eq!(
            state(&json!({"state": "closed", "merged_at": "2026-01-01"})),
            "MERGED"
        );
        assert_eq!(
            state(&json!({"state": "closed", "merged_at": null})),
            "CLOSED"
        );
        assert_eq!(
            merge_commit(&json!({"merged_at": null, "merge_commit_sha": "a"})),
            Value::Null
        );
    }
}
