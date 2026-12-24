#!/usr/bin/env bash
# scripts/autospec-write-run-summary.sh
#
# Phase 6 canonical run-summary writer. Assembles the run state into
# .autospec/run-summary.md per the schema documented in
# skills/autospec/SKILL.md §Phase 6, and writes it atomically via .tmp + mv.
#
# Schema:
#   # autospec run summary — <ISO-8601 UTC timestamp>
#
#   - HEAD SHA: <sha>
#   - Branch: <branch>
#   - Total PRs merged: N
#   - Issues closed: M
#   - Elapsed: HH:MM
#
#   ## PRs merged
#   - #1234 fix: ...
#
#   ## Issues closed
#   - #1230 ...
#
#   ## Failures
#   (empty or list)
#
#   ## Archived
#   (empty or list)
#
#   ## Done challenge
#   <content from --done-challenge-file, or conservative fallback>
#
#   ## Next steps
#   <content from --next-steps-file, or "- (none — converged)" fallback>
#
# Inputs are passed as flags. All flags optional except --output; missing
# flags resolve to safe defaults so the harvest contract still produces a
# schema-valid file (## Next steps section is always present).
#
# Exit codes: 0 success; 1 invocation error; 2 write failure.

set -eu

usage() {
    cat <<'EOF'
Usage: autospec-write-run-summary.sh [options]

Options:
  --repo <slug>             owner/name repo slug (defaults: "")
  --prs <file|csv>          file with one PR per line OR comma-separated list
  --issues <file|csv>       file with one issue per line OR comma-separated list
  --failures <file|csv>     file with failures OR comma-separated list
  --archived <file|csv>     file with archived items OR comma-separated list
  --done-challenge-file <file>
                            file with markdown for the ## Done challenge section
  --elapsed <HH:MM>         elapsed wall-clock time (defaults: "")
  --next-steps-file <file>  file with markdown for the ## Next steps section
                            (defaults to "- (none — converged)" when empty/missing)
  --quality-audit-json <file>
                            repo quality audit JSON from repo-quality-audit.sh
  --output <path>           output markdown path (REQUIRED)
  --sha <sha>               HEAD SHA override (defaults: git rev-parse HEAD)
  --branch <name>           branch override (defaults: git symbolic-ref HEAD)
  -h, --help                show this help and exit
EOF
}

REPO=""
PRS_INPUT=""
ISSUES_INPUT=""
FAILURES_INPUT=""
ARCHIVED_INPUT=""
DONE_CHALLENGE_FILE=""
ELAPSED=""
NEXT_STEPS_FILE=""
QUALITY_AUDIT_JSON=""
OUTPUT=""
SHA_OVERRIDE=""
BRANCH_OVERRIDE=""

while [ $# -gt 0 ]; do
    case "$1" in
        --repo) REPO="${2:-}"; shift 2 ;;
        --prs) PRS_INPUT="${2:-}"; shift 2 ;;
        --issues) ISSUES_INPUT="${2:-}"; shift 2 ;;
        --failures) FAILURES_INPUT="${2:-}"; shift 2 ;;
        --archived) ARCHIVED_INPUT="${2:-}"; shift 2 ;;
        --done-challenge-file) DONE_CHALLENGE_FILE="${2:-}"; shift 2 ;;
        --elapsed) ELAPSED="${2:-}"; shift 2 ;;
        --next-steps-file) NEXT_STEPS_FILE="${2:-}"; shift 2 ;;
        --quality-audit-json) QUALITY_AUDIT_JSON="${2:-}"; shift 2 ;;
        --output) OUTPUT="${2:-}"; shift 2 ;;
        --sha) SHA_OVERRIDE="${2:-}"; shift 2 ;;
        --branch) BRANCH_OVERRIDE="${2:-}"; shift 2 ;;
        -h|--help) usage; exit 0 ;;
        *) echo "unknown flag: $1" >&2; usage >&2; exit 1 ;;
    esac
done

if [ -z "$OUTPUT" ]; then
    echo "ERROR: --output is required" >&2
    usage >&2
    exit 1
fi

# Resolve git state with defaults (so the helper works in test fixtures
# outside a real repo).
if [ -n "$SHA_OVERRIDE" ]; then
    SHA="$SHA_OVERRIDE"
