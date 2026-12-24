//! `dispatch tick` reports what it could not dispatch, every run (#4455).
//!
//! The incident: 156 queue entries, 38 with no staged body, 26 of 28 GPU slots
//! idle for days. The precondition that skipped the 38 was a bare `continue`,
//! so the queue length never predicted what could run and nothing said so.
//! These tests drive the real binary: a fresh entry without a staged body is
//! named, tallied and not dispatched, and the tally line carries every counter
//! and the free-slot count on every run.

use std::path::PathBuf;
use std::process::Output;

#[path = "support/temp_directory.rs"]
mod temp_directory;
use temp_directory::unique as temp_dir;

const NOW: u64 = 1_800_000_000;

struct Harness {
    temp: PathBuf,
    specs: PathBuf,
}

impl Harness {
    /// A live, stamped queue of `entries`, every hop beating, and a staged
    /// body for each issue in `staged`.
    fn new(tag: &str, entries: &[u64], staged: &[u64]) -> Self {
        let temp = temp_dir(tag);
        let specs = temp.join("specs");
        std::fs::create_dir_all(&specs).expect("spec dir");
        let mut queue = format!("# refreshed-at: {NOW}\n# refreshed-by: refresh-queue\n");
        for entry in entries {
            queue.push_str(&format!("{entry}\n"));
        }
        std::fs::write(temp.join("queue.txt"), queue).expect("queue written");
        for issue in staged {
            std::fs::write(specs.join(format!("{issue}.md")), "# the task\n").expect("body staged");
        }
        let harness = Self { temp, specs };
        for hop in ["refresh-queue", "topup", "dispatch-agent"] {
            let beat = harness.dispatch(&["beat", "--step", hop, "--at", &NOW.to_string()]);
            assert_eq!(beat.status.code(), Some(0), "{}", text(&beat));
        }
        harness
    }

    fn dispatch(&self, args: &[&str]) -> Output {
        let file = |name: &str| self.temp.join(name).display().to_string();
        std::process::Command::new(env!("CARGO_BIN_EXE_autospec"))
            .arg("dispatch")
            .args(args)
            .args(["--queue", &file("queue.txt")])
            .args(["--state-file", &file("dispatch-liveness.json")])
            .args(["--lifecycle", &file("dispatch-lifecycle.json")])
            .output()
            .expect("autospec runs")
    }

    fn tick(&self, extra: &[&str]) -> Output {
        let specs = self.specs.display().to_string();
        let now = NOW.to_string();
        let mut args = vec!["tick", "--now", &now, "--spec-dir", &specs];
        args.extend_from_slice(extra);
        self.dispatch(&args)
    }

    fn ledger(&self) -> String {
        std::fs::read_to_string(self.temp.join("dispatch-lifecycle.json")).unwrap_or_default()
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.temp);
    }
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// The incident in miniature: nothing has a body, capacity is idle, and the
/// run says exactly that and exits non-zero.
#[test]
fn entries_without_a_staged_body_are_named_tallied_and_stall_the_tick() {
    let harness = Harness::new("tick-tally-stall", &[501, 502], &[]);
    let output = harness.tick(&["--max-agents", "28", "--running", "2"]);
    let out = text(&output);

    assert_eq!(output.status.code(), Some(1), "idle capacity behind a precondition is a stall:\n{out}");
    assert!(out.contains("dispatched=0"), "{out}");
    assert!(out.contains("no-body=2 running=2 free=26"), "{out}");
    for issue in [501, 502] {
        assert!(out.contains(&format!("#{issue} skipped — no staged body at")), "{out}");
    }
    assert!(!harness.ledger().contains("\"501\""), "no dispatch is recorded for work that cannot start");
}

/// A staged entry dispatches; its unstaged neighbour is reported, not started.
#[test]
fn only_the_staged_entry_is_dispatched() {
    let harness = Harness::new("tick-tally-mixed", &[601, 602], &[601]);
    let output = harness.tick(&["--max-agents", "4", "--running", "0"]);
    let out = text(&output);

    assert_eq!(output.status.code(), Some(0), "{out}");
    assert!(out.contains("dispatched=1"), "{out}");
    assert!(out.contains("no-body=1 running=0 free=4"), "{out}");
    assert!(out.contains("#601 dispatch"), "{out}");
    assert!(out.contains("#602 skipped — no staged body at"), "{out}");
    let ledger = harness.ledger();
    assert!(ledger.contains("\"601\"") && !ledger.contains("\"602\""), "{ledger}");
}

/// Every counter is present when all are zero, and an unmeasured value says so.
#[test]
fn the_tally_is_printed_when_there_is_nothing_to_report() {
    let harness = Harness::new("tick-tally-empty", &[], &[]);
    let out = text(&harness.tick(&[]));
    assert!(
        out.contains(
            "dispatch tally: dispatched=0 convert=0 held=0 converted=0 in-flight=0 over-bound=0 \
             refused=0 no-body=0 running=unknown free=unknown"
        ),
        "{out}"
    );
}

/// The JSON report carries the same facts.
#[test]
fn the_json_report_names_the_entries_without_a_body() {
    let harness = Harness::new("tick-tally-json", &[701], &[]);
    let output = harness.tick(&["--max-agents", "3", "--running", "1", "--json"]);
    let report: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("the tick prints JSON");
    assert_eq!(report["tally"]["no_body"], serde_json::json!([701]));
    assert_eq!(report["tally"]["free"], 2);
    assert_eq!(output.status.code(), Some(1));
}

/// Half a capacity measurement measures nothing.
#[test]
fn a_cap_without_a_running_count_is_refused() {
    let harness = Harness::new("tick-tally-half", &[801], &[801]);
    let output = harness.tick(&["--max-agents", "3"]);
    assert_eq!(output.status.code(), Some(2), "{}", text(&output));
    assert!(text(&output).contains("--max-agents and --running are given together"));
}
