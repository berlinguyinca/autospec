#!/usr/bin/env bash
# scripts/stack-guard.sh — per-layer size + linearity gate for always-stacked PRs.
#
# The PR size cap is enforced on a SINGLE stack layer (the base...head delta) rather
# than the whole accumulated diff, so a large change can ship as a chain of small PRs,
# each within the cap. It also validates the stack is linear: a PR's base must be the
# default branch or the head branch of another open PR (no orphan target branches).
#
# Advisory by default (INFO findings, exit 0). Under AUTOSPEC_PR_SIZE_STRICT=1 the
# findings are blocking (ERROR, exit 1). The size cap is reused from
# scripts/lint-implementation.sh via its --diff-file mode — a single source of truth,
# so this gate never drifts from the pre-commit / PR linter's PR_SIZE rule.
#
# Usage:
#   scripts/stack-guard.sh --pr N [--repo OWNER/NAME]
#   scripts/stack-guard.sh --base <ref> --head <ref> [--default-branch BR]
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
LINT_IMPL="${SCRIPT_DIR}/lint-implementation.sh"

PR=""
BASE=""
HEAD_REF=""
REPO=""
DEFAULT_BRANCH="${AUTOSPEC_STACK_DEFAULT_BRANCH:-}"
ASSUME_LINEAR=0
OPEN_HEADS_CMD="${AUTOSPEC_OPEN_HEADS_CMD:-}"
STRICT="${AUTOSPEC_PR_SIZE_STRICT:-0}"

usage() {
    cat <<'EOF'
Usage: scripts/stack-guard.sh [options]

Gate one stack layer: enforce the PR size cap on the base...head delta and validate
the base is linear (the default branch or an open PR's head branch). Advisory by
default; blocking under AUTOSPEC_PR_SIZE_STRICT=1.

Options:
  --pr N             Gate PR N (base/head resolved via gh)
  --base REF         Base ref (branch or commit)
  --head REF         Head ref (branch or commit)
  --repo OWNER/NAME  Repo for gh queries (default: current repo)
  --default-branch B Default branch name (default: gh repo view, else main)
  --assume-linear    Skip the open-PR linearity check (base just needs to resolve)
  --open-heads-cmd C Command printing open PR head branches, one per line. Used
                     instead of gh and the REST API; its exit status decides
                     whether the linearity check ran. The repo slug is exported
                     as AUTOSPEC_OPEN_HEADS_REPO (#4724).
  -h, --help         Show this help

Environment:
  AUTOSPEC_PR_SIZE_STRICT=1      Make findings blocking instead of advisory
  AUTOSPEC_STACK_DEFAULT_BRANCH  Default branch name
  AUTOSPEC_OPEN_HEADS_CMD   Same as --open-heads-cmd
EOF
}

die() { printf 'stack-guard: %s\n' "$*" >&2; exit 2; }

while [ $# -gt 0 ]; do
    case "$1" in
        --pr) [ $# -ge 2 ] || die "--pr requires an argument"; PR="$2"; shift 2 ;;
        --base) [ $# -ge 2 ] || die "--base requires an argument"; BASE="$2"; shift 2 ;;
        --head) [ $# -ge 2 ] || die "--head requires an argument"; HEAD_REF="$2"; shift 2 ;;
        --repo) [ $# -ge 2 ] || die "--repo requires an argument"; REPO="$2"; shift 2 ;;
        --default-branch) [ $# -ge 2 ] || die "--default-branch requires an argument"; DEFAULT_BRANCH="$2"; shift 2 ;;
        --assume-linear) ASSUME_LINEAR=1; shift ;;
        --open-heads-cmd) [ $# -ge 2 ] || die "--open-heads-cmd requires an argument"; OPEN_HEADS_CMD="$2"; shift 2 ;;
        -h|--help) usage; exit 0 ;;
        *) usage >&2; die "unknown argument: $1" ;;
    esac
done

gh_cmd() { if [ -n "$REPO" ]; then gh --repo "$REPO" "$@"; else gh "$@"; fi; }

# Resolve the repo slug for the REST API, from --repo or the git remote.
repo_slug() {
    if [ -n "$REPO" ]; then printf '%s\n' "$REPO"; return 0; fi
    git config --get remote.origin.url 2>/dev/null \
        | sed -n 's#^.*github\.com[:/]\(.*/[^/.]*\)\(\.git\)$#\1#p; s#^.*github\.com[:/]\(.*/[^/.]*\)$#\1#p'
}

# List the head branches of open PRs. Prints the branches on success and
# returns 0; on failure it prints nothing and returns non-zero, so a caller can
# tell "no open PRs" from "could not ask". That distinction is the point of
# #4724: reading a failed query as an empty list reported every stacked PR as
# non-linear, and at AUTOSPEC_PR_SIZE_STRICT=0 that is a green check asserting
# nothing.
#
# Order of preference: an explicit --open-heads-cmd, then gh when it actually
# answers, then the REST API through curl+jq -- both of which are in the
# Woodpecker CI image and gh is not. The query is unauthenticated, so a repo
# over the anonymous rate limit reports unverified rather than failing the build.
#
# `command -v gh` alone is not enough to prefer gh: a gh that exists but cannot
# authenticate answers the probe and then fails the real query, and treating
# that failure as "no open PRs" is the exact bug this closes. gh is therefore
# used only when its query itself succeeds.
open_pr_heads() {
    local slug heads
    if [ -n "$OPEN_HEADS_CMD" ]; then
        # A caller that already has GitHub access passes the whole command (#4724
        # option 3), with the repo slug exported as AUTOSPEC_OPEN_HEADS_REPO so a
        # command needing the owner/name can reach it. Its exit status is the
        # verdict, unmodified.
        AUTOSPEC_OPEN_HEADS_REPO="$(repo_slug)" bash -c "$OPEN_HEADS_CMD"
        return $?
    fi
    if command -v gh >/dev/null 2>&1; then
        if heads="$(gh_cmd pr list --state open --limit 200 --json headRefName \
            --jq '.[].headRefName' 2>/dev/null)"; then
            printf '%s\n' "$heads"
            return 0
        fi
    fi
    command -v curl >/dev/null 2>&1 && command -v jq >/dev/null 2>&1 || return 1
    slug="$(repo_slug)"
    [ -n "$slug" ] || return 1
    curl -fsS --max-time 15 \
        -H 'Accept: application/vnd.github+json' \
        "https://api.github.com/repos/${slug}/pulls?state=open&per_page=200" 2>/dev/null \
        | jq -r '.[].head.ref' 2>/dev/null
}

