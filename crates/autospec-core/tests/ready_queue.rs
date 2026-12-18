use std::collections::BTreeMap;

use autospec_core::coordination::{
    dependency_numbers, parse_remote_pull_request_page_json, plan_ready_queue, CapabilityState,
    PullRequestEvidence, QueuePolicy, ReadyQueueInput, RemoteIssue, RemotePullRequest,
    RemotePullRequestCheck,
};

const SAFETY_REVIEW: &str = "## Safety review\n\n<!-- autospec-safety:begin -->\n- **decision:** `SAFETY_PASS`\n<!-- autospec-safety:end -->\n\n";

fn issue(number: u64, body: impl Into<String>, labels: &[&str]) -> RemoteIssue {
    issue_titled(number, format!("issue-{number}"), body, labels)
}

fn issue_titled(
    number: u64,
    title: impl Into<String>,
    body: impl Into<String>,
    labels: &[&str],
) -> RemoteIssue {
    let body = body.into();
    RemoteIssue::open(
        number,
        title,
        format!("{SAFETY_REVIEW}{body}"),
        labels.iter().map(|label| (*label).to_string()).collect(),
        "agent",
    )
}

fn ready_input(candidates: Vec<RemoteIssue>) -> ReadyQueueInput {
    ready_input_with(candidates, BTreeMap::new(), BTreeMap::new())
}

fn ready_input_with(
    candidates: Vec<RemoteIssue>,
    capabilities: BTreeMap<String, CapabilityState>,
    no_output_streaks: BTreeMap<u64, usize>,
) -> ReadyQueueInput {
    ReadyQueueInput {
        candidates,
        active: Vec::new(),
        dependencies: BTreeMap::new(),
        pull_requests: PullRequestEvidence::Available(Vec::new()),
        policy: QueuePolicy::new(3, 0),
        capabilities,
        no_output_streaks,
    }
}

#[test]
fn parses_cursor_paged_pull_request_evidence_and_rejects_a_missing_cursor() {
    let page = parse_remote_pull_request_page_json(
        r#"{"items":[{"number":900,"state":"OPEN","body":"Fixes #400","statusCheckRollup":[{"name":"tests","status":"COMPLETED","conclusion":"SUCCESS"}]}],"page_info":{"has_next_page":true,"end_cursor":"cursor-900"}}"#,
    )
    .expect("parse paged pull request evidence");

    assert!(page.has_next_page);
    assert_eq!(page.end_cursor.as_deref(), Some("cursor-900"));
    assert_eq!(page.pull_requests[0].number, 900);
    assert_eq!(
        page.pull_requests[0].checks[0].conclusion.as_deref(),
        Some("SUCCESS")
    );
    assert!(parse_remote_pull_request_page_json(
        r#"{"items":[],"page_info":{"has_next_page":true,"end_cursor":null}}"#
    )
    .is_err());
}

#[test]
fn scopes_dependency_edges_to_the_dependencies_heading() {
    let mut input = ready_input(vec![issue(
        100,
        "## Shared contracts\n\n#100 depends on #101.\n\n## Implementation outline\n\n- edit `src/a.rs`\n",
        &["auto-implement", "safety:reviewed"],
    )]);
    input.dependencies.insert(
        101,
        RemoteIssue::open(101, "upstream", "", Vec::new(), "agent"),
    );

    let plan = plan_ready_queue(&input);

    assert_eq!(plan.ready_numbers(), vec![100]);
    assert!(plan.blocked.is_empty());
}

#[test]
fn blocks_dependencies_and_reports_a_cycle_without_reordering_candidates() {
    let mut input = ready_input(vec![issue(
        200,
        "## Dependencies\n\nDepends on issue #201\n\n## Implementation outline\n\n- edit `src/a.rs`\n",
        &["auto-implement", "safety:reviewed"],
    )]);
    input.dependencies.insert(
        201,
        RemoteIssue::open(
            201,
            "upstream",
            "## Dependencies\n\nDepends on #200\n",
            Vec::new(),
            "agent",
        ),
    );

    let plan = plan_ready_queue(&input);
    let blocked = &plan.blocked[0];

    assert_eq!(blocked.issue.number, 200);
    assert_eq!(blocked.reason.as_deref(), Some("blocked_cycle"));
    assert_eq!(blocked.unmet_dependencies, vec![201]);
    assert_eq!(blocked.cycle_dependencies, vec![201]);
}

#[test]
fn treats_epic_and_children_back_edges_as_observable_non_blocking_references() {
    let mut input = ready_input(vec![issue(
        300,
        "## Dependencies\n\nDepends on #301\nDepends on #302\n\n## Implementation outline\n\n- edit `src/a.rs`\n",
        &["auto-implement", "safety:reviewed"],
    )]);
    input.dependencies.insert(
        301,
        RemoteIssue::open(301, "epic", "", vec!["epic".to_string()], "agent"),
    );
    input.dependencies.insert(
        302,
        RemoteIssue::open(
            302,
            "tracker",
            "## Children\n\n- [ ] #300 child\n",
            Vec::new(),
            "agent",
        ),
    );

    let plan = plan_ready_queue(&input);
    let ready = &plan.ready[0];

    assert_eq!(ready.issue.number, 300);
    assert_eq!(ready.non_blocking_refs.len(), 2);
    assert_eq!(ready.non_blocking_refs[0].reason, "epic_label");
    assert_eq!(ready.non_blocking_refs[1].reason, "children_back_edge");
    assert!(ready.non_blocking_refs[1].cycle);
}

#[test]
fn blocks_a_candidate_when_linked_pr_evidence_is_unavailable() {
    let mut input = ready_input(vec![issue(
        400,
        "## Implementation outline\n\n- edit `src/a.rs`\n",
        &["auto-implement", "safety:reviewed"],
    )]);
    input.pull_requests = PullRequestEvidence::Unavailable("gh pr list failed".to_string());

    let plan = plan_ready_queue(&input);

    assert_eq!(
        plan.blocked[0].reason.as_deref(),
        Some("linked_pr_evidence_unavailable")
    );
}

#[test]
fn blocks_open_linked_pull_requests_with_nonterminal_checks() {
    let mut input = ready_input(vec![issue(
        401,
        "## Implementation outline\n\n- edit `src/a.rs`\n",
        &["auto-implement", "safety:reviewed"],
    )]);
    input.pull_requests = PullRequestEvidence::Available(vec![RemotePullRequest::open(
        900,
        "Fixes #401",
        vec![RemotePullRequestCheck::in_progress("tests")],
    )]);

    let plan = plan_ready_queue(&input);
    let blocked = &plan.blocked[0];

    assert_eq!(blocked.reason.as_deref(), Some("linked_pr_open"));
    assert_eq!(blocked.linked_pr, Some(900));
}

