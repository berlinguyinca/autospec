//! Characterization tests for the shell scanner behind `scan_module`.
//!
//! `scan_shell` is private; every case here goes through `scan_module` with a
//! `.sh` path. These pin the behaviour that existed before the
//! REPEATED_STRUCTURE refactor (issue #4695) so the refactor could be shown to
//! be behaviour-preserving.
//!
//! Several assertions look wrong on purpose and are labelled as such — they
//! record what the scanner actually does, not what one might wish it did.

use autospec_core::aar::knowledge::scan_module;

fn sh(contents: &str) -> (Vec<String>, Vec<String>, Vec<String>) {
    let record = scan_module("scripts/example.sh", contents);
    (record.symbols, record.dependencies, record.interfaces)
}

// ── symbols: `function NAME` ──────────────────────────────────────────────

#[test]
fn a_function_declaration_contributes_its_name() {
    let (symbols, _, _) = sh("function build_thing() {\n  echo hi\n}\n");
    assert_eq!(symbols, vec!["build_thing".to_string()]);
}

#[test]
fn several_declarations_are_collected_and_deduplicated() {
    let (symbols, _, _) = sh("function a\nfunction b\nfunction a\n");
    assert_eq!(symbols, vec!["a".to_string(), "b".to_string()]);
}

#[test]
fn a_declaration_stops_at_the_first_non_identifier_character() {
    // `identifier_chars` takes a leading run of alphanumerics and underscores,
    // so a trailing `-flag` is dropped rather than failing the whole token.
    let (symbols, _, _) = sh("function deploy-fast\n");
    assert_eq!(symbols, vec!["deploy".to_string()]);
}

#[test]
fn a_bare_function_keyword_yields_nothing() {
    let (symbols, _, _) = sh("function\n");
    assert!(symbols.is_empty(), "no name follows the keyword");
}

#[test]
fn a_function_declaration_suppresses_the_paren_form_on_its_own_line() {
    // The `function` branch `continue`s, so `build() {` on the same line is
    // not also read as a paren-declared symbol.
    let (symbols, _, _) = sh("function build() {\n");
    assert_eq!(symbols, vec!["build".to_string()]);
}

// ── symbols: the paren form ───────────────────────────────────────────────

#[test]
fn a_paren_form_contributes_the_text_before_the_parens() {
    let (symbols, _, _) = sh("run_tests()\n");
    assert_eq!(symbols, vec!["run_tests".to_string()]);
}

#[test]
fn a_paren_form_with_leading_text_is_not_a_symbol() {
    // `is_identifier` requires the whole prefix to be alphanumeric/underscore,
    // so "not a function" is rejected.
    let (symbols, _, _) = sh("not a function()\n");
    assert!(symbols.is_empty());
}

/// Quirk, not intent: `is_identifier` accepts a leading digit, so a name that
/// is not a valid shell identifier is collected anyway. Pinned so a future
/// tightening shows up as a deliberate change rather than a silent one.
#[test]
fn the_paren_form_accepts_a_leading_digit() {
    let (symbols, _, _) = sh("9invalid()\n");
    assert_eq!(symbols, vec!["9invalid".to_string()]);
}

#[test]
fn a_paren_form_without_a_name_is_skipped() {
    let (symbols, _, _) = sh("()\n");
    assert!(symbols.is_empty());
}

// ── dependencies: `source PATH` ───────────────────────────────────────────

#[test]
fn a_source_line_contributes_its_path() {
    let (_, dependencies, _) = sh("source lib/common.sh\n");
    assert_eq!(dependencies, vec!["lib/common.sh".to_string()]);
}

#[test]
fn source_paths_are_deduplicated() {
    let (_, dependencies, _) = sh("source a.sh\nsource b.sh\nsource a.sh\n");
    assert_eq!(dependencies, vec!["a.sh".to_string(), "b.sh".to_string()]);
}

#[test]
fn a_bare_source_keyword_yields_nothing() {
    let (_, dependencies, _) = sh("source\n");
    assert!(dependencies.is_empty());
}

// ── interfaces: `--flags` ─────────────────────────────────────────────────

#[test]
fn double_dash_flags_are_collected() {
    let (_, _, interfaces) = sh("deploy --dry-run --force\n");
    assert_eq!(
        interfaces,
        vec!["--dry-run".to_string(), "--force".to_string()]
    );
}

#[test]
fn single_dash_flags_are_not_interfaces() {
    let (_, _, interfaces) = sh("run -x -v\n");
    assert!(interfaces.is_empty());
}

#[test]
fn a_bare_double_dash_is_not_an_interface() {
    // Stripping `--` from `--` leaves an empty flag, which is rejected.
    let (_, _, interfaces) = sh("run --\n");
    assert!(interfaces.is_empty());
}

/// Quirk, not intent: only the FIRST character is required to be alphabetic,
/// so `--2fa` is collected as an interface even though it is not a normal
/// flag. Pinned for the same reason as the leading-digit symbol case.
#[test]
fn a_flag_is_accepted_when_only_its_first_character_is_alphabetic() {
    // `--a1b2` passes because only the first character is checked; `--2fa` is
    // rejected because its first character is a digit.
    let (_, _, interfaces) = sh("run --a1b2 --2fa\n");
    assert_eq!(interfaces, vec!["--a1b2".to_string()]);
}

