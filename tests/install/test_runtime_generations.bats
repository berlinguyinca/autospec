#!/usr/bin/env bats

bats_require_minimum_version 1.5.0

# A wedged generation install must fail loudly instead of blocking the whole
# suite (#3391). The slowest healthy test here measures ~25s, so 180s is a
# generous ceiling that only a genuine wedge can hit.
BATS_TEST_TIMEOUT=180

setup() {
  REPO_ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
  TEST_ROOT="$(mktemp -d "${BATS_TMPDIR:-/tmp}/runtime-generations.XXXXXX")"
  TEST_HOME="$TEST_ROOT/home"
  FIXTURE_REPO="$TEST_ROOT/repo"
  FAKE_BIN="$TEST_ROOT/bin"
  BUILD_LOG="$TEST_ROOT/build.log"
  mkdir -p "$TEST_HOME" "$FIXTURE_REPO/crates/demo/src" \
    "$FIXTURE_REPO/crates/autospec-cli" "$FAKE_BIN"
  printf '[workspace]\nmembers=["crates/demo"]\n' >"$FIXTURE_REPO/Cargo.toml"
  printf '# lock\n' >"$FIXTURE_REPO/Cargo.lock"
  printf '[package]\nname="demo"\nversion="0.1.0"\n' >"$FIXTURE_REPO/crates/demo/Cargo.toml"
  printf '[package]\nname="autospec-cli"\nversion="0.1.0"\n' \
    >"$FIXTURE_REPO/crates/autospec-cli/Cargo.toml"
  printf 'pub const BUILD: &str = "one";\n' >"$FIXTURE_REPO/crates/demo/src/lib.rs"
  git -C "$FIXTURE_REPO" init -q
  git -C "$FIXTURE_REPO" config user.email test@example.com
  git -C "$FIXTURE_REPO" config user.name 'Generation Test'
  git -C "$FIXTURE_REPO" add .
  git -C "$FIXTURE_REPO" commit -qm fixture

  cat >"$FAKE_BIN/cargo" <<'SH'
#!/usr/bin/env bash
set -eu
printf 'build %s\n' "$PWD" >>"$AUTOSPEC_TEST_BUILD_LOG"
if [ "${AUTOSPEC_TEST_BUILD_FAIL:-0}" = 1 ]; then exit 1; fi
mkdir -p "$CARGO_TARGET_DIR/release"
cat >"$CARGO_TARGET_DIR/release/autospec" <<'EOF'
#!/usr/bin/env bash
# `project --help` is the installer's post-copy smoke probe; it must exit 0
# without being recorded as a launch.
if [ "${1:-}" = project ]; then exit 0; fi
printf '%s\n' "$@" >"${AUTOSPEC_TEST_LAUNCH_ARGS:?}"
EOF
sed 's/^/# source: /' "$PWD/crates/demo/src/lib.rs" >>"$CARGO_TARGET_DIR/release/autospec"
chmod +x "$CARGO_TARGET_DIR/release/autospec"
if [ -n "${AUTOSPEC_TEST_BUILD_ENTERED:-}" ]; then
  : >"$AUTOSPEC_TEST_BUILD_ENTERED"
  while [ ! -e "$AUTOSPEC_TEST_BUILD_RELEASE" ]; do sleep 0.02; done
fi
if [ "${AUTOSPEC_TEST_ZERO_BUILD:-0}" = 1 ]; then
  size=$(wc -c <"$CARGO_TARGET_DIR/release/autospec" | tr -d ' ')
  head -c "$size" /dev/zero >"$CARGO_TARGET_DIR/release/autospec"
  chmod +x "$CARGO_TARGET_DIR/release/autospec"
fi
if [ "${AUTOSPEC_TEST_MUTATE_SOURCE:-0}" = 1 ]; then
  printf '// moved\n' >>"$PWD/crates/demo/src/lib.rs"
fi
SH
  chmod +x "$FAKE_BIN/cargo"
}

@test "runtime source resolution keeps a generic target checkout separate" {
  install_runtime
  [ "$status" -eq 0 ]
  target="$TEST_ROOT/target"
  mkdir -p "$target/crates/autospec-cli"
  printf '[workspace]\n' >"$target/Cargo.toml"
  printf '[package]\nname="autospec-cli"\nversion="9.9.9"\n' \
    >"$target/crates/autospec-cli/Cargo.toml"
  git -C "$target" init -q

  run env HOME="$TEST_HOME" bash "$REPO_ROOT/scripts/autonomous-runtime-refresh.sh" \
    source --repo-dir "$target"

  [ "$status" -eq 0 ]
  [ "$output" = "$(cd -P "$FIXTURE_REPO" && pwd -P)" ]
}

@test "runtime source resolution accepts a verified checkout that advanced" {
  install_runtime
  [ "$status" -eq 0 ]
  printf '// next source revision\n' >>"$FIXTURE_REPO/crates/demo/src/lib.rs"
  git -C "$FIXTURE_REPO" add crates/demo/src/lib.rs
  git -C "$FIXTURE_REPO" commit -qm 'advance source'
  target="$TEST_ROOT/target"
  mkdir -p "$target"
  git -C "$target" init -q

  run env HOME="$TEST_HOME" bash "$REPO_ROOT/scripts/autonomous-runtime-refresh.sh" \
    source --repo-dir "$target"

  [ "$status" -eq 0 ]
  [ "$output" = "$(cd -P "$FIXTURE_REPO" && pwd -P)" ]
  run env HOME="$TEST_HOME" PATH="$FAKE_BIN:$PATH" \
    bash "$REPO_ROOT/scripts/autonomous-runtime-refresh.sh" check --repo-dir "$FIXTURE_REPO"
  [ "$status" -eq 10 ]
}

