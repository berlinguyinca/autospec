//! Deterministic issue-body lint rules shared with the shell autospec linter.

pub mod dag;
pub mod diff;
pub mod evidence;
pub mod implementation;
pub mod pr_size;
mod text;

pub use diff::{parse_unified_diff, DiffFile, DiffHunk, DiffLine, DiffLineKind, UnifiedDiff};
pub use evidence::{lint_failure_evidence, trap_removal_targets, EvidenceFinding, EvidenceRule};
pub use implementation::{
    commit_blocking_rules, declared_implementation_scope, directive_for, lint_implementation,
    lint_issue_implementation_contract, CommitBlockingRule, ImplementationLintContext,
    ImplementationLintFinding, ImplementationLintOptions, ImplementationLintResult,
    ImplementationLintRule, ImplementationLintSeverity, RepositoryIndex,
};
pub use pr_size::{
    evaluate_patch_size, PatchSize, PatchSizeDimension, PatchSizeEvaluation, PatchSizeLimits,
    DEFAULT_MAX_CHANGED_LINES, DEFAULT_MAX_LOGICAL_UNITS, DEFAULT_MAX_RAW_FILES,
    PROACTIVE_CHANGED_LINES, PROACTIVE_RAW_FILES,
};

use std::collections::BTreeSet;

use text::{
    count_sentence_terminals, first_word_match, has_concrete_goal_object, is_path_character,
    is_word_boundary,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueQualityRule {
    GoalNotOneSentence,
    GoalVague,
    GoalHedge,
    AcEmpty,
    AcProse,
    AcSubjective,
    AcTooLong,
    AcProhibitionOnly,
    SmokeNotFenced,
    SmokePlaceholder,
    SmokeMultiLine,
    MissingSectionFilesToRead,
    MissingSectionImplOutline,
    MissingSectionTests,
    DepsMalformed,
    FilesTouchedMalformed,
    TooManyFiles,
    BodyTooLong,
    OutlineTooLong,
    UiSectionsIncomplete,
    DagDependencyUnjustified,
    DagMetadataMismatch,
}

impl IssueQualityRule {
    pub fn id(self) -> &'static str {
        match self {
            Self::GoalNotOneSentence => "GOAL_NOT_ONE_SENTENCE",
            Self::GoalVague => "GOAL_VAGUE",
            Self::GoalHedge => "GOAL_HEDGE",
            Self::AcEmpty => "AC_EMPTY",
            Self::AcProse => "AC_PROSE",
            Self::AcSubjective => "AC_SUBJECTIVE",
            Self::AcTooLong => "AC_TOO_LONG",
            Self::AcProhibitionOnly => "AC_PROHIBITION_ONLY",
            Self::SmokeNotFenced => "SMOKE_NOT_FENCED",
            Self::SmokePlaceholder => "SMOKE_PLACEHOLDER",
            Self::SmokeMultiLine => "SMOKE_MULTI_LINE",
            Self::MissingSectionFilesToRead => "MISSING_SECTION_FILES_TO_READ",
            Self::MissingSectionImplOutline => "MISSING_SECTION_IMPL_OUTLINE",
            Self::MissingSectionTests => "MISSING_SECTION_TESTS",
            Self::DepsMalformed => "DEPS_MALFORMED",
            Self::FilesTouchedMalformed => "FILES_TOUCHED_MALFORMED",
            Self::TooManyFiles => "TOO_MANY_FILES",
            Self::BodyTooLong => "BODY_TOO_LONG",
            Self::OutlineTooLong => "OUTLINE_TOO_LONG",
            Self::UiSectionsIncomplete => "UI_SECTIONS_INCOMPLETE",
            Self::DagDependencyUnjustified => "AS-DAG-001",
            Self::DagMetadataMismatch => "AS-DAG-009",
        }
    }
}

/// Severity of an issue-lint finding.
///
/// `Warning` findings (rollout stage 1 of the AS-DAG catalogue) are reported
/// but never affect the exit code or rejection decisions, matching
/// `scripts/lint-issue.sh`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueLintSeverity {
    Blocking,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueLintFinding {
    pub rule: IssueQualityRule,
    pub message: String,
    pub severity: IssueLintSeverity,
}

impl IssueLintFinding {
    fn new(rule: IssueQualityRule, message: impl Into<String>) -> Self {
        Self {
            rule,
            message: message.into(),
            severity: IssueLintSeverity::Blocking,
        }
    }

