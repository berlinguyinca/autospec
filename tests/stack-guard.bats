#!/usr/bin/env bats
# tests/stack-guard.bats — tests for scripts/stack-guard.sh (per-layer size + linearity gate).

setup() {
    REPO_ROOT="$(cd "$BATS_TEST_DIRNAME/.." && pwd)"
    GUARD="$REPO_ROOT/scripts/stack-guard.sh"
    WORK="$(mktemp -d -t stack-guard-test.XXXXXX)"
    REPO="$WORK/repo"
    BIN="$WORK/bin"
    mkdir -p "$BIN"
    git init -q -b main "$REPO"
    git -C "$REPO" config user.email t@t
    git -C "$REPO" config user.name t
    ( cd "$REPO" && echo seed > README.md && git add . && git commit -qm seed )
}

teardown() {
    [ -d "${WORK:-}" ] && rm -rf "$WORK"
}

# commit_on <branch> <file> <content> — create <branch> off the current branch, add <file>, commit.
commit_on() {
    local branch="$1" file="$2" content="$3"
    ( cd "$REPO" && git checkout -qb "$branch" && printf '%s\n' "$content" > "$file" && git add . && git commit -qm "$branch" )
}

# over_cap_file — in $REPO, write a file with 401 lines (over the 400-line cap) and commit it.
over_cap_file() {
    ( cd "$REPO" && for i in $(seq 1 401); do echo "line $i padding padding padding padding"; done > big.txt && git add . && git commit -qm overcap )
}

# stub_gh <branch> — fake gh on $BIN that reports <branch> as an open PR head.
stub_gh() {
    local out="$1"
    {
        printf '#!/usr/bin/env bash\n'
        printf 'if [ "$1" = "pr" ] && [ "$2" = "list" ]; then\n'
        printf '  printf "%%s\\n" %s\n' "'$out'"
        printf '  exit 0\n'
        printf 'fi\n'
        printf 'exit 0\n'
    } > "$BIN/gh"
    chmod +x "$BIN/gh"
}

# gh_no_prs — fake gh that WORKS and reports no open PRs. A successful empty
# answer is a fact about the stack: the base really is an orphan.
# (Distinct from no_gh_at_all, which removes gh and must not be read this way.)
gh_no_prs() {
    {
        printf '#!/usr/bin/env bash\n'
        printf 'if [ "$1" = "pr" ] && [ "$2" = "list" ]; then exit 0; fi\n'
        printf 'exit 0\n'
    } > "$BIN/gh"
    chmod +x "$BIN/gh"
}

# no_gh_at_all — remove gh from PATH entirely, the Woodpecker CI image shape (#4724).
# no_gh_at_all — put NO gh on PATH, the Woodpecker CI image shape (#4724).
#
# `rm $BIN/gh` is not enough: a developer machine has a real gh at
# /opt/homebrew/bin/gh or /usr/local/bin/gh, and PATH still resolves it, so the
# guard would take the gh branch and the test would pass for the wrong reason.
# A `gh` that fails to execute stands in for absence, which is what the CI image
# really looks like to `command -v` plus a failed call.
no_gh_at_all() {
    printf '#!/usr/bin/env bash\nexit 127\n' > "$BIN/gh"
    chmod -x "$BIN/gh"
}

# no_gh — alias kept for the pre-#4724 tests, which use it to mean "the open-PR
# query returns nothing". Those tests assert the verified non-linear finding, so
# they need a gh that answers, not one that is missing.
no_gh() { gh_no_prs; }

# stub_open_heads <branches...> — fake curl serving the open-PR list from the GitHub
# REST API, the seam stack-guard.sh uses when gh is absent (#4724). The payload
# mirrors the real response shape: an array of objects with a nested head.ref,
# not a bare list of strings.
stub_open_heads() {
    local payload="[" first=1 branch
    for branch in "$@"; do
        [ "$first" -eq 1 ] || payload+=$','
        payload+="{\"head\":{\"ref\":\"${branch}\"}}"
        first=0
    done
    payload+=']'
    # Written with a heredoc, not nested printf: the payload carries double
    # quotes and a printf format string would eat them.
    cat > "$BIN/curl" <<CURL
#!/usr/bin/env bash
for a in "\$@"; do
  case "\$a" in
    *pulls*) cat <<'JSON'
${payload}
JSON
exit 0 ;;
  esac
done
exit 1
CURL
    chmod +x "$BIN/curl"
}

# run_guard <guard-args...> — run the guard in $REPO with the stubbed PATH, advisory mode.
run_guard() { ( cd "$REPO" && PATH="$BIN:$PATH" bash "$GUARD" --default-branch main "$@" ); }

# run_guard_strict <guard-args...> — same, but with AUTOSPEC_PR_SIZE_STRICT=1.
run_guard_strict() { ( cd "$REPO" && PATH="$BIN:$PATH" AUTOSPEC_PR_SIZE_STRICT=1 bash "$GUARD" --default-branch main "$@" ); }

# ── Syntax / invocation ───────────────────────────────────────────────────────

@test "stack-guard.sh: bash -n syntax check" {
    run bash -n "$GUARD"
    [ "$status" -eq 0 ]
}

@test "stack-guard.sh: --help exits 0" {
    run bash "$GUARD" --help
    [ "$status" -eq 0 ]
    [[ "$output" == *"Usage: scripts/stack-guard.sh"* ]]
}

@test "stack-guard.sh: missing base/head exits 2" {
    no_gh
    run run_guard
    [ "$status" -eq 2 ]
    [[ "$output" == *"need --pr N or both --base and --head"* ]]
}

# ── Per-layer size ────────────────────────────────────────────────────────────