@test "generic-target launcher fails before execution when the source receipt is missing" {
  install_runtime
  [ "$status" -eq 0 ]
  generation="$(dirname "$output")"
  chmod 700 "$generation"
  rm "$generation/receipt"
  chmod 500 "$generation"
  target="$TEST_ROOT/target"
  mkdir -p "$target"
  git -C "$target" init -q
  install_launcher_runtime_fixture

  run env HOME="$TEST_HOME" PATH="$TEST_HOME/.autospec/bin:$FAKE_BIN:$PATH" \
    "$LAUNCHER" start --repo-dir "$target"

  [ "$status" -ne 0 ]
  # check-target reports the missing receipt as an invalid (status 2) check,
  # so the launcher fails on the status-2 branch, not the stale (10) branch.
  [[ "$output" == *"cannot resolve or verify the installed Autospec source checkout"* ]]
  [ ! -e "$AUTOSPEC_TEST_LAUNCH_ARGS" ]
}

@test "warm generic-target launcher stays bounded and preserves target arguments" {
  install_runtime
  [ "$status" -eq 0 ]
  target="$TEST_ROOT/target"
  mkdir -p "$target"
  git -C "$target" init -q
  install_launcher_runtime_fixture

  env HOME="$TEST_HOME" PATH="$TEST_HOME/.autospec/bin:$FAKE_BIN:$PATH" \
    "$LAUNCHER" start --repo-dir "$target" --json 2>"$TEST_ROOT/prime.err"
  [ ! -s "$TEST_ROOT/prime.err" ]
  rm -f "$AUTOSPEC_TEST_LAUNCH_ARGS"
  { /usr/bin/time -p env HOME="$TEST_HOME" \
    PATH="$TEST_HOME/.autospec/bin:$FAKE_BIN:$PATH" \
    "$LAUNCHER" start --repo-dir "$target" --json >"$TEST_ROOT/launcher.out"; } \
    2>"$TEST_ROOT/launcher.time"
  launcher_status=$?
  elapsed_seconds="$(awk '/^real / { print $2 }' "$TEST_ROOT/launcher.time")"
  echo "generic-target launcher elapsed: ${elapsed_seconds}s" >&3

  [ "$launcher_status" -eq 0 ]
  [ "$(grep -vc '^real \|^user \|^sys ' "$TEST_ROOT/launcher.time" || true)" -eq 0 ]
  awk -v elapsed="$elapsed_seconds" 'BEGIN { exit !(elapsed <= 0.20) }'
  [ "$(sed -n '1p' "$AUTOSPEC_TEST_LAUNCH_ARGS")" = autonomous ]
  [ "$(sed -n '2p' "$AUTOSPEC_TEST_LAUNCH_ARGS")" = start ]
  [ "$(sed -n '3p' "$AUTOSPEC_TEST_LAUNCH_ARGS")" = --repo-dir ]
  [ "$(sed -n '4p' "$AUTOSPEC_TEST_LAUNCH_ARGS")" = "$target" ]
}

@test "canonical check-target keeps warm and stale diagnostics clean" {
  install_runtime
  [ "$status" -eq 0 ]
  target="$TEST_ROOT/target"
  mkdir -p "$target"
  git -C "$target" init -q
  install_launcher_runtime_fixture

  run --separate-stderr env HOME="$TEST_HOME" PATH="$FAKE_BIN:$PATH" \
    bash "$TEST_ROOT/scripts/autonomous-runtime-refresh.sh" check-target --repo-dir "$target"
  [ "$status" -eq 0 ]
  [ -z "$stderr" ]

  printf '// stale source\n' >>"$FIXTURE_REPO/crates/demo/src/lib.rs"
  run --separate-stderr env HOME="$TEST_HOME" PATH="$FAKE_BIN:$PATH" \
    bash "$TEST_ROOT/scripts/autonomous-runtime-refresh.sh" check-target --repo-dir "$target"
  [ "$status" -eq 10 ]
  [ "$output" = stale:generation-invalid ]
  [ -z "$stderr" ]
}

teardown() {
  find "$TEST_ROOT" -type d -exec chmod u+w {} + 2>/dev/null || true
  rm -rf "$TEST_ROOT"
}

install_runtime() {
  run env HOME="$TEST_HOME" PATH="$FAKE_BIN:$PATH" AUTOSPEC_TEST_BUILD_LOG="$BUILD_LOG" \
    bash "$REPO_ROOT/scripts/autospec-runtime-install.sh" --repo-dir "$FIXTURE_REPO"
}