    fn warning(rule: IssueQualityRule, message: impl Into<String>) -> Self {
        Self {
            rule,
            message: message.into(),
            severity: IssueLintSeverity::Warning,
        }
    }

    pub fn rule_id(&self) -> &'static str {
        self.rule.id()
    }

    /// True for findings that affect the exit code and rejection decisions.
    pub fn is_blocking(&self) -> bool {
        matches!(self.severity, IssueLintSeverity::Blocking)
    }
}

/// Lint an issue body using the same ordered policy as `scripts/lint-issue.sh`.
///
/// This function is deliberately pure: callers provide the body and receive every
/// finding in shell order, with no file-system or process dependency.
pub fn lint_issue_body(body: &str) -> Vec<IssueLintFinding> {
    let document = IssueDocument::parse(body);
    let mut findings = Vec::new();

    check_goal(&document, &mut findings);
    check_acceptance_criteria(&document, &mut findings);
    check_primary_smoke(&document, &mut findings);
    check_sections(&document, &mut findings);
    check_files_touched(&document, &mut findings);
    check_body_size(&document, &mut findings);
    check_outline_size(&document, &mut findings);
    check_ui_sections(&document, &mut findings);
    check_dag_metadata(&document, &mut findings);

    findings
}

struct IssueDocument<'a> {
    lines: Vec<&'a str>,
}

impl<'a> IssueDocument<'a> {
    fn parse(source: &'a str) -> Self {
        Self {
            lines: source.lines().collect(),
        }
    }

    /// Mirrors the shell `extract_section` helper: the heading itself must be an
    /// exact line, and content ends only at the next `## ` heading.
    fn section(&self, heading: &str) -> Option<Vec<&'a str>> {
        let start = self.lines.iter().position(|line| *line == heading)? + 1;
        let end = self.lines[start..]
            .iter()
            .position(|line| line.starts_with("## "))
            .map_or(self.lines.len(), |offset| start + offset);
        Some(self.lines[start..end].to_vec())
    }

    /// Mirrors `extract_subsection`: the requested text may occur anywhere in
    /// its heading line, and any line beginning with `##` ends the subsection.
    fn subsection(&self, heading: &str) -> Option<Vec<&'a str>> {
        let start = self.lines.iter().position(|line| line.contains(heading))? + 1;
        let end = self.lines[start..]
            .iter()
            .position(|line| line.starts_with("##"))
            .map_or(self.lines.len(), |offset| start + offset);
        Some(self.lines[start..end].to_vec())
    }

    /// Required heading checks accept trailing shell whitespace but no indent.
    fn has_heading(&self, heading: &str) -> bool {
        self.lines.iter().any(|line| {
            line.strip_prefix(heading)
                .is_some_and(|suffix| suffix.chars().all(char::is_whitespace))
        })
    }
}

fn check_goal(document: &IssueDocument<'_>, findings: &mut Vec<IssueLintFinding>) {
    let Some(goal) = document.section("## Goal") else {
        findings.push(IssueLintFinding::new(
            IssueQualityRule::GoalNotOneSentence,
            "Goal section is empty or missing",
        ));
        return;
    };
    let nonempty_lines = goal
        .iter()
        .copied()
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>();
    if nonempty_lines.is_empty() {
        findings.push(IssueLintFinding::new(
            IssueQualityRule::GoalNotOneSentence,
            "Goal section is empty or missing",
        ));
        return;
    }

    let text = collapse_lines(&nonempty_lines);
    let sentence_count = count_sentence_terminals(&text);
    let word_count = text.split_whitespace().count();
    if sentence_count > 2 || word_count > 30 {
        findings.push(IssueLintFinding::new(
            IssueQualityRule::GoalNotOneSentence,
            format!(
                "Goal must be at most 2 sentences and 30 words; found {sentence_count} sentence(s) and {word_count} word(s)"
            ),
        ));
    }

    if !has_concrete_goal_object(&text) {
        if let Some(vague) = first_word_match(
            &text,
            &[
                "improve", "enhance", "optimize", "polish", "simplify", "refactor", "harden",
            ],
        ) {
            findings.push(IssueLintFinding::new(
                IssueQualityRule::GoalVague,
                format!(
                    "Bare vague verb '{vague}' used without a concrete object (path, backtick term, number, or UPPER_SNAKE label)"
                ),
            ));
        }
    }

    if let Some(hedge) = first_word_match(&text, &["should", "might", "could try", "try to"]) {
        findings.push(IssueLintFinding::new(
            IssueQualityRule::GoalHedge,
            format!("Hedging word '{hedge}' found in Goal section; state the outcome flatly"),
        ));
    }
}

