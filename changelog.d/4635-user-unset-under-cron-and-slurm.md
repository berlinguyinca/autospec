### Fixed

- `scripts/dogfood-control-plane.sh` no longer aborts when `USER` is unset (#4635). cron and
  Slurm do not export `USER`; the default worker id read `$USER` under `set -u`, so the script
  died on line 73 -- even for `--help` -- in any scheduled context. It now resolves the name
  with `id -un`.

### Added

- `crates/autospec-core/tests/scheduled_env_user_guard.rs` scans every `.sh` and `.bats` file in
  the repository and fails on a `$USER` / `${USER}` read that states no fallback. The rule is a
  test, not a memory: resolve with `id -un`, or write `${USER:-...}` / `${USER:?...}`. The scan
  asserts it is non-empty. Shell embedded in Markdown skill bodies and `std::env::var("USER")`
  in Rust are outside the scan; the four Markdown reads and four Rust reads found by hand all
  carry a fallback already.
