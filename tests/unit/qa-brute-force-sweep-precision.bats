#!/usr/bin/env bats

setup() {
    REPO_FIXTURE="$BATS_TEST_TMPDIR/repo"
    BIN_DIR="$BATS_TEST_TMPDIR/bin"
    VERDICT="$BATS_TEST_TMPDIR/qa-verdict.json"
    mkdir -p "$REPO_FIXTURE/src" "$BIN_DIR"
    git -C "$REPO_FIXTURE" init -q

    cat > "$BIN_DIR/gh" <<'SH'
#!/usr/bin/env bash
if [ "${1:-} ${2:-}" = "issue list" ]; then
    printf '[]\n'
fi
exit 0
SH
    chmod +x "$BIN_DIR/gh"

    SWEEP="$BATS_TEST_DIRNAME/../../scripts/qa-brute-force-sweep.sh"
    export REPO_FIXTURE BIN_DIR VERDICT SWEEP
}

run_sweep() {
    rm -f "$VERDICT"
    run env PATH="$BIN_DIR:$PATH" REPO_DIR="$REPO_FIXTURE" VERDICT_FILE="$VERDICT" bash "$SWEEP"
}

rule_count() {
    local rule_id="$1"
    if [ ! -f "$VERDICT" ]; then
        printf '0\n'
        return
    fi
    jq -s --arg rule_id "$rule_id" '[.[] | select(.rule_id == $rule_id)] | length' "$VERDICT"
}

write_rust_warn_fixture() {
    cat > "$REPO_FIXTURE/src/warn.rs" <<'RUST'
use serde::Deserialize;

fn classify(value: &str) -> u8 {
    if value.contains("alpha") { warn!("alpha"); return 1; }
    if value.contains("beta") { warn!("beta"); return 2; }
    if value.contains("gamma") { warn!("gamma"); return 3; }
    0
}
RUST
}

@test "Rust output assertions do not count as string-match domain logic" {
    cat > "$REPO_FIXTURE/src/output.rs" <<'RUST'
use std::time::Duration;

fn verify_output(stdout: &str) {
    assert!(stdout.contains("created"));
    assert!(stdout.contains("updated"));
    assert!(stdout.contains("complete"));
    let _timeout = Duration::from_secs(1);
}
RUST

    run_sweep

    [ "$status" -eq 0 ]
    [ "$(rule_count STRING_MATCH_DOMAIN_LOGIC)" -eq 0 ]
}

@test "Rust control-flow substring checks still emit one string-match finding" {
    cat > "$REPO_FIXTURE/src/classify.rs" <<'RUST'
use serde::Deserialize;

fn classify(value: &str) -> u8 {
    if value.contains("alpha") { return 1; }
    if value.contains("beta") { return 2; }
    if value.contains("gamma") { return 3; }
    0
}
RUST

    run_sweep

    [ "$status" -eq 0 ]
    [ "$(rule_count STRING_MATCH_DOMAIN_LOGIC)" -eq 1 ]
    [ "$(jq -sr '[.[] | select(.rule_id == "STRING_MATCH_DOMAIN_LOGIC")][0].line' "$VERDICT")" -eq 4 ]
}

@test "mixed assertion expectation snapshot logging and comments do not inflate the threshold" {
    cat > "$REPO_FIXTURE/src/mixed.rs" <<'RUST'
use std::time::Duration;

fn classify(value: &str) -> u8 {
    if value.contains("alpha") { return 1; }
    if value.contains("beta") { return 2; }
    assert!(value.contains("assertion"));
    expect(value.contains("expectation"));
    assert_snapshot!(value.contains("snapshot"));
    println!("{}", value.contains("logging"));
    // value.contains("comment-only")
    let _timeout = Duration::from_secs(1);
    0
}
RUST

    run_sweep

    [ "$status" -eq 0 ]
    [ "$(rule_count STRING_MATCH_DOMAIN_LOGIC)" -eq 0 ]
}