fn check_acceptance_criteria(document: &IssueDocument<'_>, findings: &mut Vec<IssueLintFinding>) {
    let ac = document
        .section("## Acceptance criteria")
        .filter(|lines| !section_command_output(lines).is_empty())
        .or_else(|| document.section("## Acceptance Criteria"))
        .unwrap_or_default();
    let lines = ac
        .into_iter()
        .filter(|line| !line.trim().is_empty())
        .collect::<Vec<_>>();

    if lines.is_empty() {
        findings.push(IssueLintFinding::new(
            IssueQualityRule::AcEmpty,
            "Acceptance criteria section has no checkbox items (section missing or empty)",
        ));
        return;
    }

    if lines.iter().all(|line| !starts_with_checkbox(line)) {
        findings.push(IssueLintFinding::new(
            IssueQualityRule::AcEmpty,
            "Acceptance criteria section has no '- [ ]' checkbox items",
        ));
        return;
    }

    for (index, line) in lines.iter().enumerate() {
        let line_number = index + 1;
        if !is_checkbox_with_content(line) {
            findings.push(IssueLintFinding::new(
                IssueQualityRule::AcProse,
                format!(
                    "AC line {line_number} is not a checkbox ('- [ ]' with content required): {}",
                    first_chars(line, 60)
                ),
            ));
            continue;
        }

        if let Some(subjective) = first_word_match(
            line,
            &[
                "looks",
                "feels",
                "seems",
                "nice",
                "clean",
                "elegant",
                "appropriate",
            ],
        ) {
            findings.push(IssueLintFinding::new(
                IssueQualityRule::AcSubjective,
                format!(
                    "AC item {line_number} contains subjective word '{subjective}': {}",
                    first_chars(line, 60)
                ),
            ));
        }

        let item_body = checkbox_item_body(line);
        let item_length = item_body.chars().count();
        if item_length > 120 {
            findings.push(IssueLintFinding::new(
                IssueQualityRule::AcTooLong,
                format!(
                    "AC item {line_number} is {item_length} chars (max 120): {}...",
                    first_chars(item_body, 60)
                ),
            ));
        }

        if let Some(finding) = prohibition_only_finding(line_number, line, item_body) {
            findings.push(finding);
        }
    }
}

fn prohibition_only_finding(
    line_number: usize,
    line: &str,
    item_body: &str,
) -> Option<IssueLintFinding> {
    if has_prohibition(item_body) && !has_concrete_backtick_span(item_body) {
        Some(IssueLintFinding::new(
            IssueQualityRule::AcProhibitionOnly,
            format!(
                "AC item {line_number} is prohibition-only; name a check that runs, a type that constrains, or a helper that call sites must go through: {}",
                first_chars(line, 60),
            ),
        ))
    } else {
        None
    }
}

/// Prohibition phrases that mark an acceptance criterion built around a rule
/// rather than a mechanism (issue #3780).
const AC_PROHIBITION_PHRASES: &[&str] = &[
    "never",
    "do not",
    "does not",
    "did not",
    "don't",
    "doesn't",
    "didn't",
    "must not",
    "shall not",
    "cannot",
    "can't",
];

fn has_prohibition(text: &str) -> bool {
    first_word_match(text, AC_PROHIBITION_PHRASES).is_some()
}

/// True when a backtick span names something concrete — the check, type, or
/// helper a prohibition-only criterion must point at to be implementable.
fn has_concrete_backtick_span(text: &str) -> bool {
    let mut remainder = text;
    while let Some(open) = remainder.find('`') {
        let after_open = &remainder[open + 1..];
        let Some(close) = after_open.find('`') else {
            return false;
        };
        if after_open[..close].bytes().any(is_path_character) {
            return true;
        }
        remainder = &after_open[close + 1..];
    }
    false
}

