### Fixed

`gate_rust_tools` no longer dies on CI-host housekeeping. `prune_ci_homes` ends
in a `while` loop whose status is its last iteration's, so a stale ci-home
holding runtime-generation artifacts written by another uid — which this uid
cannot unlink — made `rm -rf` exit non-zero, aborted the gate under
`set -euo pipefail`, and skipped the eight steps behind it: clippy, the ownership
contracts, catalog parity, build, the behaviour probes, validate and the
workspace suite.

Pipelines 104, 105 and 107 all died there, each on a different directory,
because the loop removes what it can and only the final failure sets the status.
It is not PR-specific: the prune runs on every pipeline, and the same stale homes
would have taken `main` red on its next push. `rust-tools` passed on pipeline 102
only because the directories were not yet older than the two-day threshold the
prune matches on.

The removal now names what it could not delete and carries on, which is what the
function's own comment already implies by calling the prune optional ("Set
`AUTOSPEC_CI_HOME_PRUNE=0` to turn it off and prune by hand"). Verified by
reproducing the failure against an undeletable file — the unpatched function
exits 1 and never returns, the patched one warns, still removes every deletable
home, and returns 0.

A patch alone does not clear the backlog: the existing undeletable
`ci-home/autospec-*` directories need an operator with host access, since the CI
uid cannot remove them.

### Changed

Shell ratchet: `ops/ci/woodpecker-rust-gates.sh` rises from 468 to 474 counted
lines. The raise is the minimum for a fix that keeps the function's documented
"never silently" property — the alternative, `rm -rf "$dir" || true`, is one line
but swallows the very information an operator needs to clear the backlog by hand.
Raised deliberately and recorded here, per the allowlist's own rule.

`AGENTS.md` pointed stack-guard's CI at `.github/workflows/stack-guard.yml`,
which `bcf8fd4f` deleted along with every other workflow; it runs as a
`.woodpecker.yml` step now.
