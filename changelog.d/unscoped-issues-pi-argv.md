### Fixed

- The next acquirer of an issue now retires the heartbeat of a claim that recovery marked
  `available`, as it already did for a released one. Before, `claim acquire` failed with
  `heartbeat_write_failed` on every attempt until the file was removed by hand (#3455).
- The commit hook no longer refuses every file when the issue a branch names has neither
  `## Implementation outline` nor `## Files touched`. It prints
  `INFO:OUT_OF_SCOPE:-:-: not checked` instead, also when the commit passes. An issue with an empty section, and the
  autonomous executor, still refuse (#3364).
- `build_pi_argv` builds a command line Pi accepts (checked against 0.84.4 and 1.11.0): a
  headless session with JSON events, the role and working rules as the appended system
  prompt, and the reasoning budget as a `--thinking` level. The caller starts it in the
  worktree. The role policy's `glob` tool is now passed under Pi's name for it, `find`
  (#3508).