fn check_primary_smoke(document: &IssueDocument<'_>, findings: &mut Vec<IssueLintFinding>) {
    let smoke = document
        .subsection("### Primary smoke test")
        .filter(|lines| !section_command_output(lines).is_empty())
        .or_else(|| document.section("## Verification"));
    let Some(smoke) = smoke else {
        return;
    };
    if section_command_output(&smoke).is_empty() {
        return;
    }

    let Some(block) = first_fenced_block(&smoke) else {
        findings.push(IssueLintFinding::new(
            IssueQualityRule::SmokeNotFenced,
            "No fenced code block found under Primary smoke test heading",
        ));
        return;
    };

    if let Some(placeholder) = first_placeholder(&block) {
        findings.push(IssueLintFinding::new(
            IssueQualityRule::SmokePlaceholder,
            format!("Primary smoke test block contains placeholder '{placeholder}'"),
        ));
    }

    let code_line_count = block
        .iter()
        .filter(|line| {
            let trimmed = line.trim_start();
            !trimmed.is_empty() && !trimmed.starts_with('#')
        })
        .count();
    if code_line_count > 1 {
        findings.push(IssueLintFinding::new(
            IssueQualityRule::SmokeMultiLine,
            format!(
                "Primary smoke test has {code_line_count} non-blank/non-comment lines (must be exactly 1; use '&&' to chain)"
            ),
        ));
    }
}

fn check_sections(document: &IssueDocument<'_>, findings: &mut Vec<IssueLintFinding>) {
    for (heading, rule, message) in [
        (
            "## Files to read first",
            IssueQualityRule::MissingSectionFilesToRead,
            "Body has no '## Files to read first' heading (implementer reads it)",
        ),
        (
            "## Implementation outline",
            IssueQualityRule::MissingSectionImplOutline,
            "Body has no '## Implementation outline' heading (implementer reads it)",
        ),
        (
            "## Tests required",
            IssueQualityRule::MissingSectionTests,
            "Body has no '## Tests required' heading (implementer reads it)",
        ),
    ] {
        if !document.has_heading(heading) {
            findings.push(IssueLintFinding::new(rule, message));
        }
    }

    if document.has_heading("## Dependencies") {
        if let Some(dependencies) = document.section("## Dependencies") {
            if let Some(bad_dependency) = dependencies.into_iter().find(|line| {
                !line.trim().is_empty() && *line != "none" && !is_dependency_line(line)
            }) {
                findings.push(IssueLintFinding::new(
                    IssueQualityRule::DepsMalformed,
                    format!(
                        "Dependencies line must be 'Depends on issue #N' or 'none': {}",
                        first_chars(bad_dependency, 60)
                    ),
                ));
            }
        }
    }
}

fn check_files_touched(document: &IssueDocument<'_>, findings: &mut Vec<IssueLintFinding>) {
    if !document.has_heading("## Files touched") {
        return;
    }
    let Some(files) = document.section("## Files touched") else {
        return;
    };

    let mut units = BTreeSet::new();
    for line in files.into_iter().filter(|line| !line.trim().is_empty()) {
        match parse_declared_path(line) {
            Ok(path) => {
                if let Some(unit) = normalize_logical_unit(path.as_str()) {
                    units.insert(unit);
                }
            }
            Err(()) => findings.push(IssueLintFinding::new(
                IssueQualityRule::FilesTouchedMalformed,
                format!(
                    "Files touched entry must be one safe repo-relative file or trailing-slash directory: {}",
                    line.trim()
                ),
            )),
        }
    }

    if units.len() > DEFAULT_MAX_LOGICAL_UNITS {
        findings.push(IssueLintFinding::new(
            IssueQualityRule::TooManyFiles,
            format!(
                "Files touched lists {} logical units (max {}; trio members + derived goldens count as one); split the issue to stay small-LLM-sized",
                units.len(),
                DEFAULT_MAX_LOGICAL_UNITS
            ),
        ));
    }
}

/// The five `ui-feature` sections (spec §L1a,
/// docs/superpowers/specs/2026-08-04-autospec-web-ui-design.md): excluded from
/// the ≤400-word body count because Phase 3.5/3.75 append Model-fit and
/// Shared-contracts blocks after the trim, so classified UI children would
/// otherwise systematically trip `needs-quality-bar`.
const UI_SECTION_HEADINGS: [&str; 5] = [
    "## Design reference",
    "## Interaction states",
    "## UX flows",
    "## Motion & feedback",
    "## Device & viewport",
];

/// True when `line` is one of the UI section headings. Trailing whitespace is
/// tolerated, matching `has_heading`, which is what decides the section is present.
/// The two must agree: a heading accepted there but rejected here would be counted
/// against the word cap it is supposed to be exempt from — and markdown's own
/// hard-line-break convention is two trailing spaces, so this is not hypothetical.
fn is_ui_section_heading(line: &str) -> bool {
    UI_SECTION_HEADINGS.iter().any(|heading| {
        line.strip_prefix(heading)
            .is_some_and(|suffix| suffix.chars().all(char::is_whitespace))
    })
}

