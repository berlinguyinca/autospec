//! Check runs and commit statuses: `gh pr checks` and the `statusCheckRollup` field.

use std::time::Duration;

use serde_json::{json, Value};

use super::api::{encode, Api};
use super::args::{Parsed, Spec};
use super::repo::{pull_target, Repo};
use super::{fail, fields, output, CommandFailure, Outcome};

const CHECKS: Spec = Spec {
    values: &["repo|R", "json", "jq|q", "interval|i"],
    switches: &["watch", "fail-fast", "required"],
};
/// The exit code `gh pr checks` uses while checks are still running.
const PENDING: i32 = 8;

fn run(raw: &Value) -> Value {
    json!({
        "__typename": "CheckRun", "name": raw["name"], "status": fields::upper(&raw["status"]),
        "conclusion": fields::upper(&raw["conclusion"]), "detailsUrl": raw["details_url"],
        "startedAt": raw["started_at"], "completedAt": raw["completed_at"], "workflowName": "",
    })
}

fn status(raw: &Value) -> Value {
    json!({
        "__typename": "StatusContext", "context": raw["context"],
        "state": fields::upper(&raw["state"]), "targetUrl": raw["target_url"],
        "startedAt": raw["created_at"], "description": raw["description"],
    })
}

pub(super) fn rollup(api: &Api, repo: &Repo, sha: &Value) -> Outcome<Value> {
    let commit = repo.path(&format!("commits/{}", sha.as_str().unwrap_or_default()));
    let runs = api.pages(
        &format!("{commit}/check-runs"),
        Some("check_runs"),
        usize::MAX,
        |_| true,
    )?;
    let statuses = api.pages(
        &format!("{commit}/status"),
        Some("statuses"),
        usize::MAX,
        |_| true,
    )?;
    Ok(runs
        .iter()
        .map(run)
        .chain(statuses.iter().map(status))
        .collect())
}

fn bucket(state: &str) -> &'static str {
    match state {
        "SUCCESS" => "pass",
        "SKIPPED" | "NEUTRAL" => "skipping",
        "CANCELLED" => "cancel",
        "ERROR" | "FAILURE" | "TIMED_OUT" | "ACTION_REQUIRED" | "STARTUP_FAILURE" | "STALE" => {
            "fail"
        }
        _ => "pending",
    }
}

/// One rollup entry as a row of `gh pr checks`.
fn row(entry: &Value) -> Value {
    let is_run = entry["__typename"] == "CheckRun";
    let state = match (is_run, entry["status"] == "COMPLETED") {
        (true, true) => &entry["conclusion"],
        (true, false) => &entry["status"],
        (false, _) => &entry["state"],
    };
    json!({
        "name": entry[if is_run { "name" } else { "context" }], "state": state,
        "bucket": bucket(state.as_str().unwrap_or_default()),
        "link": entry[if is_run { "detailsUrl" } else { "targetUrl" }],
        "description": entry["description"].as_str().unwrap_or_default(),
        "startedAt": entry["startedAt"], "completedAt": entry["completedAt"],
        "workflow": "", "event": "",
    })
}

/// Drop a cancelled run that a later run of the same name replaced. Other repeats stay: two
/// workflows can use one name, and a pass of one must not hide a failure of the other.
fn without_replaced(rows: Vec<Value>) -> Vec<Value> {
    let replaced = |row: &Value| {
        row["bucket"] == "cancel"
            && rows.iter().any(|other| {
                other["name"] == row["name"]
                    && other["startedAt"].as_str() > row["startedAt"].as_str()
            })
    };
    rows.iter().filter(|row| !replaced(row)).cloned().collect()
}

/// Names that branch protection or a ruleset requires on the base branch.
fn required(api: &Api, repo: &Repo, base: &str) -> Outcome<Vec<Value>> {
    let branch = api.get(&repo.path(&format!("branches/{}", encode(base))))?;
    let contexts = &branch["protection"]["required_status_checks"]["contexts"];
    let mut names = contexts.as_array().cloned().unwrap_or_default();
    let rules = repo.path(&format!("rules/branches/{}", encode(base)));
    for rule in api.pages(&rules, None, usize::MAX, |rule| {
        rule["type"] == "required_status_checks"
    })? {
        let checks = rule["parameters"]["required_status_checks"]
            .as_array()
            .into_iter()
            .flatten();
        names.extend(checks.map(|check| check["context"].clone()));
    }
    Ok(names)
}

