//! Scoped review authority. Only the live independent-review exit path can
//! issue an attestation. A restart can verify it but cannot refresh its age.
use super::*;
use crate::commands::review_quorum::{gate, promotion_report};
use autospec_core::autonomous::review_quorum::{
    canonical_identity, evaluate_quorum, receipt_binding, QuorumOutcome, QuorumPolicy,
    QuorumStatus, QuorumVote,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Mode {
    Legacy,
    Supervised,
    Merge,
    Deploy,
}

pub(crate) fn roadmap_review_preflight(root: &Path) -> Result<String, String> {
    let environment: BTreeMap<_, _> = std::env::vars_os()
        .filter_map(|(k, v)| k.into_string().ok().map(|k| (k, v)))
        .collect();
    if environment.contains_key("AUTOSPEC_EXECUTOR_REVIEW_COMMAND") {
        return Err("roadmap review requires a structured harness".into());
    }
    let config = HarnessConfig::load(root, &environment)?;
    let implementer = config.resolve(&environment)?;
    let reviewer = roadmap_reviewer_harness(&config, implementer.kind, &environment)?;
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    if reviewer.executable.starts_with(&root) || implementer.executable.starts_with(&root) {
        return Err("roadmap harnesses must be external to the checkout".into());
    }
    Ok(format!(
        "implementer={} reviewer={}",
        implementer.kind.as_str(),
        reviewer.kind.as_str()
    ))
}

pub(super) fn mode(path: &Path, state: &PersistedInvocation) -> Result<Option<Mode>, String> {
    let id = &state.identity;
    let grant = gate::roadmap::load(&id.repository_path, &id.repository)?;
    if grant
        .as_ref()
        .is_some_and(|g| !g.issues.contains(&id.issue))
    {
        return Err(format!("issue #{} outside authorized roadmap", id.issue));
    }
    bind_mode(
        path,
        grant.as_ref().map(|g| (g.mode.as_str(), g.id.as_str())),
    )
}

pub(super) fn before_publish(path: &Path, state: &PersistedInvocation) -> Result<(), String> {
    let id = &state.identity;
    if mode(path, state)?.is_some() {
        super::super::roadmap::verify_issue(&id.repository, id.issue)?;
        super::roadmap_recovery::verify_publication(state)?;
        super::super::roadmap::origin(&id.worktree, &id.repository)?;
        mode(path, state)?.ok_or("roadmap authority lost before publication")?;
    }
    Ok(())
}

pub(super) fn reserve_launch(
    path: &Path,
    state: &PersistedInvocation,
    phase: &str,
) -> Result<(), String> {
    let id = &state.identity;
    if mode(path, state)?.is_none() {
        return Ok(());
    }
    let grant = gate::roadmap::load(&id.repository_path, &id.repository)?
        .ok_or("roadmap authority lost before model launch")?;
    let spent = super::super::resilience::spend_status(&id.repository)
        .map_err(|e| super::super::command_error(super::super::resilience_admission_error(e)))?;
    bind_mode(path, Some((&grant.mode, &grant.id)))?;
    gate::roadmap::budget::reserve(&grant, spent.tokens, id.issue, phase, &id.invocation_id)?;
    mode(path, state)?.ok_or("roadmap authority lost before model launch")?;
    Ok(())
}

fn bind_mode(path: &Path, access: Option<(&str, &str)>) -> Result<Option<Mode>, String> {
    // The marker is outside the checkout. Losing the scoped policy mid-run
    // must never select the legacy administrative merge.
    let marker = path.with_extension("roadmap-scope");
    let (name, grant) = match access {
        None => match fs::symlink_metadata(&marker) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            _ => return Err("roadmap authorization missing for scoped invocation".into()),
        },
        Some(access) => access,
    };
    let mode = match name {
        "supervised" => Mode::Supervised,
        "merge" => Mode::Merge,
        "deploy" => Mode::Deploy,
        _ => return Err("unknown roadmap authorization".into()),
    };
    write_private_create_once(
        &marker,
        format!("{name} {grant}\n").as_bytes(),
        "roadmap invocation scope",
    )?;
    Ok(Some(mode))
}

pub(super) fn artifacts(path: &Path, state: &PersistedInvocation) -> Result<PathBuf, String> {
    let root = path.with_extension("review-artifacts");
    Ok(if mode(path, state)?.is_some() {
        root.join(review_binding(state)?)
    } else {
        root
    })
}

pub(super) fn gh(adapter: &DraftPrAdapter) -> gate::Gh {
    gate::Gh {
        program: Some(adapter.gh.clone()),
        env: adapter
            .environment
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    }
}

pub(super) struct Pull {
    target: String,
    author: String,
}

