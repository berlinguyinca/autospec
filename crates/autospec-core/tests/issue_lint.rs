use autospec_core::lint::lint_issue_body;

fn valid_issue_body(goal: &str, ac: &str, smoke: &str) -> String {
    format!(
        "## Goal\n{goal}\n\n## Files to read first\n- crates/autospec-core/src/lib.rs\n\n## Implementation outline\n1. Implement the policy.\n\n## Tests required\n- `cargo test -p autospec-core --test issue_lint`\n\n## Dependencies\nnone\n\n## Files touched\n- crates/autospec-core/src/lint/mod.rs\n\n## Acceptance criteria\n{ac}\n\n## Verification\n\n### Primary smoke test (inner loop)\n\n```bash\n{smoke}\n```\n"
    )
}

fn findings(body: &str) -> Vec<(String, String)> {
    lint_issue_body(body)
        .into_iter()
        .map(|finding| (finding.rule_id().to_string(), finding.message))
        .collect()
}

fn expected(rows: &[(&str, &str)]) -> Vec<(String, String)> {
    rows.iter()
        .map(|(rule, message)| ((*rule).to_string(), (*message).to_string()))
        .collect()
}

fn assert_findings(body: &str, rows: &[(&str, &str)]) {
    assert_eq!(findings(body), expected(rows));
}

fn replace_once(body: String, needle: &str, replacement: &str) -> String {
    assert!(body.contains(needle), "body did not contain {needle:?}");
    body.replacen(needle, replacement, 1)
}

#[test]
fn issue_lint_valid_complete_issue_passes() {
    let body = valid_issue_body(
        "Add `lint_issue_body` parity fixtures.",
        "- [ ] `cargo test -p autospec-core --test issue_lint` passes.",
        "cargo test -p autospec-core --test issue_lint",
    );

    assert!(lint_issue_body(&body).is_empty());
}

#[test]
fn issue_lint_allows_two_short_goal_sentences() {
    let body = valid_issue_body(
        "Add `lint_issue_body` fixtures. Keep `cargo test issue_lint` green.",
        "- [ ] `cargo test issue_lint` reports no findings.",
        "cargo test issue_lint",
    );

    assert!(lint_issue_body(&body).is_empty());
}

#[test]
fn issue_lint_allows_a_zero_terminal_goal() {
    let body = valid_issue_body(
        "Add lint issue parity fixtures without terminal punctuation",
        "- [ ] `cargo test issue_lint` reports no findings.",
        "cargo test issue_lint",
    );

    assert!(lint_issue_body(&body).is_empty());
}

#[test]
fn issue_lint_reports_a_goal_over_the_sentence_limit_with_the_shell_message() {
    let body = valid_issue_body(
        "Add `lint_issue_body` fixtures. Keep the tests green. Preserve shell parity.",
        "- [ ] `cargo test issue_lint` reports no findings.",
        "cargo test issue_lint",
    );

    assert_findings(
        &body,
        &[(
            "GOAL_NOT_ONE_SENTENCE",
            "Goal must be at most 2 sentences and 30 words; found 3 sentence(s) and 10 word(s)",
        )],
    );
}

#[test]
fn issue_lint_reports_goal_vague_with_the_shell_message() {
    let body = valid_issue_body(
        "improve the issue body.",
        "- [ ] `cargo test issue_lint` passes.",
        "cargo test issue_lint",
    );

    assert_findings(
        &body,
        &[(
            "GOAL_VAGUE",
            "Bare vague verb 'improve' used without a concrete object (path, backtick term, number, or UPPER_SNAKE label)",
        )],
    );
}

#[test]
fn issue_lint_uses_any_nonempty_backtick_span_as_a_concrete_goal_object() {
    let body = valid_issue_body(
        "improve `` `lint_issue_body` output.",
        "- [ ] `cargo test issue_lint` passes.",
        "cargo test issue_lint",
    );

    assert!(lint_issue_body(&body).is_empty());
}

#[test]
fn issue_lint_does_not_treat_a_number_inside_a_word_as_concrete() {
    let body = valid_issue_body(
        "improve v1 output.",
        "- [ ] `cargo test issue_lint` passes.",
        "cargo test issue_lint",
    );

    assert_findings(
        &body,
        &[ (
            "GOAL_VAGUE",
            "Bare vague verb 'improve' used without a concrete object (path, backtick term, number, or UPPER_SNAKE label)",
        )],
    );
}

#[test]
fn issue_lint_uses_unicode_aware_word_boundaries_like_the_shell() {
    let body = valid_issue_body(
        "éimprove improveé output.",
        "- [ ] Output élooks looksé.",
        "echo éTBD TBDé",
    );

    assert!(lint_issue_body(&body).is_empty());
}

#[test]
fn issue_lint_does_not_treat_unicode_adjacent_numbers_or_labels_as_concrete() {
    for goal in ["improve é1 output.", "improve éTOKEN output."] {
        let body = valid_issue_body(
            goal,
            "- [ ] `cargo test issue_lint` passes.",
            "cargo test issue_lint",
        );

        assert_findings(
            &body,
            &[ (
                "GOAL_VAGUE",
                "Bare vague verb 'improve' used without a concrete object (path, backtick term, number, or UPPER_SNAKE label)",
            )],
        );
    }
}

#[test]
fn issue_lint_reports_goal_hedge_with_the_shell_message() {
    let body = valid_issue_body(
        "The issue should return a stable result.",
        "- [ ] `cargo test issue_lint` passes.",
        "cargo test issue_lint",
    );

    assert_findings(
        &body,
        &[(
            "GOAL_HEDGE",
            "Hedging word 'should' found in Goal section; state the outcome flatly",
        )],
    );
}

#[test]
fn issue_lint_reports_missing_goal_with_the_shell_message() {
    let body = valid_issue_body(
        "",
        "- [ ] `cargo test issue_lint` passes.",
        "cargo test issue_lint",
    );

    assert_findings(
        &body,
        &[("GOAL_NOT_ONE_SENTENCE", "Goal section is empty or missing")],
    );
}

