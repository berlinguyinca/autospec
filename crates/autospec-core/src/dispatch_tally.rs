//! The per-run dispatch tally and the staged-body precondition (issue #4455).
//!
//! Twenty-six GPU slots idled for days while the queue held 156 entries.
//! Thirty-eight of them had no staged body, and the dispatcher's precondition
//! for that was a bare `continue`: no log line, no counter, no trace. The queue
//! looked healthy and the dispatcher looked healthy, and neither was lying. The
//! two facts that had to be compared -- entries in the queue, entries that can
//! actually run -- were never compared, and only the first was ever reported.
//!
//! The invariant: **an entry that cannot be dispatched is reported as such,
//! every run.** Two primitives carry it here, both pure:
//!
//! - [`without_staged_body`] names the entries a tick would launch a fresh
//!   agent for that have no staged body. The skip is a value the caller has to
//!   handle, not a branch that returns nothing.
//! - [`TickTally`] is the one line a run prints whether or not anything
//!   happened, every counter present including the zeros, with the free-slot
//!   count beside the dispatch count: `2 running, 26 free, 0 dispatched, 38
//!   skipped for no body` is self-diagnosing.

use crate::dispatch_pipeline::{DispatchAction, DispatchTick, LifecycleLedger, QueueFile};

/// The queue entries a tick would dispatch fresh that have no staged body, in
/// queue order.
///
/// Only fresh dispatches are checked: a body is what a new agent is handed, so
/// an entry that is held, in flight, or already has a patch does not need one
/// to make progress. `bound` is the tick's dispatch bound.
pub fn without_staged_body(
    queue: &QueueFile,
    lifecycle: &LifecycleLedger,
    bound: u64,
    has_body: impl Fn(u64) -> bool,
) -> Vec<u64> {
    DispatchTick::run_bounded(queue, lifecycle, bound)
        .dispatched()
        .iter()
        .filter(|entry| entry.action == DispatchAction::Dispatch && !has_body(entry.issue))
        .map(|entry| entry.issue)
        .collect()
}

/// `queue` without the entries in `no_body`: what the tick may act on. The
/// stamp and the refused lines are kept, so the tick still reports them.
pub fn runnable_queue(queue: &QueueFile, no_body: &[u64]) -> QueueFile {
    let mut runnable = queue.clone();
    runnable.entries.retain(|issue| !no_body.contains(issue));
    runnable
}

/// Agent capacity, as the caller measured it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slots {
    /// The agent cap.
    pub max_agents: u64,
    /// Agents running now.
    pub running: u64,
}

impl Slots {
    pub fn free(&self) -> u64 {
        self.max_agents.saturating_sub(self.running)
    }
}

/// One run's tally: every skip reason and the capacity it ran against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TickTally {
    pub dispatched: usize,
    pub convert: usize,
    pub held: usize,
    pub converted: usize,
    pub in_flight: usize,
    pub over_bound: usize,
    pub refused: usize,
    /// Entries skipped for want of a staged body; `None` when the caller named
    /// no body directory, so the precondition was not checked at all.
    pub no_body: Option<Vec<u64>>,
    /// `None` when the caller did not measure capacity.
    pub slots: Option<Slots>,
}

impl TickTally {
    /// Tally `tick`, which ran over the [`runnable_queue`].
    pub fn of(tick: &DispatchTick, no_body: Option<Vec<u64>>, slots: Option<Slots>) -> Self {
        Self {
            dispatched: tick.fresh_count(),
            convert: tick.convert_count(),
            held: tick.held_count(),
            converted: tick.converted_count(),
            in_flight: tick.in_flight_count(),
            over_bound: tick.over_bound_count(),
            refused: tick.refused().len(),
            no_body,
            slots,
        }
    }

    /// The tally line. Every field is printed on every run, zeros included: a
    /// counter that is absent when it is zero cannot be told from a reason
    /// that was never considered. A value that was not measured says so
    /// rather than reading as zero.
    pub fn line(&self) -> String {
        let no_body = match &self.no_body {
            Some(issues) => issues.len().to_string(),
            None => "unchecked".to_string(),
        };
        let (running, free) = match self.slots {
            Some(slots) => (slots.running.to_string(), slots.free().to_string()),
            None => ("unknown".to_string(), "unknown".to_string()),
        };
        format!(
            "dispatch tally: dispatched={} convert={} held={} converted={} in-flight={} \
             over-bound={} refused={} no-body={no_body} running={running} free={free}",
            self.dispatched,
            self.convert,
            self.held,
            self.converted,
            self.in_flight,
            self.over_bound,
            self.refused
        )
    }

