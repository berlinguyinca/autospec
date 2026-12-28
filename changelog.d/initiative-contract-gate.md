### Added

The Initiative contract gate now runs. `check_autospec_initiative_contract`
joins the validation catalog as an `ExternalBatch` owner over
`scripts/autospec-initiative-contract.sh`, so `autospec validate` executes it —
`--fast` included, since the script only greps tracked files.

It was written as a gate in #3482 and never wired to anything. The design
document claimed the step needed a token with `workflow` scope; that was wrong,
and the real reason it could not live in CI is that this repository has no CI:
all seven GitHub Actions workflows were removed in `bcf8fd4f` when Actions
billing failed. The catalog is the gate that actually runs, so the gate goes
there. `scripts/validate-aar.sh` and `scripts/validate-agentic-rag.sh` are still
unwired for the same reason and are left alone here.

Wiring it immediately caught the drift it exists to catch: the gate asserted the
literal dispatch arm `"initiative" => initiative::run(rest),`, which the
`commands!` macro table replaced. The assertion now pins the registration rather
than its spelling, which is the form that survives the next such refactor.

### Changed

Four frozen counts move by one, all from the single new check:
`frozen_catalog_ids()` 176 → 177, `legacy_top_level_calls()` 164 → 165 and its
unique set 159 → 160, and the direct plan 164 → 165 with `--fast` 137 → 138.