/// Generated-metadata marker families, mirroring the shell
/// `strip_generated_metadata` helper. Content between a family's begin and end
/// marker is written by autospec itself, not by the issue author, so it is
/// exempt from the authored word budget.
const GENERATED_MARKER_FAMILIES: [&str; 3] = [
    "autospec-classify",
    "autospec-quality",
    "autospec-shared-contracts",
];

fn generated_marker(line: &str, side: &str) -> Option<&'static str> {
    let trimmed = line.trim();
    GENERATED_MARKER_FAMILIES
        .into_iter()
        .find(|family| trimmed == format!("<!-- {family}:{side} -->"))
}

/// Mirrors the shell `strip_ui_sections | strip_generated_metadata` pipeline:
/// drop each UI section heading line plus its body (up to but excluding the next
/// `## ` heading or a generated begin marker), drop every marker-bounded
/// generated block, then count words over what remains. Line-by-line summation is
/// equivalent to splitting the whole source on whitespace, since word boundaries
/// never span a newline.
///
/// A generated block terminates a UI section exactly as a new heading does. Without
/// that, the UI skip swallows the block's opening marker -- it is not a `## ` line --
/// leaving an unmatched end marker, and the whole block is charged to the count.
fn word_count_excluding_ui_sections(document: &IssueDocument<'_>) -> usize {
    // Only well-formed pairs are exempt, matching the shell's
    // `begin && end && begin < end` guard: a half-written block must not
    // suppress counting.
    let mut exempt = vec![false; document.lines.len()];
    for family in GENERATED_MARKER_FAMILIES {
        let begin = format!("<!-- {family}:begin -->");
        let end = format!("<!-- {family}:end -->");
        let last = |needle: &str| {
            document
                .lines
                .iter()
                .rposition(|line| line.trim() == needle)
        };
        if let (Some(b), Some(e)) = (last(&begin), last(&end)) {
            if b < e {
                for slot in &mut exempt[b..=e] {
                    *slot = true;
                }
            }
        }
    }

    let mut skip = false;
    let mut count = 0usize;
    for (index, line) in document.lines.iter().enumerate() {
        if is_ui_section_heading(line) {
            skip = true;
            continue;
        }
        if skip && (line.starts_with("## ") || generated_marker(line, "begin").is_some()) {
            skip = false;
        }
        if skip || exempt[index] {
            continue;
        }
        count += line.split_whitespace().count();
    }
    count
}

fn check_body_size(document: &IssueDocument<'_>, findings: &mut Vec<IssueLintFinding>) {
    let word_count = word_count_excluding_ui_sections(document);
    if word_count > 400 {
        findings.push(IssueLintFinding::new(
            IssueQualityRule::BodyTooLong,
            format!(
                "Body is {word_count} words (max 400); a small-LLM implementer cannot hold an over-long issue"
            ),
        ));
    }
}

fn check_outline_size(document: &IssueDocument<'_>, findings: &mut Vec<IssueLintFinding>) {
    if !document.has_heading("## Implementation outline") {
        return;
    }
    let Some(outline) = document.section("## Implementation outline") else {
        return;
    };
    let line_count = outline
        .iter()
        .filter(|line| !line.trim().is_empty())
        .count();
    if line_count > 30 {
        findings.push(IssueLintFinding::new(
            IssueQualityRule::OutlineTooLong,
            format!(
                "Implementation outline has {line_count} non-blank lines (max 30); tighten or split"
            ),
        ));
    }
}

fn check_ui_sections(document: &IssueDocument<'_>, findings: &mut Vec<IssueLintFinding>) {
    let has_marker = document.lines.iter().any(|line| is_ui_feature_marker(line));
    let has_sections = UI_SECTION_HEADINGS
        .iter()
        .map(|section| document.has_heading(section))
        .collect::<Vec<_>>();
    if !has_marker && has_sections.iter().all(|present| !present) {
        return;
    }

    let missing = UI_SECTION_HEADINGS
        .iter()
        .zip(has_sections)
        .filter_map(|(section, present)| (!present).then_some(format!(" '{section}'")))
        .collect::<String>();
    if !missing.is_empty() {
        findings.push(IssueLintFinding::new(
            IssueQualityRule::UiSectionsIncomplete,
            format!(
                "UI feature detected; missing required section(s):{missing} (UI issues need Design reference + Interaction states + UX flows + Motion & feedback + Device & viewport)"
            ),
        ));
    }
}