#[test]
fn issue_lint_reports_ac_prose_with_the_shell_message() {
    let body = valid_issue_body(
        "Add `lint_issue_body` parity fixtures.",
        "- [ ] `cargo test issue_lint` passes.\nThis criterion is prose, not a checkbox.",
        "cargo test issue_lint",
    );

    assert_findings(
        &body,
        &[(
            "AC_PROSE",
            "AC line 2 is not a checkbox ('- [ ]' with content required): This criterion is prose, not a checkbox.",
        )],
    );
}

#[test]
fn issue_lint_reports_ac_subjective_with_the_shell_message() {
    let body = valid_issue_body(
        "Add `lint_issue_body` parity fixtures.",
        "- [ ] Output looks clean for `autospec`.",
        "cargo test issue_lint",
    );

    assert_findings(
        &body,
        &[(
            "AC_SUBJECTIVE",
            "AC item 1 contains subjective word 'looks': - [ ] Output looks clean for `autospec`.",
        )],
    );
}

#[test]
fn issue_lint_reports_ac_too_long_with_the_shell_message() {
    let item = "x".repeat(121);
    let body = valid_issue_body(
        "Add `lint_issue_body` parity fixtures.",
        &format!("- [ ] {item}"),
        "cargo test issue_lint",
    );
    let message = format!("AC item 1 is 121 chars (max 120): {}...", "x".repeat(60));

    assert_eq!(findings(&body), vec![("AC_TOO_LONG".to_string(), message)]);
}

#[test]
fn issue_lint_reports_prohibition_only_acceptance_criteria() {
    for criterion in [
        "- [ ] The parser never panics on malformed input.",
        "- [ ] Agents must not commit in the primary checkout.",
        "- [ ] The tool shall not write outside the worktree.",
        "- [ ] The renderer cannot render without a frame.",
        "- [ ] The output does not leak secrets.",
        "- [ ] Never emit `!!`.",
    ] {
        let body = valid_issue_body(
            "Add `lint_issue_body` parity fixtures.",
            criterion,
            "cargo test issue_lint",
        );
        let message = format!(
            "AC item 1 is prohibition-only; name a check that runs, a type that constrains, or a helper that call sites must go through: {criterion}"
        );

        assert_eq!(
            findings(&body),
            vec![("AC_PROHIBITION_ONLY".to_string(), message)],
            "criterion {criterion:?} must fail issue quality"
        );
    }
}

#[test]
fn issue_lint_accepts_a_prohibition_that_names_a_mechanism() {
    for criterion in [
        "- [ ] `cargo test --workspace` never skips a failing binary.",
        "- [ ] `parse_declared_path` does not accept absolute paths.",
        "- [ ] The `AUTOSPEC_NO_GUARDIAN` env var must not be required.",
    ] {
        let body = valid_issue_body(
            "Add `lint_issue_body` parity fixtures.",
            criterion,
            "cargo test issue_lint",
        );

        assert!(
            lint_issue_body(&body).is_empty(),
            "criterion {criterion:?} must pass issue quality"
        );
    }
}

#[test]
fn issue_lint_does_not_treat_an_embedded_prohibition_word_as_a_prohibition() {
    let body = valid_issue_body(
        "Add `lint_issue_body` parity fixtures.",
        "- [ ] The nevermore suite runs end to end.",
        "cargo test issue_lint",
    );

    assert!(lint_issue_body(&body).is_empty());
}

#[test]
fn issue_lint_reports_subjective_and_prohibition_only_in_item_order() {
    let criterion = "- [ ] The output looks clean and never leaks secrets.";
    let body = valid_issue_body(
        "Add `lint_issue_body` parity fixtures.",
        criterion,
        "cargo test issue_lint",
    );

    assert_findings(
        &body,
        &[
            (
                "AC_SUBJECTIVE",
                "AC item 1 contains subjective word 'looks': - [ ] The output looks clean and never leaks secrets.",
            ),
            (
                "AC_PROHIBITION_ONLY",
                "AC item 1 is prohibition-only; name a check that runs, a type that constrains, or a helper that call sites must go through: - [ ] The output looks clean and never leaks secrets.",
            ),
        ],
    );
}

#[test]
fn issue_lint_reports_empty_acceptance_criteria_with_the_shell_message() {
    let body = valid_issue_body(
        "Add `lint_issue_body` parity fixtures.",
        "",
        "cargo test issue_lint",
    );

    assert_findings(
        &body,
        &[(
            "AC_EMPTY",
            "Acceptance criteria section has no checkbox items (section missing or empty)",
        )],
    );
}

#[test]
fn issue_lint_reports_acceptance_criteria_without_any_checkbox() {
    let body = valid_issue_body(
        "Add `lint_issue_body` parity fixtures.",
        "The Rust test must pass.",
        "cargo test issue_lint",
    );

    assert_findings(
        &body,
        &[(
            "AC_EMPTY",
            "Acceptance criteria section has no '- [ ]' checkbox items",
        )],
    );
}

#[test]
fn issue_lint_keeps_the_shells_non_enforced_ac_token_check_non_enforced() {
    let body = valid_issue_body(
        "Add `lint_issue_body` parity fixtures.",
        "- [ ] the criterion has no concrete token",
        "cargo test issue_lint",
    );

    assert!(lint_issue_body(&body).is_empty());
}

#[test]
fn issue_lint_reports_multiline_smoke_with_the_shell_message() {
    let body = valid_issue_body(
        "Add `lint_issue_body` parity fixtures.",
        "- [ ] `cargo test issue_lint` passes.",
        "cargo test issue_lint\ncargo test --workspace",
    );

    assert_findings(
        &body,
        &[(
            "SMOKE_MULTI_LINE",
            "Primary smoke test has 2 non-blank/non-comment lines (must be exactly 1; use '&&' to chain)",
        )],
    );
}

#[test]
fn issue_lint_reports_smoke_placeholder_with_the_shell_message() {
    let body = valid_issue_body(
        "Add `lint_issue_body` parity fixtures.",
        "- [ ] `cargo test issue_lint` passes.",
        "cargo test <TODO>",
    );

    assert_findings(
        &body,
        &[(
            "SMOKE_PLACEHOLDER",
            "Primary smoke test block contains placeholder '<TODO>'",
        )],
    );
}

