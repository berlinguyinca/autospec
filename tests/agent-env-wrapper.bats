#!/usr/bin/env bats
# tests/agent-env-wrapper.bats — the installed autospec-env/agent-env wrapper must
# diagnose a broken autospec binary instead of printing raw shell exec errors
# (2026-12-03: an all-zero binary made every claude/codex launch fail).

REPO_ROOT="$(cd "$(dirname "$BATS_TEST_FILENAME")/.." && pwd)"

setup() {
  T="$BATS_TEST_TMPDIR"
  mkdir -p "$T/home/.autospec/bin" "$T/good" "$T/bad"
  # Generate the wrapper with the real install.sh function.
  {
    printf 'write_agent_env_wrapper() {\n'
    awk '/^write_agent_env_wrapper\(\)/ { c=1; next } c && /^}$/ { exit } c { print }' "$REPO_ROOT/install.sh"
    printf '}\n'
  } > "$T/fn.sh"
  # shellcheck source=/dev/null
  source "$T/fn.sh"
  WRAPPER="$T/home/.autospec/bin/autospec-env"
  write_agent_env_wrapper "$WRAPPER"

  # Healthy fake autospec: `project --help` succeeds, `runtime env ...` records argv.
  cat > "$T/good/autospec" <<'SH'
#!/usr/bin/env bash
[ "${1:-}" = project ] && exit 0
printf '%s\n' "$@" > "${WRAP_ARGS:?}"
exit "${WRAP_EXIT:-0}"
SH
  chmod +x "$T/good/autospec"
  # Corrupt: right size, all zeros, executable bit set (the incident).
  head -c 4096 /dev/zero > "$T/bad/autospec"
  chmod +x "$T/bad/autospec"
  # A harness that records that it ran.
  cat > "$T/harness" <<'SH'
#!/usr/bin/env bash
printf 'ran %s\n' "$*" >> "${HARNESS_LOG:?}"
SH
  chmod +x "$T/harness"
  export HARNESS_LOG="$T/harness.log" WRAP_ARGS="$T/args.log"
}

run_wrapper() { # bin args...
  local bin=$1; shift
  run env HOME="$T/home" AUTOSPEC_BIN="$bin" "$WRAPPER" "$@"
}

# Run the wrapper on a real pty, feeding $1 as the typed answer.
run_pty() {
  local answer=$1; shift
  local cmd
  cmd=$(printf '%q ' env HOME="$T/home" AUTOSPEC_BIN="$AUTOSPEC_BIN_UNDER_TEST" "$WRAPPER" "$@")
  run bash -c 'printf "%s" "$1" | script -qec "$2" /dev/null' _ "$answer" "$cmd"
}

@test "healthy binary: wrapper hands off to runtime env unchanged" {
  run_wrapper "$T/good/autospec" session -- "$T/harness" --flag
  [ "$status" -eq 0 ]
  [ "$(cat "$WRAP_ARGS")" = $'runtime\nenv\nsession\n--\n'"$T/harness"$'\n--flag' ]
  [ ! -e "$HARNESS_LOG" ]
}

@test "healthy binary: a failing harness exit status is propagated and never re-run" {
  run env HOME="$T/home" AUTOSPEC_BIN="$T/good/autospec" WRAP_EXIT=7 "$WRAPPER" session -- "$T/harness"
  [ "$status" -eq 7 ]
  [ ! -e "$HARNESS_LOG" ]
}

@test "corrupt binary: diagnosis replaces the raw shell exec errors" {
  run_wrapper "$T/bad/autospec" session -- "$T/harness"
  [ "$status" -ne 0 ]
  [[ "$output" == *"cannot start the autospec runtime"* ]]
  [[ "$output" == *"$T/bad/autospec"* ]]
  [[ "$output" == *"binary is corrupt (not an executable file)"* ]]
  [[ "$output" == *"runtime-generations/current"* ]]
  [[ "$output" != *"Exec format error"* ]]
  [[ "$output" != *"line 3"* ]]
  [ ! -e "$HARNESS_LOG" ]
}

@test "missing and non-executable binaries get their own diagnosis" {
  run_wrapper "$T/nope/autospec" session -- "$T/harness"
  [ "$status" -ne 0 ]
  [[ "$output" == *"binary is missing"* ]]
  chmod -x "$T/bad/autospec"
  run_wrapper "$T/bad/autospec" session -- "$T/harness"
  [ "$status" -ne 0 ]
  [[ "$output" == *"not executable"* ]]
}

@test "non-interactive corrupt binary never prompts and exits non-zero" {
  run env HOME="$T/home" AUTOSPEC_BIN="$T/bad/autospec" "$WRAPPER" session -- "$T/harness" </dev/null
  [ "$status" -ne 0 ]
  [[ "$output" != *"[y/N]"* ]]
  [ ! -e "$HARNESS_LOG" ]
}