fn collapse_lines(lines: &[&str]) -> String {
    lines
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn section_command_output(lines: &[&str]) -> String {
    lines.join("\n").trim_end_matches('\n').to_owned()
}

fn starts_with_checkbox(line: &str) -> bool {
    let Some(after_dash) = line.trim_start().strip_prefix('-') else {
        return false;
    };
    after_dash.trim_start().starts_with("[ ]")
}

fn is_checkbox_with_content(line: &str) -> bool {
    let Some(after_dash) = line.trim_start().strip_prefix('-') else {
        return false;
    };
    let Some(after_box) = after_dash.trim_start().strip_prefix("[ ]") else {
        return false;
    };
    after_box.chars().next().is_some_and(char::is_whitespace) && !after_box.trim().is_empty()
}

fn checkbox_item_body(line: &str) -> &str {
    let without_dash = line.trim_start().strip_prefix('-').unwrap_or(line);
    let without_box = without_dash
        .trim_start()
        .strip_prefix("[ ]")
        .unwrap_or(without_dash);
    without_box.trim_start()
}

fn first_fenced_block<'a>(lines: &[&'a str]) -> Option<Vec<&'a str>> {
    let open = lines.iter().position(|line| line.starts_with("```"))?;
    let rest = &lines[open + 1..];
    let close = rest
        .iter()
        .position(|line| line.starts_with("```"))
        .unwrap_or(rest.len());
    Some(rest[..close].to_vec())
}

fn first_placeholder(lines: &[&str]) -> Option<String> {
    let mut first = None;
    for line in lines {
        for placeholder in ["...", "<TODO>", "TBD", "XXX"] {
            let position = if matches!(placeholder, "TBD" | "XXX") {
                find_standalone_word(line, placeholder)
            } else {
                line.find(placeholder)
            };
            if let Some(position) = position {
                let candidate = (position, placeholder);
                if first
                    .as_ref()
                    .is_none_or(|(existing, _): &(usize, &str)| candidate.0 < *existing)
                {
                    first = Some(candidate);
                }
            }
        }
        if let Some((_, placeholder)) = first {
            return Some(placeholder.to_owned());
        }
    }
    None
}

fn find_standalone_word(text: &str, word: &str) -> Option<usize> {
    let mut offset = 0;
    while let Some(found) = text[offset..].find(word) {
        let start = offset + found;
        let end = start + word.len();
        if is_word_boundary(text, start, end) {
            return Some(start);
        }
        offset = end;
    }
    None
}