install_launcher_runtime_fixture() {
  mkdir -p "$TEST_ROOT/scripts"
  cp "$REPO_ROOT/scripts/autospec-autonomous-launcher.sh" \
    "$REPO_ROOT/scripts/autonomous-runtime-refresh.sh" \
    "$REPO_ROOT/scripts/autospec-runtime-install.sh" "$TEST_ROOT/scripts/"
  chmod +x "$TEST_ROOT/scripts/"*.sh
  LAUNCHER="$TEST_ROOT/scripts/autospec-autonomous-launcher.sh"
  export AUTOSPEC_TEST_LAUNCH_ARGS="$TEST_ROOT/launch.args"
}

# GNU-first stat(1) ordering: on GNU coreutils `stat -f FMT FILE` means
# "filesystem status" and prints a multi-line filesystem report for FILE to
# stdout before failing, which poisons the captured value. BSD stat has no
# `-c`, so it fails cleanly and the `-f` fallback still supplies the value.
# Mirrors autospec_runtime_stat_mode in scripts/autonomous-runtime-refresh.sh.
mode_of() {
  stat -c '%a' "$1" 2>/dev/null || stat -f '%Lp' "$1" 2>/dev/null
}

wait_for_file() {
  file=$1
  waiting_pid=$2
  attempts=0
  while [ ! -e "$file" ] && kill -0 "$waiting_pid" 2>/dev/null && [ "$attempts" -lt 250 ]; do
    sleep 0.02
    attempts=$((attempts + 1))
  done
  [ -e "$file" ]
}

@test "installer publishes an immutable digest generation and prints its exact executable" {
  install_runtime
  [ "$status" -eq 0 ]
  generation_binary="$output"
  [ -x "$generation_binary" ]
  digest="$(basename "$(dirname "$generation_binary")")"
  [[ "$digest" =~ ^[0-9a-f]{64}$ ]]
  [ "$generation_binary" = "$TEST_HOME/.autospec/runtime-generations/$digest/autospec" ]
  [ -f "$(dirname "$generation_binary")/receipt" ]
  [ "$(mode_of "$TEST_HOME/.autospec")" = 700 ]
  [ "$(mode_of "$(dirname "$generation_binary")")" = 500 ]
  [ "$(mode_of "$generation_binary")" = 500 ]
  [ "$(mode_of "$(dirname "$generation_binary")/receipt")" = 400 ]
  [ "$(readlink "$TEST_HOME/.autospec/runtime-generations/current")" = "$digest" ]

  before="$(shasum -a 256 "$generation_binary" | awk '{print $1}')"
  install_runtime
  [ "$status" -eq 0 ]
  [ "$output" = "$generation_binary" ]
  [ "$(wc -l <"$BUILD_LOG" | tr -d ' ')" -eq 1 ]
  [ "$(shasum -a 256 "$generation_binary" | awk '{print $1}')" = "$before" ]
}

@test "warm generation reuse avoids a second source inventory and stays bounded" {
  install_runtime
  [ "$status" -eq 0 ]
  real_git="$(command -v git)"
  cat >"$FAKE_BIN/git" <<SH
#!/usr/bin/env bash
for arg in "\$@"; do
  if [ "\$arg" = ls-files ]; then printf 'inventory\n' >>'$TEST_ROOT/inventory.log'; fi
done
exec '$real_git' "\$@"
SH
  chmod +x "$FAKE_BIN/git"
  { /usr/bin/time -p env HOME="$TEST_HOME" PATH="$FAKE_BIN:$PATH" AUTOSPEC_TEST_BUILD_LOG="$BUILD_LOG" \
    bash "$REPO_ROOT/scripts/autospec-runtime-install.sh" --repo-dir "$FIXTURE_REPO" >"$TEST_ROOT/warm.path"; } 2>"$TEST_ROOT/warm.time"
  warm_status=$?
  elapsed_seconds="$(awk '/^real / { print $2 }' "$TEST_ROOT/warm.time")"
  echo "warm ensure elapsed: ${elapsed_seconds}s" >&3
  [ "$warm_status" -eq 0 ]
  [ "$(cat "$TEST_ROOT/warm.path")" = "$output" ]
  [ ! -e "$TEST_ROOT/inventory.log" ]
  awk -v elapsed="$elapsed_seconds" 'BEGIN { exit !(elapsed <= 0.20) }'
}

@test "a generation built from a dirty snapshot is never reused after the checkout becomes clean" {
  printf '// dirty build\n' >>"$FIXTURE_REPO/crates/demo/src/lib.rs"
  install_runtime
  [ "$status" -eq 0 ]
  dirty_path="$output"
  git -C "$FIXTURE_REPO" restore crates/demo/src/lib.rs
  install_runtime
  [ "$status" -eq 0 ]
  [ "$output" != "$dirty_path" ]
  [ "$(wc -l <"$BUILD_LOG" | tr -d ' ')" -eq 2 ]
}

@test "installer rejects a moving source and retains the prior current generation" {
  install_runtime
  [ "$status" -eq 0 ]
  prior="$output"
  printf 'pub const BUILD: &str = "two";\n' >"$FIXTURE_REPO/crates/demo/src/lib.rs"

  run env HOME="$TEST_HOME" PATH="$FAKE_BIN:$PATH" AUTOSPEC_TEST_BUILD_LOG="$BUILD_LOG" \
    AUTOSPEC_TEST_MUTATE_SOURCE=1 bash "$REPO_ROOT/scripts/autospec-runtime-install.sh" --repo-dir "$FIXTURE_REPO"
  [ "$status" -ne 0 ]
  [ "$(readlink "$TEST_HOME/.autospec/runtime-generations/current")" = "$(basename "$(dirname "$prior")")" ]
  [ -x "$prior" ]
}