@test "Python native assertions do not count as string-match domain logic" {
    cat > "$REPO_FIXTURE/src/output.py" <<'PYTHON'
import ast

def verify_names(name):
    assert "alpha" in name
    assert "beta" in name
    assert "gamma" in name
    return ast.parse(name)
PYTHON

    run_sweep

    [ "$status" -eq 0 ]
    [ "$(rule_count STRING_MATCH_DOMAIN_LOGIC)" -eq 0 ]
}

@test "Java native assertions do not count as string-match domain logic" {
    cat > "$REPO_FIXTURE/src/Output.java" <<'JAVA'
import java.time.Instant;

class Output {
    void verifyName(String name, String candidate) {
        assert name.contains(candidate);
        assert name.contains("alpha");
        assert name.contains("beta");
        assert name.contains("gamma");
        Instant.now();
    }
}
JAVA

    run_sweep

    [ "$status" -eq 0 ]
    [ "$(rule_count STRING_MATCH_DOMAIN_LOGIC)" -eq 0 ]
}

@test "Rust control-flow candidates survive trailing same-line warnings" {
    write_rust_warn_fixture

    run_sweep

    [ "$status" -eq 0 ]
    run jq -e -s 'map(select(.rule_id == "STRING_MATCH_DOMAIN_LOGIC")) | length == 1' "$VERDICT"
    [ "$status" -eq 0 ]
}

@test "repeated-structure finding remains byte-identical" {
    cat > "$REPO_FIXTURE/src/repeated.rs" <<'RUST'
fn dispatch(value: i32) -> i32 {
    if value == 1 { return 1; }
    if value == 2 { return 2; }
    if value == 3 { return 3; }
    if value == 4 { return 4; }
    if value == 5 { return 5; }
    0
}
RUST
    blob="$(git -C "$REPO_FIXTURE" hash-object src/repeated.rs)"

    run_sweep

    [ "$status" -eq 0 ]
    expected="{\"category\":\"code_health:brute_force_string_heuristics\",\"rule_id\":\"REPEATED_STRUCTURE_AS_CODE\",\"language\":\"rust\",\"file\":\"src/repeated.rs\",\"function\":\"dispatch\",\"scope\":\"dispatch\",\"line\":2,\"blob\":\"$blob\",\"filing_status\":\"created\",\"marker\":\"<!-- autospec-qa-brute-force:v1 rule=REPEATED_STRUCTURE_AS_CODE path=src/repeated.rs scope=dispatch blob=$blob -->\"}"
    [ "$(cat "$VERDICT")" = "$expected" ]
}

@test "Rust multi-line assert! does not count: the owner is on the previous line" {
    # regression: a multi-line Rust assertion puts `assert!(` on the line ABOVE
    # the `.contains(`. The owner scan is line-scoped, so it saw no `assert!`
    # on the candidate's own line and counted it. This is the shape that filed
    # the code_health batch against crates/autospec-core/tests/recovery_path.rs,
    # where all 17 `.contains("...")` occurrences are assertion arguments.
    cat > "$REPO_FIXTURE/src/multiline.rs" <<'RUST'
use std::time::Duration;

fn check_line(line: String) {
    assert!(line.starts_with("FAIL:"), "{line}");
    assert!(
        line.contains("can never fire for the case that actually needs it"),
        "{line}"
    );
    assert!(
        line.contains("unverified, not verified"),
        "{line}"
    );
    assert!(
        line.contains("not a measured worst case"),
        "{line}"
    );
    let _t = Duration::from_secs(1);
}
RUST

    run_sweep

    [ "$status" -eq 0 ]
    [ "$(rule_count STRING_MATCH_DOMAIN_LOGIC)" -eq 0 ]
}

