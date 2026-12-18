//! Adoption is an exact, non-authoritative starting point. The original PR
//! stays untouched. A private closeout, local gates and independent review
//! must still be produced for this claim and commit.
use super::*;
use autospec_core::claim::closes_issue;
use serde_json::{json, Value};

#[derive(Clone, Debug)]
pub(crate) struct RoadmapDispatch {
    pub(crate) branch: String,
    expected: Option<OpenPullRequest>,
}

#[derive(Debug)]
struct Candidate {
    pull: OpenPullRequest,
    links: Vec<(String, u64)>,
    held: bool,
    fork: bool,
}

pub(crate) fn held_label(label: &str) -> bool {
    let label = label.to_ascii_lowercase();
    matches!(
        label.as_str(),
        "no-auto"
            | "needs-human"
            | "paused-by-user"
            | "autospec:needs-human"
            | "security:quarantined"
            | "wontfix"
            | "duplicate"
            | "hold"
            | "do-not-merge"
    ) || label.starts_with("hold:")
        || label.starts_with("locked-")
}

fn inventory(repo: &str) -> Result<Vec<Candidate>, String> {
    let output = super::super::gh_read::run_gh_read_with_retry(
        &["pr", "list", "--repo", repo, "--state", "open", "--limit", "100", "--json",
        "number,body,headRefName,headRefOid,isDraft,baseRefName,isCrossRepository,closingIssuesReferences,labels,reviewDecision"],
        "read roadmap PR links",
    ).map_err(|error| error.message)?;
    parse_inventory(&output.stdout)
}

fn parse_inventory(bytes: &[u8]) -> Result<Vec<Candidate>, String> {
    let rows: Vec<JsonObject> = serde_json::from_slice(bytes)
        .map_err(|error| format!("invalid roadmap PR inventory: {error}"))?;
    if rows.len() >= 100 {
        return Err("roadmap PR inventory saturated the 100-row limit".into());
    }
    rows.into_iter()
        .map(|row| {
            let boolean = |key| {
                required(&row, key)?
                    .as_bool()
                    .ok_or_else(|| format!("invalid PR {key}"))
            };
            let array = |key| {
                required(&row, key)?
                    .as_array()
                    .ok_or_else(|| format!("invalid PR {key}"))
            };
            let links = array("closingIssuesReferences")?
                .iter()
                .map(|link| {
                    let url = link["url"].as_str().ok_or("invalid linked issue URL")?;
                    let number = link["number"]
                        .as_u64()
                        .ok_or("invalid linked issue number")?;
                    let repo = url
                        .strip_prefix("https://github.com/")
                        .and_then(|path| path.strip_suffix(&format!("/issues/{number}")))
                        .ok_or("unrecognized linked issue URL")?;
                    Ok((repo.to_owned(), number))
                })
                .collect::<Result<Vec<_>, String>>()?;
            let mut held = text(&row, "reviewDecision")? == "CHANGES_REQUESTED";
            for label in array("labels")? {
                held |= held_label(label["name"].as_str().ok_or("invalid PR label")?);
            }
            Ok(Candidate {
                pull: OpenPullRequest {
                    number: number(&row, "number")?,
                    body: text(&row, "body")?,
                    head_ref_name: text(&row, "headRefName")?,
                    head_ref_oid: text(&row, "headRefOid")?,
                    base_ref_name: text(&row, "baseRefName")?,
                    is_draft: boolean("isDraft")?,
                },
                links,
                held,
                fork: boolean("isCrossRepository")?,
            })
        })
        .collect()
}

pub(super) fn verify_publication(state: &PersistedInvocation) -> Result<(), String> {
    let id = &state.identity;
    let rows = inventory(&id.repository)?;
    let mut found = false;
    for row in rows {
        let pr = &row.pull;
        if pr.head_ref_name == id.branch
            || Some(pr.number) == state.pr
            || row.links.iter().any(|(repo, number)| {
                repo.eq_ignore_ascii_case(&id.repository) && *number == id.issue
            })
        {
            if row.held || row.fork || pr.head_ref_name != id.branch || Some(pr.number) != state.pr
            {
                return Err("roadmap publication blocked by held or conflicting PR".into());
            }
            found = true;
        }
    }
    if state.pr.is_some() && !found {
        return Err("expected roadmap PR is no longer open".into());
    }
    Ok(())
}