@test "concurrent repositories each receive the exact generation they built" {
  OTHER_REPO="$TEST_ROOT/other"
  cp -R "$FIXTURE_REPO" "$OTHER_REPO"
  git -C "$OTHER_REPO" config user.email test@example.com
  printf 'pub const BUILD: &str = "other";\n' >"$OTHER_REPO/crates/demo/src/lib.rs"

  env HOME="$TEST_HOME" PATH="$FAKE_BIN:$PATH" AUTOSPEC_TEST_BUILD_LOG="$BUILD_LOG" \
    bash "$REPO_ROOT/scripts/autospec-runtime-install.sh" --repo-dir "$FIXTURE_REPO" >"$TEST_ROOT/one.path" &
  one_pid=$!
  env HOME="$TEST_HOME" PATH="$FAKE_BIN:$PATH" AUTOSPEC_TEST_BUILD_LOG="$BUILD_LOG" \
    bash "$REPO_ROOT/scripts/autospec-runtime-install.sh" --repo-dir "$OTHER_REPO" >"$TEST_ROOT/two.path" &
  two_pid=$!
  wait "$one_pid"
  wait "$two_pid"

  one_path="$(cat "$TEST_ROOT/one.path")"
  two_path="$(cat "$TEST_ROOT/two.path")"
  [ "$one_path" != "$two_path" ]
  grep -q 'one' "$one_path"
  grep -q 'other' "$two_path"
}

@test "lock disappearance during concurrent publication retries instead of reporting unsafe lock" {
  for attempt in 1 2 3 4 5 6; do
    attempt_home="$TEST_ROOT/race-home-$attempt"
    mkdir "$attempt_home"
    env HOME="$attempt_home" PATH="$FAKE_BIN:$PATH" AUTOSPEC_TEST_BUILD_LOG="$BUILD_LOG" \
      bash "$REPO_ROOT/scripts/autospec-runtime-install.sh" --repo-dir "$FIXTURE_REPO" >"$TEST_ROOT/race-a-$attempt" & a=$!
    env HOME="$attempt_home" PATH="$FAKE_BIN:$PATH" AUTOSPEC_TEST_BUILD_LOG="$BUILD_LOG" \
      bash "$REPO_ROOT/scripts/autospec-runtime-install.sh" --repo-dir "$FIXTURE_REPO" >"$TEST_ROOT/race-b-$attempt" & b=$!
    wait "$a"
    wait "$b"
    [ -x "$(cat "$TEST_ROOT/race-a-$attempt")" ]
    [ "$(cat "$TEST_ROOT/race-a-$attempt")" = "$(cat "$TEST_ROOT/race-b-$attempt")" ]
  done
}

@test "same-size same-mtime tracked source spoof cannot reuse the warm binary" {
  install_runtime
  [ "$status" -eq 0 ]
  prior="$output"
  source="$FIXTURE_REPO/crates/demo/src/lib.rs"
  python3 - "$source" <<'PY'
import os, sys
path = sys.argv[1]; before = os.stat(path)
data = open(path, encoding="utf-8").read()
replacement = data.replace('"one"', '"two"')
assert len(replacement) == len(data)
open(path, "w", encoding="utf-8").write(replacement)
os.utime(path, ns=(before.st_atime_ns, before.st_mtime_ns))
PY
  install_runtime
  [ "$status" -eq 0 ]
  [ "$output" != "$prior" ]
  grep -q 'two' "$output"
}

@test "signal cleanup and SIGKILL recovery never expose a partial generation" {
  entered="$TEST_ROOT/entered"
  release="$TEST_ROOT/release"
  env HOME="$TEST_HOME" PATH="$FAKE_BIN:$PATH" AUTOSPEC_TEST_BUILD_LOG="$BUILD_LOG" \
    AUTOSPEC_TEST_BUILD_ENTERED="$entered" AUTOSPEC_TEST_BUILD_RELEASE="$release" \
    bash "$REPO_ROOT/scripts/autospec-runtime-install.sh" --repo-dir "$FIXTURE_REPO" >"$TEST_ROOT/path" &
  pid=$!
  wait_for_file "$entered" "$pid"
  kill -TERM "$pid"
  touch "$release"
  wait "$pid" || true
  [ ! -e "$TEST_HOME/.autospec/runtime-install.lock" ]
  [ ! -e "$TEST_HOME/.autospec/runtime-install.transaction" ]
  [ ! -e "$TEST_HOME/.autospec/runtime-generations/current" ]

  rm -f "$entered" "$release"
  env HOME="$TEST_HOME" PATH="$FAKE_BIN:$PATH" AUTOSPEC_TEST_BUILD_LOG="$BUILD_LOG" \
    AUTOSPEC_TEST_BUILD_ENTERED="$entered" AUTOSPEC_TEST_BUILD_RELEASE="$release" \
    bash "$REPO_ROOT/scripts/autospec-runtime-install.sh" --repo-dir "$FIXTURE_REPO" >"$TEST_ROOT/path" &
  pid=$!
  wait_for_file "$entered" "$pid"
  kill -KILL "$pid"
  touch "$release"
  wait "$pid" || true

  install_runtime
  [ "$status" -eq 0 ]
  [ -x "$output" ]
  [ ! -e "$TEST_HOME/.autospec/runtime-install.lock" ]
  [ ! -e "$TEST_HOME/.autospec/runtime-install.transaction" ]
}