#[test]
fn issue_lint_reports_unfenced_smoke_with_the_shell_message() {
    let body = replace_once(
        valid_issue_body(
            "Add `lint_issue_body` parity fixtures.",
            "- [ ] `cargo test issue_lint` passes.",
            "cargo test issue_lint",
        ),
        "```bash\ncargo test issue_lint\n```",
        "Run `cargo test issue_lint`.",
    );

    assert_findings(
        &body,
        &[(
            "SMOKE_NOT_FENCED",
            "No fenced code block found under Primary smoke test heading",
        )],
    );
}

#[test]
fn issue_lint_allows_a_missing_smoke_section() {
    let body = valid_issue_body(
        "Add `lint_issue_body` parity fixtures.",
        "- [ ] `cargo test issue_lint` passes.",
        "cargo test issue_lint",
    )
    .split("\n## Verification")
    .next()
    .expect("valid fixture has verification")
    .to_owned();

    assert!(lint_issue_body(&body).is_empty());
}

#[test]
fn issue_lint_checks_only_the_first_fenced_smoke_block() {
    let body = valid_issue_body(
        "Add `lint_issue_body` parity fixtures.",
        "- [ ] `cargo test issue_lint` passes.",
        "echo first\n```\n\n```bash\necho <TODO>\necho second",
    );

    assert!(lint_issue_body(&body).is_empty());
}

#[test]
fn issue_lint_reports_each_missing_required_section_with_the_shell_message() {
    for (section, rule, message) in [
        (
            "## Files to read first\n- crates/autospec-core/src/lib.rs\n\n",
            "MISSING_SECTION_FILES_TO_READ",
            "Body has no '## Files to read first' heading (implementer reads it)",
        ),
        (
            "## Implementation outline\n1. Implement the policy.\n\n",
            "MISSING_SECTION_IMPL_OUTLINE",
            "Body has no '## Implementation outline' heading (implementer reads it)",
        ),
        (
            "## Tests required\n- `cargo test -p autospec-core --test issue_lint`\n\n",
            "MISSING_SECTION_TESTS",
            "Body has no '## Tests required' heading (implementer reads it)",
        ),
    ] {
        let body = replace_once(
            valid_issue_body(
                "Add `lint_issue_body` parity fixtures.",
                "- [ ] `cargo test issue_lint` passes.",
                "cargo test issue_lint",
            ),
            section,
            "",
        );

        assert_findings(&body, &[(rule, message)]);
    }
}

#[test]
fn issue_lint_reports_malformed_dependencies_with_the_shell_message() {
    let body = replace_once(
        valid_issue_body(
            "Add `lint_issue_body` parity fixtures.",
            "- [ ] `cargo test issue_lint` passes.",
            "cargo test issue_lint",
        ),
        "## Dependencies\nnone",
        "## Dependencies\nblocked by #5",
    );

    assert_findings(
        &body,
        &[(
            "DEPS_MALFORMED",
            "Dependencies line must be 'Depends on issue #N' or 'none': blocked by #5",
        )],
    );
}

#[test]
fn issue_lint_reports_too_many_files_with_the_shell_message() {
    let body = replace_once(
        valid_issue_body(
            "Add `lint_issue_body` parity fixtures.",
            "- [ ] `cargo test issue_lint` passes.",
            "cargo test issue_lint",
        ),
        "- crates/autospec-core/src/lint/mod.rs",
        "- scripts/a.sh\n- scripts/b.sh\n- scripts/c.sh\n- scripts/d.sh",
    );

    assert_findings(
        &body,
        &[(
            "TOO_MANY_FILES",
            "Files touched lists 4 logical units (max 3; trio members + derived goldens count as one); split the issue to stay small-LLM-sized",
        )],
    );
}

#[test]
fn issue_lint_allows_three_logical_file_units() {
    let body = replace_once(
        valid_issue_body(
            "Add `lint_issue_body` parity fixtures.",
            "- [ ] `cargo test issue_lint` passes.",
            "cargo test issue_lint",
        ),
        "- crates/autospec-core/src/lint/mod.rs",
        "- skills/autospec/SKILL.md\n- skills/autospec/codex/prompt.md\n- skills/autospec/opencode/agent.md\n- tests/fixtures/skill-goldens/autospec.sha256\n- scripts/a.sh\n- scripts/b.sh",
    );

    assert!(lint_issue_body(&body).is_empty());
}

#[test]
fn issue_lint_rejects_malformed_files_touched_entries() {
    for entry in [
        "To be determined.",
        "/",
        ".",
        "../src/changed.rs",
        "/src/changed.rs",
        "src/changed.rs//",
        "src/changed.rs vendor/other.rs",
    ] {
        let body = replace_once(
            valid_issue_body(
                "Add `lint_issue_body` parity fixtures.",
                "- [ ] `cargo test issue_lint` passes.",
                "cargo test issue_lint",
            ),
            "- crates/autospec-core/src/lint/mod.rs",
            &format!("- {entry}"),
        );

        assert_eq!(
            findings(&body),
            vec![(
                "FILES_TOUCHED_MALFORMED".to_string(),
                format!(
                    "Files touched entry must be one safe repo-relative file or trailing-slash directory: - {entry}"
                ),
            )],
            "entry {entry:?} must fail issue quality"
        );
    }
}

#[test]
fn issue_lint_rejects_whitespace_only_files_touched_bullet() {
    let body = replace_once(
        valid_issue_body(
            "Add `lint_issue_body` parity fixtures.",
            "- [ ] `cargo test issue_lint` passes.",
            "cargo test issue_lint",
        ),
        "- crates/autospec-core/src/lint/mod.rs",
        "- ",
    );

    assert_eq!(
        findings(&body),
        vec![(
            "FILES_TOUCHED_MALFORMED".to_string(),
            "Files touched entry must be one safe repo-relative file or trailing-slash directory: -"
                .to_string(),
        )]
    );
}

