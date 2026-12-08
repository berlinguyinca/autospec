#!/usr/bin/env bats
# tests/autonomous/test_guarded_merge.bats — issue #1732
# Guarded-merge wrapper: per-diff blast-radius fence at the merge chokepoint. REAL classifier +
# guardrails against a fixture registry; gh is stubbed to drive files/labels and record calls
# (LABEL_API_FAIL / COMMENT_FAIL force those calls to fail, issue #3479); autospec is stubbed.

bats_require_minimum_version 1.5.0

REPO_ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
WRAPPER="$REPO_ROOT/scripts/autospec-guarded-merge.sh"

setup() {
    TMP="$(mktemp -d -t guarded_merge.XXXXXX)"
    export PATH="$TMP/bin:$PATH"
    mkdir -p "$TMP/bin"
    GH_LOG="$TMP/gh.log"; export GH_LOG
    : > "$GH_LOG"

    # Configurable gh stub: FILES / LABELS env drive `pr view`; FILES_FAIL
    # forces the files read to fail; everything else logs and succeeds.
    cat > "$TMP/bin/gh" <<'STUB'
#!/usr/bin/env bash
printf 'gh %s\n' "$*" >> "$GH_LOG"
if [ "$1" = "pr" ] && [ "$2" = "view" ]; then
    case "$*" in
        *"--json files"*)
            [ "${FILES_FAIL:-0}" = "1" ] && exit 1
            for p in $FILES; do printf '%s\n' "$p"; done
            exit 0 ;;
        *"--json labels"*)
            for l in $LABELS; do printf '%s\n' "$l"; done
            exit 0 ;;
        *"--json statusCheckRollup"*)
            if [ "${ROLLUP_FAIL:-0}" = "1" ]; then exit 1; fi
            # No `${ROLLUP:-<json>}` default: a `}` in it closes the expansion early.
            if [ -z "${ROLLUP+x}" ]; then
                ROLLUP='[{"name":"build-test","conclusion":"SUCCESS"}]'
            fi
            printf '%s\n' "$ROLLUP"
            exit 0 ;;
        *"--json headRefOid"*)
            # Same no-default trap as ROLLUP above.
            if [ -z "${HEAD_OID+x}" ]; then
                HEAD_OID="deadbeefdeadbeefdeadbeefdeadbeefdeadbeef"
            fi
            printf '%s\n' "$HEAD_OID"
            exit 0 ;;
    esac
fi
if [ "$1" = "pr" ] && [ "$2" = "comment" ]; then
    [ "${COMMENT_FAIL:-0}" = "1" ] && exit 1
    exit 0
fi
if [ "$1" = "api" ]; then
    case "$*" in
        *"/labels"*)
            [ "${LABEL_API_FAIL:-0}" = "1" ] && exit 1
            exit 0 ;;
        *"/contents/Cargo.toml"*)
            # The PR head is a Rust workspace only when REPO_HAS_CARGO=1.
            # REPO_HAS_CARGO=err simulates a non-404 API failure (rate limit).
            [ "${REPO_HAS_CARGO:-0}" = "1" ] && exit 0
            if [ "${REPO_HAS_CARGO:-0}" = "err" ]; then
                echo "gh: API rate limit exceeded (HTTP 403)" >&2; exit 1
            fi
            echo "gh: Not Found (HTTP 404)" >&2
            exit 1 ;;
    esac
    exit 0
fi
if [ "$1" = "label" ] && [ "$2" = "create" ]; then
    exit 0
fi
exit 0
STUB
    chmod +x "$TMP/bin/gh"

    # Review-quorum gate stub (T16): a passing merge-gate pinned to HEAD_OID; QUORUM_FAIL=1 refuses.
    printf '%s\n' '#!/usr/bin/env bash' 'printf "autospec %s\n" "$*" >> "$GH_LOG"' \
        '[ "${QUORUM_FAIL:-0}" = "1" ] && { echo "{\"ok\":false,\"merge_head\":null}"; exit 1; }' \
        'printf "{\"ok\":true,\"merge_head\":\"%s\"}\n" "${HEAD_OID:-deadbeefdeadbeefdeadbeefdeadbeefdeadbeef}"' > "$TMP/bin/autospec"
    chmod +x "$TMP/bin/autospec"

    # Fixture registry: fence ONLY the risk-engine crate.
    cat > "$TMP/fenced.yml" <<'YAML'
