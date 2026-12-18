//! Bounded Tier 1 dispatch. The conductor keeps its one repository lease and
//! heartbeat. Each worker has its own durable state and exact claim receipt.
use super::*;
use autospec_core::coordination::ReadyQueuePlan;
use std::collections::BTreeSet;
use std::sync::atomic::AtomicUsize;

const IMPLEMENTATIONS: usize = 3;
const REVIEWS: usize = 2;
static REVIEWING: AtomicUsize = AtomicUsize::new(0);
static MERGING: AtomicUsize = AtomicUsize::new(0);
static BACKOFF_UNTIL: AtomicU64 = AtomicU64::new(0);

pub(super) struct Permit(&'static AtomicUsize);
impl Drop for Permit {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

fn acquire(
    counter: &'static AtomicUsize,
    cap: usize,
) -> Result<Permit, executor_bridge::BridgeRunFailure> {
    counter
        .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
            (n < cap).then_some(n + 1)
        })
        .map(|_| Permit(counter))
        .map_err(|_| executor_bridge::BridgeRunFailure::transient("conductor capacity busy"))
}

// A saturated phase returns the existing exact-generation pending receipt.
// Never sleep in a permit queue while a claim needs renewal.
pub(super) fn review_permit() -> Result<Permit, executor_bridge::BridgeRunFailure> {
    acquire(&REVIEWING, REVIEWS)
}
pub(super) fn merge_permit() -> Result<Permit, executor_bridge::BridgeRunFailure> {
    acquire(&MERGING, 1)
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub(super) fn backpressure(message: &str) -> bool {
    if message == "conductor capacity busy" {
        return true;
    }
    let message = message.to_ascii_lowercase();
    if [
        "gateway busy",
        "gateway_busy",
        "http 429",
        "http 503",
        "rate limit",
        "too many requests",
    ]
    .iter()
    .any(|text| message.contains(text))
    {
        BACKOFF_UNTIL.fetch_max(now().saturating_add(60), Ordering::AcqRel);
        eprintln!("autonomous blocker=gateway_busy next=retry_after_60s");
        return true;
    }
    false
}

pub(super) fn scope(options: &Options, layout: &RunLayout) -> Result<Option<Vec<u64>>, String> {
    let approved = roadmap::pinned(options, &layout.repo)?.map(|g| g.issues);
    if let Some(issue) = options
        .issue
        .filter(|_| !one_shot_selector_consumed(layout))
    {
        if approved.as_ref().is_some_and(|ids| !ids.contains(&issue)) {
            return Err("one-shot task is outside the authorized roadmap".into());
        }
        return Ok(Some(vec![issue]));
    }
    Ok(approved)
}

pub(super) fn validate_scope(
    state: &ConductorState,
    allowed: Option<&[u64]>,
) -> Result<(), CommandFailure> {
    if let (Some(issue), Some(scope)) = (state.selected_issue(), allowed) {
        if !scope.contains(&issue) {
            return Err(CommandFailure::diagnostic(format!(
                "recovered issue {issue} is outside the authorized scope"
            )));
        }
    }
    Ok(())
}

pub(super) fn ready(
    layout: &RunLayout,
    options: &Options,
    allowed: Option<&[u64]>,
    limit: usize,
) -> Result<ReadyQueuePlan, String> {
    let mut plan = queue::ready_plan_scoped(&layout.repo, limit, allowed).map_err(command_error)?;
    if allowed.is_some()
        && !plan.ready.is_empty()
        && roadmap::pinned(options, &layout.repo)?.is_some()
    {
        let ids: Vec<_> = plan.ready.iter().map(|v| v.issue.number).collect();
        let branch = gh_default_branch(&layout.repo)?;
        let evidence = roadmap::inventory(&layout.repo, &ids, &branch)?;
        let blocked = evidence
            .iter()
            .filter(|item| item["queue_eligible"] != true)
            .filter_map(|item| item["issue"].as_u64())
            .collect();
        plan.defer_blocked(&blocked, limit, "roadmap_hold");
    }
    if options.issue.is_none() && plan.ready.len() > 1 {
        let capped =
            resilience::capped_issues(&layout.repo, plan.ready.iter().map(|v| v.issue.number))?;
        plan.defer_capped(&capped, limit);
    }
    Ok(plan)
}

fn next_action(reason: &str) -> &'static str {
    match reason {
        "blocked_dependencies" | "security_prerequisite_blocked" => "wait_for_prerequisites",
        "path_conflict" | "waits_on_foundation" => "serialize_and_rescan",
        "linked_pr_open" => "wait_for_checks",
        "linked_pr_evidence_unavailable" => "retry_observation",
        "failure_cap" | "zero_output_review" => "inspect_failures_before_retry",
        "blocked_capabilities" => "restore_capability",
        "blocked_cycle" => "resolve_dependency_cycle",
        _ => "hold_for_review",
    }
}

