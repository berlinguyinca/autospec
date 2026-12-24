### Fixed

- The conversion gate no longer passes a test stage that exited 0 without running a test
  (#4105). `run_gate` already decided on the stage's exit status, but a green stage was then
  checked only when the patch added test functions, so a scope that executed nothing --
  `0 passed; 0 failed` -- read as a clean run. A failure count cannot detect a failure to
  produce failures: the patch is now held with `the test stage exited 0 but its scope ran no
  test (0 passed; 0 failed across N targets) — 0 of 0 is not a pass`, the scope named. The
  decision lives in `autospec_core::green_stage_evidence::green_stage_hold`, which also
  carries the unchanged-count contradiction (#4532) so a green stage is asked one question.

### Added

- `crates/autospec-cli/src/commands/convert/zero_tests_gate.rs` runs the real gate over a
  throwaway crate: a scope with no test is held, and the same scope with one passing test
  passes. Not covered by this change: the PR body still states the gate scope without the
  `N passed of M run` figures the issue's third criterion asks for.
