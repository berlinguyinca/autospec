### Added

- `autospec gh-rest` answers the `gh issue`, `gh pr`, `gh label`, `gh repo view` and
  `gh auth status` commands autospec uses over the REST API, for Claude cloud sessions, where
  GraphQL is refused. `autospec gh-rest install --dir DIR` installs a `gh` launcher for it.
  Merging is refused there unless `AUTOSPEC_GH_MERGE=1`. See
  `docs/runbooks/claude-cloud-sessions.md`.