pub(super) fn report_blockers(plan: &ReadyQueuePlan) {
    for view in plan.blocked.iter().chain(&plan.conflicts) {
        let reason = view.reason.as_deref().unwrap_or("unknown");
        eprintln!(
            "autonomous issue={} blocker={} next={} dependencies={:?}",
            view.issue.number,
            reason,
            next_action(reason),
            view.unmet_dependencies
        );
    }
}

pub(super) fn check_retry(
    layout: &RunLayout,
    options: &Options,
    issue: u64,
) -> Result<(), ForegroundFailure> {
    let admission = resilience::admit_lifecycle(
        &layout.repo,
        Some(issue),
        options.budget_tokens,
        options.budget_issues,
    )
    .map_err(foreground_resilience_admission_error)?;
    if admission.failure_count >= autospec_core::autonomous_lifecycle::ISSUE_FAILURE_CAP
        || admission.capacity != CapacityDecision::WithinCap
    {
        return Err(
            CommandFailure::diagnostic("conductor retry stopped by lifecycle admission").into(),
        );
    }
    Ok(())
}

pub(super) fn width(
    spend: &resilience::ResilienceSpend,
    (tokens, issues, reserve): (u64, u64, u64),
) -> usize {
    let token_slots = if tokens == 0 {
        u64::MAX
    } else if spend.tokens >= tokens {
        0
    } else if reserve == 0 {
        1
    } else {
        tokens.saturating_sub(spend.tokens) / reserve
    };
    let issue_slots = if issues == 0 {
        u64::MAX
    } else {
        issues.saturating_sub(spend.budget_issues)
    };
    token_slots.min(issue_slots).min(IMPLEMENTATIONS as u64) as usize
}

struct Job {
    path: PathBuf,
    state: ConductorState,
    fresh: Option<ForegroundSelection>,
}

type Outcome = Result<ForegroundCompletion, ForegroundFailure>;

impl Job {
    fn execute(
        self,
        layout: &RunLayout,
        options: &Options,
        lease: &resilience::ConductorLease,
        branch: &str,
    ) -> Outcome {
        let path = self.path;
        let result = match self.fresh {
            None => recover_foreground_selection(
                layout,
                options,
                branch,
                path.clone(),
                self.state,
                true,
            ),
            Some(selection) => {
                persist_foreground_state(&path, &self.state).map_err(CommandFailure::diagnostic)?;
                dispatch_foreground(layout, options, lease, &path, self.state, selection, branch)
                    .map(|result| match result {
                        ForegroundDispatchResult::State(state) => {
                            ForegroundCompletion::State(state)
                        }
                        ForegroundDispatchResult::Lifecycle(decision) => {
                            ForegroundCompletion::Lifecycle(decision)
                        }
                    })
            }
        };
        let state = match result {
            Err(ForegroundFailure::CandidateDeferred { json, .. }) => {
                println!("{json}");
                let state = load_foreground_state(&path, layout, foreground_scope(options, layout))
                    .map_err(CommandFailure::diagnostic)?;
                let issue = state
                    .selected_issue()
                    .ok_or_else(|| CommandFailure::diagnostic("deferred worker has no issue"))?;
                let state = state
                    .record_blocked_backlog_cycle("claim_deferred", vec![issue])
                    .map_err(CommandFailure::diagnostic)?;
                if state.phase() == ConductorPhase::AllBlocked {
                    state
                } else {
                    blocked_cycle::retire_deferred_selection(state)
                        .map_err(CommandFailure::diagnostic)?
                }
            }
            Ok(ForegroundCompletion::State(state)) => {
                blocked_cycle::blocked_cycle_continuation(*state)
                    .map_err(CommandFailure::diagnostic)?
                    .0
            }
            other => return other,
        };
        persist_foreground_state(&path, &state).map_err(CommandFailure::diagnostic)?;
        Ok(ForegroundCompletion::State(Box::new(state)))
    }
}

fn parallel_map<T: Send, R: Send>(items: Vec<T>, work: impl Fn(T) -> R + Sync) -> Vec<R> {
    thread::scope(|scope| {
        let workers = items
            .into_iter()
            .map(|item| scope.spawn(|| work(item)))
            .collect::<Vec<_>>();
        workers
            .into_iter()
            .map(|worker| worker.join().expect("conductor worker panicked"))
            .collect()
    })
}

