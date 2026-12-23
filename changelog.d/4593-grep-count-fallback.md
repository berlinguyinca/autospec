### Fixed

- Thirteen shell sites counted with `grep -c ... || echo 0` (#4593). `grep -c` prints `0` *and*
  exits 1 when nothing matches, so the fallback fired in the case where grep had already
  answered and the result was `"0\n0"`. `scripts/autospec-write-run-summary.sh` showed it: an
  empty `--prs` or `--issues` list rendered `Total PRs merged: 0` followed by a stray `0` line.
  The other sites (`compose-pr-body.sh`, `validate-regrade.sh`, `cross-repo-search.sh`,
  `inject-relevant-memory.sh` and four Bats files) had the same shape and would have failed a
  numeric test with `integer expression expected`. All now use
  `n=$(grep -c ...) || n=${n:-0}`, which keeps "no match" and "could not read" apart. Every
  edit is line-for-line, so no shell-ratchet entry moves.

### Added

- `crates/autospec-core/tests/grep_count_fallback_guard.rs` scans every `.sh` and `.bats` file
  outside `fixtures/` and fails on the idiom; the scan asserts it is non-empty. It covers the
  one extraction bug in the issue that is a property of a line. The issue's wider rule -- read
  the structured artifact, never a live log -- is not mechanically enforced by this change.