@test "crashes immediately before and after generation rename recover through the durable journal" {
  real_mv="$(command -v mv)"
  for boundary in before after; do
    boundary_home="$TEST_ROOT/home-$boundary"
    mkdir "$boundary_home"
    cat >"$FAKE_BIN/mv" <<SH
#!/usr/bin/env bash
case "\$1" in */.stage.*)
  if [ '$boundary' = before ]; then kill -KILL "\$PPID"; sleep 1; exit 137; fi
  '$real_mv' "\$@" || exit \$?
  kill -KILL "\$PPID"; sleep 1; exit 137 ;;
esac
exec '$real_mv' "\$@"
SH
    chmod +x "$FAKE_BIN/mv"
    env HOME="$boundary_home" PATH="$FAKE_BIN:$PATH" AUTOSPEC_TEST_BUILD_LOG="$BUILD_LOG" \
      bash "$REPO_ROOT/scripts/autospec-runtime-install.sh" --repo-dir "$FIXTURE_REPO" >"$TEST_ROOT/$boundary.path" &
    pid=$!
    wait "$pid" || true
    [ -f "$boundary_home/.autospec/runtime-install.transaction" ]
    rm "$FAKE_BIN/mv"
    run env HOME="$boundary_home" PATH="$FAKE_BIN:$PATH" AUTOSPEC_TEST_BUILD_LOG="$BUILD_LOG" \
      bash "$REPO_ROOT/scripts/autospec-runtime-install.sh" --repo-dir "$FIXTURE_REPO"
    [ "$status" -eq 0 ]
    [ -x "$output" ]
    [ ! -e "$boundary_home/.autospec/runtime-install.transaction" ]
  done
}

@test "planned journal survives crashes at stage and build directory creation boundaries" {
  real_mkdir="$(command -v mkdir)"
  for boundary in .stage. .runtime-build.; do
    boundary_home="$TEST_ROOT/mkdir-${boundary//./x}"
    mkdir "$boundary_home"
    cat >"$FAKE_BIN/mkdir" <<SH
#!/usr/bin/env bash
case "\$*" in *'$boundary'*) kill -KILL "\$PPID"; sleep 1; exit 137 ;; esac
exec '$real_mkdir' "\$@"
SH
    chmod +x "$FAKE_BIN/mkdir"
    env HOME="$boundary_home" PATH="$FAKE_BIN:$PATH" AUTOSPEC_TEST_BUILD_LOG="$BUILD_LOG" \
      bash "$REPO_ROOT/scripts/autospec-runtime-install.sh" --repo-dir "$FIXTURE_REPO" >/dev/null &
    pid=$!
    wait "$pid" || true
    journal="$boundary_home/.autospec/runtime-install.transaction"
    [ -f "$journal" ]
    grep -q '^phase=planned$' "$journal"
    rm "$FAKE_BIN/mkdir"
    run env HOME="$boundary_home" PATH="$FAKE_BIN:$PATH" AUTOSPEC_TEST_BUILD_LOG="$BUILD_LOG" \
      bash "$REPO_ROOT/scripts/autospec-runtime-install.sh" --repo-dir "$FIXTURE_REPO"
    [ "$status" -eq 0 ]
  done
}

@test "planned journal from a moved checkout recovers without bricking global installation" {
  mkdir -p "$TEST_HOME/.autospec/runtime-generations"
  chmod 700 "$TEST_HOME/.autospec" "$TEST_HOME/.autospec/runtime-generations"
  source_sha="$(bash -c 'source "$1"; autospec_runtime_source_digest "$2"' _ "$REPO_ROOT/scripts/autonomous-runtime-refresh.sh" "$FIXTURE_REPO")"
  head="$(git -C "$FIXTURE_REPO" rev-parse HEAD)"
  digest="$(bash "$REPO_ROOT/scripts/autonomous-runtime-refresh.sh" identity --repo-dir "$FIXTURE_REPO")"
  old_repo="$FIXTURE_REPO"
  moved_repo="$TEST_ROOT/moved-repo"
  journal="$TEST_HOME/.autospec/runtime-install.transaction"
  printf 'schema=1\nphase=planned\nrepo=%s\nhead=%s\nsource_sha256=%s\ndigest=%s\nstage=%s\nbuild=%s\ndestination=%s\n' \
    "$old_repo" "$head" "$source_sha" "$digest" \
    "$TEST_HOME/.autospec/runtime-generations/.stage.$digest" "$TEST_HOME/.autospec/.runtime-build.$digest" \
    "$TEST_HOME/.autospec/runtime-generations/$digest" >"$journal"
  chmod 600 "$journal"
  mv "$FIXTURE_REPO" "$moved_repo"
  FIXTURE_REPO="$moved_repo"
  install_runtime
  [ "$status" -eq 0 ]
  [ -x "$output" ]
  [ ! -e "$journal" ]
}

