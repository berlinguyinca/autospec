//! `dispatch tick`: the staged-body precondition and the per-run tally (#4455).
//!
//! The decisions are `autospec_core::dispatch_tally`; this file is the part
//! that touches the world -- reading the flags and asking the filesystem
//! whether an issue's body is staged.
//!
//! - `--spec-dir <DIR>`: the staged-spec directory `scripts/refresh-queue.sh`
//!   writes. A fresh entry is dispatchable only when `<DIR>/<n>.md` holds a
//!   task. Without the flag the precondition is not checked, and the tally
//!   says `no-body=unchecked` rather than `no-body=0`.
//! - `--max-agents <N>` with `--running <N>`: capacity as the caller measured
//!   it, so the tally reports free slots beside the dispatch count.

use std::fs;
use std::path::PathBuf;

use autospec_core::dispatch_pipeline::{
    DispatchTick, LifecycleLedger, QueueFile, DEFAULT_MAX_DISPATCH_ATTEMPTS,
};
use autospec_core::dispatch_tally::{runnable_queue, without_staged_body, Slots, TickTally};
use autospec_core::staged_spec::spec_is_empty;

use super::{opt_string, opt_u64, CommandFailure};

/// The tick's dispatch bound from `--max-attempts`.
pub(super) fn max_attempts(args: &[String]) -> Result<u64, CommandFailure> {
    match opt_u64(args, "--max-attempts")?.unwrap_or(DEFAULT_MAX_DISPATCH_ATTEMPTS) {
        0 => Err(CommandFailure::diagnostic(
            "--max-attempts must be greater than zero".to_string(),
        )),
        bound => Ok(bound),
    }
}

/// What the tick was told about staged bodies and capacity, and what it found.
pub(super) struct BodyGate {
    spec_dir: Option<PathBuf>,
    no_body: Option<Vec<u64>>,
    slots: Option<Slots>,
}

impl BodyGate {
    pub(super) fn read(
        args: &[String],
        queue: &QueueFile,
        ledger: &LifecycleLedger,
        bound: u64,
    ) -> Result<Self, CommandFailure> {
        let slots = match (opt_u64(args, "--max-agents")?, opt_u64(args, "--running")?) {
            (Some(max_agents), Some(running)) => Some(Slots { max_agents, running }),
            (None, None) => None,
            _ => {
                return Err(CommandFailure::diagnostic(
                    "--max-agents and --running are given together: free slots are their \
                     difference, and one without the other measures nothing"
                        .to_string(),
                ))
            }
        };
        let spec_dir = opt_string(args, "--spec-dir")?.map(PathBuf::from);
        let no_body = spec_dir.as_ref().map(|dir| {
            without_staged_body(queue, ledger, bound, |issue| {
                // An unreadable or blank file is not a body: fail closed.
                fs::read_to_string(dir.join(format!("{issue}.md")))
                    .is_ok_and(|text| !spec_is_empty(&text))
            })
        });
        Ok(Self { spec_dir, no_body, slots })
    }

    /// The queue the tick acts on: entries with no staged body are left out,
    /// so the tick records no dispatch for work it cannot start.
    pub(super) fn runnable(&self, queue: &QueueFile) -> QueueFile {
        runnable_queue(queue, self.no_body.as_deref().unwrap_or_default())
    }

    fn tally(&self, tick: &DispatchTick) -> TickTally {
        TickTally::of(tick, self.no_body.clone(), self.slots)
    }

    /// The tally line, then one line per entry skipped for want of a body.
    pub(super) fn lines(&self, tick: &DispatchTick) -> Vec<String> {
        let tally = self.tally(tick);
        let dir = self.spec_dir.as_ref().map(|dir| dir.display().to_string());
        let mut lines = vec![tally.line()];
        lines.extend(tally.no_body_lines(dir.as_deref().unwrap_or_default()));
        lines
    }

    /// The tick's JSON report with the tally added under `tally`.
    pub(super) fn json(&self, tick: &DispatchTick) -> String {
        let tally = self.tally(tick);
        let mut report: serde_json::Value =
            serde_json::from_str(&tick.to_json()).unwrap_or(serde_json::Value::Null);
        if let Some(object) = report.as_object_mut() {
            object.insert(
                "tally".to_string(),
                serde_json::json!({
                    "line": tally.line(),
                    "no_body": tally.no_body,
                    "running": tally.slots.map(|slots| slots.running),
                    "free": tally.slots.map(|slots| slots.free()),
                }),
            );
        }
        serde_json::to_string_pretty(&report).unwrap_or_else(|_| tick.to_json())
    }

    /// Entries were skipped for want of a body and nothing started.
    pub(super) fn stalled(&self, tick: &DispatchTick) -> bool {
        self.tally(tick).stalled_on_bodies()
    }
}
