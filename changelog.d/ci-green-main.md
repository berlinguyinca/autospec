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
