//! Read admission evidence without claiming, relabelling, or reconciling issues.
use super::*;
use autospec_core::coordination::{dependency_numbers, QueuePolicy, RemoteIssue};

pub(super) fn issues(
    repo: &str,
    ids: &[u64],
    fields: &str,
) -> Result<BTreeMap<u64, Value>, String> {
    let (owner, name) = repo.split_once('/').ok_or("invalid repository")?;
    let mut rows = BTreeMap::new();
    for chunk in ids.chunks(20) {
        let selection = chunk
            .iter()
            .map(|n| format!("i{n}:issue(number:{n}){{number state {fields}}}"))
            .collect::<Vec<_>>()
            .join(" ");
        let query = format!("query($owner:String!,$name:String!){{repository(owner:$owner,name:$name){{{selection}}}}}");
        let data = read(&[
            "api",
            "graphql",
            "-f",
            &format!("query={query}"),
            "-f",
            &format!("owner={owner}"),
            "-f",
            &format!("name={name}"),
        ])?;
        if !data["errors"].is_null() {
            return Err("incomplete GitHub issue evidence".into());
        }
        for n in chunk {
            let row = &data["data"]["repository"][format!("i{n}")];
            if row["number"] != *n || !matches!(row["state"].as_str(), Some("OPEN" | "CLOSED")) {
                return Err(format!("no verified issue #{n} in {repo}"));
            }
            rows.insert(*n, row.clone());
        }
    }
    Ok(rows)
}

fn parse_issue(number: u64, row: &Value) -> Result<RemoteIssue, String> {
    if row["labels"]["pageInfo"]["hasNextPage"] != false {
        return Err("incomplete issue label evidence".into());
    }
    let mut labels = Vec::new();
    for node in row["labels"]["nodes"]
        .as_array()
        .ok_or("missing issue labels")?
    {
        labels.push(node["name"].as_str().ok_or("invalid label")?.to_owned());
    }
    let body = row["body"].as_str().ok_or("missing dependency evidence")?;
    let mut issue = RemoteIssue::open(number, "", body, labels, "");
    issue.closed = row["state"] == "CLOSED";
    Ok(issue)
}

fn snapshot(repo: &str, ids: &[u64]) -> Result<BTreeMap<u64, RemoteIssue>, String> {
    let fetch = |numbers: &[u64]| -> Result<BTreeMap<u64, RemoteIssue>, String> {
        issues(
            repo,
            numbers,
            "body labels(first:100){nodes{name} pageInfo{hasNextPage}}",
        )?
        .into_iter()
        .map(|(id, row)| Ok((id, parse_issue(id, &row)?)))
        .collect()
    };
    let mut known = fetch(ids)?;
    // Read direct prerequisites outside the grant without adding them to its scope.
    let external: BTreeSet<_> = known
        .values()
        .filter(|issue| !issue.closed)
        .flat_map(|issue| dependency_numbers(&issue.body))
        .filter(|id| !known.contains_key(id))
        .collect();
    if external.len() > 1000 {
        return Err("too many external dependencies. Narrow the roadmap scope".into());
    }
    known.extend(fetch(&external.into_iter().collect::<Vec<_>>())?);
    Ok(known)
}

fn annotate(
    item: &mut Value,
    issue: &RemoteIssue,
    known: &BTreeMap<u64, RemoteIssue>,
    policy: &QueuePolicy,
) {
    let mut reasons = Vec::new();
    let mut admitted = false;
    for label in &issue.labels {
        let name = label.as_str();
        admitted |= name == "auto-implement" || name == "in-progress-by-bot";
        if super::super::executor_bridge::held_label(name) {
            reasons.push(name);
        }
    }
    if issue.closed {
        reasons.push("closed");
    } else if !admitted {
        reasons.push("missing auto-implement");
    }
    if item["status"] == "blocked" {
        reasons.push("pull request blocked");
    }
    let unmet = if issue.closed {
        Vec::new()
    } else {
        issue.unmet_dependencies(known, policy)
    };
    if !unmet.is_empty() {
        reasons.push("blocked_dependencies");
    }
    item["unmet_dependencies"] = json!(unmet);
    item["state"] = json!(if issue.closed { "CLOSED" } else { "OPEN" });
    item["queue_eligible"] = json!(reasons.is_empty());
    item["queue_blockers"] = json!(reasons);
}

fn policy() -> QueuePolicy {
    let mut policy = QueuePolicy::new(1, 1);
    policy.non_blocking_dependency_labels =
        crate::commands::queue::non_blocking_dependency_labels();
    policy
}

/// Count immediate changes only. An issue held for another reason, or waiting
/// for multiple prerequisites, would still be blocked after a single merge.
pub(super) fn dependency_summary(items: &[Value]) -> Result<(Vec<u64>, Vec<Value>), String> {
    let mut eligible = Vec::new();
    let mut pulls = BTreeMap::new();
    let mut impact = BTreeMap::<u64, Vec<u64>>::new();
    for item in items {
        let id = item["issue"].as_u64().ok_or("missing issue ID")?;
        if let Some(pr) = item["pr"].as_u64() {
            pulls.insert(id, pr);
        }
        if item["queue_eligible"] == true {
            eligible.push(id);
        } else if item["queue_blockers"] == json!(["blocked_dependencies"]) {
            let deps = item["unmet_dependencies"]
                .as_array()
                .ok_or("missing dependencies")?;
            if let [only] = deps.as_slice() {
                let dep = only.as_u64().ok_or("invalid prerequisite")?;
                if dep != id {
                    impact.entry(dep).or_default().push(id);
                }
            }
        }
    }
    let mut ranked: Vec<_> = impact.into_iter().collect();
    ranked.sort_by_key(|(id, ids)| (std::cmp::Reverse(ids.len()), *id));
    let rows = ranked
        .into_iter()
        .map(|(id, mut ids)| {
            ids.sort_unstable();
            json!({"issue":id,"pr":pulls.get(&id),"count":ids.len(),"unblocks":ids})
        })
        .collect();
    eligible.sort_unstable();
    Ok((eligible, rows))
}

