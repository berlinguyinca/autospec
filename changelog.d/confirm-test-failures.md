### Fixed

- `autospec convert` no longer holds a patch for a test that fails only now and then. Each
  failing test, up to ten, is run again alone three times and counts only if it fails every
  time. When the base is red too, a failure that is not on the base now holds the patch; a
  patch that adds no failure is still skipped, and the log names the tests as
  `BASELINE-NOT-GREEN`. A failing test that the patch itself adds always holds it (#3727, #3517).