@test "small layer under cap is OK (advisory)" {
    no_gh
    commit_on small note.txt "one"
    run run_guard --base main --head small
    [ "$status" -eq 0 ]
    [[ "$output" == *"per-layer (base...head) under cap"* ]]
    [[ "$output" == *"linear: base main == default branch main"* ]]
}

@test "over-cap layer is advisory by default (INFO, exit 0)" {
    no_gh
    commit_on big big.txt x
    over_cap_file
    run run_guard --base main --head big
    [ "$status" -eq 0 ]
    [[ "$output" == *"INFO:PR_SIZE"* ]]
    [[ "$output" == *"changed_lines="* ]]
    [[ "$output" == *"advisory=1"* ]]
}

@test "over-cap layer is blocking under strict (ERROR, exit 1)" {
    no_gh
    commit_on big big.txt x
    over_cap_file
    run run_guard_strict --base main --head big
    [ "$status" -eq 1 ]
    [[ "$output" == *"ERROR:PR_SIZE"* ]]
    [[ "$output" == *"stack-guard: FAIL"* ]]
}

# ── Linearity ─────────────────────────────────────────────────────────────────

@test "orphan base with no open PRs is non-linear (advisory INFO, exit 0)" {
    no_gh
    commit_on orphan o.txt "x"
    commit_on child c.txt "y"
    run run_guard --base orphan --head child
    [ "$status" -eq 0 ]
    [[ "$output" == *"base orphan is not main and not an open PR head"* ]]
    [[ "$output" == *"(advisory)"* ]]
}

@test "orphan base with no open PRs is blocking under strict (ERROR, exit 1)" {
    no_gh
    commit_on orphan o.txt "x"
    commit_on child c.txt "y"
    run run_guard_strict --base orphan --head child
    [ "$status" -eq 1 ]
    [[ "$output" == *"ERROR:STACK_BASE"* ]]
    [[ "$output" == *"stack-guard: FAIL"* ]]
}

@test "base that is an open PR head is linear" {
    commit_on orphan o.txt "x"
    commit_on child c.txt "y"
    stub_gh "orphan"
    run run_guard --base orphan --head child
    [ "$status" -eq 0 ]
    [[ "$output" == *"base orphan is the head of an open PR"* ]]
}

@test "--assume-linear skips the open-PR check for a non-default base" {
    no_gh
    commit_on orphan o.txt "x"
    commit_on child c.txt "y"
    run run_guard --base orphan --head child --assume-linear
    [ "$status" -eq 0 ]
    [[ "$output" == *"linear"* ]]
}

@test "stack-guard: an absent gh never reports a stack non-linear (#4724)" {
    # The Woodpecker image has no gh. Before #4724 the linearity half read an
    # empty open-head list and reported EVERY non-default base as non-linear —
    # a green advisory asserting nothing, the bad shape. It must now say it could
    # not verify, and must not be confused with a verified non-linear stack.
    no_gh_at_all
    commit_on orphan o.txt "x"
    commit_on child c.txt "y"
    run run_guard --base orphan --head child
    [ "$status" -eq 0 ]
    [[ "$output" == *"STACK_BASE_UNVERIFIED"* ]]
    # A verified non-linear finding must NOT be emitted when the check could not run.
    [[ "$output" != *"is not main and not an open PR head"* ]]
}

@test "stack-guard: the curl+jq seam finds an open PR head when gh is absent (#4724)" {
    # Option 2 from the issue: query the REST API directly. curl and jq are in the
    # image; gh is not.
    no_gh_at_all
    stub_open_heads orphan other-branch
    git -C "$REPO" remote add origin https://github.com/berlinguyinca/autospec.git
    commit_on orphan o.txt "x"
    commit_on child c.txt "y"
    # A real gh on the developer's PATH answers `gh pr list` successfully and
    # would mask the seam under test, so the seam is selected explicitly.
    run run_guard --base orphan --head child --open-heads-cmd "curl -fsS https://api.github.com/repos/$AUTOSPEC_OPEN_HEADS_REPO/pulls | jq -r '.[].head.ref'"
    [ "$status" -eq 0 ]
    [[ "$output" == *"base orphan is the head of an open PR"* ]]
}

@test "stack-guard: an unreachable API is unverified, not non-linear (#4724)" {
    # A failed query must not be read as "no open PRs". Distinguishing the two is
    # the whole point: one is a fact about the stack, the other is a fact about
    # the network.
    no_gh_at_all
    printf '#!/usr/bin/env bash\nexit 7\n' > "$BIN/curl"
    chmod +x "$BIN/curl"
    commit_on orphan o.txt "x"
    commit_on child c.txt "y"
    run run_guard --base orphan --head child
    [ "$status" -eq 0 ]
    [[ "$output" == *"STACK_BASE_UNVERIFIED"* ]]
    [[ "$output" != *"is not main and not an open PR head"* ]]
}

@test "stack-guard: a verified empty open-PR list is still non-linear (#4724)" {
    # The converse guard: a query that SUCCEEDS and returns nothing really does
    # mean the base is an orphan, so the finding must still fire.
    no_gh_at_all
    stub_open_heads
    git -C "$REPO" remote add origin https://github.com/berlinguyinca/autospec.git
    commit_on orphan o.txt "x"
    commit_on child c.txt "y"
    run run_guard --base orphan --head child --open-heads-cmd "curl -fsS https://api.github.com/repos/$AUTOSPEC_OPEN_HEADS_REPO/pulls | jq -r '.[].head.ref'"
    [ "$status" -eq 0 ]
    [[ "$output" == *"is not main and not an open PR head"* ]]
    [[ "$output" != *"STACK_BASE_UNVERIFIED"* ]]
}