fn is_dependency_line(line: &str) -> bool {
    let Some(number) = line.strip_prefix("Depends on issue #") else {
        return false;
    };
    !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct DeclaredPath {
    path: String,
    directory: bool,
}

impl DeclaredPath {
    pub(crate) fn as_str(&self) -> &str {
        &self.path
    }

    pub(crate) fn authorizes(&self, changed_path: &str) -> bool {
        if self.directory {
            changed_path
                .strip_prefix(&self.path)
                .is_some_and(|suffix| !suffix.is_empty())
        } else {
            changed_path == self.path
        }
    }
}

pub(crate) fn parse_declared_path(line: &str) -> Result<DeclaredPath, ()> {
    let line = line.trim_start();
    let line = line
        .strip_prefix('-')
        .filter(|suffix| suffix.chars().next().is_some_and(char::is_whitespace))
        .map_or(line, str::trim_start);
    let line = line.trim_end();
    let path = match (line.strip_prefix('`'), line.strip_suffix('`')) {
        (Some(without_open), Some(_)) => without_open.strip_suffix('`').ok_or(())?,
        (None, None) => line,
        _ => return Err(()),
    };
    parse_repo_relative_path(path)
}

pub(crate) fn parse_repo_relative_path(path: &str) -> Result<DeclaredPath, ()> {
    if path.is_empty()
        || path == "."
        || path == "/"
        || path.starts_with('/')
        || path.ends_with("//")
        || !path.bytes().all(is_path_character)
    {
        return Err(());
    }

    let directory = path.ends_with('/');
    let segments = path.trim_end_matches('/').split('/').collect::<Vec<_>>();
    if segments.is_empty()
        || segments
            .iter()
            .any(|segment| segment.is_empty() || matches!(*segment, "." | ".."))
    {
        return Err(());
    }

    Ok(DeclaredPath {
        path: path.to_string(),
        directory,
    })
}

pub(crate) fn normalize_logical_unit(path: &str) -> Option<String> {
    if path.starts_with("tests/fixtures/skill-goldens/") && path.ends_with(".sha256") {
        return None;
    }
    if path.starts_with("skills/")
        && (path.ends_with("/SKILL.md")
            || path.ends_with("/codex/prompt.md")
            || path.ends_with("/opencode/agent.md"))
    {
        if let Some(skill) = path.split('/').nth(1) {
            return Some(format!("skills/{skill}/<trio>"));
        }
    }
    Some(path.to_string())
}

fn is_ui_feature_marker(line: &str) -> bool {
    let mut remaining = line;
    while let Some(open) = remaining.find("<!--") {
        let marker = &remaining[open + "<!--".len()..];
        if let Some(close) = marker.find("-->") {
            if marker[..close].trim() == "ui-feature" {
                return true;
            }
        }
        // The shell regex searches each opener independently, including a
        // syntactically nested marker after an earlier malformed comment.
        remaining = marker;
    }
    false
}

fn first_chars(input: &str, max: usize) -> &str {
    input
        .char_indices()
        .nth(max)
        .map_or(input, |(index, _)| &input[..index])
}

/// One hard dependency entry from the `autospec:` machine metadata block.
#[derive(Debug, Clone, Default)]
struct MetadataHardDependency {
    issue: u64,
    reason_code: Option<String>,
    artifact: Option<String>,
}

/// Find the fenced `autospec:` machine metadata block, if present (spec §15).
///
/// The block is a fenced code block whose first non-blank interior line is
/// exactly `autospec:` at column 0. The block may appear anywhere in the body,
/// including after the primary smoke block, so every fenced block is scanned.
fn autospec_metadata_block<'a>(document: &IssueDocument<'a>) -> Option<Vec<&'a str>> {
    let mut index = 0;
    while index < document.lines.len() {
        if !document.lines[index].starts_with("```") {
            index += 1;
            continue;
        }
        let open = index;
        index += 1;
        while index < document.lines.len() && !document.lines[index].starts_with("```") {
            index += 1;
        }
        let close = index;
        let interior = &document.lines[open + 1..close];
        let is_metadata = interior
            .iter()
            .find(|line| !line.trim().is_empty())
            .is_some_and(|line| *line == "autospec:");
        if is_metadata {
            return Some(interior.to_vec());
        }
        index = if close < document.lines.len() {
            close + 1
        } else {
            close
        };
    }
    None
}

/// Strip one pair of matching surrounding quotes (single or double) from a
/// YAML scalar; unquoted scalars pass through unchanged.
fn metadata_scalar(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    let first = *value.as_bytes().first()?;
    let last = *value.as_bytes().last()?;
    match (first, last) {
        (b'"', b'"') if value.len() >= 2 => Some(value[1..value.len() - 1].to_string()),
        (b'\'', b'\'') if value.len() >= 2 => Some(value[1..value.len() - 1].to_string()),
        _ => Some(value.to_string()),
    }
}

/// The subkeys of one `hard:` list item that fill in the current entry.
///
/// `issue:` is deliberately absent: it *opens* an entry rather than filling
/// one in, so it is handled separately. The sweep reported the three
/// near-identical strip-prefix / parse-scalar / assign blocks as
/// REPEATED_STRUCTURE_AS_CODE (issue #4684); the two that share a shape are
/// now data.
const ITEM_FIELDS: [(&str, fn(&mut MetadataHardDependency, String)); 2] = [
    ("reason_code:", |entry, value| {
        entry.reason_code = Some(value)
    }),
    ("artifact:", |entry, value| entry.artifact = Some(value)),
];

/// The unquoted scalar after `prefix` on an item line, if the item carries it.
fn metadata_field(item: &str, prefix: &str) -> Option<String> {
    item.strip_prefix(prefix).and_then(metadata_scalar)
}

