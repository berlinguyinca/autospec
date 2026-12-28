# A number in a title is not a closing keyword

A merge must close the issue it delivers, by a mechanism the tracker
enforces, not by a convention in a title. The conversion pass's PRs named
the issue in the title (`auto-implement: issue #3246`); GitHub closes on a
closing keyword in the body (`Closes #3246.`). Eighteen merged PRs left
their issues open, and every pass since then re-fetched the patch, applied
it, ran a full gate, and reached "no change" — the gate's entire cost,
spent per pass, on work already on the base (#4501).

The invariant: **a merge states in the body what it does to its issue, and a
patch that yields an empty diff against the base is residue, not a
candidate.**

Consequences, enforced in `convert` + `conversion_pass`:

- Every PR the pass opens ends its body with `Closes #<issue>` when the run's
  `acceptance.txt` shows every acceptance criterion met with a citation, and
  otherwise with a `Refs #<issue> (…)` line that says the issue stays open
  (#4295). The tracker closes on the body, never on a title.
- `autospec queue reconcile` lists the open issues whose work has merged, so an
  issue that stayed open waits for a decision in plain sight.
- The pass detects the residue with a read-only `git apply --reverse
  --check` in one shared worktree at the base, and reports it as its own
  category: `delivered=N` on the selection line, `  DELIVERED #N` per
  patch, a `delivered` array in `--json` — never offered, never gated.
- `--apply` archives a delivered patch (never discards it) and releases
  its queue entry, so the backlog number stops counting work that has
  already landed.

A PR body with neither line is a regression: a convention in a title is
documentation, and a green gate is not evidence that the issue is done.
