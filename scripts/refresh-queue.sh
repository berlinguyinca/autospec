#!/usr/bin/env bash
# refresh-queue.sh — regenerate the Phase 4 dispatch queue from the live tracker.
#
# Background (issue #3655): the dispatch queue was a hand-maintained snapshot. It
# drifted from the tracker — resolved issues stayed queued (dispatched as no-ops) and
# newly labelled ones sat unqueued (never dispatched). The queue is now regenerated
# from the live tracker (`open + auto-implement`) on every refresh:
#
#   * Regenerates from the tracker, not a snapshot: the fresh `open + auto-implement`
#     set is the source of truth on every run.
#   * Preserves the order of entries still live: surviving issues keep their position
#     from the previous queue, and newly dispatchable ones are appended in tracker
#     (fetch) order. Dispatch is in order, so reshuffling would starve whatever is
#     near the front.
#   * Prunes resolved issues: an entry that is no longer `open + auto-implement`
#     (closed, or label removed) drops out of the queue.
#   * Reports what it changed so operators see the delta instead of inferring it:
#         excluded 29 issues that already have an open PR
#         queue: 202 -> 134, dropped 86 resolved, added 18 newly labelled
#
# Background (issue #3658): the queue also carried issues whose work was already done
# — on a live fleet 21% of queued issues had an open PR (in review, awaiting merge)
# and the dispatcher re-dispatched them. The filter looked only at the PROBLEM state
# (issue open, label present) and ignored the SOLUTION state (an open PR exists). This
# script applies that filter at refresh time too:
#
#   * Excludes every issue that already has an open PR. An issue is "covered" when
#     any open PR has head branch `fix/issue-N`, or its body references the issue
#     with a closing verb ("Closes #N", "Fixes #N", "Resolves #N" — case-insensitive,
#     no partial-number matches such as #36580).
#   * Filtering, not deletion: the script never mutates GitHub state. If a PR is
#     closed unmerged, its issue simply reappears on the next refresh.
#   * `--check N` is the dispatcher's second line of defense: the dispatcher calls
#     it right before dispatch and refuses issues that already have an open PR
#     (exit 2 — the same refusal channel `autospec claim acquire` uses for
#     in-flight issues).
#
# Background (issue #3686): the queue covered one repository, so a defect found in
# any other in-scope repo could be filed, labelled and prioritised and no agent
# would ever see it — work that *looks* scheduled but is never dispatched. The
# queue is now multi-repository, and coverage is asserted:
#
#   * The repo option is repeatable: the queue covers the set of repos given, and
#     the default (current repo) still works unchanged.
#   * Every covered repo must be reachable via gh api and must carry the
#     auto-implement label the pipeline reads, or the refresh fails loudly
#     (exit 3) before the queue file is touched — a label a pipeline never reads
#     (or cannot read) is how the gap stayed hidden.
#   * Queue entries carry their repo ({"repo","number"} objects) so a dispatcher
#     knows where to open the PR. A previous single-repo queue (bare issue
#     numbers) is still read and its entries re-stamped with the repo.
#   * `--check` covers exactly one repo: the dispatcher passes the repo it is
#     dispatching into, taken from the queue entry.
#
# Background (issue #3736): the dispatcher also requires a staged spec at
# <spec-dir>/<n>.md (non-empty) for every queued issue, and that check was a
# bare `|| continue` with no producer that ever established it — a queue of 146
# advertised 146 items of work but could dispatch six, the other 69 (the newest,
# i.e. exactly the work filed to fix the pipeline) silently unrunnable. This
# script is now the component that establishes that precondition:
#
#   * For every queued issue whose staged spec is missing or empty, fetch its
#     body from GitHub (where gh is authenticated) and write it to
#     <spec-dir>/<n>.md, so an issue that enters the queue is dispatchable
#     within one refresh cycle.
#   * The queue reports *eligibility*, not just membership: how many queued
#     issues now have a spec, and — when nonzero — which ones could not be
#     established (body missing/empty on GitHub), so a silent filter is
#     surfaced instead of inferred.
#
# Background (issue #4002): this queue was once built from list calls capped
# at a literal page limit — its sibling conversion script convert3.sh carried
# the same cap, and the sibling call sites were enumerated repo-wide as part
# of the fix. A truncated exclusion set silently re-queues issues whose PRs
# already cover them. convert3.sh is superseded by the current conversion
# pass; in this script every list fetch goes through fetch_pages, which owns
# the page size in one place. A call site passes the endpoint's filters —
# never its own per_page.
#
# Usage:
#   refresh-queue.sh [refresh options]
#   refresh-queue.sh [refresh options] --check N
#
# Refresh options:
#   --repo OWNER/REPO   target repo, repeatable to cover a set of repos
#                       (default: current repo, via `gh api repo`)
#   --out FILE          queue file to write (default: ~/.autospec/queue.json)
#   --spec-dir DIR      staged-spec directory the dispatcher reads (default:
#                       autospec/issues); a queued issue is dispatchable only
#                       when DIR/<n>.md exists and is non-empty (issue #3736)
#
# Output:
#   refresh: the report lines above on stdout (plus one per-repo line when
#            several repos are covered) — a spec-staging line ("staged N spec(s)"
#            or "all queued issues have a spec") and an eligibility line ("eligible
#            E of Q queued issues", naming any without a spec); the queue file is a
#            JSON array of the surviving {"repo","number"} objects — previous order
#            kept for entries still live, newly dispatchable issues appended in
#            tracker order. Each queued issue's staged spec is written to
#            <spec-dir>/<n>.md when missing (issue #3736).
#   check:   silent on pass; one refusal line on stderr on refuse.
#
# Exit codes:
#   0  refresh OK (queue written) / check pass (no open PR for the issue)
#   1  usage error
#   2  check refused: issue N already has an open PR
#   3  refresh/check failed (missing gh or jq, API error, non-array response,
#      covered repo unreachable, or covered repo missing the auto-implement
#      label) — fail-closed: any previous queue file is left untouched.
#
# Implementation note: this script calls `gh api` endpoints rather than the long
# flags of `gh issue list` / `gh pr list`, so the new file introduces no
# undocumented CLI surface (issue #3658 scopes the diff to this file alone).
#
set -euo pipefail

