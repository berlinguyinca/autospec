# Runbook: the Woodpecker gate

autospec's CI gates run on Woodpecker at <https://ci.metabolomics.us>. This
runbook says what runs, where it runs, how to reproduce a failure by hand, and
which parts of the previous TeamCity setup are **not** reproduced.

## What replaced what

Seven TeamCity build configurations published seven separate commit statuses
onto every pull request. They are now steps of one pipeline, so the repository
has one check.

| TeamCity build configuration       | Woodpecker step        | `woodpecker-gates.sh` argument |
| ---------------------------------- | ---------------------- | ------------------------------ |
| `Autospec_AccessibilityWorkstream` | `accessibility-workstream` | `accessibility`            |
| `Autospec_ArchitectureFitness`     | *(not in the pipeline)* | `architecture-fitness`        |
| `Autospec_FileSizeRatchet`         | `file-size-ratchet`    | `file-size-ratchet`            |
| `Autospec_PythonSuites`            | `python-suites`        | `python-suites`                |
| `Autospec_SecurityWorkstream`      | `security-workstream`  | `security-workstream`          |
| `Autospec_StackGuard`              | `stack-guard`          | `stack-guard`                  |
| `Autospec_UxUiWorkstream`          | `ux-ui-workstream`     | `ux-ui-workstream`             |

The pipeline also reproduces one **GitHub Actions** job, which is a separate
matter from the TeamCity migration and the reason the pipeline is now minutes
rather than seconds:

| GitHub Actions job (`.github/workflows/rust.yml`) | Woodpecker steps | `woodpecker-gates.sh` arguments |
| --- | --- | --- |
| `build-test` | `rust-tools` → `rust-clippy` → `rust-ownership-contracts` → `rust-catalog-parity` → `rust-build` → `rust-behaviour-probes` → then `rust-validate` and `rust-workspace-test` in parallel | the same eight names |

`build-test` is the check `main`'s branch protection requires. Its last GitHub
run was 2026-09-17 and it failed; nothing has produced the status since, so
every pull request has been blocked on a check that is neither passing nor
being recomputed. The eight steps above are that job, split by its own step
names so a failure is attributable, and running in sequence because they share
one cargo target directory. See **The `build-test` job** below for the parts
of it that do not run here.

Configuration lives in three files:

- `.woodpecker.yml` — when the pipeline runs, the checkout, and the step fan-out.
- `ops/ci/woodpecker-gates.sh` — the TeamCity gates' actual commands, plus the
  dispatch table and the shared helpers.
- `ops/ci/woodpecker-rust-gates.sh` — the eight `rust-*` gates. **Sourced** by
  the file above, never run on its own. It is a separate file because the
  file-size ratchet this repository gates on caps a file at 600 lines, and the
  two together would be ~875; the split follows the seam between one GitHub
  Actions job and the TeamCity migration.

## Running a gate by hand

The gate script takes no Woodpecker-specific input it cannot default. From a
clean checkout:

```bash
bash ops/ci/woodpecker-gates.sh                               # every gate the pipeline runs
bash ops/ci/woodpecker-gates.sh file-size-ratchet stack-guard # a subset
bash ops/ci/woodpecker-gates.sh architecture-fitness          # not in the pipeline; red today
```

A bare invocation runs the **fourteen** gates the pipeline runs — the six
workstream gates plus the eight `rust-*` gates — so it passes on a clean
checkout, and takes the same time the pipeline does.
`architecture-fitness` is implemented in the same script but is not in that
list and runs only when named — it fails on `main` today, and a bare run that
inherited that failure would make the documented reproduce-it-locally command
useless.

Every gate prints `ELAPSED <gate>: <n>s` when it finishes, so the cost of a
change to one of them is visible in its own log rather than only as a wall
clock number on the server.

Outside CI the `CI_*` variables are unset and each gate falls back to the
defaults the TeamCity steps used: base branch `main`, and `HEAD`'s own sha in
place of `GITHUB_SHA`.

Thresholds are environment variables, set on the step in `.woodpecker.yml` and
defaulted in the script:

| Variable                   | Default | Gate               |
| -------------------------- | ------- | ------------------ |
| `MAX_LOC`                  | `600`   | file-size-ratchet  |
| `HARD_LOC`                 | `2000`  | file-size-ratchet  |
| `AUTOSPEC_PR_SIZE_STRICT`  | `0`     | stack-guard        |
| `WOODPECKER_JOURNAL_DIR`   | unset   | all (log journal)  |
| `CARGO_BUILD_JOBS`         | `4`     | every `rust-*` gate |

