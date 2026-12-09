#!/usr/bin/env bats
# tests/woodpecker-python-floor.bats — regression for #4725.
#
# The python-suites gate used to assert `sys.version_info[:2] == (3, 13)`, an
# equality. That is the shape that caused the issue: an equality asserts the
# interpreter matches one version, when what is actually declared is a floor
# (requires-python = ">=3.10" in the package). A pinned equality either fails on
# a legitimately-newer image or, worse, passes while the suites exercise a
# version nothing supports.
#
# The gate now reads the floor from pyproject.toml. These tests verify:
#   1. The floor is read from the package, not hardcoded in the gate.
#   2. The old hardcoded equality is gone.
#   3. A below-floor interpreter fails the gate.
#   4. An undeclared floor fails the gate (no silent fallback).

GATES_SH="${BATS_TEST_DIRNAME}/../ops/ci/woodpecker-gates.sh"
PYPROJECT_REL="packages/autospec_context_monitor/pyproject.toml"
PYPROJECT="${BATS_TEST_DIRNAME}/../${PYPROJECT_REL}"
REPO_ROOT="$(cd "${BATS_TEST_DIRNAME}/.." && pwd)"

setup() {
    # The negative tests need a pyproject.toml with a different floor, and
    # editing the repository's own file is how this suite corrupted it: an
    # assertion that failed before the restore line left `requires-python`
    # deleted in the working tree. Instead each test builds a throwaway tree
    # holding a link to the real source plus its own pyproject.toml, and the
    # repository file is never written to.
    SANDBOX="$(mktemp -d)"
    mkdir -p "$SANDBOX/packages/autospec_context_monitor"
    cp "$PYPROJECT" "$SANDBOX/$PYPROJECT_REL"
}

teardown() {
    [ -n "${SANDBOX:-}" ] && [ -d "$SANDBOX" ] && rm -rf "$SANDBOX"
    return 0
}

@test "the gate reads requires-python from the package, not a hardcoded version" {
    # The old shape was: assert sys.version_info[:2] == (3, 13).
    # The new shape reads the floor from pyproject.toml.
    run grep -c 'requires-python' "$GATES_SH"
    [ "$status" -eq 0 ]
    [ "$output" -ge 1 ]
}

@test "the gate does not assert a hardcoded python equality" {
    # The old assertion: sys.version_info[:2] == (3, 13). That equality is gone.
    run grep -c 'version_info\[:2\] == (3, 13)' "$GATES_SH"
    [ "$output" -eq 0 ]
}

@test "pyproject.toml declares a python floor the gate can read" {
    # The gate's regex: requires-python = ">=N.M"
    run grep -c 'requires-python = ">=3\.' "$PYPROJECT"
    [ "$status" -eq 0 ]
    [ "$output" -ge 1 ]
}

@test "a below-floor interpreter fails the gate" {
    # Claim a floor above any real interpreter; the gate must refuse to run.
    sed 's/requires-python = ">=3\.[0-9]*"/requires-python = ">=3.99"/' \
        "$SANDBOX/$PYPROJECT_REL" > "$SANDBOX/tmp" \
        && mv "$SANDBOX/tmp" "$SANDBOX/$PYPROJECT_REL"
    tmp="$(mktemp)"
    sed -n '/^    python3 - <<'\''PY'\''$/,/^PY$/p' "$GATES_SH" | sed '1d;$d' > "$tmp"
    run bash -c "cd '$SANDBOX' && set -euo pipefail; python3 '$tmp'"
    rm -f "$tmp"
    [ "$status" -ne 0 ]
    [[ "$output" == *"below the declared floor"* ]]
}

@test "an undeclared floor fails the gate, not silently passes" {
    grep -v 'requires-python' "$SANDBOX/$PYPROJECT_REL" > "$SANDBOX/tmp" \
        && mv "$SANDBOX/tmp" "$SANDBOX/$PYPROJECT_REL"
    tmp="$(mktemp)"
    sed -n '/^    python3 - <<'\''PY'\''$/,/^PY$/p' "$GATES_SH" | sed '1d;$d' > "$tmp"
    run bash -c "cd '$SANDBOX' && set -euo pipefail; python3 '$tmp'"
    rm -f "$tmp"
    [ "$status" -ne 0 ]
    [[ "$output" == *"cannot read requires-python"* ]]
}

@test "the current interpreter satisfies the declared floor" {
    # The happy path: the declared floor as committed, the real python.
    tmp="$(mktemp)"
    sed -n '/^    python3 - <<'\''PY'\''$/,/^PY$/p' "$GATES_SH" | sed '1d;$d' > "$tmp"
    run bash -c "cd '$SANDBOX' && set -euo pipefail; python3 '$tmp'"
    rm -f "$tmp"
    [ "$status" -eq 0 ]
    [[ "$output" == *"satisfies requires-python"* ]]
}

@test "the suite never writes to the repository's pyproject.toml" {
    # Guard against the failure mode that corrupted the working tree while this
    # file was being written: a negative test leaving a mutated pyproject.toml
    # behind. Run every mutation against the sandbox and assert the repo file is
    # untouched.
    before="$(git -C "$REPO_ROOT" diff --name-only -- "$PYPROJECT_REL")"
    sed 's/requires-python = ">=3\.[0-9]*"/requires-python = ">=3.99"/' \
        "$SANDBOX/$PYPROJECT_REL" > "$SANDBOX/tmp" \
        && mv "$SANDBOX/tmp" "$SANDBOX/$PYPROJECT_REL"
    grep -v 'requires-python' "$SANDBOX/$PYPROJECT_REL" > "$SANDBOX/tmp2" \
        && mv "$SANDBOX/tmp2" "$SANDBOX/$PYPROJECT_REL"
    after="$(git -C "$REPO_ROOT" diff --name-only -- "$PYPROJECT_REL")"
    [ -z "$after" ]
    [ "$before" = "$after" ]
}