fenced_surfaces:
  - id: trading-risk
    severity: fenced
    reason: risk engine moves capital
    paths:
      - "crates/risk-engine/**"
YAML
}

teardown() { rm -rf "$TMP"; }

@test "allow: non-fenced diff merges via the wrapper" {
    export FILES="crates/backtesting/src/engine.rs" LABELS=""
    run bash "$WRAPPER" --pr 5 --repo o/r --fenced-surfaces "$TMP/fenced.yml"
    [ "$status" -eq 0 ]
    grep -q "merged fenced_surface_ok" <<<"$output"
    grep -q "pr merge 5" "$GH_LOG"
}

@test "quarantine: fenced diff, no override -> blocked, NOT merged, needs-human applied" {
    export FILES="crates/risk-engine/src/lib.rs" LABELS=""
    run bash "$WRAPPER" --pr 6 --repo o/r --fenced-surfaces "$TMP/fenced.yml"
    [ "$status" -eq 1 ]
    grep -q "blocked fenced_surface" <<<"$output"
    # gh pr edit --add-label is broken on this repo (Projects-classic GraphQL
    # error) — the label MUST go through `gh api -X POST .../labels`, never
    # through the historical `pr edit --add-label` form.
    grep -q "api -X POST repos/o/r/issues/6/labels -f labels\[\]=autospec:needs-human" "$GH_LOG"
    run ! grep -q "add-label" "$GH_LOG"
    run ! grep -q "pr edit" "$GH_LOG"
    run ! grep -q "pr merge 6" "$GH_LOG"
}

@test "quarantine: label ensured to exist before it is applied" {
    export FILES="crates/risk-engine/src/lib.rs" LABELS=""
    run bash "$WRAPPER" --pr 20 --repo o/r --fenced-surfaces "$TMP/fenced.yml"
    [ "$status" -eq 1 ]
    grep -q "label create autospec:needs-human --repo o/r" "$GH_LOG"
}

@test "quarantine: failed label application warns on stderr and still blocks the merge" {
    export FILES="crates/risk-engine/src/lib.rs" LABELS="" LABEL_API_FAIL=1
    run --separate-stderr bash "$WRAPPER" --pr 21 --repo o/r --fenced-surfaces "$TMP/fenced.yml"
    [ "$status" -eq 1 ]
    grep -q "blocked fenced_surface" <<<"$output"
    # The warning must actually land on stderr (not merely somewhere in
    # combined output) and must name both the PR and the label that could
    # not be applied, on the same line, so the operator can act on it.
    grep -qi "WARNING.*autospec:needs-human.*PR #21" <<<"$stderr"
    ! grep -q "pr merge 21" "$GH_LOG"
}

@test "quarantine: failed comment warns on stderr and still blocks the merge" {
    export FILES="crates/risk-engine/src/lib.rs" LABELS="" COMMENT_FAIL=1
    run --separate-stderr bash "$WRAPPER" --pr 22 --repo o/r --fenced-surfaces "$TMP/fenced.yml"
    [ "$status" -eq 1 ]
    grep -q "blocked fenced_surface" <<<"$output"
    grep -qi "WARNING.*PR #22" <<<"$stderr"
    ! grep -q "pr merge 22" "$GH_LOG"
}

@test "override: fenced diff with override label merges" {
    export FILES="crates/risk-engine/src/lib.rs" LABELS="autospec:fenced-approved"
    run bash "$WRAPPER" --pr 7 --repo o/r --fenced-surfaces "$TMP/fenced.yml"
    [ "$status" -eq 0 ]
    grep -q "merged fenced_surface_ok" <<<"$output"
    grep -q "pr merge 7" "$GH_LOG"
}

@test "fail-closed: cannot read changed files -> exit 2, NOT merged" {
    export FILES="crates/backtesting/src/engine.rs" LABELS="" FILES_FAIL=1
    run bash "$WRAPPER" --pr 8 --repo o/r --fenced-surfaces "$TMP/fenced.yml"
    [ "$status" -eq 2 ]
    ! grep -q "pr merge 8" "$GH_LOG"
}

@test "empty diff: nothing to classify -> merges" {
    export FILES="" LABELS=""
    run bash "$WRAPPER" --pr 9 --repo o/r --fenced-surfaces "$TMP/fenced.yml"
    [ "$status" -eq 0 ]
    grep -q "pr merge 9" "$GH_LOG"
}