elif command -v git >/dev/null 2>&1 && git rev-parse HEAD >/dev/null 2>&1; then
    SHA=$(git rev-parse HEAD 2>/dev/null || echo "unknown")
else
    SHA="unknown"
fi

if [ -n "$BRANCH_OVERRIDE" ]; then
    BRANCH="$BRANCH_OVERRIDE"
elif command -v git >/dev/null 2>&1 && git symbolic-ref --short HEAD >/dev/null 2>&1; then
    BRANCH=$(git symbolic-ref --short HEAD 2>/dev/null || echo "unknown")
else
    BRANCH="unknown"
fi

TIMESTAMP=$(date -u +'%Y-%m-%dT%H:%M:%SZ')

# Render an input list as one-bullet-per-line markdown. Accepts either a path
# to a file (one entry per line) or a comma-separated string.
render_list() {
    raw="$1"
    if [ -z "$raw" ]; then
        return 0
    fi
    if [ -f "$raw" ]; then
        # File: emit lines verbatim, prefixing "- " if missing.
        while IFS= read -r line || [ -n "$line" ]; do
            [ -z "$line" ] && continue
            case "$line" in
                -\ *) printf '%s\n' "$line" ;;
                *) printf -- '- %s\n' "$line" ;;
            esac
        done < "$raw"
    else
        # CSV: split on commas, one bullet each.
        # shellcheck disable=SC2001
        echo "$raw" | tr ',' '\n' | while IFS= read -r item; do
            item=$(printf '%s' "$item" | sed 's/^ *//;s/ *$//')
            [ -z "$item" ] && continue
            case "$item" in
                -\ *) printf '%s\n' "$item" ;;
                *) printf -- '- %s\n' "$item" ;;
            esac
        done
    fi
}

count_list() {
    raw="$1"
    if [ -z "$raw" ]; then
        echo 0
        return
    fi
    if [ -f "$raw" ]; then
        grep -c '[^[:space:]]' "$raw" 2>/dev/null || [ "$?" -eq 1 ] || echo 0
    else
        echo "$raw" | tr ',' '\n' | grep -c '[^[:space:]]' || true
    fi
}

PRS_RENDERED=$(render_list "$PRS_INPUT")
ISSUES_RENDERED=$(render_list "$ISSUES_INPUT")
FAILURES_RENDERED=$(render_list "$FAILURES_INPUT")
ARCHIVED_RENDERED=$(render_list "$ARCHIVED_INPUT")
PR_COUNT=$(count_list "$PRS_INPUT")
ISSUE_COUNT=$(count_list "$ISSUES_INPUT")

if [ -n "$DONE_CHALLENGE_FILE" ] && [ -f "$DONE_CHALLENGE_FILE" ] \
    && grep -q '[^[:space:]]' "$DONE_CHALLENGE_FILE" 2>/dev/null; then
    DONE_CHALLENGE_BODY=$(cat "$DONE_CHALLENGE_FILE")
    HAS_DONE_CHALLENGE=1
else
    DONE_CHALLENGE_BODY="- Done challenge not recorded; verify queue, Phase 5.5, failures, and next steps before claiming convergence."
    HAS_DONE_CHALLENGE=0
fi

# Resolve ## Next steps content. The section is REQUIRED — fall back to
# `- (none — converged)` so the harvest contract sees convergence_clean.
if [ -n "$NEXT_STEPS_FILE" ] && [ -f "$NEXT_STEPS_FILE" ] \
    && grep -q '[^[:space:]]' "$NEXT_STEPS_FILE" 2>/dev/null; then
    NEXT_STEPS_BODY=$(cat "$NEXT_STEPS_FILE")
    if [ "$HAS_DONE_CHALLENGE" -eq 0 ] \
        && [ "$(printf '%s\n' "$NEXT_STEPS_BODY" | sed '/^[[:space:]]*$/d')" = "- (none — converged)" ]; then
        NEXT_STEPS_BODY="- Run and record the Done challenge before declaring convergence."
    fi
elif [ "$HAS_DONE_CHALLENGE" -eq 0 ]; then
    NEXT_STEPS_BODY="- Run and record the Done challenge before declaring convergence."
