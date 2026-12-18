use super::super::*;
use super::support_base::{git as fixture_git, git_stdout as read_git, GitFixture};
use super::support_invocation::{commit_implementation, implementation_proof_fixture};

#[test]
fn adopted_branch_is_provisioned_from_exact_remote_commit_and_rejects_head_drift() {
    let mut fixture = GitFixture::new("roadmap-exact-branch");
    let branch = "feat/quality-a01";
    let head = fixture.branch(branch);
    fixture_git(&fixture.repo, &["branch", "-d", branch]);
    let base = resolve_base(&fixture.repo, &BTreeMap::new()).unwrap();
    let mut pr = OpenPullRequest {
        number: 170,
        body: "Closes #101".into(),
        head_ref_name: branch.into(),
        base_ref_name: "main".into(),
        head_ref_oid: head.clone(),
        is_draft: false,
    };
    let scope = format!("test/roadmap-{}", std::process::id());
    let w = provision_selected_worktree(
        &fixture.repo,
        &scope,
        101,
        &base,
        Some(("claim", "invocation")),
        Some(&pr),
    )
    .unwrap();
    fixture
        .executor_scope_roots
        .push(w.path.parent().unwrap().to_owned());
    assert_eq!(w.branch, branch);
    assert_eq!(read_git(&w.path, &["rev-parse", "HEAD"]), head);
    assert_eq!(
        read_git(&fixture.repo, &["branch", "--show-current"]),
        "main"
    );
    assert!(!git_ref_exists(&fixture.repo, "refs/heads/feat/autonomous-issue-101").unwrap());
    let seed = fixture.root.join("seed");
    fs::write(seed.join("new-base"), "next\n").unwrap();
    fixture_git(&seed, &["add", "new-base"]);
    fixture_git(&seed, &["commit", "-m", "new base"]);
    fixture_git(&seed, &["push", "origin", "main"]);
    let advanced = resolve_base(&fixture.repo, &BTreeMap::new()).unwrap();
    assert_ne!(advanced.base_oid, base.base_oid);
    let original = roadmap_recovery::fetch_adoption(&fixture.repo, &advanced, &pr).unwrap();
    assert_eq!(original.base_oid, base.base_oid);
    pr.head_ref_oid = "b".repeat(40);
    assert!(roadmap_recovery::fetch_adoption(&fixture.repo, &advanced, &pr).is_err());
}

#[cfg(unix)]
#[test]
fn adopted_work_requires_verification_without_a_second_implementation_or_pr() {
    let (fixture, mut state, snapshot, closeout) = implementation_proof_fixture("roadmap-proof");
    commit_implementation(&state);
    let original_body = "Closes #42\n\nOriginal human text";
    let original_head = read_git(&state.identity.worktree, &["rev-parse", "HEAD"]);
    state.pr = Some(170);
    state.head_oid = Some(original_head.clone());
    state.adopted_body_digest = Some(sha256_hex(original_body.as_bytes()));
    let prompt =
        build_worker_prompt_assembly(&state.identity, "Issue", "body", &closeout, true).unwrap();
    assert!(prompt.text().contains("Verify the existing pull request"));
    assert!(!prompt.text().contains("Implement the issue"));
    let path = fixture.root.join("state/roadmap.json");
    let proof = prove_implementation(&path, &mut state, &snapshot, &closeout).unwrap();
    let mut state = PersistedInvocation::from_json(&fs::read_to_string(&path).unwrap()).unwrap();
    assert!(roadmap_recovery::bind_verified_adoption(
        &path,
        &mut state,
        &proof,
        "## Acceptance criteria\n- [ ] unproven"
    )
    .is_err());
    assert!(
        roadmap_recovery::bind_verified_adoption(&path, &mut state, &proof, "")
            .unwrap_err()
            .contains("OUT_OF_SCOPE")
    );
    roadmap_recovery::bind_verified_adoption(
        &path,
        &mut state,
        &proof,
        super::support_launch::DRAFT_ISSUE_BODY,
    )
    .unwrap();
    assert_eq!(state.phase, BridgePhase::DraftCreated);
    assert_eq!(state.pr, Some(170));
    assert!(pull_request_body_matches_state(original_body, &state));
    assert!(!pull_request_body_matches_state(
        "Closes #42\n\nEdited",
        &state
    ));
    assert_eq!(
        read_git(&state.identity.worktree, &["rev-parse", "HEAD"]),
        original_head
    );
    assert!(validate_patch_size_admission(&path, &state).is_ok());
    state.head_oid = Some("9".repeat(40));
    assert!(prove_implementation(&path, &mut state, &snapshot, &closeout).is_err());
}
