//! A drained queue alone cannot close a roadmap. Collect merged PR evidence
//! for every authorized issue and check the exact default branch revision.
use super::super::tier2_publisher::{create_issue_arguments, PublicationDraft};
use super::*;
use crate::commands::review_quorum::gate::roadmap::{next_repair, receipt};
use autospec_core::lint::lint_issue_body;

fn proof(row: &Value, issue: u64, repo: &str, branch: &str) -> Result<(), String> {
    if row["number"] != issue || row["state"] != "CLOSED" {
        return Err(format!("roadmap pending: issue #{issue} is open or inaccessible. Check dependencies and review holds"));
    }
    if !row["closedByPullRequestsReferences"]["nodes"]
        .as_array()
        .is_some_and(|nodes| {
            nodes.iter().any(|pr| {
                pr["mergedAt"].is_string()
                    && pr["baseRefName"] == branch
                    && pr["repository"]["nameWithOwner"]
                        .as_str()
                        .is_some_and(|name| name.eq_ignore_ascii_case(repo))
            })
        })
    {
        return Err(format!("no matching merged pull request for #{issue}"));
    }
    Ok(())
}

pub(super) fn prove_merges(g: &Grant, branch: &str) -> Result<(), String> {
    for (number, row) in admission::issues(&g.repo, &g.issues, "closedByPullRequestsReferences(first:20){nodes{mergedAt baseRefName repository{nameWithOwner}}}")? {
        proof(&row, number, &g.repo, branch)?;
    }
    Ok(())
}

// Only the authorized clean default checkout can advance. Never reset a
// checkout or merge a divergent branch to make acceptance pass.
fn advance(g: &Grant, branch: &str) -> Result<(), String> {
    origin(&g.root, &g.repo)?;
    let git = |args: &[&str]| -> Result<String, String> {
        let output = Command::new("git")
            .current_dir(&g.root)
            .args(args)
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(format!("cannot {} for roadmap acceptance", args[0]));
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    };
    if git(&["branch", "--show-current"])? != branch || !git(&["status", "--porcelain"])?.is_empty()
    {
        return Err("acceptance needs the clean default branch".into());
    }
    let remote = read(&["api", &format!("repos/{}/commits/HEAD", g.repo)])?;
    let target = remote["sha"]
        .as_str()
        .filter(|s| s.len() == 40 && s.bytes().all(|c| c.is_ascii_hexdigit()))
        .ok_or("invalid revision")?;
    if git(&["rev-parse", "HEAD"])? != target {
        git(&[
            "fetch",
            "--no-tags",
            "origin",
            &format!("refs/heads/{branch}"),
        ])?;
        if git(&["rev-parse", "FETCH_HEAD"])? != target
            || load(&g.root, &g.repo)?.is_none_or(|now| now.id != g.id)
        {
            return Err("default commit or grant changed during fetch".into());
        }
        git(&["merge", "--ff-only", target])?;
    }
    Ok(())
}

fn tip(g: &Grant) -> Result<String, String> {
    let output = Command::new("git")
        .current_dir(&g.root)
        .args(["rev-parse", "HEAD"])
        .output()
        .map_err(|e| e.to_string())?;
    let sha = String::from_utf8(output.stdout)
        .map_err(|e| e.to_string())?
        .trim()
        .to_string();
    if !output.status.success()
        || sha.len() != 40
        || read(&["api", &format!("repos/{}/commits/HEAD", g.repo)])?["sha"] != sha
    {
        return Err("acceptance requires the current default branch checkout".into());
    }
    let status = Command::new("git")
        .current_dir(&g.root)
        .args(["status", "--porcelain"])
        .output()
        .map_err(|e| e.to_string())?;
    if !status.status.success() || !status.stdout.is_empty() {
        return Err("acceptance requires a clean checkout".into());
    }
    Ok(sha)
}

fn current(g: &Grant, sha: &str) -> Result<(), String> {
    if tip(g)? != sha
        || load(&g.root, &g.repo)?.is_none_or(|now| now.id != g.id || now.issues != g.issues)
    {
        return Err("roadmap authorization or tested revision changed".into());
    }
    Ok(())
}

