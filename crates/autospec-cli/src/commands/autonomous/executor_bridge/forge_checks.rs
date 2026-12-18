use super::*;

pub(super) fn fetch_required_checks(
    state: &PersistedInvocation,
    adapter: &DraftPrAdapter,
) -> Result<String, BridgeRunFailure> {
    let pull_request = state
        .pr
        .ok_or_else(|| "executor CI fetch requires a pull request".to_string())?;
    let output = Command::new(&adapter.gh)
        .args([
            "pr",
            "view",
            &pull_request.to_string(),
            "--repo",
            &state.identity.repository,
            "--json",
            "headRefOid,statusCheckRollup",
        ])
        .envs(&adapter.environment)
        .output()
        .map_err(|error| {
            BridgeRunFailure::transient(format!("fetch executor exact-head checks: {error}"))
        })?;
    if !output.status.success() || output.stdout.is_empty() {
        return Err(BridgeRunFailure::transient(format!(
            "fetch executor exact-head checks returned no evidence: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        BridgeRunFailure::invariant(format!("parse executor exact-head checks: {error}"))
    })?;
    let object = strict_object(
        value,
        &["headRefOid", "statusCheckRollup"],
        "executor exact-head checks",
    )?;
    let expected_head = state
        .head_oid
        .as_deref()
        .ok_or_else(|| "executor exact-head checks require a stable head".to_string())?;
    if text(&object, "headRefOid")? != expected_head {
        return Err("executor CI evidence is for a stale pull-request head"
            .to_string()
            .into());
    }
    let rollup = object
        .get("statusCheckRollup")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "executor exact-head statusCheckRollup is not an array".to_string())?;
    let checks = rollup
        .iter()
        .enumerate()
        .map(|(index, check)| {
            let check = check
                .as_object()
                .ok_or_else(|| format!("executor exact-head check[{index}] is not an object"))?;
            let name = check
                .get("name")
                .or_else(|| check.get("context"))
                .and_then(serde_json::Value::as_str)
                .filter(|name| !name.trim().is_empty())
                .ok_or_else(|| format!("executor exact-head check[{index}] has no name"))?;
            let state = if let Some(state) = check.get("state").and_then(serde_json::Value::as_str)
            {
                state.to_ascii_uppercase()
            } else {
                let status = check
                    .get("status")
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(|| {
                        format!("executor exact-head check[{index}] has no status or state")
                    })?
                    .to_ascii_uppercase();
                if status == "COMPLETED" {
                    check
                        .get("conclusion")
                        .and_then(serde_json::Value::as_str)
                        .ok_or_else(|| {
                            format!("executor exact-head check[{index}] has no conclusion")
                        })?
                        .replace('-', "_")
                        .to_ascii_uppercase()
                } else {
                    status
                }
            };
            Ok(serde_json::json!({"name": name, "state": state}))
        })
        .collect::<Result<Vec<_>, String>>()
        .map_err(BridgeRunFailure::invariant)?;
    serde_json::to_string(&checks).map_err(|error| {
        BridgeRunFailure::invariant(format!("serialize executor exact-head checks: {error}"))
    })
}

pub(super) fn list_bridge_comments(
    state: &PersistedInvocation,
    adapter: &DraftPrAdapter,
) -> Result<Vec<RemoteComment>, BridgeRunFailure> {
    let endpoint = format!(
        "repos/{}/issues/{}/comments",
        state.identity.repository, state.identity.issue
    );
    let output = Command::new(&adapter.gh)
        .args(["api", &endpoint, "--paginate", "--slurp"])
        .envs(&adapter.environment)
        .output()
        .map_err(|error| {
            BridgeRunFailure::transient(format!("list executor issue comments: {error}"))
        })?;
    if !output.status.success() {
        return Err(BridgeRunFailure::transient(format!(
            "list executor issue comments failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    crate::commands::claim::parse_paginated_comments_json(&String::from_utf8_lossy(&output.stdout))
        .map_err(|error| {
            BridgeRunFailure::invariant(format!("parse executor issue comments: {error}"))
        })
}

pub(super) fn configured_advisory_checks(adapter: &DraftPrAdapter) -> Result<BTreeSet<String>, String> {
    let value = adapter
        .environment
        .get(&OsString::from("AUTOSPEC_PR_ADVISORY_CHECKS"))
        .cloned()
        .or_else(|| std::env::var_os("AUTOSPEC_PR_ADVISORY_CHECKS"))
        .or_else(|| {
            adapter
                .environment
                .get(&OsString::from("AUTOSPEC_MAIN_HEALTH_IGNORE_CHECKS"))
                .cloned()
        })
        .or_else(|| std::env::var_os("AUTOSPEC_MAIN_HEALTH_IGNORE_CHECKS"))
        .unwrap_or_else(|| OsString::from("^$"));
    let pattern = value
        .into_string()
        .map_err(|_| "executor advisory-check regex is not UTF-8".to_string())?;
    advisory_check_matches(&pattern, "")?;
    Ok(BTreeSet::from([pattern]))
}