@test "Rust multi-line assert in a cfg(test) module does not count" {
    # regression: unit tests live inline in src/ under #[cfg(test)], not in a
    # tests/ directory, so path-based scoping cannot exclude them.
    cat > "$REPO_FIXTURE/src/inline_tests.rs" <<'RUST'
use serde::Deserialize;

pub fn grade(v: &str) -> u8 {
    if v.contains("alpha") { 1 } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grades() {
        let line = grade("a");
        assert!(
            line.to_string().contains("expected `cargo clippy`"),
            "{line}"
        );
        assert!(
            line.to_string().contains("ran `cargo clippy`"),
            "{line}"
        );
        assert!(
            line.to_string().contains("not run: clippy"),
            "{line}"
        );
    }
}
RUST

    run_sweep

    [ "$status" -eq 0 ]
    [ "$(rule_count STRING_MATCH_DOMAIN_LOGIC)" -eq 0 ]
}

@test "genuine multi-line substring logic outside any assertion still counts" {
    # The owner scan must not become blanket leniency: the same multi-line
    # shape, without an assert! owner, is a real finding.
    cat > "$REPO_FIXTURE/src/real.rs" <<'RUST'
use serde::Deserialize;

pub fn is_test_file(name: &str) -> bool {
    name.contains("_test.")
        || name.contains(".test.")
        || name.contains(".spec.")
        || name.contains(".e2e.")
        || name.contains("_spec.")
}
RUST

    run_sweep

    [ "$status" -eq 0 ]
    [ "$(rule_count STRING_MATCH_DOMAIN_LOGIC)" -eq 1 ]
}

@test "Rust assert! over a closure body counts as an assertion on every line" {
    # regression beyond the two-line case: `assert!(` opens on one line, the
    # `.contains(` sits inside a closure two lines down. Paren depth has to
    # accumulate across lines, and the carried enclosing call must survive the
    # intermediate lines that open and close their own parens.
    cat > "$REPO_FIXTURE/src/closure.rs" <<'RUST'
use std::time::Duration;

fn f(findings: Vec<String>) {
    assert!(
        findings
            .iter()
            .any(|f| f.contains("how long readiness may take")),
        "{findings:?}"
    );
    assert!(
        findings.iter().any(|f| f.contains("who retries")),
        "{findings:?}"
    );
    assert!(
        findings.iter().any(|f| f.contains("not ready yet")),
        "{findings:?}"
    );
    let _t = Duration::from_secs(1);
}
RUST

    run_sweep

    [ "$status" -eq 0 ]
    [ "$(rule_count STRING_MATCH_DOMAIN_LOGIC)" -eq 0 ]
}

# The sweep walks the working tree with `find`, so an untracked scratch
# directory inside the repo is scanned like source and filed against GitHub.
# That is how 117 issues came to be opened against a Python package unpacked
# into a temporary directory (2026-12-12): none of those paths exist in the
# repository. Only tracked files are the repository's business.
@test "an untracked scratch directory is not scanned" {
    # The shape the sweep's python rule matches: a literal on the left, the
    # domain name on the right of `in`. Written the other way round (`name in
    # (...)`) it matches nothing and this test would pass for the wrong reason.
    scratch_py='
import rdkit


def classify(name, s, x):
    if "alpha" in name:
        return 1
    if "beta" in s:
        return 2
    if "gamma" in x:
        return 3
    return 0
'

    mkdir -p "$REPO_FIXTURE/.scratch/vendor" "$REPO_FIXTURE/src"
    printf '%s' "$scratch_py" > "$REPO_FIXTURE/.scratch/vendor/unrelated.py"
    printf '%s' "$scratch_py" > "$REPO_FIXTURE/src/tracked.py"

    # The tracked file has to be tracked for the scope question to be testable;
    # an empty tracked set falls back to the working-tree walk.
    git -C "$REPO_FIXTURE" add src/tracked.py
    git -C "$REPO_FIXTURE" -c user.email=t@t -c user.name=t commit -qm fixture

    run_sweep

    [ "$status" -eq 0 ]
    # Exactly one finding, and it names the tracked file — not the scratch copy.
    [ "$(rule_count STRING_MATCH_DOMAIN_LOGIC)" -eq 1 ]
    [ "$(jq -sr '[.[] | select(.rule_id == "STRING_MATCH_DOMAIN_LOGIC")][0].file' "$VERDICT")" = "src/tracked.py" ]
}