/// Parse the interior of an `autospec:` metadata block for hard dependencies
/// (spec §15). Linear state machine only: no regex, no YAML dependency.
///
/// Indentation tiers: ≤2 spaces is a top-level key, 3–4 spaces is a
/// `dependencies:` subkey, and >4 spaces is a `hard:` list item.
fn parse_autospec_metadata(interior: &[&str]) -> Vec<MetadataHardDependency> {
    let mut entries: Vec<MetadataHardDependency> = Vec::new();
    let mut current: Option<MetadataHardDependency> = None;
    let mut in_dependencies = false;
    let mut in_hard = false;

    let flush = |entries: &mut Vec<MetadataHardDependency>,
                 current: &mut Option<MetadataHardDependency>| {
        if current.is_some() {
            entries.push(current.take().unwrap());
        }
    };

    for line in interior {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = line
            .chars()
            .take_while(|character| *character == ' ')
            .count();
        if indent <= 2 {
            flush(&mut entries, &mut current);
            in_hard = false;
            in_dependencies = trimmed.starts_with("dependencies:");
            continue;
        }
        if indent <= 4 {
            if in_dependencies {
                flush(&mut entries, &mut current);
                in_hard = trimmed.starts_with("hard:");
            } else {
                in_hard = false;
            }
            continue;
        }
        if !in_hard {
            continue;
        }
        // List items carry a `- ` prefix; continuation lines of the same
        // entry (e.g. `reason_code:` under `- issue:`) align with the item's
        // content instead and have no prefix.
        let item = if trimmed.starts_with("- ") {
            trimmed[2..].trim()
        } else {
            trimmed
        };
        // `issue:` opens an entry, so a well-formed one ends the previous
        // entry first. A malformed one (`issue: abc`) still ends it and leaves
        // `current` empty, which discards the item's other subkeys.
        if let Some(value) = item.strip_prefix("issue:") {
            if current.is_some() {
                flush(&mut entries, &mut current);
            }
            if let Some(scalar) = metadata_scalar(value) {
                if let Ok(issue) = scalar.parse::<u64>() {
                    current = Some(MetadataHardDependency {
                        issue,
                        ..MetadataHardDependency::default()
                    });
                }
            }
            continue;
        }
        // An unrecognised item line is ignored, and so are subkeys when no
        // entry is open — `current.as_mut()` is the `current.is_none()` guard.
        if let Some(entry) = current.as_mut() {
            for (prefix, assign) in ITEM_FIELDS {
                if let Some(value) = metadata_field(item, prefix) {
                    assign(entry, value);
                }
            }
        }
    }
    flush(&mut entries, &mut current);
    entries
}

/// Extract the issue numbers from a Markdown `## Dependencies` section.
///
/// Only canonical dependency lines (`Depends on issue #N`) count, matching the
/// `DEPS_MALFORMED` validation in `check_sections`; `none` yields an empty set.
fn parse_markdown_dependencies(lines: &[&str]) -> Vec<u64> {
    lines
        .iter()
        .filter(|line| is_dependency_line(line))
        .filter_map(|line| {
            line.strip_prefix("Depends on issue #")
                .and_then(|rest| rest.parse::<u64>().ok())
        })
        .collect()
}

/// AS-DAG stage-1 checks (spec §14, §15, §36, §37): warning-level findings
/// that are reported but never affect the exit code.
fn check_dag_metadata(document: &IssueDocument<'_>, findings: &mut Vec<IssueLintFinding>) {
    let Some(dependency_lines) = document.section("## Dependencies") else {
        return;
    };
    let markdown_deps = parse_markdown_dependencies(&dependency_lines);
    if markdown_deps.is_empty() {
        return;
    }
    let metadata =
        autospec_metadata_block(document).map(|interior| parse_autospec_metadata(&interior[..]));

    for number in &markdown_deps {
        let entry = metadata
            .as_ref()
            .and_then(|entries| entries.iter().find(|entry| &entry.issue == number))
            .cloned();
        if let Some(finding) = dag::unjustified_dependency(
            entry
                .as_ref()
                .and_then(|entry| entry.reason_code.as_deref()),
            entry.as_ref().and_then(|entry| entry.artifact.as_deref()),
        ) {
            findings.push(IssueLintFinding::warning(
                IssueQualityRule::DagDependencyUnjustified,
                finding.message,
            ));
        }
    }

    if let Some(entries) = metadata {
        let yaml_deps: Vec<u64> = entries.iter().map(|entry| entry.issue).collect();
        if let Some(finding) = dag::metadata_mismatch(&yaml_deps, &markdown_deps) {
            findings.push(IssueLintFinding::warning(
                IssueQualityRule::DagMetadataMismatch,
                finding.message,
            ));
        }
    }
}
