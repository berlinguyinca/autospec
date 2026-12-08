# Quality audit: scan only git-tracked files

`repo-quality-audit.sh` walked the whole directory tree, so untracked and ignored
paths (nested `.worktrees/*` copies with their `dist/` output, `.omc/`, `coverage/`)
produced bogus findings, and `--file-issues` filed roughly 270 GitHub issues from them.

In a git work tree every file-scanning probe (`source_scan_find`, including the tests,
route, template, large-file and Rust probes that previously ran a raw `find`) now
reads `git ls-files` and ignores everything else; outside git it keeps the old walk.

Shell ratchet: the script's net line count is unchanged (1617, the extension filter
was deduplicated to pay for the new branch). The one deliberate raise is
`repo-quality-audit-prune.bats` 53 -> 71: the regression test for this fix, which needs
a real git repo with an untracked nested worktree and an ignored directory. A
duplicated `mkdir` line in that file was removed in the same change.

Review follow-ups: the tracked-file path is used only when `$REPO` is itself the git
work-tree root and `git ls-files` returns at least one file; a repo nested untracked
inside another git repo, a fresh `git init` with no commits, or a tracked subdirectory of a
larger repo (a monorepo package) falls back to the walk, as on main.
Untracked new files are not audited inside a git work tree (stage them to include them).
The route, template and mock probes now share the standard excludes. The duplicated
`SCAN_EXCLUDE_RE` assignment was removed. Path prefixing avoids `${@/#/...}` so macOS
`/bin/bash` 3.2 works. Shell ratchet: script stays at 1617; `repo-quality-audit-prune.bats`
53 -> 98 in total (regression tests: tracked-only, nested repo, fresh init, bash 3.2).