pub(super) fn run(
    layout: &RunLayout,
    options: &Options,
    lease: &resilience::ConductorLease,
    branch: &str,
    state: &ConductorState,
    preview: &Result<ReadyQueuePlan, String>,
    allowed: Option<&[u64]>,
) -> Result<Option<ForegroundCompletion>, ForegroundFailure> {
    let enabled = std::env::var("AUTOSPEC_AUTONOMOUS_PARALLEL").as_deref() == Ok("1");
    let canonical = foreground_state_path(layout, state.scope());
    let mut jobs = Vec::new();
    let mut vacant = Vec::new();
    let mut pending = BTreeSet::new();
    for index in 0..IMPLEMENTATIONS {
        let path = canonical.with_extension(format!("worker-{index}.json"));
        if !path
            .try_exists()
            .map_err(|e| CommandFailure::diagnostic(e.to_string()))?
        {
            vacant.push(path);
            continue;
        }
        let worker = load_foreground_state(&path, layout, state.scope())
            .map_err(CommandFailure::diagnostic)?;
        if worker.phase() == ConductorPhase::Scan {
            if read_claim_acquisition_receipt(&path)
                .map_err(CommandFailure::diagnostic)?
                .is_some()
            {
                return Err(CommandFailure::diagnostic(
                    "idle worker retains an unsettled claim receipt",
                )
                .into());
            }
            vacant.push(path);
            continue;
        }
        validate_scope(&worker, allowed)?;
        if let Some(issue) = worker.selected_issue() {
            if !pending.insert(issue) {
                return Err(
                    CommandFailure::diagnostic("multiple workers selected the same issue").into(),
                );
            }
        }
        jobs.push(Job {
            path,
            state: worker,
            fresh: None,
        });
    }
    let candidates = preview
        .as_ref()
        .is_ok_and(|plan| plan.gate_counts.candidate > 0);
    if jobs.is_empty() && (!enabled || !candidates) {
        return Ok(None);
    }
    let mut budget = resilience_admission_for_issue(layout, options, None, Some(lease))?;
    let mut limits =
        resilience::dispatch_limits(options).map_err(foreground_resilience_admission_error)?;
    if let Some(g) = roadmap::pinned(options, &layout.repo).map_err(CommandFailure::diagnostic)? {
        let reserved = crate::commands::review_quorum::gate::roadmap::budget::charged(&g)
            .map_err(CommandFailure::diagnostic)?;
        budget.spend.tokens = budget.spend.tokens.saturating_add(reserved);
        limits.2 = g.reserve;
    }
    let slots = if enabled {
        width(&budget.spend, limits)
    } else {
        1
    };
    if slots == 0 {
        let park = LifecycleDecision::Park {
            reason: LifecycleParkReason::BudgetHardCap,
        };
        persist_foreground_lifecycle(layout, &park)?;
        return Ok(Some(ForegroundCompletion::Lifecycle(park)));
    }
    if BACKOFF_UNTIL.load(Ordering::Acquire) > now() {
        return Ok(Some(ForegroundCompletion::State(Box::new(
            state
                .clone()
                .record_no_progress_cycle("gateway_busy")
                .map_err(CommandFailure::diagnostic)?,
        ))));
    }
    jobs.truncate(slots);
    if enabled && candidates && jobs.len() < slots {
        let scanned = state
            .clone()
            .clear_no_progress_diagnostic()
            .and_then(|s| s.transition(ConductorEvent::ScanFoundWork))
            .map_err(CommandFailure::diagnostic)?;
        let reviewed =
            review_foreground(layout, scanned, allowed).map_err(CommandFailure::diagnostic)?;
        let plan =
            ready(layout, options, allowed, IMPLEMENTATIONS).map_err(CommandFailure::diagnostic)?;
        report_blockers(&plan);
        // A recovered worker may not yet be visible in the active list. Until
        // its scope is known, recover it alone rather than guessing independence.
        if pending
            .iter()
            .all(|n| plan.claimed.iter().any(|item| item.number == *n))
        {
            for (view, path) in plan
                .independent_batch(slots - jobs.len())
                .into_iter()
                .zip(vacant)
            {
                let selection =
                    select_foreground(layout, options, lease, reviewed.clone(), Some(view))?;
                match selection {
                    ForegroundSelectionResult::Lifecycle(decision) => {
                        return Ok(Some(ForegroundCompletion::Lifecycle(decision)))
                    }
                    ForegroundSelectionResult::State(worker, Some(fresh)) => jobs.push(Job {
                        path,
                        state: *worker,
                        fresh: Some(fresh),
                    }),
                    ForegroundSelectionResult::State(_, None) => {
                        unreachable!("selected an explicit candidate")
                    }
                }
            }
        }
    }
    if jobs.is_empty() {
        let state = state
            .clone()
            .record_no_progress_cycle("no_independent_candidate")
            .map_err(CommandFailure::diagnostic)?;
        persist_foreground_state(&canonical, &state).map_err(CommandFailure::diagnostic)?;
        return Ok(Some(ForegroundCompletion::State(Box::new(state))));
    }
    // Linux subreaper ownership is process-wide. Hold it for the conductor
    // lifetime so concurrent executor guards cannot unset it for a sibling.
    #[cfg(target_os = "linux")]
    if jobs.len() > 1 {
        nix::sys::prctl::set_child_subreaper(true).map_err(|error| {
            CommandFailure::diagnostic(format!("enable conductor descendant ownership: {error}"))
        })?;
    }
    let outcomes = parallel_map(jobs, |job| job.execute(layout, options, lease, branch));
    let mut terminal = None;
    for result in outcomes {
        match result? {
            ForegroundCompletion::State(worker) => {
                eprintln!("autonomous worker {}", worker.to_json());
                if !blocked_cycle::foreground_cycle_is_loopable(&ForegroundCompletion::State(
                    worker.clone(),
                ))
                .map_err(CommandFailure::diagnostic)?
                {
                    terminal = Some(ForegroundCompletion::State(worker));
                }
            }
            ForegroundCompletion::Lifecycle(decision) => {
                persist_foreground_lifecycle(layout, &decision)?;
                terminal = Some(ForegroundCompletion::Lifecycle(decision));
            }
        }
    }
    if terminal.is_some() {
        return Ok(terminal);
    }
    let state = state
        .clone()
        .clear_no_progress_diagnostic()
        .map_err(CommandFailure::diagnostic)?;
    persist_foreground_state(&canonical, &state).map_err(CommandFailure::diagnostic)?;
    Ok(Some(ForegroundCompletion::State(Box::new(state))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lifetime_headroom_is_reserved_once_across_workers() {
        let mut spend = resilience::ResilienceSpend {
            tokens: 300_000,
            filed_issues: 100,
            budget_issues: 8,
        };
        assert_eq!(width(&spend, (1_800_000, 11, 500_000)), 3);
        spend.tokens += 1;
        assert_eq!(width(&spend, (1_800_000, 11, 500_000)), 2);
        assert_eq!(width(&spend, (1_800_000, 9, 500_000)), 1);
        assert_eq!(width(&spend, (1_800_000, 8, 500_000)), 0);
        assert_eq!(width(&spend, (800_000, 0, 500_000)), 0);
        assert_eq!(width(&spend, (0, 0, 500_000)), 3);
        assert_eq!(width(&spend, (1_800_000, 0, 0)), 1);
        assert_eq!(width(&spend, (300_001, 0, 0)), 0);
    }

    #[test]
    fn sibling_workers_overlap_and_return_all_outcomes_in_selection_order() {
        let barrier = std::sync::Barrier::new(IMPLEMENTATIONS);
        let results = parallel_map(vec![5, 3, 1], |issue| {
            barrier.wait();
            if issue == 3 {
                Err("claim_deferred")
            } else {
                Ok(issue)
            }
        });
        assert_eq!(results, [Ok(5), Err("claim_deferred"), Ok(1)]);
    }

    #[test]
    fn two_reviews_and_one_merge_hold_permits_until_drop() {
        static REVIEW: AtomicUsize = AtomicUsize::new(0);
        static MERGE: AtomicUsize = AtomicUsize::new(0);
        let first = acquire(&REVIEW, REVIEWS).unwrap();
        let _second = acquire(&REVIEW, REVIEWS).unwrap();
        assert!(acquire(&REVIEW, REVIEWS).is_err());
        let _merge = acquire(&MERGE, 1).unwrap();
        assert!(acquire(&MERGE, 1).is_err());
        drop(first);
        assert!(acquire(&REVIEW, REVIEWS).is_ok());
    }

    #[test]
    fn recovery_and_blocker_routing_keep_authority_scoped() {
        let selected = ConductorState::new("owner/repo", ConductorScope::Repository, 3)
            .unwrap()
            .transition(ConductorEvent::ScanFoundWork)
            .unwrap()
            .transition(ConductorEvent::SafetyReviewed)
            .unwrap()
            .transition(ConductorEvent::Selected {
                issue: 9,
                serialization_reasons: vec![],
            })
            .unwrap();
        assert!(validate_scope(&selected, Some(&[9])).is_ok());
        assert!(validate_scope(&selected, Some(&[10])).is_err());
        assert!(validate_scope(&selected, Some(&[])).is_err());
        assert_eq!(next_action("autospec_needs_human"), "hold_for_review");
        assert_eq!(
            next_action("linked_pr_evidence_unavailable"),
            "retry_observation"
        );
        assert_eq!(
            next_action("blocked_dependencies"),
            "wait_for_prerequisites"
        );
        assert!(backpressure("conductor capacity busy"));
        assert!(!backpressure("invalid signature"));
    }
}