@test "missing required args -> invocation error (exit 2)" {
    run bash "$WRAPPER" --repo o/r
    [ "$status" -eq 2 ]
}

# ── CI-conclusion gate (issue #3220) ────────────────────────────────────────
# `main` carries no branch protection, so no check is "required" and a PR whose
# checks are pending or failing reports mergeStateStatus UNSTABLE. The Phase 4
# loop treats UNSTABLE as ready and breaks straight to merge, so its
# `wait_for_ci_green` never runs on the normal path. #3148 and #3216 both
# merged before their run reported; #3148's build-test was already failing.

@test "checks gate: a failing non-advisory check refuses the merge" {
    export FILES="crates/backtesting/src/engine.rs" LABELS=""
    export ROLLUP='[{"name":"build-test","conclusion":"FAILURE"}]'
    run bash "$WRAPPER" --pr 10 --repo o/r --fenced-surfaces "$TMP/fenced.yml"
    [ "$status" -eq 1 ]
    grep -q "blocked checks_not_green" <<<"$output"
    ! grep -q "pr merge 10" "$GH_LOG"
}

@test "checks gate: a pending check refuses rather than merging early" {
    export FILES="crates/backtesting/src/engine.rs" LABELS=""
    export ROLLUP='[{"name":"build-test","conclusion":null}]'
    run bash "$WRAPPER" --pr 11 --repo o/r --fenced-surfaces "$TMP/fenced.yml" --checks-timeout 1 --checks-poll 1
    [ "$status" -eq 1 ]
    grep -q "blocked checks_not_green" <<<"$output"
    ! grep -q "pr merge 11" "$GH_LOG"
}

@test "checks gate: an empty rollup is not proof of green" {
    export FILES="crates/backtesting/src/engine.rs" LABELS=""
    export ROLLUP='[]'
    run bash "$WRAPPER" --pr 12 --repo o/r --fenced-surfaces "$TMP/fenced.yml" --checks-timeout 1 --checks-poll 1
    [ "$status" -eq 1 ]
    ! grep -q "pr merge 12" "$GH_LOG"
}

@test "checks gate: SKIPPED and NEUTRAL are green, not pending" {
    export FILES="crates/backtesting/src/engine.rs" LABELS=""
    export ROLLUP='[{"name":"doc-drift","conclusion":"SKIPPED"},{"name":"x","conclusion":"NEUTRAL"},{"name":"build-test","conclusion":"SUCCESS"}]'
    run bash "$WRAPPER" --pr 13 --repo o/r --fenced-surfaces "$TMP/fenced.yml"
    [ "$status" -eq 0 ]
    grep -q "pr merge 13" "$GH_LOG"
}

@test "checks gate: an advisory check may fail without blocking" {
    export FILES="crates/backtesting/src/engine.rs" LABELS=""
    export ROLLUP='[{"name":"TeamCity","conclusion":"FAILURE"},{"name":"build-test","conclusion":"SUCCESS"}]'
    export AUTOSPEC_PR_ADVISORY_CHECKS='^TeamCity$'
    run bash "$WRAPPER" --pr 14 --repo o/r --fenced-surfaces "$TMP/fenced.yml"
    [ "$status" -eq 0 ]
    grep -q "pr merge 14" "$GH_LOG"
}

@test "checks gate: a pending advisory check does not stall the gate" {
    export FILES="crates/backtesting/src/engine.rs" LABELS=""
    export ROLLUP='[{"name":"TeamCity","conclusion":null},{"name":"build-test","conclusion":"SUCCESS"}]'
    export AUTOSPEC_PR_ADVISORY_CHECKS='^TeamCity$'
    run bash "$WRAPPER" --pr 15 --repo o/r --fenced-surfaces "$TMP/fenced.yml" --checks-timeout 1 --checks-poll 1
    [ "$status" -eq 0 ]
    grep -q "pr merge 15" "$GH_LOG"
}

@test "checks gate: a StatusContext state is honored like a conclusion" {
    export FILES="crates/backtesting/src/engine.rs" LABELS=""
    export ROLLUP='[{"context":"legacy/ci","state":"FAILURE"}]'
    run bash "$WRAPPER" --pr 16 --repo o/r --fenced-surfaces "$TMP/fenced.yml"
    [ "$status" -eq 1 ]
    grep -q "blocked checks_not_green" <<<"$output"
    ! grep -q "pr merge 16" "$GH_LOG"
}