#[test]
fn recognizes_linked_pr_closures_with_flexible_whitespace() {
    let mut input = ready_input(vec![issue(
        402,
        "## Implementation outline\n\n- edit `src/a.rs`\n",
        &["auto-implement", "safety:reviewed"],
    )]);
    input.pull_requests = PullRequestEvidence::Available(vec![RemotePullRequest::open(
        901,
        "Resolves    #402",
        vec![RemotePullRequestCheck::in_progress("tests")],
    )]);

    let plan = plan_ready_queue(&input);

    assert_eq!(plan.blocked[0].reason.as_deref(), Some("linked_pr_open"));
    assert_eq!(plan.blocked[0].linked_pr, Some(901));
}

#[test]
fn detects_active_and_same_batch_path_conflicts_before_selecting_a_batch() {
    let mut input = ready_input(vec![
        issue(
            500,
            "## Implementation outline\n\n- edit `src/shared.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
        issue(
            501,
            "## Implementation outline\n\n- edit `src/shared.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
        issue(
            502,
            "## Implementation outline\n\n- edit `docs/independent.md`\n",
            &["auto-implement", "safety:reviewed"],
        ),
    ]);
    input.active.push(issue(
        499,
        "## Implementation outline\n\n- edit `src/active.rs`\n",
        &["in-progress-by-bot"],
    ));

    let plan = plan_ready_queue(&input);

    assert_eq!(plan.ready_numbers(), vec![500, 502]);
    assert_eq!(plan.conflicts.len(), 1);
    assert_eq!(plan.conflicts[0].issue.number, 501);
    assert_eq!(
        plan.conflicts[0].reason.as_deref(),
        Some("waits_on_foundation")
    );
    assert_eq!(plan.batch_numbers(), vec![500, 502]);
}

#[test]
fn holds_sibling_issues_that_share_a_new_foundation_module_declared_in_files_touched() {
    // Reproduces the five-siblings incident: each issue is self-contained and
    // declares the shared foundation module under `## Files touched` (the
    // issue-quality-contract section), in mixed backtick/dash forms. The
    // dispatch backstop must serialize them on the foundation path.
    let input = ready_input(vec![
        issue(
            900,
            "## Files touched\n\ncrates/autospec-core/src/evaluation/mod.rs\ncrates/autospec-core/src/evaluation/digest.rs\n",
            &["auto-implement", "safety:reviewed"],
        ),
        issue(
            901,
            "## Files touched\n\n- `crates/autospec-core/src/evaluation/mod.rs`\n- crates/autospec-core/src/evaluation/statistics.rs\n",
            &["auto-implement", "safety:reviewed"],
        ),
        issue(
            902,
            "## Files touched\n\ncrates/autospec-core/src/spec/parser.rs\n",
            &["auto-implement", "safety:reviewed"],
        ),
    ]);

    let plan = plan_ready_queue(&input);

    assert_eq!(plan.ready_numbers(), vec![900, 902]);
    assert_eq!(plan.conflicts.len(), 1);
    assert_eq!(plan.conflicts[0].issue.number, 901);
    assert_eq!(
        plan.conflicts[0].reason.as_deref(),
        Some("waits_on_foundation")
    );
    assert_eq!(plan.conflicts[0].conflicts_with, Some(900));
    assert_eq!(
        plan.conflicts[0].path.as_deref(),
        Some("crates/autospec-core/src/evaluation/mod.rs")
    );
    assert_eq!(plan.batch_numbers(), vec![900, 902]);
}

#[test]
fn holds_a_candidate_when_an_active_worker_already_claims_a_files_touched_path() {
    let mut input = ready_input(vec![issue(
        910,
        "## Files touched\n\n- `crates/autospec-core/src/evaluation/mod.rs`\n",
        &["auto-implement", "safety:reviewed"],
    )]);
    input.active.push(issue(
        909,
        "## Files touched\n\ncrates/autospec-core/src/evaluation/mod.rs\n",
        &["in-progress-by-bot"],
    ));

    let plan = plan_ready_queue(&input);

    assert!(plan.ready.is_empty());
    assert_eq!(plan.conflicts.len(), 1);
    assert_eq!(plan.conflicts[0].issue.number, 910);
    assert_eq!(plan.conflicts[0].reason.as_deref(), Some("path_conflict"));
    assert_eq!(plan.conflicts[0].conflicts_with, Some(909));
    assert!(plan.batch.is_empty());
}

#[test]
fn gives_the_first_serial_issue_an_exclusive_batch_and_respects_worker_capacity() {
    let mut input = ready_input(vec![
        issue(
            600,
            "## Implementation outline\n\n- edit `src/deep.rs`\n",
            &["auto-implement", "safety:reviewed", "reasoning:deep"],
        ),
        issue(
            601,
            "## Implementation outline\n\n- edit `src/safe.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
    ]);
    input.policy = QueuePolicy::new(3, 2);
    input.active.push(issue(
        599,
        "## Implementation outline\n\n- edit `src/active.rs`\n",
        &["in-progress-by-bot"],
    ));

    let plan = plan_ready_queue(&input);

    assert_eq!(plan.worker_cap.remaining, 1);
    assert_eq!(plan.ready[0].serialization_reasons, vec!["reasoning:deep"]);
    assert_eq!(plan.batch_numbers(), vec![600]);
}

#[test]
fn blocks_unreviewed_and_needs_human_candidates_before_other_planning() {
    let input = ready_input(vec![
        issue(
            700,
            "## Implementation outline\n\n- edit `src/a.rs`\n",
            &["auto-implement"],
        ),
        issue(
            701,
            "## Implementation outline\n\n- edit `src/b.rs`\n",
            &["auto-implement", "safety:reviewed", "autospec:needs-human"],
        ),
    ]);

    let plan = plan_ready_queue(&input);

    assert_eq!(
        plan.blocked[0].reason.as_deref(),
        Some("safety_gate_failed")
    );
    assert_eq!(
        plan.blocked[1].reason.as_deref(),
        Some("autospec_needs_human")
    );
}

#[test]
fn blocks_classification_drafts_and_requires_the_implementation_label() {
    let input = ready_input(vec![
        issue(
            702,
            "## Implementation outline\n\n- edit `src/draft.rs`\n",
            &["auto-implement", "needs-classify", "safety:reviewed"],
        ),
        issue(
            703,
            "## Implementation outline\n\n- edit `src/unlabeled.rs`\n",
            &["safety:reviewed"],
        ),
        issue(
            704,
            "## Implementation outline\n\n- edit `src/promoted.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
    ]);

    let plan = plan_ready_queue(&input);

    assert_eq!(plan.ready_numbers(), vec![704]);
    assert_eq!(plan.batch_numbers(), vec![704]);
    assert_eq!(plan.blocked[0].reason.as_deref(), Some("needs_classify"));
    assert_eq!(
        plan.blocked[0].blocked_label.as_deref(),
        Some("needs-classify")
    );
    assert_eq!(
        plan.blocked[1].reason.as_deref(),
        Some("missing_auto_implement")
    );
}

#[test]
fn blocks_question_titled_issues_even_when_labeled_for_dispatch() {
    // Invariant 3: a question-form title is a decision request, not dispatchable
    // work. The positive label alone cannot carry state about that; the
    // structural title gate must catch it even when every label says "go".
    let input = ready_input(vec![
        issue_titled(
            720,
            "Which of these two schedulers should we keep?",
            "## Implementation outline\n\n- edit `src/scheduler.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
        issue_titled(
            721,
            "Use `autospec queue ready` rationale to log dispatch decisions?",
            "## Implementation outline\n\n- edit `src/log.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
        issue(
            722,
            "## Implementation outline\n\n- edit `src/plain.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
    ]);

    let plan = plan_ready_queue(&input);

    assert_eq!(plan.ready_numbers(), vec![722]);
    assert_eq!(plan.batch_numbers(), vec![722]);
    assert_eq!(plan.blocked.len(), 2);
    assert_eq!(plan.blocked[0].issue.number, 720);
    assert_eq!(plan.blocked[0].reason.as_deref(), Some("decision_request"));
    assert_eq!(plan.blocked[1].issue.number, 721);
    assert_eq!(plan.blocked[1].reason.as_deref(), Some("decision_request"));
}

#[test]
fn question_title_without_label_reports_the_label_gate_first() {
    // Gate order: absence of the positive label is the coarser failure and is
    // reported as such; a question title is never read as readiness on its own.
    let input = ready_input(vec![issue_titled(
        723,
        "Should we adopt the frontier tool here?",
        "## Implementation outline\n\n- edit `src/x.rs`\n",
        &[],
    )]);

    let plan = plan_ready_queue(&input);

    assert!(plan.ready.is_empty());
    assert_eq!(
        plan.blocked[0].reason.as_deref(),
        Some("missing_auto_implement")
    );
}

#[test]
fn ready_views_carry_the_dispatch_rationale() {
    // Invariant 4: a dispatched issue is logged with WHY it was considered
    // ready — the positive label, no blockers, open deps, unblocks — so the
    // dispatch line is auditable on its own.
    let input = ready_input(vec![
        issue(
            730,
            "## Implementation outline\n\n- edit `src/foundation.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
        issue(
            731,
            "## Dependencies\n\nDepends on issue #730\n\n## Implementation outline\n\n- edit `src/leaf.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
    ]);

    let plan = plan_ready_queue(&input);

    assert_eq!(plan.ready_numbers(), vec![730]);
    assert_eq!(
        plan.ready[0].readiness.as_deref(),
        Some("auto-implement label, no blocker label, 0 open deps, unblocks 1")
    );
    // The withheld dependent carries its hold as a reason, not a rationale.
    assert_eq!(plan.blocked[0].readiness.as_deref(), None);
}

#[test]
fn ready_views_without_downstream_work_report_zero_unblocks_in_the_rationale() {
    let input = ready_input(vec![issue(
        740,
        "## Implementation outline\n\n- edit `src/leaf.rs`\n",
        &["auto-implement", "safety:reviewed"],
    )]);

    let plan = plan_ready_queue(&input);

    assert_eq!(
        plan.ready[0].readiness.as_deref(),
        Some("auto-implement label, no blocker label, 0 open deps, unblocks 0")
    );
}

#[test]
fn blocks_groom_proposed_issues_until_admission() {
    let input = ready_input(vec![
        issue(
            710,
            "## Implementation outline\n\n- edit `src/proposed.rs`\n",
            &["auto-implement", "groom:proposed", "safety:reviewed"],
        ),
        issue(
            711,
            "## Implementation outline\n\n- edit `src/admitted.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
    ]);

    let plan = plan_ready_queue(&input);

    assert_eq!(plan.ready_numbers(), vec![711]);
    assert_eq!(plan.batch_numbers(), vec![711]);
    assert_eq!(plan.blocked[0].reason.as_deref(), Some("groom_proposed"));
    assert_eq!(
        plan.blocked[0].blocked_label.as_deref(),
        Some("groom:proposed")
    );
}

#[test]
fn blocks_security_prerequisites_even_when_auto_implement_is_stale() {
    let input = ready_input(vec![
        issue(
            712,
            "## Prerequisites\n\n- blocking: replica unavailable\n",
            &[
                "auto-implement",
                "autospec:blocked-prerequisite",
                "safety:reviewed",
            ],
        ),
        issue(
            713,
            "## Prerequisites\n\n- verified: replica available\n",
            &["auto-implement", "safety:reviewed"],
        ),
    ]);

    let plan = plan_ready_queue(&input);

    assert_eq!(plan.ready_numbers(), vec![713]);
    assert_eq!(
        plan.blocked[0].reason.as_deref(),
        Some("security_prerequisite_blocked")
    );
    assert_eq!(
        plan.blocked[0].blocked_label.as_deref(),
        Some("autospec:blocked-prerequisite")
    );
}

#[test]
fn excludes_closed_auto_implement_issues_from_the_ready_queue() {
    let closed = RemoteIssue::closed(
        705,
        "closed candidate",
        format!("{SAFETY_REVIEW}## Implementation outline\n\n- edit `src/closed.rs`\n"),
        vec!["auto-implement".to_string(), "safety:reviewed".to_string()],
        "agent",
    );
    let input = ready_input(vec![
        closed,
        issue(
            706,
            "## Implementation outline\n\n- edit `src/open.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
    ]);

    let plan = plan_ready_queue(&input);

    assert_eq!(plan.ready_numbers(), vec![706]);
    assert_eq!(plan.batch_numbers(), vec![706]);
    assert_eq!(plan.gate_counts.open, 1);
    assert_eq!(plan.gate_counts.candidate, 1);
}

#[test]
fn deduplicates_issue_numbers_before_planning_and_reports_gate_counts() {
    let mut input = ready_input(vec![
        issue(
            800,
            "## Implementation outline\n\n- edit `src/ready.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
        issue(
            800,
            "## Implementation outline\n\n- edit `src/duplicate.rs`\n",
            &["auto-implement", "needs-classify", "safety:reviewed"],
        ),
        issue(
            801,
            "## Dependencies\n\nDepends on #802\n\n## Implementation outline\n\n- edit `src/dependent.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
        issue(
            803,
            "## Implementation outline\n\n- edit `src/linked-pr.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
        issue(
            804,
            "## Implementation outline\n\n- edit `src/active.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
        issue(
            805,
            "## Implementation outline\n\n- edit `src/unreviewed.rs`\n",
            &["auto-implement"],
        ),
    ]);
    input.dependencies.insert(
        802,
        RemoteIssue::open(802, "unmerged dependency", "", Vec::new(), "agent"),
    );
    input.pull_requests = PullRequestEvidence::Available(vec![RemotePullRequest::open(
        900,
        "Fixes #803",
        vec![RemotePullRequestCheck::in_progress("tests")],
    )]);
    input.active = vec![
        issue(
            700,
            "## Implementation outline\n\n- edit `src/active.rs`\n",
            &["in-progress-by-bot"],
        ),
        issue(
            700,
            "## Implementation outline\n\n- edit `src/ignored-duplicate.rs`\n",
            &["in-progress-by-bot"],
        ),
    ];

    let plan = plan_ready_queue(&input);

    assert_eq!(plan.ready_numbers(), vec![800]);
    assert_eq!(
        plan.claimed
            .iter()
            .map(|issue| issue.number)
            .collect::<Vec<_>>(),
        vec![700]
    );
    assert_eq!(plan.gate_counts.open, 5);
    assert_eq!(plan.gate_counts.candidate, 5);
    assert_eq!(plan.gate_counts.reviewed, 4);
    assert_eq!(plan.gate_counts.blocked, 3);
    assert_eq!(plan.gate_counts.duplicates, 0);
    assert_eq!(plan.gate_counts.dependency_blocked, 1);
    assert_eq!(plan.gate_counts.linked_pr_blocked, 1);
    assert_eq!(plan.gate_counts.path_conflicted, 1);
    assert_eq!(plan.gate_counts.ready, 1);
    assert_eq!(plan.gate_counts.claimed, 1);
    assert_eq!(plan.gate_counts.selected, 1);
}

const DUP_SPEC: &str = "docs/specs/2026-08-12-language-selection-axis-design.md";

fn dup_body(goal: &str, anchors: &str, path: &str) -> String {
    format!(
        "## Goal\n\n{goal}\n\n## Source spec\n\n`{DUP_SPEC}` {anchors}\n\n## Implementation outline\n\n- edit `{path}`\n"
    )
}

#[test]
fn blocks_the_later_issue_when_spec_citation_and_goal_match() {
    let input = ready_input(vec![
        issue(
            3404,
            dup_body(
                "Add  the\nlanguage selection axis to the define skill.",
                "L209-224 and L240-241",
                "src/b.rs",
            ),
            &["auto-implement", "safety:reviewed"],
        ),
        issue(
            3402,
            dup_body(
                "Add the language selection axis to the define skill.",
                "L209-224 and L240-241",
                "src/a.rs",
            ),
            &["auto-implement", "safety:reviewed"],
        ),
    ]);

    let plan = plan_ready_queue(&input);

    assert_eq!(plan.ready_numbers(), vec![3402]);
    assert_eq!(plan.batch_numbers(), vec![3402]);
    assert_eq!(plan.blocked.len(), 1);
    assert_eq!(plan.blocked[0].issue.number, 3404);
    assert_eq!(plan.blocked[0].reason.as_deref(), Some("duplicate_issue"));
    assert_eq!(plan.blocked[0].duplicate_of, Some(3402));
    assert_eq!(plan.gate_counts.duplicates, 1);
}

#[test]
fn keeps_distinct_goals_that_cite_the_same_spec_section() {
    let input = ready_input(vec![
        issue(
            3402,
            dup_body(
                "Add the language selection axis to the define skill.",
                "L209-224 and L240-241",
                "src/a.rs",
            ),
            &["auto-implement", "safety:reviewed"],
        ),
        issue(
            3404,
            dup_body(
                "Render the selected language axis in the issue body.",
                "L209-224 and L240-241",
                "src/b.rs",
            ),
            &["auto-implement", "safety:reviewed"],
        ),
    ]);

    let plan = plan_ready_queue(&input);

    assert_eq!(plan.ready_numbers(), vec![3402, 3404]);
    assert_eq!(plan.batch_numbers(), vec![3402, 3404]);
    assert!(plan.blocked.is_empty());
    assert_eq!(plan.gate_counts.duplicates, 0);
}

#[test]
fn keeps_distinct_spec_sections_that_share_a_goal() {
    let input = ready_input(vec![
        issue(
            3402,
            dup_body(
                "Add the language selection axis to the define skill.",
                "L209-224 and L240-241",
                "src/a.rs",
            ),
            &["auto-implement", "safety:reviewed"],
        ),
        issue(
            3404,
            dup_body(
                "Add the language selection axis to the define skill.",
                "L300-310",
                "src/b.rs",
            ),
            &["auto-implement", "safety:reviewed"],
        ),
    ]);

    let plan = plan_ready_queue(&input);

    assert_eq!(plan.ready_numbers(), vec![3402, 3404]);
    assert!(plan.blocked.is_empty());
    assert_eq!(plan.gate_counts.duplicates, 0);
}

#[test]
fn leaves_issues_without_a_spec_citation_undeduplicated() {
    let body = |path: &str| {
        format!(
            "## Goal\n\nAdd the language selection axis to the define skill.\n\n## Implementation outline\n\n- edit `{path}`\n"
        )
    };
    let input = ready_input(vec![
        issue(
            3402,
            body("src/a.rs"),
            &["auto-implement", "safety:reviewed"],
        ),
        issue(
            3404,
            body("src/b.rs"),
            &["auto-implement", "safety:reviewed"],
        ),
    ]);

    let plan = plan_ready_queue(&input);

    assert_eq!(plan.ready_numbers(), vec![3402, 3404]);
    assert!(plan.blocked.is_empty());
    assert_eq!(plan.gate_counts.duplicates, 0);
}

#[test]
fn blocks_the_twin_of_an_already_active_issue() {
    let mut input = ready_input(vec![issue(
        3404,
        dup_body(
            "Add the language selection axis to the define skill.",
            "L209-224 and L240-241",
            "src/b.rs",
        ),
        &["auto-implement", "safety:reviewed"],
    )]);
    input.active.push(issue(
        3402,
        dup_body(
            "Add the language selection axis to the define skill.",
            "L209-224 and L240-241",
            "src/a.rs",
        ),
        &["in-progress-by-bot"],
    ));

    let plan = plan_ready_queue(&input);

    assert!(plan.ready.is_empty());
    assert!(plan.batch.is_empty());
    assert_eq!(plan.blocked.len(), 1);
    assert_eq!(plan.blocked[0].issue.number, 3404);
    assert_eq!(plan.blocked[0].reason.as_deref(), Some("duplicate_issue"));
    assert_eq!(plan.blocked[0].duplicate_of, Some(3402));
    assert_eq!(plan.gate_counts.duplicates, 1);
}

#[test]
fn keeps_both_candidates_ready_when_they_share_a_conflict_domain() {
    // Spec §27.6: a conflict domain is scheduling metadata, not a readiness
    // edge. Two issues that name the same conflict domain must both stay
    // ready (and both make the batch) when their write paths differ.
    let body = |path: &str| {
        format!(
            "## Concurrency\n\nParallel safe: yes\n\n### Conflict domains\n- `router-http`\n\n## Implementation outline\n\n- edit `{path}`\n"
        )
    };
    let input = ready_input(vec![
        issue(
            910,
            body("crates/router/src/http.rs"),
            &["auto-implement", "safety:reviewed"],
        ),
        issue(
            911,
            body("crates/router/src/grpc.rs"),
            &["auto-implement", "safety:reviewed"],
        ),
    ]);

    let plan = plan_ready_queue(&input);

    assert_eq!(plan.ready_numbers(), vec![910, 911]);
    assert_eq!(plan.batch_numbers(), vec![910, 911]);
    assert!(plan.blocked.is_empty(), "no issue may be blocked");
    assert!(
        plan.conflicts.is_empty(),
        "a shared conflict domain is not a path conflict"
    );
    for view in &plan.ready {
        assert!(view.unmet_dependencies.is_empty());
        assert!(view.conflicts_with.is_none());
    }
}

#[test]
fn keeps_both_candidates_ready_when_they_share_a_write_surface() {
    // Spec §27.6: shared write surfaces declared in the Concurrency section
    // are metadata; they only become a conflict when the same file also
    // appears in both Implementation outlines.
    let body = |path: &str| {
        format!(
            "## Concurrency\n\nParallel safe: yes\n\n### Exclusive write ownership\n- `{path}`\n\n### Shared write surfaces\n- `crates/core/src/lib.rs`\n\n## Implementation outline\n\n- edit `{path}`\n"
        )
    };
    let input = ready_input(vec![
        issue(
            912,
            body("crates/core/src/a.rs"),
            &["auto-implement", "safety:reviewed"],
        ),
        issue(
            913,
            body("crates/core/src/b.rs"),
            &["auto-implement", "safety:reviewed"],
        ),
    ]);

    let plan = plan_ready_queue(&input);

    assert_eq!(plan.ready_numbers(), vec![912, 913]);
    assert_eq!(plan.batch_numbers(), vec![912, 913]);
    assert!(plan.blocked.is_empty());
    assert!(plan.conflicts.is_empty());
}

#[test]
fn withholds_the_dependent_of_a_hard_dependency_edge() {
    // Spec §27.6: only the `## Dependencies` heading creates readiness edges.
    // `Depends on issue #A` against an open issue must withhold the
    // dependent while the dependency itself stays ready.
    let input = ready_input(vec![
        issue(
            920,
            "## Implementation outline\n\n- edit `src/parent.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
        issue(
            921,
            "## Dependencies\n\nDepends on issue #920\n\n## Implementation outline\n\n- edit `src/child.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
    ]);

    let plan = plan_ready_queue(&input);

    assert_eq!(plan.ready_numbers(), vec![920]);
    assert_eq!(plan.batch_numbers(), vec![920]);
    assert_eq!(plan.blocked.len(), 1);
    assert_eq!(plan.blocked[0].issue.number, 921);
    assert_eq!(
        plan.blocked[0].reason.as_deref(),
        Some("blocked_dependencies")
    );
    assert_eq!(plan.blocked[0].unmet_dependencies, vec![920]);
    assert!(plan.blocked[0].non_blocking_refs.is_empty());
    assert!(plan.conflicts.is_empty());
}

#[test]
fn dependency_numbers_is_asserted_against_known_cases() {
    // Issue #4135: a set-membership pattern that silently matches nothing is
    // indistinguishable from "nothing is blocked". The dependency parser is
    // therefore pinned to at least one issue known to carry dependencies and
    // at least one known not to, in every line form it accepts.

    // Known to carry dependencies — the bullet form third-party trackers
    // (e.g. InferWeave) write under a plain `## Dependencies` heading.
    let bullet_form = "## Dependencies\n\n- #52 — gateway request path\n- #61 — proxy streaming\n\n## Implementation outline\n\n- edit `src/a.rs`\n";
    assert_eq!(dependency_numbers(bullet_form), vec![52, 61]);

    // The same edges survive the canonical phrase form.
    assert_eq!(
        dependency_numbers("## Dependencies\n\nDepends on issue #201\n"),
        vec![201]
    );
    assert_eq!(
        dependency_numbers("## Dependencies\n\nDepends on #301\n"),
        vec![301]
    );

    // Known not to carry dependencies.
    assert!(dependency_numbers("## Dependencies\n\nnone\n").is_empty());
    assert!(dependency_numbers("## Dependencies\n\nNo hard dependencies.\n").is_empty());
    assert!(dependency_numbers("## Goal\nDo the thing.\n").is_empty());

    // A `#N` in prose inside the section is not an edge: the parser must not
    // over-match either, or it withholds work that is ready.
    assert!(dependency_numbers("## Dependencies\n\nsee #7 for background context\n").is_empty());
}

#[test]
fn withholds_a_candidate_on_bullet_list_dependencies() {
    // The InferWeave shape from issue #4135: dependencies declared as bullet
    // items under a plain `## Dependencies` heading. Before the fix the
    // parser returned nothing for these bodies and reported every issue in
    // a serial chain as ready.
    let input = ready_input(vec![
        issue(
            940,
            "## Implementation outline\n\n- edit `src/base.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
        issue(
            941,
            "## Implementation outline\n\n- edit `src/mid.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
        issue(
            942,
            "## Dependencies\n\n- #940 — base contract\n- #941 — mid surface\n\n## Implementation outline\n\n- edit `src/top.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
    ]);

    let plan = plan_ready_queue(&input);

    assert_eq!(plan.ready_numbers(), vec![940, 941]);
    assert_eq!(plan.blocked.len(), 1);
    assert_eq!(plan.blocked[0].issue.number, 942);
    assert_eq!(
        plan.blocked[0].reason.as_deref(),
        Some("blocked_dependencies")
    );
    assert_eq!(plan.blocked[0].unmet_dependencies, vec![940, 941]);
}

#[test]
fn releases_a_candidate_when_a_bullet_list_dependency_closes() {
    let mut input = ready_input(vec![issue(
        951,
        "## Dependencies\n\n- #950 — prerequisite surface\n\n## Implementation outline\n\n- edit `src/child.rs`\n",
        &["auto-implement", "safety:reviewed"],
    )]);
    input.dependencies.insert(
        950,
        RemoteIssue::closed(950, "done", "", Vec::new(), "agent"),
    );

    let plan = plan_ready_queue(&input);

    assert_eq!(plan.ready_numbers(), vec![951]);
    assert!(plan.blocked.is_empty());
}

#[test]
fn treats_expected_parallel_peers_as_informative_only() {
    // Spec §27.6: `### Expected parallel peers` is informative only and must
    // not become authoritative scheduling state, even when the peers name
    // each other.
    let body = |path: &str, peer: u64| {
        format!(
            "## Concurrency\n\nParallel safe: yes\n\n### Expected parallel peers\n- issue #{peer}\n\n## Implementation outline\n\n- edit `{path}`\n"
        )
    };
    let input = ready_input(vec![
        issue(
            930,
            body("src/peer_a.rs", 931),
            &["auto-implement", "safety:reviewed"],
        ),
        issue(
            931,
            body("src/peer_b.rs", 930),
            &["auto-implement", "safety:reviewed"],
        ),
    ]);

    let plan = plan_ready_queue(&input);

    assert_eq!(plan.ready_numbers(), vec![930, 931]);
    assert_eq!(plan.batch_numbers(), vec![930, 931]);
    assert!(plan.blocked.is_empty());
    assert!(plan.conflicts.is_empty());
    for view in &plan.ready {
        assert!(view.unmet_dependencies.is_empty());
    }
}

#[test]
fn ignores_dependency_mentions_outside_the_dependencies_heading() {
    // Spec §27.6 + security review: a crafted body must not smuggle a
    // readiness edge in from prose or the Concurrency section.
    let input = ready_input(vec![
        issue(
            940,
            "## Concurrency\n\nParallel safe: yes\n\n### Conflict domains\n- `router-http` (depends on issue #999)\n\n## Implementation outline\n\n- edit `src/router.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
        issue(
            941,
            "## Concurrency\n\nParallel safe: yes\n\n### Shared write surfaces\n- `crates/core/src/lib.rs` (depends on issue #999)\n\n## Implementation outline\n\n- edit `src/core.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
    ]);

    let plan = plan_ready_queue(&input);

    assert_eq!(plan.ready_numbers(), vec![940, 941]);
    assert!(plan.blocked.is_empty());
    for view in &plan.ready {
        assert!(view.unmet_dependencies.is_empty());
    }
}

#[test]
fn a_closed_owner_does_not_block_its_open_duplicate() {
    let closed = RemoteIssue::closed(
        3402,
        "issue-3402",
        format!(
            "{}{}",
            SAFETY_REVIEW,
            dup_body(
                "Add the language selection axis to the define skill.",
                "L209-224 and L240-241",
                "src/a.rs",
            )
        ),
        vec!["auto-implement".to_string(), "safety:reviewed".to_string()],
        "agent",
    );
    let input = ready_input(vec![
        closed,
        issue(
            3404,
            dup_body(
                "Add the language selection axis to the define skill.",
                "L209-224 and L240-241",
                "src/b.rs",
            ),
            &["auto-implement", "safety:reviewed"],
        ),
    ]);

    let plan = plan_ready_queue(&input);

    assert_eq!(plan.ready_numbers(), vec![3404]);
    assert_eq!(plan.batch_numbers(), vec![3404]);
    assert!(plan.blocked.is_empty());
    assert_eq!(plan.gate_counts.duplicates, 0);
}

const CAPABILITY_LABELS: &[&str] = &["auto-implement", "safety:reviewed"];

fn requires_body(capabilities: &[&str]) -> String {
    let list = capabilities
        .iter()
        .map(|capability| format!("- {capability}"))
        .collect::<Vec<_>>()
        .join("\n");
    format!("## Goal\nDo the thing.\n\n## Requires\n{list}\n")
}

#[test]
fn unmet_capability_blocks_the_issue_and_names_it() {
    let input = ready_input_with(
        vec![issue(
            1000,
            requires_body(&["gateway:up"]),
            CAPABILITY_LABELS,
        )],
        BTreeMap::from([("gateway:up".to_string(), CapabilityState::Unmet)]),
        BTreeMap::new(),
    );

    let plan = plan_ready_queue(&input);

    assert!(plan.ready.is_empty());
    assert_eq!(plan.blocked.len(), 1);
    let blocked = &plan.blocked[0];
    assert_eq!(blocked.issue.number, 1000);
    assert_eq!(blocked.reason.as_deref(), Some("blocked_capabilities"));
    assert_eq!(blocked.blocked_capabilities, vec!["gateway:up".to_string()]);
    assert_eq!(plan.gate_counts.capability_blocked, 1);
}

#[test]
fn satisfied_capability_re_admits_the_same_issue() {
    let issue = issue(1000, requires_body(&["gateway:up"]), CAPABILITY_LABELS);
    let blocked_input = ready_input_with(
        vec![issue.clone()],
        BTreeMap::from([("gateway:up".to_string(), CapabilityState::Unmet)]),
        BTreeMap::new(),
    );
    let admitted_input = ready_input_with(
        vec![issue],
        BTreeMap::from([("gateway:up".to_string(), CapabilityState::Satisfied)]),
        BTreeMap::new(),
    );

    assert!(plan_ready_queue(&blocked_input).ready.is_empty());
    assert_eq!(
        plan_ready_queue(&admitted_input).ready_numbers(),
        vec![1000]
    );
}

#[test]
fn capability_with_no_observation_fails_closed() {
    let input = ready_input_with(
        vec![issue(
            1000,
            requires_body(&["db:populated"]),
            CAPABILITY_LABELS,
        )],
        BTreeMap::new(),
        BTreeMap::new(),
    );

    let plan = plan_ready_queue(&input);

    assert!(plan.ready.is_empty());
    assert_eq!(
        plan.blocked[0].reason.as_deref(),
        Some("blocked_capabilities")
    );
    assert_eq!(
        plan.blocked[0].blocked_capabilities,
        vec!["db:populated".to_string()]
    );
}

#[test]
fn unmet_capabilities_are_sorted_for_deterministic_holds() {
    let input = ready_input_with(
        vec![issue(
            1000,
            requires_body(&["zeta:up", "alpha:up"]),
            CAPABILITY_LABELS,
        )],
        BTreeMap::new(),
        BTreeMap::new(),
    );

    let plan = plan_ready_queue(&input);

    assert_eq!(
        plan.blocked[0].blocked_capabilities,
        vec!["alpha:up".to_string(), "zeta:up".to_string()]
    );
}

#[test]
fn single_zero_output_run_still_redispatches() {
    let input = ready_input_with(
        vec![issue(2000, "## Goal\nDo the thing.\n", CAPABILITY_LABELS)],
        BTreeMap::new(),
        BTreeMap::from([(2000, 1)]),
    );

    let plan = plan_ready_queue(&input);

    assert_eq!(plan.ready_numbers(), vec![2000]);
    assert!(plan.blocked.is_empty());
    assert!(plan.ready[0].zero_output_streak.is_none());
    assert_eq!(plan.gate_counts.zero_output_review, 0);
}

#[test]
fn two_consecutive_zero_output_runs_route_the_issue_to_review() {
    let input = ready_input_with(
        vec![issue(2000, "## Goal\nDo the thing.\n", CAPABILITY_LABELS)],
        BTreeMap::new(),
        BTreeMap::from([(2000, 2)]),
    );

    let plan = plan_ready_queue(&input);

    assert!(plan.ready.is_empty());
    assert_eq!(plan.blocked.len(), 1);
    let blocked = &plan.blocked[0];
    assert_eq!(blocked.issue.number, 2000);
    assert_eq!(blocked.reason.as_deref(), Some("zero_output_review"));
    assert_eq!(blocked.zero_output_streak, Some(2));
    assert_eq!(plan.gate_counts.zero_output_review, 1);
}

#[test]
fn longer_zero_output_streaks_stay_routed_to_review() {
    let input = ready_input_with(
        vec![issue(2000, "## Goal\nDo the thing.\n", CAPABILITY_LABELS)],
        BTreeMap::new(),
        BTreeMap::from([(2000, 5)]),
    );

    let plan = plan_ready_queue(&input);

    assert_eq!(
        plan.blocked[0].reason.as_deref(),
        Some("zero_output_review")
    );
    assert_eq!(plan.blocked[0].zero_output_streak, Some(5));
}

#[test]
fn populated_frontier_offers_only_work_whose_prerequisites_hold() {
    // #3793-shaped frontier: several open auto-implement issues whose issue
    // dependencies are all closed, but which declare world-state
    // prerequisites. Only the task whose capability is actually satisfied
    // may be offered.
    let gateway_issue = issue(
        3793,
        "## Goal\nDo the thing.\n\n## Dependencies\n\nDepends on #3790\n\n## Requires\n\n- gateway:up\n",
        CAPABILITY_LABELS,
    );
    let database_issue = issue(3794, requires_body(&["db:populated"]), CAPABILITY_LABELS);
    let plain_issue = issue(3795, "## Goal\nDo the thing.\n", CAPABILITY_LABELS);
    let zeroed_issue = issue(3796, "## Goal\nDo the thing.\n", CAPABILITY_LABELS);

    let mut input = ready_input_with(
        vec![gateway_issue, database_issue, plain_issue, zeroed_issue],
        BTreeMap::from([
            ("gateway:up".to_string(), CapabilityState::Satisfied),
            ("db:populated".to_string(), CapabilityState::Unmet),
        ]),
        BTreeMap::from([(3796, 2)]),
    );
    let mut closed_dependency = RemoteIssue::open(3790, "upstream", "", Vec::new(), "agent");
    closed_dependency.closed = true;
    input.dependencies.insert(3790, closed_dependency);

    let plan = plan_ready_queue(&input);

    // The satisfied-capability issue (with a closed dep) and the plain
    // issue are the only offers.
    assert_eq!(plan.ready_numbers(), vec![3793, 3795]);
    // The unmet-capability issue and the twice-zero-output issue are held.
    let blocked_by_reason: BTreeMap<u64, String> = plan
        .blocked
        .iter()
        .map(|view| {
            (
                view.issue.number,
                view.reason.clone().unwrap_or_else(|| "<none>".to_string()),
            )
        })
        .collect();
    assert_eq!(
        blocked_by_reason.get(&3794).map(String::as_str),
        Some("blocked_capabilities")
    );
    assert_eq!(
        blocked_by_reason.get(&3796).map(String::as_str),
        Some("zero_output_review")
    );
    assert_eq!(plan.gate_counts.capability_blocked, 1);
    assert_eq!(plan.gate_counts.zero_output_review, 1);
    assert_eq!(plan.gate_counts.ready, 2);
}

#[test]
fn hold_view_names_the_missing_capability_for_the_hold_message() {
    let input = ready_input_with(
        vec![issue(
            4000,
            requires_body(&["gateway:up", "db:populated"]),
            CAPABILITY_LABELS,
        )],
        BTreeMap::from([("gateway:up".to_string(), CapabilityState::Satisfied)]),
        BTreeMap::new(),
    );

    let plan = plan_ready_queue(&input);

    // gateway:up is satisfied; only db:populated remains, and it is the
    // name a hold message must surface.
    assert_eq!(
        plan.blocked[0].blocked_capabilities,
        vec!["db:populated".to_string()]
    );
    assert_eq!(
        plan.blocked[0].reason.as_deref(),
        Some("blocked_capabilities")
    );
}

#[test]
fn orders_the_ready_frontier_by_unblocking_value_not_issue_age() {
    let input = ready_input(vec![
        // #40 is a leaf with no dependents: lowest unblocking value, but the
        // lowest issue number. It must be dispatched *after* the foundation.
        issue(
            40,
            "## Implementation outline\n\n- edit `src/a.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
        // #50 is the foundation two open issues wait on.
        issue(
            50,
            "## Implementation outline\n\n- edit `src/b.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
        issue(
            60,
            "## Dependencies\n\nDepends on #50\n\n## Implementation outline\n\n- edit `src/c.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
        issue(
            61,
            "## Dependencies\n\nDepends on #50\n\n## Implementation outline\n\n- edit `src/d.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
    ]);

    let plan = plan_ready_queue(&input);

    // The foundation (#50) is dispatched before the lower-numbered leaf (#40).
    assert_eq!(plan.ready_numbers(), vec![50, 40]);
    assert_eq!(plan.batch_numbers(), vec![50, 40]);
    let foundation = plan
        .ready
        .iter()
        .find(|view| view.issue.number == 50)
        .expect("foundation ready");
    assert_eq!(foundation.unblocks, 2);
    let leaf = plan
        .ready
        .iter()
        .find(|view| view.issue.number == 40)
        .expect("leaf ready");
    assert_eq!(leaf.unblocks, 0);
    // The two downstream issues stay held, not dispatched.
    let blocked: Vec<u64> = plan.blocked.iter().map(|view| view.issue.number).collect();
    assert_eq!(blocked, vec![60, 61]);
}

#[test]
fn breaks_unblocking_value_ties_by_issue_number() {
    let input = ready_input(vec![
        // #70 gates #90; #80 gates #91. Both unblock exactly one issue, so the
        // tie falls back to the pre-existing issue-number order.
        issue(
            70,
            "## Implementation outline\n\n- edit `src/a.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
        issue(
            80,
            "## Implementation outline\n\n- edit `src/b.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
        issue(
            90,
            "## Dependencies\n\nDepends on #70\n\n## Implementation outline\n\n- edit `src/c.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
        issue(
            91,
            "## Dependencies\n\nDepends on #80\n\n## Implementation outline\n\n- edit `src/d.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
    ]);

    let plan = plan_ready_queue(&input);

    assert_eq!(plan.ready_numbers(), vec![70, 80]);
    let a = plan
        .ready
        .iter()
        .find(|view| view.issue.number == 70)
        .expect("first foundation");
    let b = plan
        .ready
        .iter()
        .find(|view| view.issue.number == 80)
        .expect("second foundation");
    assert_eq!(a.unblocks, 1);
    assert_eq!(b.unblocks, 1);
}

#[test]
fn counts_transitive_dependents_in_unblocking_value() {
    let input = ready_input(vec![
        // #10 is the root of a chain: #20 waits on #10 and #30 waits on #20.
        issue(
            10,
            "## Implementation outline\n\n- edit `src/a.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
        issue(
            20,
            "## Dependencies\n\nDepends on #10\n\n## Implementation outline\n\n- edit `src/b.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
        issue(
            30,
            "## Dependencies\n\nDepends on #20\n\n## Implementation outline\n\n- edit `src/c.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
    ]);

    let plan = plan_ready_queue(&input);

    assert_eq!(plan.ready_numbers(), vec![10]);
    assert_eq!(plan.ready[0].unblocks, 2);
    let blocked: Vec<u64> = plan.blocked.iter().map(|view| view.issue.number).collect();
    assert_eq!(blocked, vec![20, 30]);
}

#[test]
fn ignores_non_dependency_references_when_ordering_by_unblocking_value() {
    // "Expected parallel peers" is informative, not a `## Dependencies` edge, so
    // the cross-referenced issue must not raise #40's unblocking value.
    let input = ready_input(vec![
        issue(
            40,
            "## Expected parallel peers\n\n- #55\n\n## Implementation outline\n\n- edit `src/a.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
        issue(
            55,
            "## Implementation outline\n\n- edit `src/b.rs`\n",
            &["auto-implement", "safety:reviewed"],
        ),
    ]);

    let plan = plan_ready_queue(&input);

    // No real dependency: both issues unblock nothing and keep issue-number
    // order, so the peer mention did not promote either one.
    assert_eq!(plan.ready_numbers(), vec![40, 55]);
    assert_eq!(plan.ready[0].unblocks, 0);
    assert_eq!(plan.ready[1].unblocks, 0);
}

#[test]
fn tier_and_class_labels_do_not_block_readiness() {
    // #4475: a permanent tier/class label describes *how* a task runs (human
    // review at execution), not *whether* it is ready. A gate/tier-review
    // issue whose dependencies are closed must become ready — the label must
    // not sit in the readiness predicate forever.
    let input = ready_input(vec![issue(
        800,
        "## Implementation outline\n\n- edit `src/a.rs`\n",
        &["auto-implement", "safety:reviewed", "tier-review", "gate"],
    )]);

    let plan = plan_ready_queue(&input);

    assert_eq!(plan.ready_numbers(), vec![800]);
    assert!(plan.blocked.is_empty());
    assert_eq!(plan.gate_counts.decision_blocked, 0);
    assert!(plan.readiness_predicate_defects.is_empty());
}

#[test]
fn frontier_counts_decision_blocked_separately_from_dependency_blocked() {
    // #4475: the report must distinguish "blocked on a decision" (a real
    // autospec:needs-human question) from "blocked on dependencies", so "0
    // resolvable" is not reported when the real count of open questions is 1.
    // The gate task carries its tier labels, not a decision label, so it is
    // dependency-blocked, not decision-blocked.
    let mut input = ready_input(vec![
        issue(
            272,
            "## Implementation outline\n\n- edit `src/a.rs`\n",
            &["auto-implement", "safety:reviewed", "autospec:needs-human"],
        ),
        issue(
            122,
            "## Dependencies\n\nDepends on #121\n\n## Implementation outline\n\n- edit `src/b.rs`\n",
            &["auto-implement", "safety:reviewed", "tier-review", "gate"],
        ),
    ]);
    input.dependencies.insert(
        121,
        RemoteIssue::open(121, "upstream", "", Vec::new(), "agent"),
    );

    let plan = plan_ready_queue(&input);

    assert_eq!(plan.gate_counts.decision_blocked, 1);
    assert_eq!(plan.gate_counts.dependency_blocked, 1);
    assert_eq!(plan.gate_counts.blocked, 2);
}

#[test]
fn frontier_reports_a_permanent_label_in_the_readiness_predicate_as_a_defect() {
    // #4475: the frontier asserts every readiness-predicate label is removable.
    // A permanent (tier/class) label in the predicate is a defect the report
    // surfaces rather than a silent deletion from the plan.
    let input = ready_input(vec![issue(
        801,
        "## Implementation outline\n\n- edit `src/a.rs`\n",
        &["auto-implement", "safety:reviewed"],
    )]);

    let plan = plan_ready_queue(&input);

    // The shipped predicate is sound: no permanent label is present.
    assert!(plan.readiness_predicate_defects.is_empty());
}

fn dispatch_issue(number: u64, files: &str) -> RemoteIssue {
    issue(
        number,
        format!("## Files touched\n{files}\n"),
        &["auto-implement", "safety:reviewed"],
    )
}

#[test]
fn bounded_dispatch_skips_capped_foundation_and_preserves_other_holds() {
    let mut held = dispatch_issue(5, "src/e.rs");
    held.labels.push("autospec:needs-human".into());
    let plan = ready_input(vec![
        dispatch_issue(1, "src/a.rs"),
        dispatch_issue(2, "src/b.rs"),
        dispatch_issue(3, "src/c.rs"),
        dispatch_issue(4, "src/d.rs\n## Dependencies\nDepends on issue #1"),
        held,
    ]);
    let mut ready = plan_ready_queue(&plan);
    assert_eq!(ready.batch_numbers(), [1, 2, 3]);
    ready.defer_capped(&[1].into_iter().collect(), 3);
    assert_eq!(ready.batch_numbers(), [2, 3]);
    assert_eq!(ready.gate_counts.selected, 2);
    assert_eq!(ready.gate_counts.decision_blocked, 1);
    assert_eq!(ready.gate_counts.dependency_blocked, 1);
    assert_eq!(ready.gate_counts.blocked, 3);
    assert_eq!(
        ready.blocked.last().unwrap().reason.as_deref(),
        Some("failure_cap")
    );
}

#[test]
fn bounded_dispatch_excludes_overlapping_directories_root_files_and_serial_requests() {
    for (left, right) in [
        ("src/mod/", "src/mod/file.rs"),
        ("Cargo.toml\nsrc/a.rs", "cargo.toml\nsrc/b.rs"),
        ("src/mod/../a.rs", "src/b.rs"),
        ("src/*", "src/b.rs"),
        ("src/a.rs\n## Concurrency\nParallel safe: no", "src/b.rs"),
        (
            "src/a.rs\n## Concurrency\n### Conflict domains\n- `router`",
            "src/b.rs\n## Concurrency\n### Conflict domains\n- `router`",
        ),
    ] {
        let ready = plan_ready_queue(&ready_input(vec![
            dispatch_issue(10, left),
            dispatch_issue(11, right),
        ]));
        assert_eq!(
            ready
                .independent_batch(3)
                .iter()
                .map(|v| v.issue.number)
                .collect::<Vec<_>>(),
            [10],
            "{left}"
        );
    }
}

#[test]
fn bounded_dispatch_observes_active_workers_and_finds_independent_work() {
    let mut input = ready_input(vec![
        dispatch_issue(1, "src/a/"),
        dispatch_issue(2, "src/b.rs"),
        dispatch_issue(3, "src/c.rs"),
    ]);
    input.active.push(dispatch_issue(4, "src/a/file.rs"));
    input.policy = QueuePolicy::new(3, 2);
    let ready = plan_ready_queue(&input);
    assert_eq!(
        ready
            .independent_batch(3)
            .iter()
            .map(|v| v.issue.number)
            .collect::<Vec<_>>(),
        [2]
    );
    input.active.push(dispatch_issue(5, "src/d.rs"));
    assert!(plan_ready_queue(&input).independent_batch(3).is_empty());
}

#[test]
fn roadmap_hold_defer_keeps_independent_work_and_never_falls_back_to_held() {
    let mut input = ready_input(vec![
        dispatch_issue(1, "src/a.rs"),
        dispatch_issue(2, "src/b.rs"),
    ]);
    input.policy = QueuePolicy::new(1, 2);
    let mut plan = plan_ready_queue(&input);
    plan.defer_blocked(&[1].into(), 1, "roadmap_hold");
    assert_eq!(plan.batch[0].issue.number, 2);
    plan.defer_blocked(&[2].into(), 1, "roadmap_hold");
    assert!(plan.batch.is_empty());
    assert!(plan.independent_batch(3).is_empty());
    assert_eq!(plan.gate_counts.candidate, 2);
}
