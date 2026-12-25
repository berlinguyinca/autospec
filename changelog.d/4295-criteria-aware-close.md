### Changed

- A PR opened by `autospec convert` closes its issue only when the run's
  `acceptance.txt` shows every acceptance criterion met with a citation.
  Otherwise it refers to the issue and leaves it open. The PR body lists each
  criterion with its result (#4295).
- `autospec dispatch stage` asks the run for `acceptance.txt` when the issue
  lists acceptance criteria.
- `autospec queue ready` and `refresh-queue.sh` hold back an issue whose
  conversion merged without closing it, so finished work is not dispatched again.

### Added

- `autospec queue reconcile` lists open issues whose work has already merged,
  grouped by what is left to do (#4184).

### Fixed

- Reading issue references from a PR body no longer crashes on a line with a
  non-ASCII character near its start.