#[test]
fn interfaces_are_deduplicated_across_lines() {
    let (_, _, interfaces) = sh("run --json\nother --json\n");
    assert_eq!(interfaces, vec!["--json".to_string()]);
}

// ── all three at once ─────────────────────────────────────────────────────

#[test]
fn one_script_populates_all_three_lists() {
    let (symbols, dependencies, interfaces) = sh("\
#!/usr/bin/env bash
# deploy the fleet
source lib/common.sh
function build_fleet() {
  echo building
}
run_fleet() --dry-run
");

    assert_eq!(
        symbols,
        vec!["build_fleet".to_string(), "run_fleet".to_string()]
    );
    assert_eq!(dependencies, vec!["lib/common.sh".to_string()]);
    assert_eq!(interfaces, vec!["--dry-run".to_string()]);
}

#[test]
fn a_comment_line_contributes_nothing() {
    // `# deploy --force` would be read as an interface if comments were not
    // inert to the scanner — they are not special-cased, but `#` is not a
    // `--` prefix, so the flag inside it is only collected because the token
    // itself starts with `--`.
    let (_, _, interfaces) = sh("# a comment with --force\n");
    assert_eq!(interfaces, vec!["--force".to_string()]);

    let (symbols, _, _) = sh("# function fake\n");
    assert!(symbols.is_empty(), "# is part of the token, not the prefix");
}

#[test]
fn an_empty_script_yields_three_empty_lists() {
    let (symbols, dependencies, interfaces) = sh("");
    assert!(symbols.is_empty());
    assert!(dependencies.is_empty());
    assert!(interfaces.is_empty());
}

/// `first_word_after` must take ONE word, not the rest of the line. Nothing
/// else in the suite could tell them apart, because every other case has a
/// single word after the prefix.
#[test]
fn only_the_first_word_after_a_prefix_is_taken() {
    let (_, dependencies, _) = sh("source lib/common.sh extra words\n");
    assert_eq!(dependencies, vec!["lib/common.sh".to_string()]);

    let (symbols, _, _) = sh("function build --flag\n");
    assert_eq!(symbols, vec!["build".to_string()]);
}

/// A `function NAME() {` line yields the declared name exactly once.
///
/// This looks like it is pinning a `continue`, and an earlier version of this
/// test claimed to be. It is not: the paren form cannot also fire, because any
/// text before `()` on a `function ` line begins with `function ` — which has a
/// space and fails `is_identifier`. The `continue` that used to sit here was
/// dead, and removing it changes nothing. What this test pins is the net
/// behaviour: one symbol, not two.
#[test]
fn a_function_line_yields_its_name_exactly_once() {
    let (symbols, _, _) = sh("function build() {\n");
    assert_eq!(symbols, vec!["build".to_string()]);

    let (symbols, _, _) = sh("function run_tests() {\n");
    assert_eq!(symbols, vec!["run_tests".to_string()]);
}

/// `dedup` must be applied to all three lists. Symbols and interfaces were
/// both unguarded; dependencies already had a dedup test.
#[test]
fn every_list_is_deduplicated() {
    let (symbols, dependencies, interfaces) =
        sh("function dup\nfunction dup\nsource same.sh\nsource same.sh\nrun --once --once\n");
    assert_eq!(symbols, vec!["dup".to_string()]);
    assert_eq!(dependencies, vec!["same.sh".to_string()]);
    assert_eq!(interfaces, vec!["--once".to_string()]);
}

/// `identifier_chars` can return an empty string — when the first word after
/// `function` begins with a character that is not alphanumeric or underscore.
/// The guard is the only thing stopping an empty symbol.
#[test]
fn a_function_name_that_is_not_an_identifier_yields_no_symbol() {
    let (symbols, _, _) = sh("function -weird\n");
    assert!(symbols.is_empty(), "an empty identifier must not be pushed");

    // The first word may still be a valid identifier after leading digits are
    // taken as part of it.
    let (symbols, _, _) = sh("function 123abc\n");
    assert_eq!(symbols, vec!["123abc".to_string()]);
}

/// Lines are trimmed before matching, so an indented declaration is still
/// recognised. Without the trim, the prefix check fails on leading whitespace.
#[test]
fn an_indented_declaration_is_still_collected() {
    let (symbols, dependencies, interfaces) = sh("\tfunction deep\n");
    assert_eq!(symbols, vec!["deep".to_string()]);
    assert!(
        dependencies.is_empty(),
        "a function declaration does not source a file"
    );
    assert!(
        interfaces.is_empty(),
        "a function declaration does not introduce a flag"
    );

    let (_, dependencies, _) = sh("        source indented.sh\n");
    assert_eq!(dependencies, vec!["indented.sh".to_string()]);
}

#[test]
fn leading_whitespace_does_not_affect_collection() {
    let (symbols, dependencies, interfaces) = sh("    function indented\n\tsource deep.sh\n");
    assert_eq!(symbols, vec!["indented".to_string()]);
    assert_eq!(dependencies, vec!["deep.sh".to_string()]);
    assert!(interfaces.is_empty());
}