    /// One line per entry skipped for want of a body, naming where the body
    /// was looked for.
    pub fn no_body_lines(&self, body_dir: &str) -> Vec<String> {
        self.no_body
            .iter()
            .flatten()
            .map(|issue| {
                format!(
                    "#{issue} skipped — no staged body at {body_dir}/{issue}.md; queued but \
                     not dispatchable until it is staged"
                )
            })
            .collect()
    }

    /// True when entries were skipped for want of a body and the run started
    /// nothing: capacity is idle behind a precondition, which is a stall the
    /// caller must exit non-zero on, never a quiet success.
    pub fn stalled_on_bodies(&self) -> bool {
        self.dispatched + self.convert == 0 && self.no_body.as_ref().is_some_and(|n| !n.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dispatch_pipeline::DEFAULT_MAX_DISPATCH_ATTEMPTS as BOUND;

    fn queue(entries: &[u64]) -> QueueFile {
        QueueFile {
            entries: entries.to_vec(),
            ..QueueFile::default()
        }
    }

    #[test]
    fn a_fresh_entry_with_no_body_is_named_and_leaves_the_runnable_queue() {
        let queue = queue(&[101, 102, 103]);
        let ledger = LifecycleLedger::default();
        let no_body = without_staged_body(&queue, &ledger, BOUND, |issue| issue == 102);
        assert_eq!(no_body, vec![101, 103]);
        assert_eq!(runnable_queue(&queue, &no_body).entries, vec![102]);
    }

    #[test]
    fn an_entry_that_is_not_a_fresh_dispatch_needs_no_body() {
        let queue = queue(&[101, 102]);
        let mut ledger = LifecycleLedger::default();
        assert!(ledger.hold(101, "branch dirty", 10));
        // 101 is held: it is reported as held, never as missing a body.
        let no_body = without_staged_body(&queue, &ledger, BOUND, |_| false);
        assert_eq!(no_body, vec![102]);
    }

    #[test]
    fn the_tally_prints_every_counter_when_all_are_zero() {
        let tick = DispatchTick::run_bounded(&queue(&[]), &LifecycleLedger::default(), BOUND);
        let slots = Slots { max_agents: 28, running: 28 };
        let tally = TickTally::of(&tick, Some(Vec::new()), Some(slots));
        assert_eq!(
            tally.line(),
            "dispatch tally: dispatched=0 convert=0 held=0 converted=0 in-flight=0 \
             over-bound=0 refused=0 no-body=0 running=28 free=0"
        );
        assert!(!tally.stalled_on_bodies());
    }

    #[test]
    fn the_incident_reads_as_idle_capacity_behind_missing_bodies() {
        let full = queue(&[1, 2, 3]);
        let ledger = LifecycleLedger::default();
        let no_body = without_staged_body(&full, &ledger, BOUND, |_| false);
        let tick = DispatchTick::run_bounded(&runnable_queue(&full, &no_body), &ledger, BOUND);
        let slots = Slots { max_agents: 28, running: 2 };
        let tally = TickTally::of(&tick, Some(no_body), Some(slots));
        assert!(tally.line().ends_with("no-body=3 running=2 free=26"), "{}", tally.line());
        assert!(tally.stalled_on_bodies());
        assert_eq!(tally.no_body_lines("specs").len(), 3);
        assert!(tally.no_body_lines("specs")[0].contains("specs/1.md"));
    }

    #[test]
    fn an_unmeasured_value_is_not_reported_as_zero() {
        let tick = DispatchTick::run_bounded(&queue(&[7]), &LifecycleLedger::default(), BOUND);
        let tally = TickTally::of(&tick, None, None);
        assert!(
            tally.line().ends_with("no-body=unchecked running=unknown free=unknown"),
            "{}",
            tally.line()
        );
        assert!(!tally.stalled_on_bodies());
    }
}