@test "checks gate: unreadable rollup fails closed, NOT merged" {
    export FILES="crates/backtesting/src/engine.rs" LABELS="" ROLLUP_FAIL=1
    run bash "$WRAPPER" --pr 17 --repo o/r --fenced-surfaces "$TMP/fenced.yml" --checks-timeout 1 --checks-poll 1
    [ "$status" -eq 2 ]
    ! grep -q "pr merge 17" "$GH_LOG"
}

@test "checks gate: --no-require-checks restores the unguarded merge" {
    export FILES="crates/backtesting/src/engine.rs" LABELS=""
    export ROLLUP='[{"name":"build-test","conclusion":"FAILURE"}]'
    run bash "$WRAPPER" --pr 18 --repo o/r --fenced-surfaces "$TMP/fenced.yml" --no-require-checks
    [ "$status" -eq 0 ]
    grep -q "pr merge 18" "$GH_LOG"
}

@test "checks gate: an unnamed pending check still blocks" {
    # An entry with neither name nor context cannot be matched by the advisory
    # regex, so it must count toward pending rather than being filtered out.
    # Excluding it would let an unidentifiable in-flight check pass as green.
    export FILES="crates/backtesting/src/engine.rs" LABELS=""
    # Paired with a green named check so the two filters are distinguishable:
    # if the unnamed entry is wrongly filtered out, the rollup looks like a
    # single SUCCESS and merges. A lone unnamed entry cannot tell them apart --
    # it would refuse either way, via the empty-rollup path.
    export ROLLUP='[{"conclusion":null},{"name":"build-test","conclusion":"SUCCESS"}]'
    run bash "$WRAPPER" --pr 19 --repo o/r --fenced-surfaces "$TMP/fenced.yml" --checks-timeout 1 --checks-poll 1
    [ "$status" -eq 1 ]
    grep -q "blocked checks_not_green" <<<"$output"
    ! grep -q "pr merge 19" "$GH_LOG"
}

# ── Full-suite evidence gate (issue #3523) ──────────────────────────────────
# "The full suite passed, on the commit being merged" was prose-only. The
# writer records head_sha/command/status/recorded_at; the gate refuses a merge
# whose recorded evidence names a different commit, or a failing run. Silence
# (absent file) warns and merges; staleness always refuses.

RECORD="$REPO_ROOT/scripts/record-verify-evidence.sh"

write_evidence() {
    # $1 = path, $2 = head_sha, $3 = status
    jq -n --arg head_sha "$2" --argjson status "$3" \
        '{head_sha: $head_sha, command: "cargo test --workspace", status: $status, recorded_at: "2026-01-01T00:00:00Z"}' > "$1"
}

@test "evidence: a matching head_sha with status 0 merges" {
    export FILES="crates/backtesting/src/engine.rs" LABELS=""
    export HEAD_OID="abc123abc123abc123abc123abc123abc123abc1"
    write_evidence "$TMP/ev.json" "$HEAD_OID" 0
    run bash "$WRAPPER" --pr 30 --repo o/r --fenced-surfaces "$TMP/fenced.yml" --verify-evidence "$TMP/ev.json"
    [ "$status" -eq 0 ]
    grep -q "pr merge 30" "$GH_LOG"
}

@test "evidence: stale head_sha refuses, NOT merged" {
    export FILES="crates/backtesting/src/engine.rs" LABELS=""
    export HEAD_OID="abc123abc123abc123abc123abc123abc123abc1"
    write_evidence "$TMP/ev.json" "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef" 0
    run bash "$WRAPPER" --pr 31 --repo o/r --fenced-surfaces "$TMP/fenced.yml" --verify-evidence "$TMP/ev.json"
    [ "$status" -eq 1 ]
    grep -q "blocked verify_evidence_stale" <<<"$output"
    ! grep -q "pr merge 31" "$GH_LOG"
}

@test "evidence: non-zero recorded status refuses, NOT merged" {
    export FILES="crates/backtesting/src/engine.rs" LABELS=""
    export HEAD_OID="abc123abc123abc123abc123abc123abc123abc1"
    write_evidence "$TMP/ev.json" "$HEAD_OID" 1
    run bash "$WRAPPER" --pr 32 --repo o/r --fenced-surfaces "$TMP/fenced.yml" --verify-evidence "$TMP/ev.json"
    [ "$status" -eq 1 ]
    grep -q "blocked verify_evidence_failing" <<<"$output"
    ! grep -q "pr merge 32" "$GH_LOG"
}