The `rust-*` gates set four more themselves, in `rust_env`, and none of them
can be left at its default here. `AUTOSPEC_CI_HOME_ROOT`
(`/home/wohlgemuth/woodpecker/ci-home`) is the only one meant to be
overridden — see **Environment the image forces** below for what each is
working around.

| Variable       | Value in CI                                  |
| -------------- | -------------------------------------------- |
| `HOME`         | `$AUTOSPEC_CI_HOME_ROOT/autospec-<pipeline>` |
| `CI_TOOLS`     | `$HOME/.local` (pinned tools in `bin/`)      |
| `CARGO_HOME`   | `${TMPDIR:-/tmp}/autospec-ci-cargo-<pipeline>` |
| `CARGO_TARGET_DIR` | `target/` in the workspace, as on GitHub |

A developer running a gate by hand keeps their own `HOME`: it is relocated
only when it is already on temporary storage.

## What an agent actually is

A Woodpecker agent here is a Slurm job on a Rocky 9 node, but the agent execs
itself into an Apptainer image (`woodpecker/images/ci.sif`) and runs every step
as a child process. **A step therefore sees the image, not the node**:

- Debian 13 (trixie), `python3` 3.13.5, plus `git`, `jq`, `node`, `npm`, `cargo`,
  and `shellcheck` 0.10.0 (added by the image rebuild of 2026-09-22).
- **Not** present: `gh`, `python3.12`.
- No docker, no `sudo`, no `apt`. Anything a step needs is either in the image
  already or installed by the step into a temp dir (a venv is fine).
