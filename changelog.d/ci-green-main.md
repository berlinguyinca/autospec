### Fixed

- Woodpecker `python-suites`: the doctor JSON test derives its expected check
  count from the check list instead of asserting a stale eight.
- Woodpecker `rust-tools`: the gate installed the standalone Compose binary as
  `docker`, which cannot run `docker compose` (`unknown docker command:
  "compose compose"`), so the gate failed and every later `rust-*` gate was
  skipped. It now installs the sha256-pinned Debian trixie Docker client and
  the pinned Compose binary as its CLI plugin, and a Cargo test runner puts
  that client on `PATH` only for the `runtime_resources` test binaries
  (ported from #5038).
- `rust-clippy`: `find_protocol_schema_dir` returned from inside its loop on
  the first start path, so later start paths were never searched
  (`clippy::never_loop`); it now keeps searching. A test assertion that could
  not fail (`!x.is_empty() || true`) is removed (ported from #5038).
- `autospec convert --apply` reported every patch that applied cleanly as
  already delivered and archived it unconverted: the reverse check that
  detects a delivered patch ran after the apply instead of before it
  (ported from #5032).
- `rust-validate`, checks that were red on `main`:
  - the flake issue filed by `test-quality-workstream.sh` now passes the issue
    linter (its third acceptance criterion was vacuous);
  - the observatory fallback event id is unique within one process, so two
    events in the same second are no longer deduplicated on a host without
    `uuidgen`;
  - `qa-deploy-runner.sh` finds Ajv's 2020 dialect when `npm install --prefix`
    hoists `ajv` next to `ajv-cli`;
  - `disk-hygiene.sh` decides `dh_pushed` on the lookup itself rather than on
    a pipeline's last exit status;
  - the brute-force sweep's dogfood allowlist drops 59 rows the sweep no
    longer reports;
  - tests: mid-body negated assertions that could not fail are rewritten, the
    QA range-function test sources the AWK prelude it depends on, the QA filing
    fixture cites evidence that exists, the watchdog GC fixture works from a
    detached checkout and its real-`gh` tests skip instead of passing empty,
    and the security workstream test asserts the Woodpecker step that replaced
    the retired GitHub workflow.
- `rust-workspace-test`: an executor-bridge test read its fixture's pid file
  before the pid was written and failed intermittently; the fixture now
  publishes the file by rename.
- The shell ratchet scan skips the gitignored `.test-tmp/`. `rust-validate` and
  `rust-workspace-test` share one checkout, and the disk-hygiene bats fixtures
  clone the repository there, so the scan counted every shell file twice.
- `autospec validate` could hang without output when run from a terminal. Each
  check had its own process group but kept the caller's terminal, so the kernel
  stopped a check that touched it; `tests/install/test_star_prompt.sh` does.
  Checks now run in their own session with no terminal and no stdin.
- `autospec validate` names a check command that runs longer than five minutes
  on stderr, with its processes and their states, and repeats it every five
  minutes. A check that never returned used to leave nothing in the log.
- `rust-workspace-test`: 22 executor-bridge fixtures that wrote a script and ran
  it could fail with "Text file busy" under parallel tests; they use the shared
  `write_executable` helper now (#3495).
- `autospec validate` reports which command of a check failed, its exit code and
  the output from the failing test on. It kept the first six lines, so a bats
  failure after test 5 was not shown. Install tests that hide `install.sh`
  output print its last lines when it fails.
- `tests/install/test_autospec_bin_path.sh` answers the installer's Codex
  sandbox probe with a stub. The probe cannot pass inside the CI container, so
  `check_install_tests` failed there; the probe keeps its own test.
- `tests/install/test_star_prompt.sh` clears `CI` for the installer. The
  installer asks nothing when `CI` is set, so the test could not pass in CI.
- Executor-bridge tests no longer report an exited orphan as leaked while init
  has yet to reap it. An unreaped child of the process under test still fails.
- Woodpecker `rust-tools` retries every download for about a minute. A short
  DNS failure ended the run.
- Woodpecker `rust-tools` installs the sha256-pinned Semgrep wheel into a
  venv, so the installer's required-scanner check and the Semgrep scanner tests
  run instead of failing on a missing binary (ported from #5032).
- The shell ratchet allowlist records the eleven budgets that drifted on
  `main` between 2026-12-08 and 2026-12-12 (#5031, ported from #5034).