@test "evidence: unparseable JSON exits 2 and never merges" {
    export FILES="crates/backtesting/src/engine.rs" LABELS=""
    printf 'this is { not json' > "$TMP/ev.json"
    run bash "$WRAPPER" --pr 33 --repo o/r --fenced-surfaces "$TMP/fenced.yml" --verify-evidence "$TMP/ev.json"
    [ "$status" -eq 2 ]
    ! grep -q "pr merge 33" "$GH_LOG"
}

@test "evidence: absent file warns verify-evidence-absent on stderr and merges" {
    export FILES="crates/backtesting/src/engine.rs" LABELS=""
    run --separate-stderr bash "$WRAPPER" --pr 34 --repo o/r --fenced-surfaces "$TMP/fenced.yml" --verify-evidence "$TMP/absent.json"
    [ "$status" -eq 0 ]
    grep -q "pr merge 34" "$GH_LOG"
    grep -q "verify-evidence-absent" <<<"$stderr"
}

@test "record-verify-evidence: writes the 4-key JSON at the current HEAD" {
    EVREPO="$TMP/evrepo"
    mkdir -p "$EVREPO"
    git -C "$EVREPO" init -q
    git -C "$EVREPO" -c user.email=t@t -c user.name=t commit -q --allow-empty -m init
    ( cd "$EVREPO" && bash "$RECORD" --pr 42 --command "cargo test --workspace" --status 0 )
    OUT="$EVREPO/.autospec/verify-evidence/42.json"
    [ -f "$OUT" ]
    [ "$(jq -r '.head_sha' "$OUT")" = "$(git -C "$EVREPO" rev-parse HEAD)" ]
    [ "$(jq -r '.command' "$OUT")" = "cargo test --workspace" ]
    [ "$(jq -r '.status' "$OUT")" = "0" ]
    [ -n "$(jq -r '.recorded_at' "$OUT")" ]
}

@test "record-verify-evidence: records a failing status as a JSON number" {
    EVREPO="$TMP/evrepo"
    mkdir -p "$EVREPO"
    git -C "$EVREPO" init -q
    git -C "$EVREPO" -c user.email=t@t -c user.name=t commit -q --allow-empty -m init
    ( cd "$EVREPO" && bash "$RECORD" --pr 43 --command "cargo test --workspace" --status 1 )
    OUT="$EVREPO/.autospec/verify-evidence/43.json"
    [ -f "$OUT" ]
    [ "$(jq -r '.status' "$OUT")" = "1" ]
}

@test "record-verify-evidence: missing or non-integer arguments -> exit 2" {
    # Argument validation fires before any git call or write, so these are
    # safe to run from the test's own cwd.
    run bash "$RECORD"
    [ "$status" -eq 2 ]
    run bash "$RECORD" --pr notanumber --command c --status 0
    [ "$status" -eq 2 ]
    run bash "$RECORD" --pr 44 --command c --status noexit
    [ "$status" -eq 2 ]
}

# ── Local buildability gate (issue #4108) ───────────────────────────────────
# The gate builds the PR's exact head commit and reads the EXIT STATUS —
# not test-line output. Fail-closed on a failed build; warn-skip only when
# no local build of the head is possible. The cargo stub shadows the real
# cargo (PATH order) and exits with $CARGO_RC.

install_cargo_stub() {
    cat > "$TMP/bin/cargo" <<'CARGO'
#!/usr/bin/env bash
printf 'cargo %s\n' "$*" >> "${CARGO_LOG:?}"
if [ "$1" = "test" ]; then exit "${CARGO_TEST_RC:-0}"; fi
exit "${CARGO_RC:-0}"
CARGO
    chmod +x "$TMP/bin/cargo"
    CARGO_LOG="$TMP/cargo.log"; export CARGO_LOG
    : > "$CARGO_LOG"
}