usage() {
    local end
    end="$(grep -n '^set -euo pipefail' "$0" | head -n 1 | cut -d: -f1)"
    sed -n "2,$((end - 1))p" "$0"
}

die_usage() {
    printf 'refresh-queue.sh: %s\n' "$1" >&2
    usage >&2
    exit 1
}

fail() {
    printf 'refresh-queue.sh: %s\n' "$1" >&2
    exit 3
}

# chmod_mode MODE FILE — set permissions on FILE.
#
# `chmod 600 -- "$file"` is correct on GNU coreutils and wrong everywhere else:
# BSD chmod (macOS) has no `--` option, treats `--` as a mode operand, and fails
# with "chmod: --: No such file or directory". Under `set -e` that aborts every
# queue write on a BSD host. Prepending `./` is the portable way to keep a
# filename starting with `-` from being read as an option, so it works the same
# on both without the separator.
chmod_mode() {
    chmod "$1" "./$2" 2>/dev/null || chmod "$1" "$2"
}

repos_list=""
out_file="$HOME/.autospec/queue.json"
spec_dir="autospec/issues"
check_issue=""

while [ $# -gt 0 ]; do
    case "$1" in
        -h|--help)
            usage
            exit 0
            ;;
        --repo)
            [ $# -ge 2 ] || die_usage "option $1 needs a value"
            repos_list="${repos_list:+${repos_list} }$2"
            shift 2
            ;;
        --out)
            [ $# -ge 2 ] || die_usage "option $1 needs a value"
            out_file="$2"
            shift 2
            ;;
        --spec-dir)
            [ $# -ge 2 ] || die_usage "option $1 needs a value"
            spec_dir="$2"
            shift 2
            ;;
        --check)
            [ $# -ge 2 ] || die_usage "option $1 needs a value"
            check_issue="$2"
            shift 2
            ;;
        *)
            die_usage "unknown argument: $1"
            ;;
    esac
done

for tool in gh jq; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        fail "required tool not found on PATH: $tool"
    fi
done