#[test]
fn issue_lint_accepts_an_explicit_repo_relative_directory() {
    let body = replace_once(
        valid_issue_body(
            "Add `lint_issue_body` parity fixtures.",
            "- [ ] `cargo test issue_lint` passes.",
            "cargo test issue_lint",
        ),
        "- crates/autospec-core/src/lint/mod.rs",
        "- crates/autospec-core/src/lint/",
    );

    assert!(lint_issue_body(&body).is_empty());
}

#[test]
fn issue_lint_reports_body_too_long_with_the_shell_message() {
    let body = format!(
        "{}\n## Notes\n{}",
        valid_issue_body(
            "Add `lint_issue_body` parity fixtures.",
            "- [ ] `cargo test issue_lint` passes.",
            "cargo test issue_lint",
        ),
        "word ".repeat(401)
    );
    let word_count = body.split_whitespace().count();

    assert_eq!(
        findings(&body),
        vec![(("BODY_TOO_LONG").to_string(), format!(
            "Body is {word_count} words (max 400); a small-LLM implementer cannot hold an over-long issue"
        ))]
    );
}

#[test]
fn issue_lint_keeps_the_400_word_body_limit_inclusive() {
    let mut body = valid_issue_body(
        "Add `lint_issue_body` parity fixtures.",
        "- [ ] `cargo test issue_lint` passes.",
        "cargo test issue_lint",
    );
    let extra_words = 400 - body.split_whitespace().count();
    body.push(' ');
    body.push_str(&"word ".repeat(extra_words));
    assert_eq!(body.split_whitespace().count(), 400);

    assert!(lint_issue_body(&body).is_empty());
}

#[test]
fn issue_lint_reports_outline_too_long_with_the_shell_message() {
    let outline = (1..=31)
        .map(|index| format!("{index}. Implement step {index}."))
        .collect::<Vec<_>>()
        .join("\n");
    let body = replace_once(
        valid_issue_body(
            "Add `lint_issue_body` parity fixtures.",
            "- [ ] `cargo test issue_lint` passes.",
            "cargo test issue_lint",
        ),
        "1. Implement the policy.",
        &outline,
    );

    assert_findings(
        &body,
        &[(
            "OUTLINE_TOO_LONG",
            "Implementation outline has 31 non-blank lines (max 30); tighten or split",
        )],
    );
}

#[test]
fn issue_lint_keeps_the_30_line_outline_limit_inclusive() {
    let outline = (1..=30)
        .map(|index| format!("{index}. Implement step {index}."))
        .collect::<Vec<_>>()
        .join("\n");
    let body = replace_once(
        valid_issue_body(
            "Add `lint_issue_body` parity fixtures.",
            "- [ ] `cargo test issue_lint` passes.",
            "cargo test issue_lint",
        ),
        "1. Implement the policy.",
        &outline,
    );

    assert!(lint_issue_body(&body).is_empty());
}

#[test]
fn issue_lint_preserves_the_shell_rule_order_for_multiple_findings() {
    let outline = (1..=31)
        .map(|index| format!("{index}. Implement step {index}."))
        .collect::<Vec<_>>()
        .join("\n");
    let body = format!(
        "{}\n<!-- ui-feature -->\n\n## Notes\n{}",
        replace_once(
            replace_once(
                replace_once(
                    replace_once(
                        replace_once(
                            replace_once(
                                valid_issue_body(
                                    "improve the issue body should become better.",
                                    "- [ ] Output looks clean for `autospec`.\nThis line is prose.",
                                    "echo <TODO>\necho two",
                                ),
                                "## Files to read first\n- crates/autospec-core/src/lib.rs\n\n",
                                "",
                            ),
                            "## Tests required\n- `cargo test -p autospec-core --test issue_lint`\n\n",
                            "",
                        ),
                        "## Dependencies\nnone",
                        "## Dependencies\nblocked by #5",
                    ),
                    "- crates/autospec-core/src/lint/mod.rs",
                    "- scripts/a.sh\n- scripts/b.sh\n- scripts/c.sh\n- scripts/d.sh",
                ),
                "1. Implement the policy.",
                &outline,
            ),
            "## Verification",
            "## Verification",
        ),
        "word ".repeat(401)
    );
    let word_count = body.split_whitespace().count();

    assert_eq!(
        findings(&body),
        vec![
            (
                "GOAL_VAGUE".to_string(),
                "Bare vague verb 'improve' used without a concrete object (path, backtick term, number, or UPPER_SNAKE label)".to_string(),
            ),
            (
                "GOAL_HEDGE".to_string(),
                "Hedging word 'should' found in Goal section; state the outcome flatly".to_string(),
            ),
            (
                "AC_SUBJECTIVE".to_string(),
                "AC item 1 contains subjective word 'looks': - [ ] Output looks clean for `autospec`.".to_string(),
            ),
            (
                "AC_PROSE".to_string(),
                "AC line 2 is not a checkbox ('- [ ]' with content required): This line is prose.".to_string(),
            ),
            (
                "SMOKE_PLACEHOLDER".to_string(),
                "Primary smoke test block contains placeholder '<TODO>'".to_string(),
            ),
            (
                "SMOKE_MULTI_LINE".to_string(),
                "Primary smoke test has 2 non-blank/non-comment lines (must be exactly 1; use '&&' to chain)".to_string(),
            ),
            (
                "MISSING_SECTION_FILES_TO_READ".to_string(),
                "Body has no '## Files to read first' heading (implementer reads it)".to_string(),
            ),
            (
                "MISSING_SECTION_TESTS".to_string(),
                "Body has no '## Tests required' heading (implementer reads it)".to_string(),
            ),
            (
                "DEPS_MALFORMED".to_string(),
                "Dependencies line must be 'Depends on issue #N' or 'none': blocked by #5".to_string(),
            ),
            (
                "TOO_MANY_FILES".to_string(),
                "Files touched lists 4 logical units (max 3; trio members + derived goldens count as one); split the issue to stay small-LLM-sized".to_string(),
            ),
            (
                "BODY_TOO_LONG".to_string(),
                format!("Body is {word_count} words (max 400); a small-LLM implementer cannot hold an over-long issue"),
            ),
            (
                "OUTLINE_TOO_LONG".to_string(),
                "Implementation outline has 31 non-blank lines (max 30); tighten or split".to_string(),
            ),
            (
                "UI_SECTIONS_INCOMPLETE".to_string(),
                "UI feature detected; missing required section(s): '## Design reference' '## Interaction states' '## UX flows' '## Motion & feedback' '## Device & viewport' (UI issues need Design reference + Interaction states + UX flows + Motion & feedback + Device & viewport)".to_string(),
            ),
        ]
    );
}