fn rows(api: &Api, repo: &Repo, number: u64, only_required: bool) -> Outcome<Vec<Value>> {
    let pull = api.get(&repo.path(&format!("pulls/{number}")))?;
    let head = pull["head"]["ref"].as_str().unwrap_or_default();
    let entries = rollup(api, repo, &pull["head"]["sha"])?;
    let mut rows = entries
        .as_array()
        .into_iter()
        .flatten()
        .map(row)
        .collect::<Vec<_>>();
    rows = without_replaced(rows);
    if only_required && !rows.is_empty() {
        let names = required(api, repo, pull["base"]["ref"].as_str().unwrap_or_default())?;
        rows.retain(|row| names.contains(&row["name"]));
        if rows.is_empty() {
            return fail(format!(
                "no required checks reported on the '{head}' branch"
            ));
        }
    }
    if rows.is_empty() {
        return fail(format!("no checks reported on the '{head}' branch"));
    }
    Ok(rows)
}

fn has(rows: &[Value], bucket: &str) -> bool {
    rows.iter().any(|row| row["bucket"] == bucket)
}

fn verdict(rows: &[Value]) -> Outcome {
    if has(rows, "fail") || has(rows, "cancel") {
        return Err(CommandFailure::status(String::new(), 1));
    }
    if has(rows, "pending") {
        return Err(CommandFailure::status(String::new(), PENDING));
    }
    Ok(())
}

fn interval(parsed: &Parsed) -> Outcome<Duration> {
    match parsed.value("interval").unwrap_or("10").parse() {
        Ok(seconds) if seconds > 0 => Ok(Duration::from_secs(seconds)),
        _ => fail("invalid value for --interval: must be a positive number of seconds"),
    }
}

pub(super) fn checks(api: &Api, args: &[String]) -> Outcome {
    let parsed = Parsed::parse(args, &CHECKS)?;
    let pause = interval(&parsed)?;
    let (repo, number) = pull_target(api, &parsed)?;
    let read = || rows(api, &repo, number, parsed.switch("required"));
    let mut rows = read()?;
    while parsed.switch("watch") && has(&rows, "pending") {
        if parsed.switch("fail-fast") && has(&rows, "fail") {
            break;
        }
        std::thread::sleep(pause);
        rows = read()?;
    }
    let names = parsed.list("json");
    if !names.is_empty() {
        let picked = rows
            .iter()
            .map(|row| output::select(&names, |name| Ok(row.get(name).cloned())));
        return output::emit(&Value::Array(picked.collect::<Outcome<Vec<_>>>()?), &parsed);
    }
    for row in &rows {
        let text = |key: &str| row[key].as_str().unwrap_or_default().to_owned();
        say!(
            "{}\t{}\t0\t{}\t{}",
            text("name"),
            text("bucket"),
            text("link"),
            text("description")
        );
    }
    verdict(&rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_replaced_cancelled_run_no_longer_counts() {
        let row = |bucket: &str, at: &str| json!({"name": "a", "bucket": bucket, "startedAt": at});
        let left = without_replaced(vec![row("cancel", "2026-01-01"), row("pass", "2026-01-02")]);
        assert_eq!(left, [row("pass", "2026-01-02")]);
        assert_eq!(without_replaced(vec![row("cancel", "2026-01-01")]).len(), 1);
        let failed = without_replaced(vec![row("fail", "2026-01-01"), row("pass", "2026-01-02")]);
        assert!(has(&failed, "fail"));
    }

    #[test]
    fn only_success_and_skipped_count_as_done() {
        let code = |states: &[&str]| {
            let rows = states.iter().map(|state| json!({"bucket": bucket(state)}));
            verdict(&rows.collect::<Vec<_>>()).map_or_else(|error| error.exit_code, |()| 0)
        };
        assert_eq!(code(&["SUCCESS", "SKIPPED", "NEUTRAL"]), 0);
        assert_eq!(code(&["SUCCESS", "IN_PROGRESS"]), PENDING);
        assert_eq!(code(&["QUEUED", "FAILURE"]), 1);
        assert_eq!(code(&["CANCELLED"]), 1);
        // A state this code does not know must never read as a pass.
        assert_eq!(code(&["SOMETHING_NEW"]), PENDING);
    }
}