pub(in crate::commands::autonomous) fn inventory(
    repo: &str,
    ids: &[u64],
    branch: &str,
) -> Result<Vec<Value>, String> {
    let rows = snapshot(repo, ids)?;
    let policy = policy();
    let inventory = super::super::executor_bridge::roadmap_recovery_inventory(repo, ids, branch)?;
    let mut items = inventory
        .as_array()
        .ok_or("invalid pull request inventory")?
        .clone();
    if items.len() != ids.len() {
        return Err("incomplete inventory".into());
    }
    for item in &mut items {
        let id = item["issue"].as_u64().ok_or("missing issue ID")?;
        annotate(
            item,
            rows.get(&id).ok_or("unknown issue ID")?,
            &rows,
            &policy,
        );
    }
    Ok(items)
}

pub(in crate::commands::autonomous) fn verify_issue(repo: &str, issue: u64) -> Result<(), String> {
    let rows = snapshot(repo, &[issue])?;
    let mut item = json!({});
    annotate(&mut item, &rows[&issue], &rows, &policy());
    if item["queue_eligible"] != true {
        return Err(format!(
            "roadmap issue #{issue} held before merge: {}",
            item["queue_blockers"]
        ));
    }
    Ok(())
}

#[test]
fn admission_is_separate_from_adoption() {
    let mut item = json!({"status":"adopt"});
    let mut issue = json!({"state":"OPEN","body":"","labels":{"pageInfo":{"hasNextPage":false},"nodes":[{"name":"auto-implement"}]}});
    annotate(
        &mut item,
        &parse_issue(1, &issue).unwrap(),
        &BTreeMap::new(),
        &QueuePolicy::new(1, 1),
    );
    assert_eq!(item["queue_eligible"], true);
    issue["labels"]["nodes"] = json!([{"name":"auto-implement"}, {"name":"needs-human"}]);
    annotate(
        &mut item,
        &parse_issue(1, &issue).unwrap(),
        &BTreeMap::new(),
        &QueuePolicy::new(1, 1),
    );
    assert_eq!(item["queue_eligible"], false);
    assert_eq!(item["queue_blockers"], json!(["needs-human"]));
    issue["labels"]["pageInfo"]["hasNextPage"] = json!(true);
    assert!(parse_issue(1, &issue).is_err());
    issue["labels"]["pageInfo"]["hasNextPage"] = json!(false);
    issue["body"] = Value::Null;
    assert!(parse_issue(1, &issue).is_err());
}

#[test]
fn matches_queue_policy_for_missing_closed_and_nonblocking_prerequisites() {
    let mut known = BTreeMap::new();
    known.insert(3, RemoteIssue::closed(3, "", "", vec![], ""));
    known.insert(4, RemoteIssue::open(4, "", "", vec!["epic".into()], ""));
    let mut item = json!({"issue":166,"status":"fresh"});
    let issue = RemoteIssue::open(
        166,
        "",
        "## Dependencies\nDepends on issue #165\nDepends on issue #104\n- #3\n- #4\n- #104",
        vec!["auto-implement".into()],
        "",
    );
    annotate(&mut item, &issue, &known, &QueuePolicy::new(1, 1));
    assert_eq!(item["unmet_dependencies"], json!([104, 165]));
    assert_eq!(item["queue_eligible"], false);
    known.insert(104, RemoteIssue::closed(104, "", "", vec![], ""));
    known.insert(165, RemoteIssue::closed(165, "", "", vec![], ""));
    annotate(&mut item, &issue, &known, &QueuePolicy::new(1, 1));
    assert_eq!(item["queue_eligible"], true);
}

#[test]
fn ranks_only_last_blockers_preserving_holds_and_scope() {
    let mut items = Vec::new();
    for (id, body, held) in [
        (101, "", true),
        (106, "- #101", false),
        (105, "- #101", true),
        (104, "- #101\n- #99", false),
        (103, "- #101", false),
        (102, "- #99", false),
        (109, "- #109", false),
        (110, "", false),
    ] {
        let mut item = json!({"issue":id,"status":"fresh"});
        if id == 101 {
            item["pr"] = json!(170);
        }
        let mut labels = vec!["auto-implement".into()];
        if held {
            labels.push("needs-human".into());
        }
        let issue = RemoteIssue::open(id, "", format!("## Dependencies\n{body}"), labels, "");
        annotate(&mut item, &issue, &BTreeMap::new(), &QueuePolicy::new(1, 1));
        items.push(item);
    }
    let (eligible, ranked) = dependency_summary(&items).unwrap();
    assert_eq!(eligible, vec![110]);
    assert_eq!(
        json!(ranked),
        json!([
        {"issue":101,"pr":170,"count":2,"unblocks":[103,106]},
        {"issue":99,"pr":null,"count":1,"unblocks":[102]}])
    );
}