/// A draft may resume only through its own persisted executor generation.
/// This check never creates a claim, grant marker, or adoption candidate.
pub(crate) fn recoverable_draft(
    dir: &Path,
    lease: &crate::commands::claim::ClaimLease,
    grant: &crate::commands::review_quorum::gate::roadmap::Grant,
    base: &str,
) -> Result<bool, String> {
    let generation = &sha256_hex(lease.claim_id.as_bytes())[..16];
    let path = dir.join(format!("issue-{}-{generation}.json", lease.issue));
    if !path.try_exists().map_err(|e| e.to_string())? {
        return Ok(false);
    }
    validate_private_state_file(&path)?;
    let state =
        PersistedInvocation::from_json(&fs::read_to_string(&path).map_err(|e| e.to_string())?)?;
    if !invocation_matches_lease(&state, lease)
        || state.identity.repository_path != grant.root
        || state.adopted_body_digest.is_some()
        || !grant.issues.contains(&lease.issue)
    {
        return Ok(false);
    }
    let (Some(pr), Some(head)) = (state.pr, state.head_oid.as_deref()) else {
        return Ok(false);
    };
    let marker = path.with_extension("roadmap-scope");
    validate_private_state_file(&marker)?;
    if fs::read_to_string(&marker).map_err(|e| e.to_string())?
        != format!("{} {}\n", grant.mode, grant.id)
    {
        return Ok(false);
    }
    let mut rows = inventory(&lease.repo)?;
    Ok(matches_draft(
        &mut rows,
        &lease.repo,
        lease.issue,
        base,
        &lease.branch,
        pr,
        head,
    ))
}

fn matches_draft(
    rows: &mut [Candidate],
    repo: &str,
    issue: u64,
    base: &str,
    branch: &str,
    pr: u64,
    head: &str,
) -> bool {
    let Some(row) = rows.iter_mut().find(|row| row.pull.number == pr) else {
        return false;
    };
    if !row.pull.is_draft || row.pull.head_ref_oid != head || row.pull.head_ref_name != branch {
        return false;
    }
    // Evaluate every normal link and hold rule after proving draft ownership.
    row.pull.is_draft = false;
    select(rows, repo, issue, base).is_ok_and(|plan| plan.expected.is_some_and(|p| p.number == pr))
}

fn select(
    rows: &[Candidate],
    repo: &str,
    issue: u64,
    base: &str,
) -> Result<RoadmapDispatch, String> {
    let branch = format!("feat/autonomous-issue-{issue}");
    let links_issue = |(owner, n): &(String, u64)| *n == issue && owner.eq_ignore_ascii_case(repo);
    let mut candidates = rows.iter().filter(|row| {
        row.links.iter().any(links_issue)
            || row.pull.head_ref_name == branch
            || closes_issue(&row.pull.body, issue)
            || row
                .pull
                .body
                .lines()
                .any(|line| line.trim().eq_ignore_ascii_case(&format!("Refs #{issue}")))
    });
    let Some(row) = candidates.next() else {
        return Ok(RoadmapDispatch {
            branch,
            expected: None,
        });
    };
    let pull = &row.pull;
    if candidates.next().is_some()
        || rows
            .iter()
            .filter(|r| r.pull.head_ref_name == pull.head_ref_name)
            .count()
            != 1
    {
        return Err(format!(
            "conflicting open PRs for issue #{issue} or branch {}",
            pull.head_ref_name
        ));
    }
    if row.held
        || row.fork
        || pull.is_draft
        || pull.number == 0
        || pull.base_ref_name != base
        || pull.head_ref_name == base
        || !pull.head_ref_name.starts_with("feat/")
        || !canonical_git_oid(&pull.head_ref_oid)
        || row.links.len() != 1
        || !links_issue(&row.links[0])
        || !closes_issue(&pull.body, issue)
    {
        return Err(format!("PR #{} for issue #{issue} is held, draft, or lacks one trusted same-repository closing link and branch", pull.number));
    }
    validate_branch(&pull.head_ref_name)?;
    Ok(RoadmapDispatch {
        branch: pull.head_ref_name.clone(),
        expected: Some(pull.clone()),
    })
}

pub(crate) fn roadmap_recovery_inventory(
    repo: &str,
    issues: &[u64],
    base: &str,
) -> Result<Value, String> {
    let rows = inventory(repo)?;
    Ok(Value::Array(issues.iter().map(|&issue| {
        match select(&rows, repo, issue, base) {
            Ok(plan) => match plan.expected {
                Some(pr) => json!({"issue":issue,"status":"adopt","pr":pr.number,"branch":plan.branch,"head":pr.head_ref_oid}),
                None => json!({"issue":issue,"status":"fresh","branch":plan.branch}),
            },
            Err(reason) => json!({"issue":issue,"status":"blocked","reason":reason}),
        }
    }).collect()))
}

pub(crate) fn roadmap_dispatch(
    repo: &str,
    issue: u64,
    base: &str,
    recovered_branch: Option<&str>,
) -> Result<RoadmapDispatch, String> {
    if let Some(branch) = recovered_branch {
        // The durable generation, including a possibly merged PR, is checked
        // by the bridge. Never reinterpret it as a new selection.
        return Ok(RoadmapDispatch {
            branch: branch.to_string(),
            expected: None,
        });
    }
    select(&inventory(repo)?, repo, issue, base)
}

