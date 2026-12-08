# Shell-ratchet allowlist: admit #4739's compose CLI install (#4739)

`ops/ci/woodpecker-rust-gates.sh` grows by 21 lines to install the Compose
CLI so the 22 workspace tests in #4739 stop failing on Woodpecker. The
ratchet's drift check
(`the_shipped_allowlist_keeps_the_real_repository_scan_green`) therefore needs
one deliberate raise, per its rule that an entry may only fall and a raise
needs a stated reason.

    ops/ci/woodpecker-rust-gates.sh    447 -> 468

The entry is set to exactly its measured count, never above it. No shell
logic was moved out of Rust or into shell here: the added lines are one
checksum-verified download of a release asset, following the pattern the file
already uses for codex, gitleaks, trivy, gh, ripgrep and yq. Porting the
gates' tool installs to Rust remains tracked separately.

## What #4739 actually needed, and why the issue's framing was wrong

#4739 filed the 22 failures as requiring "a container runtime the CI image
does not have", which pointed the fix towards rootless podman inside
`ci.sif`. The tests never needed a runtime.

`autospec-core`'s compose normalizer invokes `docker` in exactly one place,
`runtime_env/compose_normalize/resolved.rs`, and runs one subcommand:
`compose config`. That subcommand reads Compose YAML, merges it, and prints
the resolved model. It is client-side and contacts no daemon.

Measured, not assumed, with `DOCKER_HOST` pointed at an endpoint nothing
listens on:

    $ DOCKER_HOST=tcp://127.0.0.1:1 docker compose -f compose.yaml config --format json
    {"name": ..., "services": {"web": ...}}   # exit 0, daemon untouched

The requirement is therefore the `docker` **binary**, and the standalone
Compose plugin is one statically-linked file publishing a sha256 beside every
asset. Installing it makes all 22 tests pass while starting no container, so
`ci.def`'s refusal to carry a container runtime inside an unprivileged
Apptainer container is neither worked around nor weakened. Nothing in this
change is something that refusal has an objection to.

The gate verifies the digest and then runs `docker compose version` before any
test executes, so a missing or corrupt binary fails `rust-tools` with its own
message instead of failing 22 tests three gates later with
`NORMALIZE_COMPOSE_CONFIG_EXEC` -- the misattribution that produced #4739 in
the first place.

## Not addressed here

The drift check was already red on `main` before this change, from #4810's
hive scripts (`scripts/hive/convert-cron.sh`,
`scripts/hive/convert-precheck.sh`, `tests/hive-convert-cron.bats`), which
have no allowlist entries. That is a separate finding left to its own PR;
raising an unrelated entry to absorb it would hide the real cause.