@test "launcher check stays within the 200ms correctness-first warm target" {
  install_runtime
  [ "$status" -eq 0 ]
  real_git="$(command -v git)"
  cat >"$FAKE_BIN/git" <<SH
#!/usr/bin/env bash
for arg in "\$@"; do [ "\$arg" = ls-files ] && printf 'inventory\n' >>'$TEST_ROOT/check-inventory'; done
exec '$real_git' "\$@"
SH
  chmod +x "$FAKE_BIN/git"
  { /usr/bin/time -p env HOME="$TEST_HOME" PATH="$FAKE_BIN:$PATH" \
    bash "$REPO_ROOT/scripts/autonomous-runtime-refresh.sh" check --repo-dir "$FIXTURE_REPO" >"$TEST_ROOT/check.path"; } 2>"$TEST_ROOT/check.time"
  elapsed="$(awk '/^real / { print $2 }' "$TEST_ROOT/check.time")"
  echo "launcher check elapsed: ${elapsed}s" >&3
  [ "$(cat "$TEST_ROOT/check.path")" = "$output" ]
  [ ! -e "$TEST_ROOT/check-inventory" ]
  awk -v elapsed="$elapsed" 'BEGIN { exit !(elapsed <= 0.20) }'
}

@test "batched warm snapshot remains bounded across a representative large tree" {
  asset_root="$FIXTURE_REPO/crates/demo/generated-assets"
  mkdir -p "$asset_root"
  index=1
  while [ "$index" -le 1500 ]; do
    printf 'asset-%s\n' "$index" >"$asset_root/asset-$index.txt"
    index=$((index + 1))
  done
  git -C "$FIXTURE_REPO" add crates/demo/generated-assets
  git -C "$FIXTURE_REPO" commit -qm 'large asset fixture'
  install_runtime
  [ "$status" -eq 0 ]
  expected="$output"
  { /usr/bin/time -p env HOME="$TEST_HOME" PATH="$FAKE_BIN:$PATH" \
    bash "$REPO_ROOT/scripts/autonomous-runtime-refresh.sh" check --repo-dir "$FIXTURE_REPO" >"$TEST_ROOT/large-check.path"; } 2>"$TEST_ROOT/large-check.time"
  elapsed="$(awk '/^real / { print $2 }' "$TEST_ROOT/large-check.time")"
  echo "large-tree launcher check elapsed: ${elapsed}s" >&3
  [ "$(cat "$TEST_ROOT/large-check.path")" = "$expected" ]
  awk -v elapsed="$elapsed" 'BEGIN { exit !(elapsed <= 0.20) }'
}

@test "partial lock acquisition is never exposed and stale ownerless legacy locks recover" {
  lock="$TEST_HOME/.autospec/runtime-install.lock"
  mkdir -p "$lock"
  chmod 700 "$TEST_HOME/.autospec" "$lock"
  install_runtime
  [ "$status" -eq 0 ]
  [ -x "$output" ]

  other_home="$TEST_ROOT/lock-crash-home"
  mkdir "$other_home"
  real_mv="$(command -v mv)"
  cat >"$FAKE_BIN/mv" <<SH
#!/usr/bin/env bash
case "\$*" in *runtime-install.lock*) kill -KILL "\$PPID"; sleep 1; exit 137 ;; esac
exec '$real_mv' "\$@"
SH
  chmod +x "$FAKE_BIN/mv"
  env HOME="$other_home" PATH="$FAKE_BIN:$PATH" AUTOSPEC_TEST_BUILD_LOG="$BUILD_LOG" \
    bash "$REPO_ROOT/scripts/autospec-runtime-install.sh" --repo-dir "$FIXTURE_REPO" >/dev/null &
  pid=$!
  wait "$pid" || true
  [ ! -e "$other_home/.autospec/runtime-install.lock" ]
}

@test "lock metadata rejects ambiguity but reclaims a reused process identity" {
  lock="$TEST_HOME/.autospec/runtime-install.lock"
  mkdir -p "$lock"
  chmod 700 "$TEST_HOME/.autospec" "$lock"
  printf 'not metadata\n' >"$lock/owner"
  chmod 600 "$lock/owner"
  install_runtime
  [ "$status" -ne 0 ]

  rm -rf "$lock"
  mkdir "$lock"
  chmod 700 "$lock"
  printf 'pid=%s\nstart=definitely-not-this-process\ncreated_at=2026-08-13T00:00:00Z\n' "$$" >"$lock/owner"
  chmod 600 "$lock/owner"
  install_runtime
  [ "$status" -eq 0 ]
  [ -x "$output" ]
}

@test "lock metadata accepts only canonical positive platform PIDs" {
  lock="$TEST_HOME/.autospec/runtime-install.lock"
  if [ -r /proc/sys/kernel/pid_max ]; then pid_max="$(cat /proc/sys/kernel/pid_max)"; else pid_max="$(sysctl -n kern.pid_max 2>/dev/null || printf 99999)"; fi
  over_max=$((pid_max + 1))
  for pid in 0 -1 +1 01 "$over_max" 999999999999999999999999; do
    rm -rf "$lock"
    mkdir -p "$lock"
    chmod 700 "$TEST_HOME/.autospec" "$lock"
    printf 'pid=%s\nstart=x\ncreated_at=2026-08-13T00:00:00Z\n' "$pid" >"$lock/owner"
    chmod 600 "$lock/owner"
    install_runtime
    [ "$status" -ne 0 ]
  done
}

