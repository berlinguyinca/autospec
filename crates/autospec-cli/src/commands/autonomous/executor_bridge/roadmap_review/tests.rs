use super::super::tests::{
    support_invocation::implementation_proof_fixture, write_valid_schema5_review_receipt,
};
use super::*;

fn pull_json(state: &PersistedInvocation, author: &str) -> serde_json::Value {
    serde_json::json!({
        "number": 17, "headRefOid": state.head_oid, "author": {"login": author},
        "url":"https://github.com/Owner/Repo/pull/17", "isDraft":false,
        "state":"OPEN", "reviewDecision":"", "latestReviews":[], "labels":[]
    })
}

fn receipt(path: &Path, state: &PersistedInvocation) -> (ResolvedReviewPolicy, ReviewVerdict) {
    let evidence_dir = path.parent().unwrap().join(review_binding(state).unwrap());
    write_valid_schema5_review_receipt(path, state, &evidence_dir);
    let (mut policy, verdict) = validated_review(path, state).unwrap();
    policy.provider_diversified = true;
    policy.selection_reason = "roadmap:provider-diversified".into();
    let evidence = load_bound_review_evidence(
        state,
        &policy.requirements,
        executor_review_inventory(state).unwrap(),
    )
    .unwrap();
    let file = review_receipt_path(path, state).unwrap();
    let mut body: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    body["selection_reason"] = policy.selection_reason.clone().into();
    body["provider_diversified"] = true.into();
    body["policy_digest"] = canonical_review_policy_digest(&policy).into();
    body["review_context_digest"] = canonical_review_context_digest(&policy, &evidence).into();
    fs::write(file, body.to_string()).unwrap();
    (policy, verdict)
}

#[test]
fn roadmap_review_attests_live_verdict_and_requires_new_evidence_after_commit() {
    use autospec_core::autonomous::review_quorum::{hmac_sha256_hex, report_attestation_message};
    let (_fixture, mut state, _, _) = implementation_proof_fixture("roadmap-receipt");
    state.pr = Some(17);
    state.harness = HarnessKind::Claude;
    let path = state
        .identity
        .repository_path
        .parent()
        .unwrap()
        .join("state/invocation.json");
    let worktree = state.identity.worktree.clone();
    let key = [0x34; 32];
    let mut paths = BTreeSet::new();
    for contents in ["one", "two"] {
        fs::write(worktree.join("delta"), contents).unwrap();
        git(&worktree, &["add", "delta"]).unwrap();
        git(&worktree, &["commit", "-m", contents]).unwrap();
        let head = git_stdout(&worktree, &["rev-parse", "HEAD"]).unwrap();
        state.head_oid = Some(head.clone());
        let pull = || parse_pull(&state, &pull_json(&state, "owner")).unwrap();
        assert!(evaluate(&path, &state, pull(), None).is_err());
        let (policy, verdict) = receipt(&path, &state);
        let evaluation = evaluate(&path, &state, pull(), Some((&policy, &verdict))).unwrap();
        assert!(evaluation.verify_receipt_binding().is_err());
        evaluation.publish(&key).unwrap();
        assert!(paths.insert(evaluation.path.clone()));
        let body: serde_json::Value =
            serde_json::from_slice(&fs::read(&evaluation.path).unwrap()).unwrap();
        assert_eq!(body["counted"], serde_json::json!(["codex"]));
        assert_eq!(body["head"], head);
        assert_eq!(body["target_id"], "pr:github.com/owner/repo#17");
        assert_eq!(body["verdict"], "pass");
        let message = report_attestation_message(
            "pr:github.com/owner/repo#17",
            &head,
            "pass",
            body["evaluated_at"].as_u64().unwrap(),
            body["votes_digest"].as_str().unwrap(),
        );
        assert_eq!(body["hmac"], hmac_sha256_hex(&key, &message));
        let recovered = evaluate(&path, &state, pull(), None).unwrap();
        recovered.verify_receipt_binding().unwrap();
        let mut changed = body;
        changed["votes_digest"] = "0".repeat(64).into();
        fs::write(&evaluation.path, changed.to_string()).unwrap();
        assert!(recovered.verify_receipt_binding().is_err());
        assert!(evaluation.publish(&key).is_err());
    }
    assert_eq!(paths.len(), 2);
}

