### Fixed

- The executor-bridge tests no longer leak scope directories into `/tmp/autospec-executor`
  (#4148). Four tests provisioned an issue worktree through the production entry point and
  never registered its scope with their fixture, so each run left four directories behind
  (`implementation_complete_transfer_*`, `pending_predecessor_transfer_*`,
  `pending_sidecar_transfer_*`, `owner_portable-admission-*`). `GitFixture`'s `Drop` now asks
  its repository which worktrees it has and removes every executor scope among them, so a
  scope is removed on the failure path and for a test that never registered it; the
  supported-host admission test, which owns no fixture, holds a `ScopeGuard`.

### Added

- `executor_bridge/tests/scratch_guard.rs`, with tests that provision an unregistered scope
  and assert it is gone once the fixture drops, including when the test body panics.

Not covered here: the executor root is still the fixed `/tmp/autospec-executor` path that
production uses, and nothing asserts at the end of a suite run that the root is empty.