@test "malformed transaction paths fail closed and preserve recovery evidence" {
  mkdir -p "$TEST_HOME/.autospec/runtime-generations"
  chmod 700 "$TEST_HOME/.autospec" "$TEST_HOME/.autospec/runtime-generations"
  journal="$TEST_HOME/.autospec/runtime-install.transaction"
  printf 'schema=1\nphase=sealed\nrepo=%s\nhead=%040d\nsource_sha256=%064d\ndigest=%064d\nstage=%s\nbuild=%s\ndestination=%s\n' \
    "$FIXTURE_REPO" 0 0 0 "$TEST_HOME/.autospec/runtime-generations/../escape" \
    "$TEST_HOME/.autospec/.runtime-build.bad" "$TEST_HOME/.autospec/runtime-generations/bad" >"$journal"
  chmod 600 "$journal"
  install_runtime
  [ "$status" -ne 0 ]
  [ -f "$journal" ]
}

@test "pointer publication uses a temporary symlink and directory sync" {
  real_python="$(command -v python3)"
  cat >"$FAKE_BIN/python3" <<SH
#!/usr/bin/env bash
script='$TEST_ROOT/python-script'
cat >"\$script"
grep -E 'os\.replace|os\.fsync' "\$script" >>'$TEST_ROOT/python.log' || true
exec '$real_python' "\$@" <"\$script"
SH
  chmod +x "$FAKE_BIN/python3"
  install_runtime
  [ "$status" -eq 0 ]
  grep -q 'replace' "$TEST_ROOT/python.log"
  grep -q 'fsync' "$TEST_ROOT/python.log"
  [ -L "$TEST_HOME/.autospec/runtime-generations/current" ]
}

@test "top-level installer delegates runtime publication to the narrow installer" {
  run env HOME="$TEST_HOME" AUTOSPEC_SKIP_SYSTEM_TOOLS=1 AUTOSPEC_SKIP_ECOSYSTEM_BOOTSTRAP=1 \
    AUTOSPEC_SKIP_SUPERPOWERS=1 \
    AUTOSPEC_NO_STAR_PROMPT=1 CI=1 \
    bash "$REPO_ROOT/install.sh" --skill autospec-autonomous --harness codex --dry-run
  [ "$status" -eq 0 ]
  [[ "$output" == *"autospec-runtime-install.sh --repo-dir"* ]]
}

# A `cp` that exits 0 but leaves a same-size all-zero file: the 2026-12-03
# OpenZFS SEEK_HOLE incident, reproduced as a real process on PATH.
install_zeroing_cp() {
  mkdir -p "$TEST_ROOT/bad-cp"
  cat >"$TEST_ROOT/bad-cp/cp" <<'SH'
#!/usr/bin/env bash
dest=${!#}
src=${@: -2:1}
case "$dest" in
  */autospec) head -c "$(wc -c <"$src" | tr -d ' ')" /dev/zero >"$dest" ;;
  *) exec /bin/cp "$@" ;;
esac
SH
  chmod +x "$TEST_ROOT/bad-cp/cp"
}

@test "a copy that yields a same-size all-zero binary is rejected and nothing is published" {
  install_zeroing_cp
  run env HOME="$TEST_HOME" PATH="$TEST_ROOT/bad-cp:$FAKE_BIN:$PATH" AUTOSPEC_TEST_BUILD_LOG="$BUILD_LOG" \
    bash "$REPO_ROOT/scripts/autospec-runtime-install.sh" --repo-dir "$FIXTURE_REPO"
  [ "$status" -ne 0 ]
  [[ "$output" == *"error:runtime-install:copy-mismatch"* ]]
  [ ! -e "$TEST_HOME/.autospec/runtime-generations/current" ]
  [ -z "$(find "$TEST_HOME/.autospec/runtime-generations" -maxdepth 1 -name '[0-9a-f]*' 2>/dev/null)" ]
}

@test "a built binary that cannot execute is rejected before the receipt is written" {
  run env HOME="$TEST_HOME" PATH="$FAKE_BIN:$PATH" AUTOSPEC_TEST_BUILD_LOG="$BUILD_LOG" AUTOSPEC_TEST_ZERO_BUILD=1 \
    bash "$REPO_ROOT/scripts/autospec-runtime-install.sh" --repo-dir "$FIXTURE_REPO"
  [ "$status" -ne 0 ]
  [[ "$output" == *"error:runtime-install:binary-not-runnable"* ]]
  [ ! -e "$TEST_HOME/.autospec/runtime-generations/current" ]
  [ -z "$(find "$TEST_HOME/.autospec/runtime-generations" -name receipt 2>/dev/null)" ]
}