fn dag_test_body(dependencies: &str, metadata: Option<&str>) -> String {
    let base = valid_issue_body(
        "Add `lint_issue_body` DAG fixtures.",
        "- [ ] `cargo test -p autospec-core --test issue_lint` passes.",
        "cargo test -p autospec-core --test issue_lint",
    );
    let body = replace_once(
        base,
        "## Dependencies\nnone",
        &format!("## Dependencies\n{dependencies}"),
    );
    match metadata {
        Some(block) => format!("{body}\n```text\n{block}\n```\n"),
        None => body,
    }
}

#[test]
fn issue_lint_warns_as_dag_001_for_reason_code_free_dependency() {
    let body = dag_test_body("Depends on issue #42", None);

    assert_findings(
        &body,
        &[(
            "AS-DAG-001",
            "dependency is unjustified: no reason code and no artifact named",
        )],
    );
}

#[test]
fn issue_lint_warns_as_dag_001_per_dependency_edge() {
    let body = dag_test_body("Depends on issue #42\nDepends on issue #43", None);

    assert_findings(
        &body,
        &[
            (
                "AS-DAG-001",
                "dependency is unjustified: no reason code and no artifact named",
            ),
            (
                "AS-DAG-001",
                "dependency is unjustified: no reason code and no artifact named",
            ),
        ],
    );
}

// The metadata parser is a hand-written indentation state machine, and the
// indentation tiers are the whole contract: a `hard:` key one space too far
// left is not a `hard:` key, and a list item one space too far right is not a
// list item. The sweep reported REPEATED_STRUCTURE in the parser (issue
// #4684); these pin its behaviour so the refactor is provably behaviour-
// preserving.

/// A metadata block whose `hard:` list carries the given item lines, with the
/// standard 6-space item indent.
fn hard_items(items: &[&str]) -> String {
    let mut block = String::from("autospec:\n  dependencies:\n    hard:");
    for item in items {
        block.push_str(&format!("\n      {item}"));
    }
    block
}

#[test]
fn metadata_a_non_numeric_issue_drops_the_entry_silently() {
    let body = dag_test_body(
        "Depends on issue #42",
        Some(&hard_items(&[
            "issue: abc",
            "reason_code: consumes-new-interface",
        ])),
    );

    // No entry is created, so the Markdown dependency is unjustified and the
    // metadata set is empty rather than {42}.
    assert_findings(
        &body,
        &[
            (
                "AS-DAG-001",
                "dependency is unjustified: no reason code and no artifact named",
            ),
            (
                "AS-DAG-009",
                "machine metadata declares {} but the Markdown dependency section declares {42}",
            ),
        ],
    );
}

#[test]
fn metadata_a_hard_list_with_no_issue_key_produces_no_entry() {
    let body = dag_test_body(
        "Depends on issue #42",
        Some(&hard_items(&["reason_code: consumes-new-interface"])),
    );

    assert_findings(
        &body,
        &[
            (
                "AS-DAG-001",
                "dependency is unjustified: no reason code and no artifact named",
            ),
            (
                "AS-DAG-009",
                "machine metadata declares {} but the Markdown dependency section declares {42}",
            ),
        ],
    );
}

#[test]
fn metadata_a_malformed_second_entry_does_not_disturb_the_first() {
    let body = dag_test_body(
        "Depends on issue #42",
        Some(&hard_items(&[
            "issue: 42",
            "reason_code: consumes-new-interface",
            "issue: abc",
            "artifact: crates/autospec-core/src/lib.rs",
        ])),
    );

    // Entry 42 parses with its reason code; the malformed second entry is
    // dropped and its `artifact:` is discarded with it (`current` is `None`,
    // so a stray subkey attaches to nothing).
    assert!(lint_issue_body(&body).is_empty());
}

#[test]
fn metadata_quoted_issue_numbers_parse() {
    for scalar in ["\"42\"", "'42'"] {
        let body = dag_test_body(
            "Depends on issue #42",
            Some(&hard_items(&[
                &format!("issue: {scalar}"),
                "reason_code: consumes-new-interface",
            ])),
        );
        assert!(
            lint_issue_body(&body).is_empty(),
            "an issue number quoted with {scalar} is still 42"
        );
    }
}

#[test]
fn metadata_comments_and_blank_lines_are_skipped_at_any_indent() {
    let block = "autospec:\n  dependencies:\n    hard:\n      # a note\n\n      - issue: 42\n        reason_code: consumes-new-interface";
    let body = dag_test_body("Depends on issue #42", Some(block));

    assert!(lint_issue_body(&body).is_empty());
}

#[test]
fn metadata_a_hard_key_at_the_wrong_indent_is_not_a_hard_key() {
    // Three indents, so the `hard:` line lands in the subkey tier but is read
    // as a top-level key.
    let too_shallow = "autospec:\n  dependencies:\n  hard:\n      - issue: 42\n        reason_code: consumes-new-interface";
    // Five indents, so `hard:` reads as a list item and is never a key.
    let too_deep = "autospec:\n  dependencies:\n     hard:\n      - issue: 42\n        reason_code: consumes-new-interface";

    for (name, block) in [("two spaces", too_shallow), ("five spaces", too_deep)] {
        let body = dag_test_body("Depends on issue #42", Some(block));
        assert_findings(
            &body,
            &[
                (
                    "AS-DAG-001",
                    "dependency is unjustified: no reason code and no artifact named",
                ),
                (
                    "AS-DAG-009",
                    "machine metadata declares {} but the Markdown dependency section declares {42}",
                ),
            ],
            // `assert_findings` compares in order; the two cases expect the
            // same pair, so reuse is fine.
        );
        let _ = name;
    }
}