- No docker **daemon**, and none is ever needed here. The compose normalizer
  only runs `compose config`, a client-side resolver; see
  [The compose CLI is a resolver](#the-compose-cli-is-a-resolver-4739).
- One container per *workflow*, not per step: all steps share a workspace.

`image:` in `.woodpecker.yml` is a **host executable**, not a container image —
`image: bash` means the job's own shell.

## Reading a failure

Woodpecker's agent reproducibly drops a step's final log chunk, so a gate that
fails in under about two seconds can show an empty step log. Every gate
therefore prints a journal path as its first line and tees its whole run there:

```
journal: /home/wohlgemuth/woodpecker/logs/autospec-gates-<sha>-<ts>-<gate>.log
```

That path is on the cluster; read it from `whiteale`. The Woodpecker server's
sqlite `log_entries` table holds the same output when the step log survived.

## The `build-test` job

### The tools it pins, and where each one comes from here

`build-test` installs its own tools rather than trusting the runner image,
verifying each archive's sha256 before unpacking it. That pattern transfers
unchanged; the versions and digests in `ops/ci/woodpecker-rust-gates.sh` are copied
from `.github/workflows/rust.yml` and must be changed in both places at once,
or the two CIs test different software while both report green.

| Tool | On GitHub | Here |
| --- | --- | --- |
| `codex` + `bwrap` | sha256-pinned musl tarball | same |
| `gitleaks` | sha256-pinned tarball | same |
| `trivy` | sha256-pinned tarball | same |
| `semgrep` | **docker image digest** | **not installed — see below** |
| `gh` | preinstalled on the runner | sha256-pinned tarball |
| `ripgrep` | `sudo apt-get install ripgrep` | sha256-pinned tarball |
| `yq` | preinstalled on the runner | sha256-pinned tarball |
| `bats` | `sudo apt-get install bats` | cloned at its tag, verified by commit |
| `docker compose` CLI | preinstalled on the runner | sha256-pinned Docker client and Compose plugin |
| `ajv`, `license-checker` | npm, via `dev-bootstrap.sh` | npm, version-pinned |
| `pytest`, `pyyaml` | `sudo apt-get install python3-…` | already in the image |

`bats-core` publishes no binary asset, and a GitHub source-archive tarball is
regenerated on demand so its sha256 is not a stable pin. The tag's commit is,
and it is the stronger pin: a moved tag changes it and the gate stops.

### The compose CLI is a resolver, not a runtime (#4739)

#4739 filed 22 workspace tests as needing "a container runtime the CI image
does not have", and that framing sent the search towards rootless podman.
The tests never needed a runtime.

`autospec-core`'s compose normalizer shells out to `docker` in exactly one
place, `runtime_env/compose_normalize/resolved.rs`, and the only subcommand it
runs is `compose config`. That subcommand reads the Compose YAML, merges it,
and prints the resolved model. It is a client-side operation: it contacts no
daemon and pulls no image.

Measured rather than assumed -- with `DOCKER_HOST` pointed at an endpoint
nothing listens on:

```
$ DOCKER_HOST=tcp://127.0.0.1:1 docker compose -f compose.yaml config --format json
{"name": ..., "services": {"web": ...}}   # exit 0, daemon untouched
```

The gate extracts the Docker client from the pinned Debian trixie package
without running package scripts. It installs the pinned Compose binary under
`$DOCKER_CONFIG/cli-plugins/docker-compose` in the CI tools directory.
A standalone Compose binary renamed to `docker` receives the command twice
and fails with `unknown docker command: "compose compose"`.
The Cargo runner adds the client directory to PATH only for the two
`runtime_resources` binaries. They use Compose to resolve configurations
without starting a daemon. Other tests inherit the host PATH. Global client
installation would make the cleanup and doctor probes attempt to query an
engine that the CI image does not provide. The runner forwards all test
arguments and returns the executable’s status.

The gate verifies the digest and then runs `docker compose version` before
any test does. A missing or corrupt binary then fails `rust-tools` with its own
message instead of failing 22 tests three gates later with
`NORMALIZE_COMPOSE_CONFIG_EXEC`, which is how #4739 came to be misattributed in
the first place.

`scripts/dev-bootstrap.sh` still runs, after those installs rather than
instead of them. It prefers `apt` whenever `apt-get` exists — which it does in
this image — and then calls `sudo apt-get`, and there is no `sudo`. Every
`install_*` function in it is idempotent, so pre-installing is what lets it
reach `check_tools`, which is the part worth having: the repository's own
statement of what a working checkout needs.

### Environment the image forces

- `CARGO_HOME` defaults to `/usr/local/cargo`, which is on the **read-only**
  SIF. The first `cargo fetch` dies with `could not create temp file …:
  Read-only file system`, which names the filesystem and not the cause.
  It moves to node-local scratch — **not into the workspace**, which is where
  it went first and where it broke three gates at once: an unpacked registry
  at `.ci-cargo/registry/src/…` made the shell ratchet, the deadline ratchet
  and the block-expansion check count 189 crates' sources as this
  repository's (`shell ratchet DRIFTED: 228530 counted lines against an
  allowlist of 227120`). Anything a gate writes into the checkout is
  repository content as far as this repository's own gates are concerned.
  `RUSTUP_HOME` is left alone: the pinned 1.91.0 toolchain is baked into the
  image, and re-downloading it per pipeline would be pure cost.
- **`LANG=en_US.UTF-8` is inherited but not generated.** Slurm exports it, the
  image has only `C`, `C.utf8` and `POSIX`, and every `perl` invocation then
  writes five `Setting locale failed` lines to stderr. That is not cosmetic:
  `check_block_expansion` hashes with `shasum`, a perl script, and asserts the
  exact byte length of the check's stderr — the warning turned a 163-byte
  message into 705 and failed the check in three places at once. The rust
  gates set `LC_ALL=C.UTF-8`.
- **`HOME` is under `/tmp`, and autospec refuses to run from `/tmp`.** The
  agent puts a whole workflow — workspace and home — under
  `/tmp/woodpecker-local-<n>/`. `harness.rs::temporary_path()` treats `/tmp`,
  `/var/tmp`, `/private/tmp`, `/private/var/tmp`, `/var/folders` and
  `$TMPDIR` as temporary storage, and `safe_executable()` refuses an executor
  harness found there. Eleven tests assert that rule, building their fixtures
  under `HOME`, so no choice of install directory rescues them. GitHub has
  `HOME=/home/runner` and never meets it. CI therefore gets a home that is
  not temporary, under `$AUTOSPEC_CI_HOME_ROOT`, one directory per pipeline,
  pruned after two days. The rule is not relaxed and no test is skipped for
  it.
- npm's global prefix is `/usr/local`, on the same read-only SIF, so the npm
  tools install with `--prefix` into the workspace and are symlinked onto the
  one PATH entry the gates add.
- `CARGO_BUILD_JOBS` is capped at 4, below the 8 CPUs an agent asks Slurm for.
  An agent gets `--mem=18G` and rustc's peak is per codegen unit; an
  OOM-killed run is *unverified*, not red, and reports a signal rather than a
  test result.
- There is **no cargo cache between pipelines.** The workspace is a fresh
  `mktemp -d` per workflow, so every run compiles the dependency graph from
  scratch. GitHub's `build-test` has `actions/cache` and does not. This is the
  single largest component of the pipeline's duration, and the first thing to
  change if it needs to come down.

### Not reproduced: `semgrep`

`build-test` pins semgrep as a **docker image digest**
(`semgrep/semgrep@sha256:44dd022c…`) and puts a `docker run` wrapper on PATH.
There is no docker in this image — `ci.def` refuses it deliberately — and a
container runtime is the only way to run that exact artifact. Two alternatives
were considered and rejected:

- `pip install semgrep==1.173.0` is a different artifact with no digest pin.
  Substituting it silently would mean the two CIs scan with different software
  while both say "semgrep".
- A shim on PATH satisfying `command -v semgrep` would turn the tests that
  require it green by fabrication.

`install.sh` declares `AUTOSPEC_EXECUTOR_SCANNERS="gitleaks semgrep trivy
license-checker"` `readonly`, so the install suites that assert the scanner
set cannot pass with semgrep absent. What that costs, exactly, is in the issue
linked from the pull request that added these steps. GitHub Actions keeps
asserting `build-test`, semgrep included, until it is resolved.

## Not reproduced from TeamCity

These are deliberate gaps, not oversights. Each has an issue.

- **`Autospec_ArchitectureFitness` is not in the pipeline.** The gate runs fine
  on these agents, but `rust_core_cli_direction` has been failing on `main`
  continuously (73 occurrences against a threshold of 0), so adding it would
  make the new check red from its first commit and stall the auto-merger.
  TeamCity keeps asserting it until the debt is cleared. The registry filter
  that drops `latency_budget_validate_fast` is implemented and commented in
  `gate_architecture_fitness`, ready for the day the gate is green.
- **`stack-guard`'s linearity half no longer reports a verdict it cannot
  support.** `scripts/stack-guard.sh` needs the head branches of open PRs to
  check that a PR's base is the head of another open PR. There is no `gh` in the
  image, so the script now falls back to the GitHub REST API through `curl` +
  `jq`, both of which are present. Before #4724 the failed `gh` call was read as
  an empty list, so any PR based on something other than the default branch read
  as non-linear — advisory at `AUTOSPEC_PR_SIZE_STRICT=0`, which made it a green
  check asserting nothing. A query that fails now emits `STACK_BASE_UNVERIFIED`
  instead of a finding, and `--open-heads-cmd` / `AUTOSPEC_OPEN_HEADS_CMD` lets a
  caller that already has GitHub access supply the list. The per-layer `PR_SIZE`
  half is fully reproduced.

  Still not reproduced: the query is unauthenticated, so it is subject to
  GitHub's anonymous rate limit. A repo that exhausts it reports unverified
  rather than failing the build. Getting a token to the step needs the agent
  environment (`ci-agent.sbatch` stages `GITHUB_TOKEN` for the git credential);
  Woodpecker secrets do not reach steps on this backend.
- **`python-suites` asserts a floor read from the package, not a pinned
  version.** TeamCity asserted `sys.version_info[:2] == (3, 12)`. That equality
  asserted something that was never true: that 3.12 is the only supported
  python. The package's own `requires-python` is `>=3.10`, and the suite is
  measured green on 3.11, 3.12 and 3.13.

  `gate_python_suites` now reads the floor out of
  `packages/autospec_context_monitor/pyproject.toml` and fails if the
  interpreter is below it. The number lives in one place, so an image bump that
  moves under the declared floor fails the gate rather than quietly changing
  what the suites exercise. A `pyproject.toml` that stops declaring
  `requires-python` also fails the gate, rather than the assertion silently
  losing its source.

  **Supported range: python 3.10 and up**, as declared in that file. Only 3.13
  is exercised in CI, because that is the image's system python and a step
  cannot install another interpreter.
- **No gate runs `shellcheck`.** It is in the image as of 2026-09-22, but none
  of the seven TeamCity configurations used it — the two that lint shell run
  `bash -n` and stop there. Adding it would be a new check arriving under cover
  of a migration, and with 400+ tracked shell scripts the severity floor it
  starts at is a decision of its own. `bash -n` is reproduced as-is.
- **`latency_budget_validate_fast` is excluded**, as it was on TeamCity. It is
  `command_max_ms` against `/usr/bin/true` with a 50 ms budget: it measures
  process-spawn overhead on whichever node Slurm picked, not anything about
  this repository's code.