@test "a tracked file is still scanned" {
    # The same fixture the existing "trailing same-line warnings" test uses, so
    # this pins the other half of the change: excluding untracked content must
    # not exclude the repository's own files.
    cat > "$REPO_FIXTURE/src/classify.rs" <<'RUST'
use serde::Deserialize;

fn classify(value: &str) -> u8 {
    if value.contains("alpha") { return 1; }
    if value.contains("beta") { return 2; }
    if value.contains("gamma") { return 3; }
    0
}
RUST
    git -C "$REPO_FIXTURE" add -A

    run_sweep

    [ "$status" -eq 0 ]
    [ "$(rule_count STRING_MATCH_DOMAIN_LOGIC)" -eq 1 ]
}

@test "a second sweep does not accumulate the first run's findings" {
    cat > "$REPO_FIXTURE/src/classify.rs" <<'RUST'
use serde::Deserialize;

fn classify(value: &str) -> u8 {
    if value.contains("alpha") { return 1; }
    if value.contains("beta") { return 2; }
    if value.contains("gamma") { return 3; }
    0
}
RUST

    # Both runs share one verdict file; nothing clears it between them. The
    # helper below deliberately does NOT `rm` the file, because clearing it in
    # the test would hide the very accumulation being asserted against.
    sweep() {
        run env PATH="$BIN_DIR:$PATH" REPO_DIR="$REPO_FIXTURE" VERDICT_FILE="$VERDICT" bash "$SWEEP"
    }

    sweep
    [ "$status" -eq 0 ]
    [ "$(rule_count STRING_MATCH_DOMAIN_LOGIC)" -eq 1 ]

    sweep
    [ "$status" -eq 0 ]
    # The verdict describes the current tree, so a re-run replaces it rather
    # than appending a second copy of every finding. Accumulating turns the
    # artifact into a log of every past run: a finding whose file has since
    # been fixed still reads as open, and repeated runs inflate the counts
    # without any new signal.
    [ "$(rule_count STRING_MATCH_DOMAIN_LOGIC)" -eq 1 ]
    [ "$(jq -s 'length' "$VERDICT")" -eq 1 ]
}

# `literal_re` is the gate that decides a candidate is a substring check rather
# than set membership, and two of its patterns are written with `\b`. The awk on
# a macOS host (one-true-awk, `awk version 20200816`) does not implement `\b`:
# the escape makes the whole regex match nothing, silently. `candidate_re` uses
# `[[:space:]]` and `[[:alnum:]_]`, so candidates are found and then every one of
# them is discarded at the gate. The python and go string-match rules therefore
# never fire on this platform, and a rule that reports nothing looks exactly like
# a rule with nothing to report.
@test "the python string-match rule fires without GNU awk" {
    cat > "$REPO_FIXTURE/src/rules.py" <<'PY'
import rdkit


def classify(name, s, x):
    if "alpha" in name:
        return 1
    if "beta" in s:
        return 2
    if "gamma" in x:
        return 3
    return 0
PY

    run_sweep

    [ "$status" -eq 0 ]
    [ "$(rule_count STRING_MATCH_DOMAIN_LOGIC)" -eq 1 ]
}

@test "the go string-match rule fires without GNU awk" {
    cat > "$REPO_FIXTURE/src/rules.go" <<'GO'
package main

import "net/url"

func classify(kind, host, path string) int {
    if strings.Contains(kind, "alpha") {
        return 1
    }
    if strings.Contains(host, "beta") {
        return 2
    }
    if strings.Contains(path, "gamma") {
        return 3
    }
    _ = url.Parse
    return 0
}
GO

    run_sweep

    [ "$status" -eq 0 ]
    [ "$(rule_count STRING_MATCH_DOMAIN_LOGIC)" -eq 1 ]
}