# Resolve base/head from the PR number when not supplied directly.
if [ -n "$PR" ]; then
    [ -n "$BASE" ] || BASE="$(gh_cmd pr view "$PR" --json baseRefName --jq .baseRefName)"
    [ -n "$HEAD_REF" ] || HEAD_REF="$(gh_cmd pr view "$PR" --json headRefName --jq .headRefName)"
fi
[ -n "$BASE" ] && [ -n "$HEAD_REF" ] || die "need --pr N or both --base and --head"

# Default branch: explicit flag > env > gh > main.
if [ -z "$DEFAULT_BRANCH" ]; then
    DEFAULT_BRANCH="$(gh_cmd repo view --json defaultBranchRef --jq .defaultBranchRef.name 2>/dev/null || true)"
    [ -n "$DEFAULT_BRANCH" ] || DEFAULT_BRANCH="main"
fi
base_name="${BASE#origin/}"

TMP_DIFF="$(mktemp -t stack-guard-diff.XXXXXX)"
trap 'rm -f "$TMP_DIFF"' EXIT

# Per-layer delta = merge-base(base,head)..head: what this layer adds on top of base.
if ! git diff "${BASE}...${HEAD_REF}" > "$TMP_DIFF" 2>/dev/null; then
    git diff "origin/${BASE}...${HEAD_REF}" > "$TMP_DIFF" 2>/dev/null \
        || die "cannot compute diff for ${BASE}...${HEAD_REF}"
fi

# ── Per-layer size: reuse lint-implementation.sh's PR_SIZE detector ──────────
pr_size_line="$(AUTOSPEC_PR_SIZE_STRICT="$STRICT" bash "$LINT_IMPL" --diff-file "$TMP_DIFF" 2>/dev/null \
    | grep -E '^(INFO|ERROR):PR_SIZE' | head -1 || true)"
pr_size_blocking=0
case "$pr_size_line" in ERROR:*) pr_size_blocking=1 ;; esac

# ── Linearity: base must be the default branch or an open PR's head branch ───
linear=1
linear_reason="base ${base_name} == default branch ${DEFAULT_BRANCH}"
linear_unverified=0
if [ "$ASSUME_LINEAR" -ne 1 ] && [ "$base_name" != "$DEFAULT_BRANCH" ]; then
    # A non-zero exit means the query failed, which is NOT the same as an empty
    # answer. Collapsing the two is what made this gate inert on Woodpecker.
    # `linear` starts at 1 (the default-branch case already settled); reaching
    # here means it is unproven, so it is cleared before the search.
    linear=0
    if heads="$(open_pr_heads)"; then
        while IFS= read -r h; do
            if [ "$h" = "$base_name" ]; then
                linear=1
                linear_reason="base ${base_name} is the head of an open PR"
                break
            fi
        done <<< "$heads"
        if [ "$linear" -eq 0 ]; then
            linear_reason="base ${base_name} is not ${DEFAULT_BRANCH} and not an open PR head"
        fi
    else
        # Could not determine the open-PR list: say so rather than assert a
        # verdict the check had no data to support.
        linear=1
        linear_unverified=1
        linear_reason="base ${base_name} != ${DEFAULT_BRANCH}, open-PR list unavailable (no gh, no curl/jq, or the API call failed)"
    fi
fi

# ── Emit findings ─────────────────────────────────────────────────────────────
blocking=0
if [ -n "$pr_size_line" ]; then
    printf '%s\n' "$pr_size_line"
    [ "$pr_size_blocking" -eq 1 ] && blocking=1
else
    printf 'INFO:PR_SIZE:-:-: per-layer (base...head) under cap\n'
fi
if [ "$linear_unverified" -eq 1 ]; then
    # A distinct token so CI and a reader can tell "not checked" from "checked
    # and clean". Advisory, never blocking: an unavailable API is not a defect
    # in the stack.
    printf 'INFO:STACK_BASE_UNVERIFIED:-:-: %s\n' "$linear_reason"
elif [ "$linear" -eq 1 ]; then
    printf 'INFO:STACK_BASE:-:-: linear: %s\n' "$linear_reason"
else
    if [ "$STRICT" = "1" ]; then
        printf 'ERROR:STACK_BASE:-:-: base %s is not %s and not an open PR head; the stack must be linear\n' \
            "$base_name" "$DEFAULT_BRANCH"
        blocking=1
    else
        printf 'INFO:STACK_BASE:-:-: base %s is not %s and not an open PR head; the stack must be linear (advisory)\n' \
            "$base_name" "$DEFAULT_BRANCH"
    fi
fi

if [ "$blocking" -eq 1 ]; then
    printf 'stack-guard: FAIL\n'
    exit 1
fi
printf 'stack-guard: OK\n'
exit 0