@test "non-interactive opt-in env var runs the command directly with a warning" {
  run env HOME="$T/home" AUTOSPEC_BIN="$T/bad/autospec" AUTOSPEC_ENV_FALLBACK=1 \
    "$WRAPPER" session -- "$T/harness" one two </dev/null
  [ "$status" -eq 0 ]
  [[ "$output" == *"AUTOSPEC_ENV_FALLBACK=1"* ]]
  [ "$(cat "$HARNESS_LOG")" = "ran one two" ]
}

@test "opt-in env var does not apply to non-session invocations" {
  run env HOME="$T/home" AUTOSPEC_BIN="$T/bad/autospec" AUTOSPEC_ENV_FALLBACK=1 \
    "$WRAPPER" up --repo /x </dev/null
  [ "$status" -ne 0 ]
  [ ! -e "$HARNESS_LOG" ]
}

@test "pty: answering y runs the harness without autospec" {
  AUTOSPEC_BIN_UNDER_TEST="$T/bad/autospec"
  run_pty $'y\n' session -- "$T/harness" a b
  [ "$status" -eq 0 ]
  [[ "$output" == *"Run $T/harness without autospec? [y/N]"* ]]
  [ "$(cat "$HARNESS_LOG")" = "ran a b" ]
}

@test "pty: answering n (or just Enter) exits non-zero and does not run it" {
  AUTOSPEC_BIN_UNDER_TEST="$T/bad/autospec"
  run_pty $'n\n' session -- "$T/harness"
  [ "$status" -ne 0 ]
  [[ "$output" == *"[y/N]"* ]]
  [ ! -e "$HARNESS_LOG" ]
  run_pty $'\n' session -- "$T/harness"
  [ "$status" -ne 0 ]
  [ ! -e "$HARNESS_LOG" ]
}

@test "pty: a healthy binary shows no diagnosis and no prompt" {
  AUTOSPEC_BIN_UNDER_TEST="$T/good/autospec"
  run_pty '' session -- "$T/harness"
  [ "$status" -eq 0 ]
  [[ "$output" != *"[y/N]"* ]]
  [[ "$output" != *"cannot start"* ]]
}

@test "a shebang-plus-zeros binary is reported with its exit status, not as corrupt" {
  { printf '#!/u'; head -c 4096 /dev/zero; } > "$T/bad/autospec"
  chmod +x "$T/bad/autospec"
  run_wrapper "$T/bad/autospec" session -- "$T/harness"
  [ "$status" -ne 0 ]
  [[ "$output" == *"fails to execute (exit 127)"* ]]
  [[ "$output" != *"problem: binary is corrupt"* ]]
}

@test "diagnosis names both opt-in variables and respects state/runtime root overrides" {
  run env HOME="$T/home" AUTOSPEC_BIN="$T/bad/autospec" AUTOSPEC_RUNTIME_ROOT="$T/rt" \
    "$WRAPPER" session -- "$T/harness" </dev/null
  [[ "$output" == *"AUTOSPEC_ENV_FALLBACK=1"* ]]
  [[ "$output" == *"AUTOSPEC_ENV_DISABLE=1"* ]]
  [[ "$output" == *"$T/rt/current"* ]]
  [[ "$output" == *"chmod -R u+w"* ]]
  [[ "$output" != *"$T/home/.autospec/runtime-generations"* ]]
  run env HOME="$T/home" AUTOSPEC_BIN="$T/bad/autospec" AUTOSPEC_STATE_ROOT="$T/st" \
    "$WRAPPER" session -- "$T/harness" </dev/null
  [[ "$output" == *"$T/st/runtime-generations/current"* ]]
}

@test "AUTOSPEC_ENV_DISABLE=1 is consent to run the command directly" {
  run env HOME="$T/home" AUTOSPEC_BIN="$T/bad/autospec" AUTOSPEC_ENV_DISABLE=1 \
    "$WRAPPER" session -- "$T/harness" x </dev/null
  [ "$status" -eq 0 ]
  [ "$(cat "$HARNESS_LOG")" = "ran x" ]
}

@test "pty: an unanswered prompt times out as no" {
  AUTOSPEC_BIN_UNDER_TEST="$T/bad/autospec"
  cmd=$(printf '%q ' env HOME="$T/home" AUTOSPEC_BIN="$T/bad/autospec" AUTOSPEC_ENV_PROMPT_TIMEOUT=1 "$WRAPPER" session -- "$T/harness")
  run bash -c '(sleep 6) | script -qec "$1" /dev/null' _ "$cmd"
  [ "$status" -ne 0 ]
  [[ "$output" == *"timed out"* ]]
  [ ! -e "$HARNESS_LOG" ]
}

@test "wrapper is bash 3.2 safe and shellcheck clean" {
  if grep -nE 'declare -A|mapfile|readarray|\$\{[a-z_]+,,\}|\$\{[a-z_]+\^\^\}|&>>|\|&' "$WRAPPER"; then false; else [ "$?" -eq 1 ]; fi
  if command -v shellcheck >/dev/null; then shellcheck "$WRAPPER"; fi
}
