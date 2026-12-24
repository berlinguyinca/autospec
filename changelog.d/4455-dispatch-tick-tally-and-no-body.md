### Added

- `autospec dispatch tick` prints a `dispatch tally:` line on every run (#4455): `dispatched`,
  `convert`, `held`, `converted`, `in-flight`, `over-bound`, `refused`, `no-body`, `running`
  and `free`, each present when it is zero. A value that was not measured reads `unchecked` or
  `unknown`, never `0`.
- `dispatch tick --spec-dir <DIR>` applies the staged-body precondition. A fresh entry with no
  task at `<DIR>/<n>.md` -- the directory `scripts/refresh-queue.sh` stages into -- is named
  on its own line, counted as `no-body`, left out of the tick so no dispatch is recorded for
  it, and makes the tick exit 1 when nothing else started. `--max-agents <N> --running <N>`
  put the free-slot count beside the dispatch count. `--json` carries the same under `tally`.
- `autospec_core::dispatch_tally` holds the decisions; `crates/autospec-cli/tests/dispatch_tick_tally.rs`
  drives the binary.

Not covered here: the incident's dispatcher is a cluster shell script outside this repository,
so the symptom stops only once that script calls `dispatch tick` with these flags. Enqueue and
staging were already one operation in `scripts/refresh-queue.sh` (#3736); this change adds no
second enqueue path.
