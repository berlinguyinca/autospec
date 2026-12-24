### Added

- `autospec lint reachability [--root <DIR>] [--diff-file <PATH>] [--json]` (#4092). It surveys
  every `pub mod` of every `crates/*/src/lib.rs` and prints `reachability: none` for each one
  that no source file outside the module's own files and tests names, then the total on every
  run, zero included. With `--diff-file` it reports only the public modules that patch adds,
  for review. It is report-only: an uncalled module can be a stated decision, so the exit is 0
  unless nothing could be surveyed. On this repository it reports 85 of 190 public modules
  with no caller.
- `autospec_core::module_reachability` holds the survey. The evidence is textual, not
  semantic: a caller is a file that names the module in a path or on a `use` line.

Not covered here: the issue's process criteria -- recording where a symptom is observable,
re-checking it before closure, and splitting capability from integration issues -- have no
code in this change, and nothing runs the report on a schedule yet.