fn live_pull(
    state: &PersistedInvocation,
    adapter: &DraftPrAdapter,
) -> Result<Pull, BridgeRunFailure> {
    let pr = state.pr.ok_or("roadmap review needs a pull request")?;
    let output = gate::gh_cmd(&gh(adapter))
        .current_dir("/")
        .args([
            "pr",
            "view",
            &pr.to_string(),
            "--repo",
            &state.identity.repository,
            "--json",
            "number,headRefOid,url,author,state,isDraft,reviewDecision,latestReviews,labels",
        ])
        .output()
        .map_err(|e| BridgeRunFailure::transient(format!("read roadmap review target: {e}")))?;
    if !output.status.success() {
        return Err(BridgeRunFailure::transient(format!(
            "read roadmap review target: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let body = serde_json::from_slice(&output.stdout)
        .map_err(|e| format!("parse roadmap review target: {e}"))?;
    Ok(parse_pull(state, &body)?)
}

fn parse_pull(state: &PersistedInvocation, body: &serde_json::Value) -> Result<Pull, String> {
    let (host, owner, repo) = gate::parse_repo(&state.identity.repository)?;
    let pr = state
        .pr
        .filter(|n| *n > 0)
        .ok_or("missing review PR number")?;
    let expected = format!("https://{host}/{owner}/{repo}/pull/{pr}");
    let head = state.head_oid.as_deref().ok_or("missing review head")?;
    if body["number"] != pr
        || body["headRefOid"] != head
        || !body["url"]
            .as_str()
            .is_some_and(|url| url.eq_ignore_ascii_case(&expected))
        || body["state"] != "OPEN"
        || body["isDraft"] != false
    {
        return Err("roadmap review requires the exact live ready PR and head".into());
    }
    match body.get("reviewDecision") {
        Some(serde_json::Value::Null) => {}
        Some(value) if matches!(value.as_str(), Some("" | "APPROVED")) => {}
        _ => {
            return Err(
                "roadmap review blocked by pending or negative GitHub review decision".into(),
            )
        }
    }
    let reviews = body["latestReviews"]
        .as_array()
        .ok_or("missing GitHub review history")?;
    for review in reviews {
        if !matches!(
            review["state"].as_str(),
            Some("APPROVED" | "COMMENTED" | "DISMISSED")
        ) {
            return Err("roadmap review blocked by an unresolved GitHub review".into());
        }
    }
    for label in body["labels"]
        .as_array()
        .ok_or("missing GitHub PR labels")?
    {
        let name = label["name"]
            .as_str()
            .ok_or("missing GitHub PR label name")?;
        if super::held_label(name)
            || matches!(
                name.to_ascii_lowercase().as_str(),
                "autospec:needs-human"
                    | "autospec:needs-human-review"
                    | "autospec:blocked-prerequisite"
            )
        {
            return Err(format!("roadmap PR held by {name}"));
        }
    }
    let author = body["author"]["login"]
        .as_str()
        .and_then(canonical_identity)
        .ok_or("roadmap review requires a valid PR author")?;
    Ok(Pull {
        target: format!("pr:{host}/{owner}/{repo}#{pr}").to_ascii_lowercase(),
        author,
    })
}

struct Evaluation {
    target: String,
    outcome: QuorumOutcome,
    digest: String,
    path: PathBuf,
}

fn evaluate(
    state_path: &Path,
    state: &PersistedInvocation,
    pull: Pull,
    observed: Option<(&ResolvedReviewPolicy, &ReviewVerdict)>,
) -> Result<Evaluation, String> {
    let (policy, verdict) = validated_review(state_path, state)?;
    if let Some((observed_policy, observed_verdict)) = observed {
        if &policy != observed_policy || &verdict != observed_verdict {
            return Err("roadmap receipt differs from observed independent review".into());
        }
    }
    let reviewer = policy.reviewer_harness.as_str();
    let head = state.head_oid.as_deref().ok_or("missing review head")?;
    let env = std::env::vars_os()
        .filter_map(|(k, v)| k.into_string().ok().map(|k| (k, v)))
        .collect();
    if !policy.provider_diversified || policy.reviewer_harness == state.harness {
        return Err("roadmap receipt requires a separate independent reviewer".into());
    }
    let digest = canonical_review_verdict_digest(&verdict);
    let votes = [QuorumVote {
        reviewer: reviewer.into(),
        target: pull.target.clone(),
        provider: known_provider(policy.reviewer_harness, &env),
        verdict: verdict.verdict,
        commit: verdict.commit,
        receipt_binding: Some(receipt_binding(&pull.target, head, reviewer, &digest)),
        receipt_digest: Some(digest),
    }];
    let quorum = QuorumPolicy {
        required: 1,
        pr_author: pull.author,
        excluded_identities: vec![
            state.identity.worker_id.clone(),
            state.harness.as_str().into(),
        ],
        eligible_reviewers: Vec::new(),
        reviewer_groups: Vec::new(),
        reviewer_logins: BTreeMap::new(),
        implementer_provider: known_provider(state.harness, &env),
        require_provider_diversity: true,
    };
    let outcome = evaluate_quorum(&pull.target, head, &votes, &quorum)?;
    if outcome.status != QuorumStatus::Satisfied {
        return Err(format!(
            "roadmap review quorum refused: {:?}",
            outcome.rejected
        ));
    }
    let digest = sha256_hex(serde_json::json!(votes).to_string().as_bytes());
    let path = state_path.with_extension("attestations").join(format!(
        "pr-{}-{}-{}.json",
        state.pr.ok_or("missing review PR")?,
        head,
        review_binding(state)?
    ));
    Ok(Evaluation {
        target: pull.target,
        outcome,
        digest,
        path,
    })
}

impl Evaluation {
    fn publish(&self, key: &[u8]) -> Result<(), String> {
        let body = promotion_report(&self.target, &self.outcome, &self.digest, Some(key));
        write_private_create_once(
            &self.path,
            format!("{body}\n").as_bytes(),
            "roadmap review attestation",
        )
    }

    fn verify_receipt_binding(&self) -> Result<(), String> {
        reject_symlink_path(&self.path)?;
        validate_private_state_file(&self.path).map_err(|e| {
            format!("roadmap review attestation unavailable, fresh review required: {e}")
        })?;
        let raw = fs::read(&self.path).map_err(|e| format!("read roadmap attestation: {e}"))?;
        let body: serde_json::Value =
            serde_json::from_slice(&raw).map_err(|e| format!("parse roadmap attestation: {e}"))?;
        if body["votes_digest"] != self.digest
            || body["counted"] != serde_json::json!(self.outcome.counted)
        {
            return Err("roadmap attestation no longer matches the validated receipt".into());
        }
        Ok(())
    }
}

// Fetch before starting the reviewer. A forge outage leaves no unsigned
// receipt for recovery to mistake for a completed attestation.
pub(super) fn review_target(
    path: &Path,
    state: &PersistedInvocation,
    adapter: &DraftPrAdapter,
) -> Result<Option<Pull>, BridgeRunFailure> {
    if matches!(mode(path, state)?, Some(Mode::Merge | Mode::Deploy)) {
        return live_pull(state, adapter).map(Some);
    }
    Ok(None)
}

pub(super) fn attest_observed(
    path: &Path,
    state: &PersistedInvocation,
    pull: Option<Pull>,
    policy: &ResolvedReviewPolicy,
    verdict: &ReviewVerdict,
) -> Result<(), BridgeRunFailure> {
    let Some(pull) = pull else {
        return Ok(());
    };
    let evaluation = evaluate(path, state, pull, Some((policy, verdict)))?;
    let id = &state.identity;
    let key = gate::roadmap_key(&id.repository_path, &id.repository, id.issue)?
        .ok_or("missing roadmap attestation key")?;
    mode(path, state)?;
    evaluation.publish(&key)?;
    Ok(())
}

pub(super) fn authorize_merge(
    path: &Path,
    state: &PersistedInvocation,
    adapter: &DraftPrAdapter,
    pr: u64,
    head: &str,
) -> Result<Mode, BridgeRunFailure> {
    let id = &state.identity;
    let current = mode(path, state)?.unwrap_or(Mode::Legacy);
    let check = match current {
        Mode::Supervised => {
            return Err("supervised roadmap review awaits merge authorization".into())
        }
        Mode::Legacy => gate::executor_gate(
            &id.repository_path,
            &id.repository,
            pr,
            head,
            adapter.quorum_operator_config.as_deref(),
            gh(adapter),
        ),
        Mode::Merge | Mode::Deploy => {
            super::super::roadmap::verify_issue(&id.repository, id.issue)?;
            let evaluation = evaluate(path, state, live_pull(state, adapter)?, None)?;
            evaluation.verify_receipt_binding()?;
            gate::executor_gate_scoped(
                &id.repository_path,
                &id.repository,
                id.issue,
                pr,
                head,
                &evaluation.path,
                gh(adapter),
            )
        }
    };
    check.map_err(|why| match why {
        gate::GateError::Unavailable(why) => {
            BridgeRunFailure::transient(format!("review quorum could not be checked: {why}"))
        }
        gate::GateError::Refused(why) => {
            BridgeRunFailure::invariant(format!("review quorum refused the merge: {why}"))
        }
    })?;
    if mode(path, state)?.unwrap_or(Mode::Legacy) != current {
        return Err("roadmap authorization changed during merge checks".into());
    }
    Ok(current)
}

#[cfg(test)]
mod tests;
