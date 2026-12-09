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
