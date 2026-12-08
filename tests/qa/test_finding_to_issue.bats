#!/usr/bin/env bats
# tests/qa/test_finding_to_issue.bats
#
# Coverage for the evidence gate on qa-finding-to-issue.sh.
#
# Why this file exists: issues #4727 through #4738 are twelve auto-filed
# `no_mock_smoke` issues whose Evidence line all read `tests/x.spec.ts`, a
# path that does not exist in this repository. `qa-finding-to-issue.sh`
# passed `.evidence` straight through to the issue body without ever checking
# that it resolved to anything, so a QA sweep that emitted a placeholder or a
# stale path produced twelve tickets that no implementer could act on -- the
# "Reproduction" section of every one of them says to re-run the probe, and
# there is no probe output to re-run.
#
# The gate under test: a finding whose evidence points at a path that is not
# there is rejected before an issue is filed, and a finding whose evidence
# resolves is filed. Non-path evidence (a URL, an issue reference, a report
# section) is left alone, because those are legitimate and this script cannot
# resolve them.
#
# Discipline: real fixtures written to a tmpdir, --dry-run so no issue is
# actually filed. No stubs.

setup() {
    SCRIPT="$BATS_TEST_DIRNAME/../../scripts/qa-finding-to-issue.sh"
    [ -x "$SCRIPT" ] || skip "qa-finding-to-issue.sh not installed"
    REPO_ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
    TMP="$(mktemp -d)"
    DEDUP="$TMP/dedup.txt"
}

teardown() {
    [ -n "${TMP:-}" ] && rm -rf "$TMP"
    return 0
}

# A finding with an evidence path that exists.
finding_with_real_evidence() {
    printf '%s' '{
        "category": "no_mock_smoke",
        "summary": "checkout path has no real payment provider",
        "evidence": "skills/autospec-qa/SKILL.md",
        "status": "FAIL",
        "release_blocking": true
    }'
}

# The exact shape #4727..#4738 carried: a path that resolves to nothing.
finding_with_missing_evidence() {
    printf '%s' '{
        "category": "no_mock_smoke",
        "summary": "finding-hs2-0",
        "evidence": "tests/x.spec.ts",
        "status": "FAIL",
        "release_blocking": true
    }'
}

@test "a finding whose evidence path exists is filed" {
    run bash "$SCRIPT" --dry-run \
        --dedup-cache "$DEDUP" \
        --finding "$(finding_with_real_evidence)"
    [ "$status" -eq 0 ]
    [[ "$output" == *"no_mock_smoke"* ]]
}

@test "a finding whose evidence path is missing is refused" {
    run bash "$SCRIPT" --dry-run \
        --dedup-cache "$DEDUP" \
        --finding "$(finding_with_missing_evidence)"
    [ "$status" -eq 2 ]
    [[ "$output" == *"evidence"* ]]
}

@test "a refused finding leaves nothing in the dedup cache" {
    # If the refusal happened after the dedup write, the real finding would be
    # suppressed forever by the garbage one.
    run bash "$SCRIPT" --dry-run \
        --dedup-cache "$DEDUP" \
        --finding "$(finding_with_missing_evidence)"
    [ "$status" -eq 2 ]
    [ ! -s "$DEDUP" ] || [ -z "$(grep -c 'no_mock_smoke' "$DEDUP" 2>/dev/null || true)" ]
}

@test "evidence that is not a path is not gated" {
    # A URL or an issue reference is legitimate evidence this script cannot
    # resolve. Gating it would silence real findings.
    local f
    f=$(printf '%s' '{
        "category": "accessibility",
        "summary": "focus trap missing in dialog",
        "evidence": "https://example.com/report#section-3",
        "status": "FAIL",
        "release_blocking": false
    }')
    run bash "$SCRIPT" --dry-run --dedup-cache "$DEDUP" --finding "$f"
    [ "$status" -eq 0 ]
}

@test "an empty evidence field is not gated" {
    # The script already renders "_no evidence reference recorded_" for this
    # case; that is a known gap, not a path that fails to resolve.
    local f
    f=$(printf '%s' '{
        "category": "other",
        "summary": "unspecified",
        "evidence": "",
        "status": "PARTIAL",
        "release_blocking": false
    }')
    run bash "$SCRIPT" --dry-run --dedup-cache "$DEDUP" --finding "$f"
    [ "$status" -eq 0 ]
}

@test "a malformed finding is still exit 2 with a JSON message" {
    run bash "$SCRIPT" --dry-run --dedup-cache "$DEDUP" --finding 'not json'
    [ "$status" -eq 2 ]
    [[ "$output" == *"not valid JSON"* ]]
}