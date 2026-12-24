### Fixed

- `autospec convert --apply` asked whether a patch was already delivered
  (`git apply --reverse --check`) after `git apply --3way` had applied it to the
  worktree, where the answer is always yes. Every cleanly-applying patch was
  reported as `DELIVERED (patch is empty against the base)` and archived without
  running the gate or opening a PR. The check now runs against the base before
  the apply, so an undelivered patch is gated and a delivered one is still
  archived.