#[test]
fn metadata_a_list_item_at_the_subkey_indent_is_not_a_list_item() {
    let block = "autospec:\n  dependencies:\n    hard:\n    - issue: 42\n      reason_code: consumes-new-interface";
    let body = dag_test_body("Depends on issue #42", Some(block));

    assert_findings(
        &body,
        &[
            (
                "AS-DAG-001",
                "dependency is unjustified: no reason code and no artifact named",
            ),
            (
                "AS-DAG-009",
                "machine metadata declares {} but the Markdown dependency section declares {42}",
            ),
        ],
    );
}

#[test]
fn metadata_a_dependencies_key_at_the_subkey_indent_is_not_the_key() {
    let block = "autospec:\n   dependencies:\n    hard:\n      - issue: 42\n        reason_code: consumes-new-interface";
    let body = dag_test_body("Depends on issue #42", Some(block));

    assert_findings(
        &body,
        &[
            (
                "AS-DAG-001",
                "dependency is unjustified: no reason code and no artifact named",
            ),
            (
                "AS-DAG-009",
                "machine metadata declares {} but the Markdown dependency section declares {42}",
            ),
        ],
    );
}

#[test]
fn metadata_a_top_level_key_ends_the_hard_list() {
    let block = "autospec:\n  dependencies:\n    hard:\n      - issue: 42\n        reason_code: consumes-new-interface\n    soft:\n      - issue: 9\n        artifact: crates/autospec-core/src/lib.rs";
    let body = dag_test_body("Depends on issue #42", Some(block));

    // Only entry 42 is a hard dependency; `soft:` closes the list and its
    // items are never parsed.
    assert!(lint_issue_body(&body).is_empty());
}

#[test]
fn metadata_two_hard_entries_both_parse() {
    let block = "autospec:\n  dependencies:\n    hard:\n      - issue: 42\n        reason_code: consumes-new-interface\n      - issue: 7\n        reason_code: consumes-new-interface";
    let body = dag_test_body("Depends on issue #42", Some(block));

    // 42 is justified, 7 is not declared in the Markdown section.
    assert_findings(
        &body,
        &[(
            "AS-DAG-009",
            "machine metadata declares {7, 42} but the Markdown dependency section declares {42}",
        )],
    );
}

#[test]
fn metadata_an_artifact_alone_justifies_a_dependency() {
    let body = dag_test_body(
        "Depends on issue #42",
        Some(&hard_items(&[
            "issue: 42",
            "artifact: crates/autospec-core/src/lib.rs",
        ])),
    );

    assert!(lint_issue_body(&body).is_empty());

    // And the version where the artifact is the ONLY thing justifying it: with
    // no reason code at all, deleting the `artifact:` key turns this silent
    // and AS-DAG-001 appears. That is what makes the key itself observable.
    let bare = dag_test_body("Depends on issue #42", Some(&hard_items(&["issue: 42"])));
    assert_findings(
        &bare,
        &[(
            "AS-DAG-001",
            "dependency is unjustified: no reason code and no artifact named",
        )],
    );
}

#[test]
fn metadata_an_unjustified_dependency_without_an_artifact_still_warns() {
    // The negative control for the test above: `artifact:` is the only thing
    // that clears AS-DAG-001 here, so deleting the key must be visible.
    let body = dag_test_body(
        "Depends on issue #42",
        Some(&hard_items(&["issue: 42", "reason_code: unknown-code"])),
    );

    assert_findings(
        &body,
        &[(
            "AS-DAG-001",
            "dependency is unjustified: reason code 'unknown-code' is not a recognized code and no artifact is named",
        )],
    );
}

#[test]
fn metadata_a_top_level_key_flushes_the_entry_before_it() {
    // `reason_code:` sits at indent 2, so it is a top-level key: it ends the
    // hard list AND flushes the open entry, which AS-DAG-001 then reports.
    let block = "autospec:\n  dependencies:\n    hard:\n      - issue: 42\n  reason_code: consumes-new-interface";
    let body = dag_test_body("Depends on issue #42", Some(block));

    assert_findings(
        &body,
        &[(
            "AS-DAG-001",
            "dependency is unjustified: no reason code and no artifact named",
        )],
    );
}

#[test]
fn metadata_a_comment_only_entry_produces_nothing() {
    // Every line of the `hard:` list is a comment, so no entry is ever opened.
    let block = "autospec:\n  dependencies:\n    hard:\n      # nothing here\n      # really";
    let body = dag_test_body("Depends on issue #42", Some(block));

    assert_findings(
        &body,
        &[
            (
                "AS-DAG-001",
                "dependency is unjustified: no reason code and no artifact named",
            ),
            (
                "AS-DAG-009",
                "machine metadata declares {} but the Markdown dependency section declares {42}",
            ),
        ],
    );
}

#[test]
fn metadata_a_comment_line_is_not_parsed_as_a_key() {
    // A comment that looks exactly like a `hard:` key must not open the list.
    let block = "autospec:\n  dependencies:\n    hard:\n      # - issue: 42\n      #   reason_code: consumes-new-interface";
    let body = dag_test_body("Depends on issue #42", Some(block));

    assert_findings(
        &body,
        &[
            (
                "AS-DAG-001",
                "dependency is unjustified: no reason code and no artifact named",
            ),
            (
                "AS-DAG-009",
                "machine metadata declares {} but the Markdown dependency section declares {42}",
            ),
        ],
    );
}

#[test]
fn metadata_a_comment_at_a_key_indent_does_not_open_a_list() {
    // At indent <=2 a comment is normally skipped. If the skip were dropped,
    // `# hard:` would still not match `hard:`... but `#   dependencies:` must
    // not be read as the dependencies key either. This pins that a comment can
    // never open the list at any indent tier.
    let block = "autospec:\n  # dependencies:\n    hard:\n      - issue: 42\n        reason_code: consumes-new-interface";
    let body = dag_test_body("Depends on issue #42", Some(block));

    assert_findings(
        &body,
        &[
            (
                "AS-DAG-001",
                "dependency is unjustified: no reason code and no artifact named",
            ),
            (
                "AS-DAG-009",
                "machine metadata declares {} but the Markdown dependency section declares {42}",
            ),
        ],
    );
}

