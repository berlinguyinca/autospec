use super::*;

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