# Overwrite a sealed generation's binary with $1 (a file) and re-seal the receipt over
# it, exactly as the 2026-12-03 incident left it: receipt matches, binary is garbage.
corrupt_generation() {
  local generation=$1 payload=$2 new_sha
  chmod 700 "$generation"; chmod 600 "$generation/receipt"; chmod 700 "$generation/autospec"
  cp "$payload" "$generation/autospec"
  new_sha=$(shasum -a 256 "$generation/autospec" | awk '{print $1}')
  sed -i.bak "s/^binary_sha256=.*/binary_sha256=$new_sha/" "$generation/receipt"
  rm -f "$generation/receipt.bak"
  chmod 500 "$generation/autospec"; chmod 400 "$generation/receipt"; chmod 500 "$generation"
}

zero_payload() { head -c 4096 /dev/zero >"$TEST_ROOT/payload"; }
shebang_payload() { { printf '#!/u'; head -c 4096 /dev/zero; } >"$TEST_ROOT/payload"; }

assert_self_healed() {
  local generation=$1 digest
  digest=$(basename "$generation")
  [ "$status" -eq 0 ]
  [ "${lines[$((${#lines[@]} - 1))]}" = "$generation/autospec" ]
  [[ "$output" == *"moved corrupt generation aside"* ]]
  "$generation/autospec" project --help
  [ "$(readlink "$TEST_HOME/.autospec/runtime-generations/current")" = "$digest" ]
  [ -n "$(find "$TEST_HOME/.autospec/runtime-generations" -maxdepth 1 -name ".corrupt.$digest.*")" ]
}

@test "a receipt-matching zero-filled generation is moved aside and rebuilt" {
  install_runtime; [ "$status" -eq 0 ]
  generation="$(dirname "$output")"
  zero_payload; corrupt_generation "$generation" "$TEST_ROOT/payload"
  install_runtime
  assert_self_healed "$generation"
  [ "$(wc -l <"$BUILD_LOG" | tr -d ' ')" -eq 2 ]
}

@test "a shebang-plus-zeros generation passes the header check but is smoke-run and rebuilt" {
  install_runtime; [ "$status" -eq 0 ]
  generation="$(dirname "$output")"
  shebang_payload; corrupt_generation "$generation" "$TEST_ROOT/payload"
  install_runtime
  [ "$status" -eq 0 ]
  assert_self_healed "$generation"
  run "$generation/autospec" project --help
  [ "$status" -eq 0 ]
}

@test "the cold warm-generation path smoke-runs too (dirty-free check-only reports stale)" {
  install_runtime; [ "$status" -eq 0 ]
  generation="$(dirname "$output")"
  shebang_payload; corrupt_generation "$generation" "$TEST_ROOT/payload"
  run env HOME="$TEST_HOME" PATH="$FAKE_BIN:$PATH" \
    bash "$REPO_ROOT/scripts/autospec-runtime-install.sh" --check-only --repo-dir "$FIXTURE_REPO"
  [ "$status" -eq 10 ]
}

@test "a good current pointer is never switched to a corrupt generation when the rebuild fails" {
  install_runtime; [ "$status" -eq 0 ]
  good="$(basename "$(dirname "$output")")"
  printf 'pub const BUILD: &str = "two";\n' >"$FIXTURE_REPO/crates/demo/src/lib.rs"
  git -C "$FIXTURE_REPO" commit -qam two
  install_runtime; [ "$status" -eq 0 ]
  bad_generation="$(dirname "$output")"
  [ "$(basename "$bad_generation")" != "$good" ]
  ln -sfn "$good" "$TEST_HOME/.autospec/runtime-generations/current"
  zero_payload; corrupt_generation "$bad_generation" "$TEST_ROOT/payload"
  run env HOME="$TEST_HOME" PATH="$FAKE_BIN:$PATH" AUTOSPEC_TEST_BUILD_LOG="$BUILD_LOG" AUTOSPEC_TEST_BUILD_FAIL=1 \
    bash "$REPO_ROOT/scripts/autospec-runtime-install.sh" --repo-dir "$FIXTURE_REPO"
  [ "$status" -ne 0 ]
  [ "$(readlink "$TEST_HOME/.autospec/runtime-generations/current")" = "$good" ]
}

@test "when cp --sparse=never is unsupported the plain cp fallback still copies and verifies" {
  mkdir -p "$TEST_ROOT/nosparse-cp"
  cat >"$TEST_ROOT/nosparse-cp/cp" <<'SH'
#!/usr/bin/env bash
for a in "$@"; do
  if [ "$a" = --sparse=never ]; then printf 'sparse\n' >>"$AUTOSPEC_TEST_CP_LOG"; exit 64; fi
done
printf 'plain\n' >>"$AUTOSPEC_TEST_CP_LOG"
exec /bin/cp "$@"
SH
  chmod +x "$TEST_ROOT/nosparse-cp/cp"
  run env HOME="$TEST_HOME" PATH="$TEST_ROOT/nosparse-cp:$FAKE_BIN:$PATH" AUTOSPEC_TEST_BUILD_LOG="$BUILD_LOG" \
    AUTOSPEC_TEST_CP_LOG="$TEST_ROOT/cp.log" \
    bash "$REPO_ROOT/scripts/autospec-runtime-install.sh" --repo-dir "$FIXTURE_REPO"
  [ "$status" -eq 0 ]
  [ "$(sed -n '1p' "$TEST_ROOT/cp.log")" = sparse ]
  [ "$(sed -n '2p' "$TEST_ROOT/cp.log")" = plain ]
  [ -x "$output" ]
}