impl ExecutorBridgeRequest {
    pub(crate) fn branch(&self) -> String {
        self.roadmap
            .as_ref()
            .map(|plan| plan.branch.clone())
            .unwrap_or_else(|| format!("feat/autonomous-issue-{}", self.issue))
    }

    pub(super) fn adoption(&self, base: &ResolvedBase) -> Result<Option<OpenPullRequest>, String> {
        let Some(plan) = &self.roadmap else {
            return Ok(None);
        };
        let base = base
            .base_ref
            .strip_prefix("origin/")
            .ok_or("roadmap base must name origin")?;
        let live = roadmap_dispatch(&self.repository, self.issue, base, None)?;
        if plan.branch != live.branch || plan.expected != live.expected {
            return Err(
                "roadmap PR changed during claim acquisition; refusing new implementation".into(),
            );
        }
        Ok(live.expected)
    }
}

pub(super) fn fetch_adoption(
    repo: &Path,
    base: &ResolvedBase,
    pr: &OpenPullRequest,
) -> Result<ResolvedBase, String> {
    let refs = remote_head_refs(repo)?;
    if refs.get(&format!("refs/heads/{}", pr.head_ref_name)) != Some(&pr.head_ref_oid)
        || refs.get(&format!("refs/heads/{}", pr.base_ref_name)) != Some(&base.base_oid)
        || pr.head_ref_oid == base.base_oid
    {
        return Err("roadmap PR head or base moved or has no work".into());
    }
    git(
        repo,
        &[
            "fetch",
            "--no-tags",
            "--no-write-fetch-head",
            "origin",
            &pr.head_ref_oid,
        ],
    )?;
    // Bind the original diff first. If the integration branch has moved,
    // the normal claim-guarded merge transaction must refresh it before CI.
    let mut original = base.clone();
    original.base_oid = git_stdout(
        repo,
        &["merge-base", "--all", &base.base_oid, &pr.head_ref_oid],
    )?;
    if !canonical_git_oid(&original.base_oid)
        || original.base_oid == pr.head_ref_oid
        || git_stdout(
            repo,
            &["diff", "--name-only", &original.base_oid, &pr.head_ref_oid],
        )?
        .is_empty()
    {
        return Err("roadmap PR is empty against its base".into());
    }
    Ok(original)
}

pub(super) fn check_live(state: &PersistedInvocation) -> Result<(), String> {
    let Some(digest) = &state.adopted_body_digest else {
        return Ok(());
    };
    let id = &state.identity;
    if !super::super::roadmap::scope(&id.repository_path, &id.repository)?
        .is_some_and(|issues| issues.contains(&id.issue))
    {
        return Err("adopted PR requires an active grant for this repository and issue".into());
    }
    if !super::super::issue_is_open_for_autonomous_work(&id.repository, id.issue)
        .map_err(|error| error.message)?
    {
        return Err("adopted issue was closed or held".into());
    }
    let base = id
        .base_ref
        .strip_prefix("origin/")
        .ok_or("roadmap base must name origin")?;
    let live = roadmap_dispatch(&id.repository, id.issue, base, None)?
        .expected
        .ok_or("adopted PR is no longer open")?;
    if state.pr != Some(live.number)
        || state.head_oid.as_ref() != Some(&live.head_ref_oid)
        || id.branch != live.head_ref_name
        || digest != &sha256_hex(live.body.as_bytes())
    {
        return Err("adopted PR identity, body or head drifted".into());
    }
    Ok(())
}

pub(super) fn bind_verified_adoption(
    state_path: &Path,
    state: &mut PersistedInvocation,
    proof: &ImplementationProof,
    issue_body: &str,
) -> Result<(), String> {
    if state.phase != BridgePhase::ImplementationProven
        || state.adopted_body_digest.is_none()
        || state.pr.is_none()
        || state.head_oid.as_ref() != Some(&proof.head_oid)
        || state.closeout_digest.as_ref() != Some(&sha256_hex(proof.closeout_body.as_bytes()))
    {
        return Err("roadmap PR needs exact proven work and closeout".into());
    }
    let criteria = parse_acceptance_criteria(issue_body);
    let (completed, unmet) = parse_closeout_criteria(&proof.closeout_body)?.unwrap_or_default();
    if !unmet.is_empty() || (!criteria.is_empty() && completed != criteria) {
        return Err("adopted PR does not verify every acceptance criterion".into());
    }
    verify_proven_local_state(state, proof)?;
    run_implementation_lint(state, proof, issue_body)?;
    refresh_patch_size_admission(state_path, state, Some(issue_body))?;
    state.phase = BridgePhase::DraftCreated;
    state.progress_at = unix_now()?;
    write_invocation_atomic(state_path, state)
}