fn repair(g: &Grant, sha: &str, feedback: &Value) -> Result<(), String> {
    if g.mode == "supervised" {
        return Err("acceptance failed, supervised repairs require approval".into());
    }
    let round = next_repair(g)?;
    let title = feedback["title"]
        .as_str()
        .filter(|t| !t.trim().is_empty() && t.len() < 200)
        .ok_or("missing or invalid repair title")?;
    let body = feedback["body"]
        .as_str()
        .ok_or("missing repair issue body")?;
    if lint_issue_body(body).iter().any(|item| item.is_blocking()) {
        return Err("acceptance repair issue failed AutoSpec issue lint".into());
    }
    let key = format!("roadmap-{}-{round}", g.id);
    let draft = PublicationDraft {
        stable_key: key.clone(),
        title: title.into(),
        body: format!("<!-- {key} -->\n{body}"),
        labels: vec!["auto-implement", "ctx:32k", "reasoning:medium"],
    };
    let args = create_issue_arguments(&g.repo, &draft);
    current(g, sha)?;
    receipt(g, &format!("pending-{round}"), sha)?;
    let result = Command::new("gh")
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    let number = String::from_utf8_lossy(&result.stdout)
        .trim()
        .parse::<u64>()
        .ok()
        .filter(|n| *n > 0 && result.status.success())
        .ok_or("repair publication uncertain. Check issues before retrying")?;
    receipt(g, &format!("repair-{round}"), &number.to_string())?;
    eprintln!(
        "roadmap repair #{} queued for ordinary safety admission",
        number
    );
    Ok(())
}

fn dispatch(g: &Grant, sha: &str, branch: &str) -> Result<(), String> {
    let workflow = g.workflow.as_deref().ok_or("no deployment workflow")?;
    current(g, sha)?;
    receipt(g, "dispatch", sha)?;
    let status = Command::new("gh")
        .args([
            "workflow",
            "run",
            workflow,
            "--repo",
            &g.repo,
            "--ref",
            branch,
            "-f",
            &format!("expected_sha={sha}"),
        ])
        .current_dir(&g.root)
        .status()
        .map_err(|e| e.to_string())?;
    if !status.success() {
        return Err("deployment dispatch failed. Inspect remote state before retrying".into());
    }
    eprintln!("deployment requested for {sha}. Check the workflow for release status");
    Ok(())
}

pub(in crate::commands::autonomous) fn finish(g: &Grant) -> Result<bool, String> {
    let branch = super::super::gh_default_branch(&g.repo)?;
    prove_merges(g, &branch)?;
    advance(g, &branch)?;
    let sha = tip(g)?;
    let checks = preflight(g)?;
    if checks["ready"] != true {
        return Err(format!("final checks blocked: {}", checks["blockers"]));
    }
    if let Some(path) = &g.check {
        let result = Command::new(path)
            .current_dir(&g.root)
            .args([&g.repo, &sha])
            .output()
            .map_err(|e| e.to_string())?;
        let report: Value = serde_json::from_slice(&result.stdout)
            .map_err(|e| format!("invalid acceptance evidence {e}"))?;
        if report["sha"] != sha {
            return Err("acceptance evidence for wrong commit".into());
        }
        match (result.status.code(), report["passed"].as_bool()) {
            (Some(0), Some(true)) if report["repair"].is_null() => {}
            (Some(1), Some(false)) => {
                repair(g, &sha, &report["repair"])?;
                return Ok(false);
            }
            _ => return Err("acceptance command failed or returned contradictory evidence".into()),
        }
    }
    current(g, &sha)?;
    if g.mode == "deploy" {
        dispatch(g, &sha, &branch)?;
    }
    eprintln!(
        "roadmap checked at {sha} for {} merged issues",
        g.issues.len()
    );
    Ok(true)
}

#[test]
fn proof_requires_the_requested_issue_repository_and_base() {
    let mut row = json!({"state":"CLOSED","number":7,"closedByPullRequestsReferences":{"nodes":[{"mergedAt":"2026-12-17T00:00:00Z","baseRefName":"main","repository":{"nameWithOwner":"Org/Repo"}}]}});
    assert!(proof(&row, 7, "org/repo", "main").is_ok());
    assert!(proof(&row, 8, "org/repo", "main").is_err());
    assert!(proof(&row, 7, "another/repo", "main").is_err());
    assert!(proof(&row, 7, "org/repo", "other").is_err());
    row["state"] = json!("OPEN");
    assert!(proof(&row, 7, "org/repo", "main").is_err());
    row["state"] = json!("CLOSED");
    row["closedByPullRequestsReferences"]["nodes"][0]["mergedAt"] = Value::Null;
    assert!(proof(&row, 7, "org/repo", "main").is_err());
}