make_build_repo() {
    # $1 = path. A one-commit git repo with a Cargo.toml so the gate treats
    # it as a buildable Rust workspace.
    local _bp="$1"
    mkdir -p "$_bp/src"
    printf '[package]\nname = "fixture"\nversion = "0.1.0"\nedition = "2021"\n' > "$_bp/Cargo.toml"
    printf 'pub fn f() -> i32 { 0 }\n' > "$_bp/src/lib.rs"
    git -C "$_bp" init -q
    git -C "$_bp" add -A
    git -C "$_bp" -c user.email=t@t -c user.name=t commit -q -m fixture
}

@test "local build: head commit builds -> merges" {
    export FILES="crates/backtesting/src/engine.rs" LABELS=""
    install_cargo_stub
    make_build_repo "$TMP/brepo"
    export HEAD_OID="$(git -C "$TMP/brepo" rev-parse HEAD)"
    cd "$TMP/brepo"
    run bash "$WRAPPER" --pr 50 --repo o/r --fenced-surfaces "$TMP/fenced.yml"
    [ "$status" -eq 0 ]
    grep -q "local build of head ${HEAD_OID:0:12} ok" <<<"$output"
    grep -q "cargo build --workspace --all-targets" "$CARGO_LOG"
    grep -q "pr merge 50" "$GH_LOG"
}

@test "local build: head commit build fails -> blocked, NOT merged" {
    export FILES="crates/backtesting/src/engine.rs" LABELS=""
    install_cargo_stub
    make_build_repo "$TMP/brepo"
    export HEAD_OID="$(git -C "$TMP/brepo" rev-parse HEAD)" CARGO_RC=101
    cd "$TMP/brepo"
    run bash "$WRAPPER" --pr 51 --repo o/r --fenced-surfaces "$TMP/fenced.yml"
    [ "$status" -eq 1 ]
    grep -q "local build of head ${HEAD_OID:0:12} failed (exit status 101)" <<<"$output"
    grep -q "blocked local_build_failed" <<<"$output"
    ! grep -q "pr merge 51" "$GH_LOG"
}

@test "local build: a failing build blocks even when CI reports green" {
    # The exit status is read, not the CI verdict: green rollup, dead build.
    export FILES="crates/backtesting/src/engine.rs" LABELS=""
    export ROLLUP='[{"name":"build-test","conclusion":"SUCCESS"}]'
    install_cargo_stub
    make_build_repo "$TMP/brepo"
    export HEAD_OID="$(git -C "$TMP/brepo" rev-parse HEAD)" CARGO_RC=101
    cd "$TMP/brepo"
    run bash "$WRAPPER" --pr 52 --repo o/r --fenced-surfaces "$TMP/fenced.yml"
    [ "$status" -eq 1 ]
    grep -q "blocked local_build_failed" <<<"$output"
    ! grep -q "pr merge 52" "$GH_LOG"
}

@test "local build: --no-require-local-build skips a failing build" {
    export FILES="crates/backtesting/src/engine.rs" LABELS=""
    install_cargo_stub
    make_build_repo "$TMP/brepo"
    export HEAD_OID="$(git -C "$TMP/brepo" rev-parse HEAD)" CARGO_RC=101
    cd "$TMP/brepo"
    run bash "$WRAPPER" --pr 53 --repo o/r --fenced-surfaces "$TMP/fenced.yml" --no-require-local-build
    [ "$status" -eq 0 ]
    grep -q "pr merge 53" "$GH_LOG"
    ! grep -q "cargo" "$CARGO_LOG"
}

@test "local build: head commit not present locally -> warn-skip, still merges" {
    export FILES="crates/backtesting/src/engine.rs" LABELS=""
    install_cargo_stub
    make_build_repo "$TMP/brepo"
    export HEAD_OID="deadbeefdeadbeefdeadbeefdeadbeefdeadbeef" CARGO_RC=101
    cd "$TMP/brepo"
    run bash "$WRAPPER" --pr 54 --repo o/r --fenced-surfaces "$TMP/fenced.yml"
    [ "$status" -eq 0 ]
    grep -q "pr merge 54" "$GH_LOG"
    ! grep -q "cargo" "$CARGO_LOG"
}

@test "local build: cwd without Cargo.toml -> warn-skip, still merges" {
    export FILES="crates/backtesting/src/engine.rs" LABELS=""
    install_cargo_stub
    mkdir -p "$TMP/plain"
    export CARGO_RC=101
    cd "$TMP/plain"
    run bash "$WRAPPER" --pr 55 --repo o/r --fenced-surfaces "$TMP/fenced.yml"
    [ "$status" -eq 0 ]
    grep -q "pr merge 55" "$GH_LOG"
    ! grep -q "cargo" "$CARGO_LOG"
}