else
    NEXT_STEPS_BODY="- (none — converged)"
fi

QUALITY_AUDIT_BODY="(not run)"
if [ -n "$QUALITY_AUDIT_JSON" ] && [ -f "$QUALITY_AUDIT_JSON" ] \
    && command -v jq >/dev/null 2>&1; then
    QA_STATUS=$(jq -r '.status // "unknown"' "$QUALITY_AUDIT_JSON" 2>/dev/null || echo "unknown")
    QA_AUDIT_STATUS="$QA_STATUS"
    QA_FINDINGS=$(jq -r '.summary.total_findings // 0' "$QUALITY_AUDIT_JSON" 2>/dev/null || echo 0)
    QA_SUPPRESSED=$(jq -r '.summary.suppressed_findings // 0' "$QUALITY_AUDIT_JSON" 2>/dev/null || echo 0)
    QA_ISSUES=$(jq -r '.summary.issue_links // 0' "$QUALITY_AUDIT_JSON" 2>/dev/null || echo 0)
    QA_RISKS=$(jq -r '.summary.unfiled_residual_risks // 0' "$QUALITY_AUDIT_JSON" 2>/dev/null || echo 0)
    case "$QA_RISKS" in
        ''|*[!0-9]*) QA_RISKS=0 ;;
    esac
    if [ "$QA_RISKS" -gt 0 ]; then
        QA_STATUS="incomplete"
    fi
    QUALITY_AUDIT_BODY=$(mktemp "${TMPDIR:-/tmp}/autospec-quality-audit.XXXXXX")
    {
        printf -- '- Status: %s\n' "$QA_STATUS"
        if [ "$QA_AUDIT_STATUS" != "$QA_STATUS" ]; then
            printf -- '- Status: %s (audit)\n' "$QA_AUDIT_STATUS"
        fi
        printf -- '- Findings: %s\n' "$QA_FINDINGS"
        printf -- '- Suppressed findings: %s\n' "$QA_SUPPRESSED"
        printf -- '- Filed issues: %s\n' "$QA_ISSUES"
        printf -- '- Unfiled residual risks: %s\n' "$QA_RISKS"
        printf '\n### Runtime and engines\n\n'
        if jq -e '.runtime' "$QUALITY_AUDIT_JSON" >/dev/null 2>&1; then
            jq -r '
              "- node: " + (.runtime.node.version // "unavailable") + " (engine: " + (.runtime.node.engine // "not configured") + ", status: " + (.runtime.node.status // "unknown") + ")",
              "- npm: " + (.runtime.package_managers.npm.version // "unavailable") + " (engine: " + (.runtime.package_managers.npm.engine // "not configured") + ", status: " + (.runtime.package_managers.npm.status // "unknown") + ")",
              "- pnpm: " + (.runtime.package_managers.pnpm.version // "unavailable") + " (engine: " + (.runtime.package_managers.pnpm.engine // "not configured") + ", status: " + (.runtime.package_managers.pnpm.status // "unknown") + ")",
              "- yarn: " + (.runtime.package_managers.yarn.version // "unavailable") + " (engine: " + (.runtime.package_managers.yarn.engine // "not configured") + ", status: " + (.runtime.package_managers.yarn.status // "unknown") + ")"
            ' "$QUALITY_AUDIT_JSON" 2>/dev/null
        else
            printf '(not recorded)\n'
        fi
        printf '\n### Artifacts\n\n'
        if ! jq -r '.artifacts // {} | to_entries[]? | "- " + .key + ": `" + (.value|tostring) + "`"' "$QUALITY_AUDIT_JSON" 2>/dev/null \
            | grep -q '^-' ; then
            printf '(none)\n'
        else
            jq -r '.artifacts // {} | to_entries[]? | "- " + .key + ": `" + (.value|tostring) + "`"' "$QUALITY_AUDIT_JSON" 2>/dev/null
        fi
        printf '\n### Verification lanes\n\n'
        if jq -e '.verification.lanes' "$QUALITY_AUDIT_JSON" >/dev/null 2>&1; then
            jq -r '
              .verification.lanes
              | to_entries[]
              | "- " + .key + ": " + (.value.status // "unknown") + (if .value.command then " (`" + .value.command + "`)" else "" end)
            ' "$QUALITY_AUDIT_JSON" 2>/dev/null
        else
            printf '(not recorded)\n'
        fi
        printf '\n### Issue links\n\n'
        if ! jq -r '.issue_links[]? | "- " + (.title // "quality audit issue") + " — " + (.url // "")' "$QUALITY_AUDIT_JSON" 2>/dev/null \
            | grep -q '^-' ; then
            printf '(none)\n'
        else
            jq -r '.issue_links[]? | "- " + (.title // "quality audit issue") + " — " + (.url // "")' "$QUALITY_AUDIT_JSON" 2>/dev/null
        fi
        printf '\n### Suppressed findings\n\n'
        if ! jq -r '.suppressed[]? | "- " + (.title // "suppressed finding") + " (`" + (.dedupe_key // "unknown") + "`)"' "$QUALITY_AUDIT_JSON" 2>/dev/null \
            | grep -q '^-' ; then
            printf '(none)\n'
        else
            jq -r '.suppressed[]? | "- " + (.title // "suppressed finding") + " (`" + (.dedupe_key // "unknown") + "`)"' "$QUALITY_AUDIT_JSON" 2>/dev/null
        fi
        printf '\n### Residual risks\n\n'
        if ! jq -r '.residual_risks[]? | "- " + .' "$QUALITY_AUDIT_JSON" 2>/dev/null \
            | grep -q '^-' ; then
            printf '(none)\n'
        else
            jq -r '.residual_risks[]? | "- " + .' "$QUALITY_AUDIT_JSON" 2>/dev/null
        fi
    } > "$QUALITY_AUDIT_BODY"
fi

# Ensure the output directory exists.
OUT_DIR=$(dirname "$OUTPUT")
mkdir -p "$OUT_DIR" || { echo "ERROR: cannot create $OUT_DIR" >&2; exit 2; }

TMP="${OUTPUT}.tmp.$$"

{
    printf '# autospec run summary — %s\n\n' "$TIMESTAMP"
    printf -- '- HEAD SHA: %s\n' "$SHA"
    printf -- '- Branch: %s\n' "$BRANCH"
    if [ -n "$REPO" ]; then
        printf -- '- Repo: %s\n' "$REPO"
    fi
    printf -- '- Total PRs merged: %s\n' "$PR_COUNT"
    printf -- '- Issues closed: %s\n' "$ISSUE_COUNT"
    printf -- '- Elapsed: %s\n' "${ELAPSED:-unknown}"
    printf '\n## PRs merged\n\n'
    if [ -n "$PRS_RENDERED" ]; then
        printf '%s\n' "$PRS_RENDERED"
    else
        printf '(none)\n'
    fi
    printf '\n## Issues closed\n\n'
    if [ -n "$ISSUES_RENDERED" ]; then
        printf '%s\n' "$ISSUES_RENDERED"
    else
        printf '(none)\n'
    fi
    printf '\n## Failures\n\n'
    if [ -n "$FAILURES_RENDERED" ]; then
        printf '%s\n' "$FAILURES_RENDERED"
    else
        printf '(none)\n'
    fi
    printf '\n## Archived\n\n'
    if [ -n "$ARCHIVED_RENDERED" ]; then
        printf '%s\n' "$ARCHIVED_RENDERED"
    else
        printf '(none)\n'
    fi
    printf '\n## Done challenge\n\n'
    printf '%s\n' "$DONE_CHALLENGE_BODY"
    printf '\n## Repo quality audit\n\n'
    if [ -f "$QUALITY_AUDIT_BODY" ]; then
        cat "$QUALITY_AUDIT_BODY"
    else
        printf '%s\n' "$QUALITY_AUDIT_BODY"
    fi
    printf '\n## Next steps\n\n'
    printf '%s\n' "$NEXT_STEPS_BODY"
} > "$TMP" || { rm -f "$TMP"; echo "ERROR: write failed" >&2; exit 2; }

mv -f "$TMP" "$OUTPUT" || { rm -f "$TMP"; echo "ERROR: mv failed" >&2; exit 2; }

if [ -f "$QUALITY_AUDIT_BODY" ]; then
    rm -f "$QUALITY_AUDIT_BODY"
fi

exit 0