resolve_repos() {
    local out r seen
    if [ -z "$repos_list" ]; then
        if ! out="$(gh api repo 2>&1)"; then
            fail "cannot resolve current repo (run inside a git checkout or pass the repo option): $out"
        fi
        repos_list="$(jq -r '.full_name // empty' <<<"$out")"
        if [ -z "$repos_list" ]; then
            fail "gh api repo did not return full_name"
        fi
    fi
    # Deduplicate, preserving the order given (order is not dispatch order — the
    # queue file is — but a stable repo order keeps per-repo output stable).
    repos=()
    seen=""
    for r in $repos_list; do
        case " $seen " in
            *" $r "*) continue ;;
        esac
        seen="${seen:+$seen }$r"
        repos+=("$r")
    done
    [ ${#repos[@]} -gt 0 ] || fail "no repos to cover"
}

# Coverage assertion (issue #3686): every covered repo must be reachable by the
# dispatcher and carry the label the pipeline reads. Runs before anything is
# fetched or written and fails loudly — an in-scope repo that is unreachable or
# missing the label is not dispatchable, and a queue that silently skips it is
# worse than no queue.
verify_repos() {
    local r out
    for r in "${repos[@]}"; do
        if ! out="$(gh api "repos/${r}" 2>&1)"; then
            fail "coverage check failed: repo ${r} is not reachable via gh api — in-scope and dispatchable must not drift; refusing to build the queue (${out})"
        fi
        if [ -z "$check_issue" ]; then
            if ! out="$(gh api "repos/${r}/labels/auto-implement" 2>&1)"; then
                fail "repo ${r} is missing the label the pipeline depends on (auto-implement) — define it (gh label create auto-implement for repo ${r}) so dispatchers can read the queue; refusing to build the queue (${out})"
            fi
        fi
    done
}

# fetch_pages ENDPOINT PAGES_FILE
# Paginate ENDPOINT, appending each page's JSON array to PAGES_FILE (one array
# per line). The page size exists only here (issue #4002): ENDPOINT carries
# the filters, and the per_page is appended by this helper, so a call site
# cannot pass its own limit. Fails closed on any non-array response.
fetch_pages() {
    local endpoint="$1"
    local pages_file="$2"
    local page_size=100
    local page=1
    local max_pages=100
    : > "$pages_file"
    while [ "$page" -le "$max_pages" ]; do
        local out
        if ! out="$(gh api "${endpoint}&per_page=${page_size}&page=${page}" 2>&1)"; then
            fail "gh api call failed (page ${page}): $out"
        fi
        if ! jq -e 'type == "array"' >/dev/null 2>&1 <<<"$out"; then
            fail "non-array response from GitHub API (page ${page}): $(head -c 200 <<<"$out")"
        fi
        printf '%s\n' "$out" >> "$pages_file"
        local count
        count="$(jq 'length' <<<"$out")"
        if [ "$count" -lt "$page_size" ]; then
            return 0
        fi
        page=$((page + 1))
    done
    fail "pagination limit exceeded (100 pages) for ${endpoint}"
}

# run_check PAGES_FILE
# Dispatcher gate: exit 2 with a refusal line when an open PR covers $check_issue;
# exit 0 when it does not.
run_check() {
    local prs_pages="$1"
    local n="$check_issue"
    case "$n" in
        ''|*[!0-9]*)
            die_usage "check issue must be a positive integer"
            ;;
    esac
    local match
    if ! match="$(check_issue="$n" jq -s '
        (env.check_issue | tonumber) as $issue
        | (add // []) as $prs
        | [ $prs[]
            | select(
                (.head.ref == ("fix/issue-" + ($issue | tostring)))
                or (((.body // "") | test(
                    "(?i)\\b(close|closes|closed|fix|fixes|fixed|resolve|resolves|resolved)[[:space:]]+#"
                    + ($issue | tostring) + "([^0-9]|$)"))))
          ]
        | .[0] // empty' "$prs_pages")"; then
        fail "jq failed while matching open PRs"
    fi
    if [ -n "$match" ]; then
        local pr_number pr_branch
        pr_number="$(jq -r '.number' <<<"$match")"
        pr_branch="$(jq -r '.head.ref' <<<"$match")"
        printf 'refresh-queue.sh: issue %s already has an open PR: #%s (head %s) — refusing dispatch\n' \
            "$n" "$pr_number" "$pr_branch" >&2
        exit 2
    fi
    exit 0
}

# refresh_repo REPO ENTRIES_FILE
# Fetch that repo's open PRs and open auto-implement issues, apply the PR-covered
# filter, and append its dispatchable entries ({"repo","number"} objects in
# tracker order) to ENTRIES_FILE. Sets last_excluded and last_dispatched.
#
# /issues also returns pull requests; drop anything that is a PR, then keep
# numbers. Keep tracker (fetch) order — NOT sorted — because the queue is
# dispatched in order and reshuffling would starve whatever is near the front
# (issue #3655).
refresh_repo() {
    local r="$1"
    local entries_file="$2"
    local safe="${r//\//_}"
    local prs_file="$work_dir/pulls-${safe}.jsonl"
    local issues_file="$work_dir/issues-${safe}.jsonl"
    fetch_pages "repos/${r}/pulls?state=open" "$prs_file"
    fetch_pages "repos/${r}/issues?labels=auto-implement&state=open" "$issues_file"
    local issues_json prs_json excluded_json dispatchable_json
    # Keep the full issue objects here: the admission-gate count below needs the
    # label list, which `map(.number)` would discard. The list response already
    # carries labels, so this costs no extra API call.
    open_issues_json="$(jq -s 'add // [] | map(select(.pull_request == null))' "$issues_file")"
    issues_json="$(jq -c 'map(.number)' <<<"$open_issues_json")"
    prs_json="$(jq -s 'add // []' "$prs_file")"
    printf '%s' "$issues_json" > "$work_dir/issues.json"
    printf '%s' "$prs_json" > "$work_dir/prs.json"
    # Issues that already have an open PR (the #4033 solution-state filter).
    excluded_json="$(jq -n '
        input as $issues
        | input as $prs
        | [ $issues[]
            | . as $num
            | select(any($prs[];
                (.head.ref == ("fix/issue-" + ($num | tostring)))
                or (((.body // "") | test(
                    "(?i)\\b(close|closes|closed|fix|fixes|fixed|resolve|resolves|resolved)[[:space:]]+#"
                    + ($num | tostring) + "([^0-9]|$)")))))
            | $num
          ]' "$work_dir/issues.json" "$work_dir/prs.json")"
    printf '%s' "$excluded_json" > "$work_dir/excluded.json"
    # Dispatchable = open + auto-implement minus PR-covered, in tracker order.
    dispatchable_json="$(jq -n '
        input as $issues
        | input as $excluded
        | $issues - $excluded' "$work_dir/issues.json" "$work_dir/excluded.json")"
    last_excluded="$(jq 'length' <<<"$excluded_json")"
    # Admission-gate backlog (#4658). `autospec queue ready` admits only issues
    # carrying safety:reviewed, and nothing schedules the pass that writes that
    # label. Counting only what survives the filter makes a rejecting gate
    # indistinguishable from an empty input, so report both sides.
    # Labels arrive as objects ({name}) from the list endpoint; coerce a bare
    # string to its own name so a legacy or hand-written fixture is counted
    # rather than crashing the whole refresh on an index error.
    last_reviewed="$(jq '[ .[]
        | select(.labels // []
            | map(if type == "object" then (.name? // "") else . end)
            | index("safety:reviewed"))
        ] | length' <<<"$open_issues_json")"
    last_dispatchable="$(jq 'length' <<<"$dispatchable_json")"
    last_unreviewed=$((last_dispatchable - last_reviewed))
    repo="$r" jq -c '[ .[] | { repo: env.repo, number: . } ]' <<<"$dispatchable_json" >> "$entries_file"
    last_dispatched="$last_dispatchable"
}

# write_queue FILE
# Atomically replace FILE with $kept_json (tmp + mv in the target directory,
# 0600 file; 0700 directory when it is the default ~/.autospec state dir).
write_queue() {
    local file="$1"
    local dir tmp
    dir="$(dirname -- "$file")"
    if ! mkdir -p -- "$dir" 2>/dev/null; then
        fail "cannot create queue directory: $dir"
    fi
    if [ "$dir" = "$HOME/.autospec" ]; then
        chmod_mode 700 "$dir"
    fi
    if ! tmp="$(mktemp -- "$dir/.refresh-queue.XXXXXX")"; then
        fail "cannot create temporary queue file in $dir"
    fi
    if ! jq -c '.' <<<"$kept_json" > "$tmp"; then
        rm -f -- "$tmp"
        fail "cannot serialize queue"
    fi
    chmod_mode 600 "$tmp"
    if ! mv -f -- "$tmp" "$file"; then
        rm -f -- "$tmp"
        fail "cannot replace queue file: $file"
    fi
}

# stage_specs
# Issue #3736: establish the dispatcher's spec precondition. For every entry in
# $kept_json (the final dispatchable queue), if <spec_dir>/<n>.md is missing or
# empty, fetch the issue body from GitHub and write it. A body that cannot be
# fetched or is empty cannot be established and is surfaced as ineligible rather
# than silently dropped. Sets queue_total, eligible_total, staged_total,
# ineligible_total and ineligible_list.
stage_specs() {
    queue_total=0
    eligible_total=0
    staged_total=0
    ineligible_total=0
    ineligible_list=""
    if ! mkdir -p -- "$spec_dir" 2>/dev/null; then
        fail "cannot create spec directory: $spec_dir"
    fi
    local entry repo number spec_file out body
    while IFS= read -r entry; do
        [ -n "$entry" ] || continue
        queue_total=$((queue_total + 1))
        repo="$(jq -r '.repo' <<<"$entry")"
        number="$(jq -r '.number' <<<"$entry")"
        spec_file="$spec_dir/$number.md"
        if [ -s "$spec_file" ]; then
            eligible_total=$((eligible_total + 1))
            continue
        fi
        if ! out="$(gh api "repos/${repo}/issues/${number}" 2>&1)"; then
            ineligible_total=$((ineligible_total + 1))
            ineligible_list="${ineligible_list:+$ineligible_list,}$number"
            continue
        fi
        body="$(jq -r '.body // empty' <<<"$out")"
        if [ -z "$body" ]; then
            ineligible_total=$((ineligible_total + 1))
            ineligible_list="${ineligible_list:+$ineligible_list,}$number"
            continue
        fi
        if ! printf '%s\n' "$body" > "$spec_file"; then
            fail "cannot write spec file: $spec_file"
        fi
        staged_total=$((staged_total + 1))
        eligible_total=$((eligible_total + 1))
    done < <(jq -c '.[]' <<<"$kept_json")
}

resolve_repos
if [ -n "$check_issue" ] && [ ${#repos[@]} -gt 1 ]; then
    die_usage "check mode covers exactly one repo: the dispatcher passes the repo it is dispatching into, taken from the queue entry"
fi
verify_repos

work_dir="$(mktemp -d)"
trap 'rm -rf -- "$work_dir"' EXIT

# Open PRs for a single repo — one fetch serves both the refresh and the --check
# path.
if [ -n "$check_issue" ]; then
    prs_file="$work_dir/pulls.jsonl"
    fetch_pages "repos/${repos[0]}/pulls?state=open" "$prs_file"
    run_check "$prs_file"
fi

# Per-repo dispatchable computation (issue #3686): the queue covers the whole
# set of repos, and every entry is stamped with the repo it belongs to.
entries_file="$work_dir/entries.jsonl"
: > "$entries_file"
excluded_total=0
reviewed_total=0
unreviewed_total=0
per_repo_lines=()
for r in "${repos[@]}"; do
    refresh_repo "$r" "$entries_file"
    excluded_total=$((excluded_total + last_excluded))
    reviewed_total=$((reviewed_total + last_reviewed))
    unreviewed_total=$((unreviewed_total + last_unreviewed))
    per_repo_lines+=("repo ${r}: ${last_dispatched} dispatchable")
done
all_file="$work_dir/all.json"
jq -s 'add // []' "$entries_file" > "$all_file"

# The previous queue, read from the same file we are about to rewrite. Entries
# are {"repo","number"} objects; a pre-#3686 single-repo queue's bare issue
# numbers are accepted and re-stamped with their repo below (attributed by
# matching the dispatchable set, so a number no covered repo dispatches is
# simply dropped). A missing, empty, or malformed file counts as a first run.
old_queue_json="$(jq -c '
    if type == "array"
    then map(
            if type == "number" then { repo: null, number: . }
            elif type == "object" and (.number? != null)
            then { repo: (.repo? // null), number: .number }
            else empty
          end)
    else [] end' "$out_file" 2>/dev/null || printf '[]')"
printf '%s' "$old_queue_json" > "$work_dir/old.json"

# Regenerate: surviving entries keep their previous position; newly dispatchable
# entries are appended in tracker order. dropped = previous entries no longer
# live (typically resolved); added = dispatchable entries new to the queue. A
# legacy bare-number entry is attributed to the (first) dispatchable entry
# sharing its number, so a single-repo queue migrates to the repo-stamped
# format without reordering.
report_json="$(jq -n '
    input as $o
    | input as $d
    | def resolved($e):
        if $e.repo == null
        then ([ $d[] | select(.number == $e.number) ] | .[0]) // $e
        else $e end;
    def dispatched($r):
        any($d[]; .repo == $r.repo and .number == $r.number);
    [ $o[] | resolved(.) | select(dispatched(.)) ] as $surviving
    | [ $d[] | select(. as $x | all($surviving[]; .repo != $x.repo or .number != $x.number)) ] as $added
    | ($surviving + $added) as $queue
    | { queue: $queue,
        old_count: ($o | length),
        new_count: ($queue | length),
        added: ($added | length),
        dropped: ([ $o[] | resolved(.) | select(dispatched(.) | not) ] | length) }' "$work_dir/old.json" "$all_file")"

kept_json="$(jq -c '.queue' <<<"$report_json")"
old_count="$(jq -r '.old_count' <<<"$report_json")"
new_count="$(jq -r '.new_count' <<<"$report_json")"
added_count="$(jq -r '.added' <<<"$report_json")"
dropped_count="$(jq -r '.dropped' <<<"$report_json")"

# Report the delta first — what changed, then the artifact. With several repos
# covered, one line per repo so the operator sees the coverage, not just the sum.
printf 'excluded %s issues that already have an open PR\n' "$excluded_total"
if [ ${#repos[@]} -gt 1 ]; then
    for line in "${per_repo_lines[@]}"; do
        printf '%s\n' "$line"
    done
fi
printf 'queue: %s -> %s, dropped %s resolved, added %s newly labelled\n' \
    "$old_count" "$new_count" "$dropped_count" "$added_count"

# The admission-gate line (#4658). A dispatch count of 0 is ambiguous on its
# own: it means either "no work exists" or "work exists but cannot be admitted".
# Naming the unreviewed count alongside the reviewed count makes the second case
# visible in the same place the operator already reads.
printf 'admission gate: dispatchable=%s reviewed=%s unreviewed=%s\n' \
    "$((reviewed_total + unreviewed_total))" "$reviewed_total" "$unreviewed_total"
if [ "$unreviewed_total" -gt 0 ]; then
    printf 'admission gate: %s dispatchable issue(s) carry no safety:reviewed label and are not admitted; run `autospec queue review-safety` to review them\n' \
        "$unreviewed_total"
fi

# Issue #3736: establish the spec precondition for every queued issue, then
# report eligibility (not just membership) so a silent filter is surfaced.
stage_specs
if [ "$staged_total" -gt 0 ]; then
    printf 'staged %s spec(s) for queued issues that lacked one\n' "$staged_total"
elif [ "$ineligible_total" -eq 0 ]; then
    printf 'all queued issues have a spec\n'
else
    printf 'no new spec staged; %s queued issue(s) could not be established\n' "$ineligible_total"
fi
if [ "$ineligible_total" -gt 0 ]; then
    printf 'eligible %s of %s queued issues; %s without a spec (ineligible): %s\n' \
        "$eligible_total" "$queue_total" "$ineligible_total" "$ineligible_list"
else
    printf 'eligible %s of %s queued issues\n' "$eligible_total" "$queue_total"
fi

write_queue "$out_file"
