### Added

The Initiative contract gate now runs. `check_autospec_initiative_contract`
joins the validation catalog as an `ExternalBatch` owner over
`scripts/autospec-initiative-contract.sh`, so `autospec validate` executes it —
`--fast` included, since the script only greps tracked files.

That also puts it in CI: the repository's gate is Woodpecker
(`.woodpecker.yml`, `ci.metabolomics.us`), whose `rust-validate` step is
`cargo run -p autospec-cli -- validate`. Woodpecker replaced both the seven
TeamCity configurations and the GitHub Actions workflows that `bcf8fd4f`
removed, and it reports as a commit status rather than a check run — which is
how an earlier pass at this concluded the repository had no CI at all.

The gate was written in #3482 and wired to nothing. Wiring it immediately
caught the drift it exists to catch: it asserted the literal dispatch arm
`"initiative" => initiative::run(rest),`, which the `commands!` macro table
replaced. The assertion now pins the registration rather than its spelling,
which is the form that survives the next such refactor.

`scripts/validate-aar.sh` and `scripts/validate-agentic-rag.sh` are still
unwired and are left alone here.

### Changed

Catalog count literals move by one in all **three** files that carry them —
`validation_catalog.rs`, `validation_runner.rs` and
`crates/autospec-cli/tests/validation_parity.rs`: `frozen_catalog_ids()`
176 → 177, `legacy_top_level_calls()` 164 → 165 and its unique set 159 → 160,
the direct plan 164 → 165, and `--fast` 137 → 138.

The parity copy was missed on the first pass and `scripts/check-catalog-count-parity.sh`
caught it, which is exactly the failure mode that script's message describes: a
missed copy breaks main and then falsely holds every later check-adding patch.
The design document now names all six registration sites and says to run that
script before pushing.