#[test]
fn roadmap_review_rejects_author_worker_implementer_and_changed_observation() {
    let (_fixture, mut state, _, _) = implementation_proof_fixture("roadmap-invalid");
    state.pr = Some(17);
    state.harness = HarnessKind::Claude;
    state.head_oid = Some(git_stdout(&state.identity.worktree, &["rev-parse", "HEAD"]).unwrap());
    let path = state
        .identity
        .repository_path
        .parent()
        .unwrap()
        .join("state/invocation.json");
    let (policy, mut verdict) = receipt(&path, &state);
    let pull =
        |state: &PersistedInvocation, who: &str| parse_pull(state, &pull_json(state, who)).unwrap();
    assert!(evaluate(
        &path,
        &state,
        pull(&state, "owner"),
        Some((&policy, &verdict))
    )
    .is_ok());
    verdict.tests_examined.push("unobserved".into());
    assert!(evaluate(
        &path,
        &state,
        pull(&state, "owner"),
        Some((&policy, &verdict))
    )
    .is_err());
    assert!(evaluate(&path, &state, pull(&state, "CODEX[bot]"), None).is_err());
    state.harness = HarnessKind::Codex;
    assert!(evaluate(&path, &state, pull(&state, "owner"), None).is_err());
    state.harness = HarnessKind::Claude;
    state.identity.worker_id = "CoDeX[bot]".into();
    let path = path.with_file_name("other.json");
    receipt(&path, &state);
    assert!(evaluate(&path, &state, pull(&state, "owner"), None)
        .err()
        .unwrap()
        .contains("ExcludedIdentity"));
}

#[test]
fn roadmap_review_rejects_stale_head_wrong_repository_human_holds_and_invalid_author() {
    let (_fixture, mut state, _, _) = implementation_proof_fixture("roadmap-pull");
    state.pr = Some(17);
    state.head_oid = Some("a".repeat(40));
    let good = pull_json(&state, "author");
    assert!(parse_pull(&state, &good).is_ok());
    for (field, value) in [
        ("headRefOid", serde_json::json!("b".repeat(40))),
        (
            "url",
            serde_json::json!("https://github.com/other/repo/pull/17"),
        ),
        ("reviewDecision", serde_json::json!("CHANGES_REQUESTED")),
        ("reviewDecision", serde_json::json!("REVIEW_REQUIRED")),
        ("isDraft", serde_json::json!(true)),
        ("labels", serde_json::json!([{"name":"needs-human"}])),
        (
            "labels",
            serde_json::json!([{"name":"autospec:needs-human"}]),
        ),
        (
            "latestReviews",
            serde_json::json!([{"state":"CHANGES_REQUESTED"}]),
        ),
        ("author", serde_json::json!({"login":"bad author"})),
        ("author", serde_json::Value::Null),
    ] {
        let mut body = good.clone();
        body[field] = value;
        assert!(parse_pull(&state, &body).is_err(), "{field}");
    }
}

#[test]
fn roadmap_review_grant_cannot_be_removed_or_upgraded_and_merge_is_non_admin() {
    let (_fixture, state, _, _) = implementation_proof_fixture("roadmap-grant");
    let path = state
        .identity
        .repository_path
        .parent()
        .unwrap()
        .join("state/invocation.json");
    assert_eq!(bind_mode(&path, None).unwrap(), None);
    assert_eq!(
        bind_mode(&path, Some(("supervised", "grant1"))).unwrap(),
        Some(Mode::Supervised)
    );
    assert!(bind_mode(&path, None).is_err());
    assert!(bind_mode(&path, Some(("deploy", "grant1"))).is_err());
    assert!(bind_mode(&path, Some(("supervised", "grant2"))).is_err());
    for mode in [Mode::Merge, Mode::Deploy, Mode::Legacy] {
        let head = "a".repeat(40);
        let cmd =
            super::super::merge_command(&DraftPrAdapter::github_cli(), &state, 17, &head, mode);
        let args: Vec<_> = cmd.get_args().map(|arg| arg.to_str().unwrap()).collect();
        if mode != Mode::Legacy {
            assert_eq!(
                args,
                [
                    "pr",
                    "merge",
                    "17",
                    "--repo",
                    &state.identity.repository,
                    "--squash",
                    "--match-head-commit",
                    &head,
                    "--delete-branch"
                ]
            );
        }
        assert!(args
            .windows(2)
            .any(|pair| pair == ["--match-head-commit", head.as_str()]));
    }
}

#[test]
fn roadmap_review_requires_different_executables_and_known_providers() {
    let mut config = HarnessConfig {
        aliases: HarnessConfig::parse_alias_table(
            "claude\t/usr/bin/true\t\tClaude\ncodex\t/usr/bin/true\t\tCodex\n",
        )
        .unwrap(),
        opencode_adapter: None,
    };
    let environment = BTreeMap::new();
    assert!(roadmap_reviewer_harness(&config, HarnessKind::Codex, &environment).is_err());
    config.aliases[0].binary = "/usr/bin/false".into();
    let reviewer = roadmap_reviewer_harness(&config, HarnessKind::Codex, &environment).unwrap();
    assert_eq!(reviewer.kind, HarnessKind::Claude);
    config.aliases[0].kind = HarnessKind::OpenCode;
    assert!(roadmap_reviewer_harness(&config, HarnessKind::Codex, &environment).is_err());
}