@test "local build: --build-dir at a non-worktree is an operator error (exit 2)" {
    export FILES="crates/backtesting/src/engine.rs" LABELS=""
    install_cargo_stub
    mkdir -p "$TMP/plain"
    printf '[package]\nname = "x"\n' > "$TMP/plain/Cargo.toml"
    run bash "$WRAPPER" --pr 56 --repo o/r --fenced-surfaces "$TMP/fenced.yml" --build-dir "$TMP/plain"
    [ "$status" -eq 2 ]
    ! grep -q "pr merge 56" "$GH_LOG"
}

@test "local build: --build-dir missing the PR head is an operator error (exit 2)" {
    export FILES="crates/backtesting/src/engine.rs" LABELS=""
    install_cargo_stub
    make_build_repo "$TMP/brepo"
    export HEAD_OID="deadbeefdeadbeefdeadbeefdeadbeefdeadbeef"
    run bash "$WRAPPER" --pr 57 --repo o/r --fenced-surfaces "$TMP/fenced.yml" --build-dir "$TMP/brepo"
    [ "$status" -eq 2 ]
    ! grep -q "pr merge 57" "$GH_LOG"
}

@test "local build: head behind HEAD builds in a detached worktree, then cleans up" {
    export FILES="crates/backtesting/src/engine.rs" LABELS=""
    install_cargo_stub
    make_build_repo "$TMP/brepo"
    git -C "$TMP/brepo" -c user.email=t@t -c user.name=t commit -q --allow-empty -m second
    export HEAD_OID="$(git -C "$TMP/brepo" rev-parse HEAD~1)"
    cd "$TMP/brepo"
    run bash "$WRAPPER" --pr 58 --repo o/r --fenced-surfaces "$TMP/fenced.yml"
    [ "$status" -eq 0 ]
    grep -q "local build of head ${HEAD_OID:0:12} ok" <<<"$output"
    grep -q "cargo build --workspace --all-targets" "$CARGO_LOG"
    grep -q "pr merge 58" "$GH_LOG"
    # The throwaway worktree must not leak.
    [ "$(git -C "$TMP/brepo" worktree list | wc -l)" -eq 1 ]
}

# ── Fail-closed local build for Rust repos (cwd-independence) ───────────────
# A merge invoked from a cwd that is not the target's checkout used to
# warn-skip the build AND the shell-ratchet test, so a red main slipped in.
# When the PR head carries a Cargo.toml, a skip is now an exit-2 refusal.

@test "local build: Rust repo + cwd without Cargo.toml -> refuses (exit 2), NOT merged" {
    export FILES="crates/backtesting/src/engine.rs" LABELS="" REPO_HAS_CARGO=1
    install_cargo_stub
    mkdir -p "$TMP/plain"
    cd "$TMP/plain"
    run bash "$WRAPPER" --pr 60 --repo o/r --fenced-surfaces "$TMP/fenced.yml"
    [ "$status" -eq 2 ]
    grep -q "local build cannot run" <<<"$output"
    ! grep -q "pr merge 60" "$GH_LOG"
}

@test "local build: Rust repo + head not present locally -> refuses (exit 2)" {
    export FILES="crates/backtesting/src/engine.rs" LABELS="" REPO_HAS_CARGO=1
    install_cargo_stub
    make_build_repo "$TMP/brepo"
    export HEAD_OID="deadbeefdeadbeefdeadbeefdeadbeefdeadbeef"
    cd "$TMP/brepo"
    run bash "$WRAPPER" --pr 61 --repo o/r --fenced-surfaces "$TMP/fenced.yml"
    [ "$status" -eq 2 ]
    ! grep -q "pr merge 61" "$GH_LOG"
}

@test "local build: Rust repo + --no-require-local-build is the explicit opt-out" {
    export FILES="crates/backtesting/src/engine.rs" LABELS="" REPO_HAS_CARGO=1
    install_cargo_stub
    mkdir -p "$TMP/plain"
    cd "$TMP/plain"
    run bash "$WRAPPER" --pr 62 --repo o/r --fenced-surfaces "$TMP/fenced.yml" --no-require-local-build
    [ "$status" -eq 0 ]
    grep -q "pr merge 62" "$GH_LOG"
}