# Issue #5003: a Rust test that writes a shell script into a multi-line string
# literal was reported as REPEATED_STRUCTURE_AS_CODE. The named function had no
# Rust branches at all — the only `if` was inside the fixture's shell script.
#
# Two defects combined. `strip_strings` runs per line, so a string continued
# across lines (the trailing `\` below) leaves the quote state desynced, and the
# braces inside the literal get counted as real ones. Once the brace depth stops
# returning to zero, the range parser swallows every following function into the
# first function's range — and the branch count becomes "branches in the rest of
# the file", which clears the >=5 threshold on any sizeable file.
#
# The reproducer is two functions, one branch each, plus a continued string
# literal holding shell `if`s and doubled braces. Correct behaviour is no
# finding, and the second function must still be seen as its own range.
@test "a continued string literal does not merge functions into one range" {
    cat > "$REPO_FIXTURE/src/fixtures.rs" <<'RUST'
fn write_script(path: &std::path::Path) {
    let body = format!("#!/bin/sh\n\
         if [ \"$1\" = 'pr view' ]; then\n\
         printf '%s\\n' '{{\"head\":{head}}}\n'\n\
         exit 0\nfi\n");
    std::fs::write(path, body).unwrap();
}

fn classify_alpha(value: &str) -> u8 {
    if value.contains("alpha") {
        1
    } else {
        0
    }
}
RUST

    run_sweep

    [ "$status" -eq 0 ]
    [ "$(rule_count REPEATED_STRUCTURE_AS_CODE)" -eq 0 ]
}

# The same defect seen from the range parser directly: a file whose first
# function contains a continued string literal must still yield one range per
# function, not one range spanning the file.
@test "each function keeps its own range when an earlier one holds a continued literal" {
    mkdir -p "$REPO_FIXTURE/src"
    cat > "$REPO_FIXTURE/src/ranges.rs" <<'RUST'
fn first() {
    let body = "x\
         if [ \"$1\" = a ]; then\n\
         {{\"k\":{v}}}\n\
         fi";
    let _ = body;
}

fn second() {
    let _x = 1;
}

fn third() {
    let _y = 2;
}
RUST
    git -C "$REPO_FIXTURE" add -A
    git -C "$REPO_FIXTURE" -c user.email=t@example.com -c user.name=t commit -qm fixture

    # Count ranges directly rather than through the sweep, so a failure names
    # the parser rather than the verdict file. One entry per function is correct;
    # a single entry spanning the file is the defect.
    # Source the sweep's helpers rather than eval-extracting one function:
    # function_ranges_brace depends on STRIP_STRINGS_PRELUDE, which is defined
    # above it in the script, and an eval of the function body alone would not
    # see it.
    cat > "$BATS_TEST_TMPDIR/ranges.sh" <<'SH'
#!/usr/bin/env bash
set -eu
# Source the sweep's helpers rather than eval-extracting one function:
# function_ranges_brace depends on STRIP_STRINGS_PRELUDE, defined above it in the
# script, and an eval of the function body alone would not see it.
# Stop before the script's driver section, which starts the sweep on source.
sed -n '1,/^# Order matters: lang-tag/p' "$1" | sed '$d' > "$2"
. "$2"
function_ranges_brace "$3" "$4"
SH

    run bash "$BATS_TEST_TMPDIR/ranges.sh" "$SWEEP" "$BATS_TEST_TMPDIR/helpers.sh" \
        "$REPO_FIXTURE/src/ranges.rs" rust

    [ "$status" -eq 0 ]
    # Three functions: first, second, third.
    [ "$(printf '%s\n' "$output" | grep -c '[0-9]')" -eq 3 ]
}
