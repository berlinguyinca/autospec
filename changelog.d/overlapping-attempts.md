### Fixed

- `autospec convert` passes that overlap on an issue no longer delete each
  other's worktree. The second pass skips the issue and says why.
- `refresh-queue.sh` reports how many dispatchable issues still wait for
  `autospec queue review-safety` (#4658), and sets file modes on macOS too.
- `autospec-explore.sh` uses the shared process-tree helper for every kill
  (#2755).
- The Windows rename request is built in memory aligned for the pointer it holds.
- The CI step that runs the workspace tests stops after 15 minutes if compiling them hangs. It
  used to hold the build lock, and `rust-validate` with it, until the pipeline timed out.