#[test]
fn metadata_a_second_top_level_key_ends_the_hard_list() {
    // The first `hard:` list is closed by a top-level `dependencies:`-less key
    // at indent 0, and a SECOND list under it must not be parsed: only the
    // keys `dependencies:` and `hard:` exist. Here the second group sits under
    // a fresh top-level key, so nothing after it parses.
    let block = "autospec:\ndependencies:\n  hard:\n    - issue: 42\n      reason_code: consumes-new-interface";
    let body = dag_test_body("Depends on issue #42", Some(block));

    // `dependencies:` at indent 0 is a top-level key, so the list never opens.
    assert_findings(
        &body,
        &[
            (
                "AS-DAG-001",
                "dependency is unjustified: no reason code and no artifact named",
            ),
            (
                "AS-DAG-009",
                "machine metadata declares {} but the Markdown dependency section declares {42}",
            ),
        ],
    );
}

#[test]
fn metadata_a_non_hard_subkey_at_the_subkey_indent_ends_the_hard_list() {
    // `- issue: 42` at indent 8 opens an entry; a `soft:` line at indent 4 is
    // a subkey that is not `hard:`, so it flushes the open entry AND closes the
    // list. Without the flush the entry would survive into `entries`.
    let block = "autospec:\n  dependencies:\n    hard:\n        reason_code: unknown-code\n        artifact: a.rs\n      - issue: 42\n    soft:\n      - issue: 42\n        artifact: b.rs";
    let body = dag_test_body("Depends on issue #42", Some(block));

    // Only one entry (42 from the `- issue:` line) is ever produced, and it has
    // no reason code and no artifact because both subkeys preceded it.
    assert_findings(
        &body,
        &[(
            "AS-DAG-001",
            "dependency is unjustified: no reason code and no artifact named",
        )],
    );
}

#[test]
fn metadata_a_top_level_key_ends_the_list_and_a_second_list_is_never_read() {
    // `other:` at indent 0 is a top-level key: it clears `in_hard`, so the
    // second `hard:` group below it is never parsed. Metadata is {42} only.
    let block = "autospec:\n  dependencies:\n    hard:\n      - issue: 42\n        artifact: crates/a.rs\n  other:\n    hard:\n      - issue: 99\n        artifact: crates/b.rs";
    let body = dag_test_body("Depends on issue #99", Some(block));

    assert_findings(
        &body,
        &[
            (
                "AS-DAG-001",
                "dependency is unjustified: no reason code and no artifact named",
            ),
            (
                "AS-DAG-009",
                "machine metadata declares {42} but the Markdown dependency section declares {99}",
            ),
        ],
    );
}

#[test]
fn metadata_a_repeated_dependencies_key_starts_a_new_list() {
    // The same block, except the second top-level key is `dependencies:` again,
    // which re-arms `in_dependencies` so the second group IS parsed: {42, 99}.
    // Together with the test above this is what pins `in_hard = false` at the
    // top-level tier.
    let block = "autospec:\n  dependencies:\n    hard:\n      - issue: 42\n        artifact: crates/a.rs\n  dependencies:\n    hard:\n      - issue: 99\n        artifact: crates/b.rs";
    let body = dag_test_body("Depends on issue #99", Some(block));

    assert_findings(
        &body,
        &[(
            "AS-DAG-009",
            "machine metadata declares {42, 99} but the Markdown dependency section declares {99}",
        )],
    );
}

#[test]
fn metadata_a_non_hard_subkey_ends_the_hard_list() {
    // `soft:` at indent 4 is a subkey that is not `hard:`, so it closes the
    // list and the group below it is never parsed. Metadata is {42} only.
    let block = "autospec:\n  dependencies:\n    hard:\n      - issue: 42\n        artifact: crates/a.rs\n    soft:\n      - issue: 99\n        artifact: crates/b.rs";
    let body = dag_test_body("Depends on issue #99", Some(block));

    assert_findings(
        &body,
        &[
            (
                "AS-DAG-001",
                "dependency is unjustified: no reason code and no artifact named",
            ),
            (
                "AS-DAG-009",
                "machine metadata declares {42} but the Markdown dependency section declares {99}",
            ),
        ],
    );
}

#[test]
fn metadata_an_item_directly_under_a_top_level_key_is_not_parsed() {
    // A top-level key at indent <=2 followed *directly* by an indent >4 line,
    // with no indent 3-4 line in between. This is the only input where the
    // top-level `in_hard = false` is load-bearing: the indent 3-4 branch
    // overwrites the flag on every path through it, so an item line that
    // arrives before any such line is the sole way a stale `in_hard` could
    // leak into parsing.
    let block = "autospec:\n  dependencies:\n    hard:\n      - issue: 42\n        artifact: crates/a.rs\n  other:\n        - issue: 99\n          artifact: crates/b.rs";
    let body = dag_test_body("Depends on issue #99", Some(block));

    // Metadata is {42}: the second group is never parsed because the top-level
    // key closed the list.
    assert_findings(
        &body,
        &[
            (
                "AS-DAG-001",
                "dependency is unjustified: no reason code and no artifact named",
            ),
            (
                "AS-DAG-009",
                "machine metadata declares {42} but the Markdown dependency section declares {99}",
            ),
        ],
    );
}

#[test]
fn metadata_a_top_level_key_flushes_an_open_entry() {
    // `reason_code:` at indent 8 is a continuation of the open entry, so the
    // entry is only ever emitted when something flushes it. A top-level key is
    // one of the two flush points; without it the entry would never reach
    // `entries` and the Markdown dependency would look unjustified.
    let block = "autospec:\n  dependencies:\n    hard:\n      - issue: 42\n        reason_code: unknown-code\n  trailing:";
    let body = dag_test_body("Depends on issue #42", Some(block));

    // The entry IS emitted, so AS-DAG-001 names the unrecognized code rather
    // than reporting "no reason code and no artifact named".
    assert_findings(
        &body,
        &[(
            "AS-DAG-001",
            "dependency is unjustified: reason code 'unknown-code' is not a recognized code and no artifact is named",
        )],
    );
}