pub(super) fn authorize_refresh(state: &PersistedInvocation, base: &str) -> Result<(), String> {
    let id = &state.identity;
    let access = crate::commands::review_quorum::gate::roadmap_access(
        &id.repository_path,
        &id.repository,
        id.issue,
    )?;
    if !matches!(access.as_deref(), Some("merge" | "deploy")) {
        return Err("adopted PR needs a base update; supervised mode preserves its branch".into());
    }
    let refs = remote_head_refs(&id.repository_path)?;
    let branch = id
        .base_ref
        .strip_prefix("origin/")
        .ok_or("expected origin base")?;
    if refs
        .get(&format!("refs/heads/{branch}"))
        .map(String::as_str)
        != Some(base)
        || refs.get(&format!("refs/heads/{}", id.branch)) != state.head_oid.as_ref()
        || !recovery_base_is_equal_or_descendant(&id.repository_path, &id.base_oid, base)?
    {
        return Err("adopted PR or base moved during refresh".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row() -> Value {
        json!({
            "number":170, "body":"Closes #101\n\nOriginal description",
            "headRefName":"feat/quality-a01", "baseRefName":"master",
            "headRefOid":"a".repeat(40), "isDraft":false, "isCrossRepository":false,
            "closingIssuesReferences":[{"number":101,"url":"https://github.com/owner/repo/issues/101"}],
            "labels":[], "reviewDecision":""
        })
    }

    fn plan(rows: &[Value]) -> Result<RoadmapDispatch, String> {
        let rows = parse_inventory(&serde_json::to_vec(rows).unwrap())?;
        select(&rows, "owner/repo", 101, "master")
    }

    #[test]
    fn adopts_only_a_unique_same_repo_link_and_uses_the_pr_branch() {
        let found = plan(&[row()]).unwrap();
        assert_eq!(found.branch, "feat/quality-a01");
        assert_eq!(found.expected.unwrap().number, 170);
        let mut another = row();
        another["number"] = json!(171);
        another["headRefName"] = json!("feat/alternative");
        assert!(plan(&[row(), another]).is_err());
        let mut unrelated = row();
        unrelated["body"] = json!("Closes #1010");
        unrelated["closingIssuesReferences"] = json!([]);
        assert_eq!(
            plan(&[unrelated]).unwrap().branch,
            "feat/autonomous-issue-101"
        );
    }

    #[test]
    fn only_the_exact_unheld_draft_can_resume() {
        let mut draft = row();
        draft["isDraft"] = json!(true);
        let parse = |row: &Value| parse_inventory(&serde_json::to_vec(&[row]).unwrap()).unwrap();
        let pr = draft["number"].as_u64().unwrap();
        let branch = draft["headRefName"].as_str().unwrap().to_owned();
        let check = |row: &Value, branch: &str, head: &str| {
            matches_draft(
                &mut parse(row),
                "owner/repo",
                101,
                "master",
                branch,
                pr,
                head,
            )
        };
        assert!(check(&draft, &branch, &"a".repeat(40)));
        assert!(!check(&draft, &branch, &"b".repeat(40)));
        assert!(!check(&draft, "feat/other", &"a".repeat(40)));
        draft["labels"] = json!([{"name":"needs-human"}]);
        assert!(!check(&draft, &branch, &"a".repeat(40)));
    }

    #[test]
    fn ambiguity_holds_and_incomplete_inventory_never_become_fresh_work() {
        for (key, value) in [
            ("headRefName", json!("master")),
            ("baseRefName", json!("dev")),
            ("headRefOid", json!("bad")),
            ("isCrossRepository", json!(true)),
            ("isDraft", json!(true)),
            ("reviewDecision", json!("CHANGES_REQUESTED")),
            ("labels", json!([{"name":"paused-by-user"}])),
            ("labels", json!([{"name":"hold:operator"}])),
            ("closingIssuesReferences", json!([])),
            (
                "closingIssuesReferences",
                json!([{"number":101,"url":"https://github.com/other/repo/issues/101"}]),
            ),
            (
                "closingIssuesReferences",
                json!([{"number":101,"url":"https://github.com/owner/repo/issues/101"},{"number":102,"url":"https://github.com/owner/repo/issues/102"}]),
            ),
        ] {
            let mut altered = row();
            altered[key] = value;
            assert!(plan(&[altered]).is_err(), "{key}");
        }
        assert!(plan(&vec![row(); 100]).is_err());
        assert!(plan(&[json!({})]).is_err());
    }
}
