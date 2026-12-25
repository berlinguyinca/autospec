### Fixed

- Two overlapping `autospec convert --apply` passes no longer share a build
  folder. Cargo gives the same crate in two worktrees the same artifact, so a
  pass could judge a patch on another worktree's build. The first pass locks the
  cache; another one builds in a temporary folder of its own.