#[test]
fn issue_lint_silent_when_dependency_has_recognized_reason_code() {
    let body = dag_test_body(
        "Depends on issue #42",
        Some(
            "autospec:\n  dependencies:\n    hard:\n      - issue: 42\n        reason_code: consumes-new-interface",
        ),
    );

    assert!(lint_issue_body(&body).is_empty());
}

#[test]
fn issue_lint_silent_when_dependency_names_an_artifact() {
    let body = dag_test_body(
        "Depends on issue #42",
        Some(
            "autospec:\n  dependencies:\n    hard:\n      - issue: 42\n        artifact: crates/autospec-core/src/lib.rs",
        ),
    );

    assert!(lint_issue_body(&body).is_empty());
}

#[test]
fn issue_lint_warns_as_dag_001_for_unrecognized_reason_code() {
    let body = dag_test_body(
        "Depends on issue #42",
        Some(
            "autospec:\n  dependencies:\n    hard:\n      - issue: 42\n        reason_code: bogus",
        ),
    );

    assert_findings(
        &body,
        &[(
            "AS-DAG-001",
            "dependency is unjustified: reason code 'bogus' is not a recognized code and no artifact is named",
        )],
    );
}

#[test]
fn issue_lint_warns_as_dag_009_when_metadata_disagrees_with_markdown() {
    let body = dag_test_body(
        "Depends on issue #123",
        Some("autospec:\n  dependencies:\n    hard:\n      - issue: 456\n        artifact: crates/autospec-core/src/lib.rs"),
    );

    assert_findings(
        &body,
        &[
            (
                "AS-DAG-001",
                "dependency is unjustified: no reason code and no artifact named",
            ),
            (
                "AS-DAG-009",
                "machine metadata declares {456} but the Markdown dependency section declares {123}",
            ),
        ],
    );
}

#[test]
fn issue_lint_warns_as_dag_009_when_metadata_declares_extra_dependency() {
    let body = dag_test_body(
        "Depends on issue #123",
        Some(
            "autospec:\n  dependencies:\n    hard:\n      - issue: 123\n        reason_code: consumes-new-type\n      - issue: 456\n        artifact: crates/autospec-core/src/lib.rs",
        ),
    );

    assert_findings(
        &body,
        &[(
            "AS-DAG-009",
            "machine metadata declares {123, 456} but the Markdown dependency section declares {123}",
        )],
    );
}

#[test]
fn issue_lint_silent_when_metadata_matches_markdown_dependencies() {
    let body = dag_test_body(
        "Depends on issue #123",
        Some("autospec:\n  dependencies:\n    hard:\n      - issue: 123\n        artifact: crates/autospec-core/src/lint/mod.rs"),
    );

    assert!(lint_issue_body(&body).is_empty());
}

#[test]
fn issue_lint_silent_for_legacy_dependencies_none_body() {
    let body = valid_issue_body(
        "Add `lint_issue_body` DAG fixtures.",
        "- [ ] `cargo test -p autospec-core --test issue_lint` passes.",
        "cargo test -p autospec-core --test issue_lint",
    );

    assert!(lint_issue_body(&body).is_empty());
}

#[test]
fn issue_lint_silent_for_body_without_dependencies_section() {
    let body = valid_issue_body(
        "Add `lint_issue_body` DAG fixtures.",
        "- [ ] `cargo test -p autospec-core --test issue_lint` passes.",
        "cargo test -p autospec-core --test issue_lint",
    );
    let body = replace_once(body, "## Dependencies\nnone\n\n", "");

    assert!(lint_issue_body(&body).is_empty());
}

#[test]
fn issue_lint_dag_findings_are_warning_severity_not_blocking() {
    let body = dag_test_body("Depends on issue #42", None);
    let findings = lint_issue_body(&body);

    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].rule_id(), "AS-DAG-001");
    assert!(!findings[0].is_blocking());
    assert_eq!(
        findings[0].severity,
        autospec_core::lint::IssueLintSeverity::Warning
    );
}

#[test]
fn issue_lint_blocking_findings_keep_blocking_severity() {
    let body = valid_issue_body(
        "improve the issue body.",
        "- [ ] `cargo test -p autospec-core --test issue_lint` passes.",
        "cargo test -p autospec-core --test issue_lint",
    );
    let findings = lint_issue_body(&body);

    assert!(!findings.is_empty());
    assert!(findings.iter().all(|finding| finding.is_blocking()));
}

#[test]
fn issue_lint_accepts_quoted_metadata_scalars() {
    let body = dag_test_body(
        "Depends on issue #42",
        Some(
            "autospec:\n  dependencies:\n    hard:\n      - issue: \"42\"\n        reason_code: 'consumes-new-interface'",
        ),
    );

    assert!(lint_issue_body(&body).is_empty());
}

#[test]
fn issue_lint_finds_metadata_block_after_the_smoke_block() {
    // The body built by dag_test_body already contains the bash smoke fence;
    // the autospec block appended after it must still be discovered.
    let body = dag_test_body(
        "Depends on issue #42",
        Some("autospec:\n  dependencies:\n    hard:\n      - issue: 42\n        artifact: crates/autospec-core/src/lib.rs"),
    );

    assert!(lint_issue_body(&body).is_empty());
}

#[test]
fn issue_lint_tolerates_comments_and_blank_lines_inside_metadata_block() {
    let body = dag_test_body(
        "Depends on issue #42",
        Some(
            "autospec:\n  # machine metadata (spec section 15)\n  dependencies:\n    hard:\n\n      - issue: 42\n        artifact: crates/autospec-core/src/lib.rs",
        ),
    );

    assert!(lint_issue_body(&body).is_empty());
}