@test "ratchet: head with the shell-ratchet test runs it after the build" {
    export FILES="crates/backtesting/src/engine.rs" LABELS=""
    install_cargo_stub
    make_build_repo "$TMP/brepo"
    mkdir -p "$TMP/brepo/crates/autospec-core/tests"
    : > "$TMP/brepo/crates/autospec-core/tests/shell_ratchet_allowlist.rs"
    git -C "$TMP/brepo" add -A
    git -C "$TMP/brepo" -c user.email=t@t -c user.name=t commit -q -m ratchet
    export HEAD_OID="$(git -C "$TMP/brepo" rev-parse HEAD)"
    cd "$TMP/brepo"
    run bash "$WRAPPER" --pr 63 --repo o/r --fenced-surfaces "$TMP/fenced.yml"
    [ "$status" -eq 0 ]
    grep -q "cargo test -p autospec-core --test shell_ratchet_allowlist" "$CARGO_LOG"
    grep -q "pr merge 63" "$GH_LOG"
}

@test "ratchet: a red shell-ratchet test blocks the merge" {
    export FILES="crates/backtesting/src/engine.rs" LABELS=""
    install_cargo_stub
    make_build_repo "$TMP/brepo"
    mkdir -p "$TMP/brepo/crates/autospec-core/tests"
    : > "$TMP/brepo/crates/autospec-core/tests/shell_ratchet_allowlist.rs"
    git -C "$TMP/brepo" add -A
    git -C "$TMP/brepo" -c user.email=t@t -c user.name=t commit -q -m ratchet
    export HEAD_OID="$(git -C "$TMP/brepo" rev-parse HEAD)" CARGO_TEST_RC=101
    cd "$TMP/brepo"
    run bash "$WRAPPER" --pr 64 --repo o/r --fenced-surfaces "$TMP/fenced.yml"
    [ "$status" -eq 1 ]
    grep -q "blocked local_build_failed" <<<"$output"
    ! grep -q "pr merge 64" "$GH_LOG"
}

@test "local build: Cargo.toml probe fails with a non-404 error -> refuses (exit 2), NOT merged" {
    export FILES="crates/backtesting/src/engine.rs" LABELS="" REPO_HAS_CARGO=err
    install_cargo_stub
    mkdir -p "$TMP/plain"
    cd "$TMP/plain"
    run bash "$WRAPPER" --pr 65 --repo o/r --fenced-surfaces "$TMP/fenced.yml"
    [ "$status" -eq 2 ]
    ! grep -q "pr merge 65" "$GH_LOG"
}

@test "local build: Cargo.toml probe 404 -> non-Rust, warn-skip, still merges" {
    export FILES="crates/backtesting/src/engine.rs" LABELS="" REPO_HAS_CARGO=0
    install_cargo_stub
    mkdir -p "$TMP/plain"
    cd "$TMP/plain"
    run bash "$WRAPPER" --pr 66 --repo o/r --fenced-surfaces "$TMP/fenced.yml"
    [ "$status" -eq 0 ]
    grep -q "local-build-skipped" <<<"$output"
    grep -q "pr merge 66" "$GH_LOG"
}

@test "ratchet: head without the shell-ratchet test runs only the build" {
    export FILES="crates/backtesting/src/engine.rs" LABELS=""
    install_cargo_stub
    make_build_repo "$TMP/brepo"
    export HEAD_OID="$(git -C "$TMP/brepo" rev-parse HEAD)"
    cd "$TMP/brepo"
    run bash "$WRAPPER" --pr 67 --repo o/r --fenced-surfaces "$TMP/fenced.yml"
    [ "$status" -eq 0 ]
    grep -q "cargo build --workspace --all-targets" "$CARGO_LOG"
    ! grep -q "cargo test" "$CARGO_LOG"
}

@test "local build: the refusal comment names both the build and the ratchet test" {
    export FILES="crates/backtesting/src/engine.rs" LABELS=""
    install_cargo_stub
    make_build_repo "$TMP/brepo"
    export HEAD_OID="$(git -C "$TMP/brepo" rev-parse HEAD)" CARGO_RC=101
    cd "$TMP/brepo"
    run bash "$WRAPPER" --pr 68 --repo o/r --fenced-surfaces "$TMP/fenced.yml"
    [ "$status" -eq 1 ]
    grep -q "shell_ratchet_allowlist" "$GH_LOG"
}
