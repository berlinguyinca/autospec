//! `autospec lint implementation-contract`: the check the commit hook runs against the
//! issue a branch names.
//!
//! An issue filed by hand names no scope, so there is none to hold a diff to. Reading that
//! as an empty scope refused every file, and the way past was to write a scope into the
//! issue the work is measured against (#3364). Such an issue is reported as not checked.
//! The autonomous executor and the publisher do not come through here: for them an issue
//! without a scope still authorizes nothing.

use std::fs;
use std::path::{Path, PathBuf};

use autospec_core::lint::{
    lint_issue_implementation_contract, parse_unified_diff, ImplementationLintFinding,
    ImplementationLintRule, ImplementationLintSeverity,
};

use super::{print_implementation_findings, CommandFailure};

const SCOPE_NOT_CHECKED: &str = "INFO:OUT_OF_SCOPE:-:-: not checked: the issue has neither ## Implementation outline nor ## Files touched";

/// Whether the issue has a scope section, however its heading is written. Only the exact
/// headings authorize a path, so a misspelt one is still held to an empty scope.
fn names_a_scope(issue_body: &str) -> bool {
    issue_body.lines().any(|line| {
        let line = line.trim();
        let title = line.trim_matches(|c: char| c == '#' || c == '*' || c == ':' || c == ' ');
        title.len() < line.len()
            && [
                "Implementation outline",
                "Implementation scope",
                "Files touched",
            ]
            .iter()
            .any(|name| title.eq_ignore_ascii_case(name))
    })
}

pub(super) fn run(args: &[String]) -> Result<(), CommandFailure> {
    if args.len() == 1 && matches!(args[0].as_str(), "--help" | "-h") {
        print_implementation_contract_help();
        return Ok(());
    }
    let (issue_body_path, diff_path) = parse_implementation_contract_options(args)?;
    let issue_body = read_implementation_contract_file(&issue_body_path, "issue body")?;
    let diff_source = read_implementation_contract_file(&diff_path, "diff")?;
    let diff = parse_unified_diff(&diff_source).map_err(|error| {
        implementation_contract_failure(format!("could not parse unified diff: {error}"))
    })?;
    let mut result = lint_issue_implementation_contract(&diff, &issue_body);
    if !names_a_scope(&issue_body) {
        let is_scope = |finding: &ImplementationLintFinding| {
            finding.rule == ImplementationLintRule::OutOfScope
        };
        let blocking = |finding: &&ImplementationLintFinding| {
            is_scope(finding) && finding.severity == ImplementationLintSeverity::Error
        };
        result.blocking_count -= result.findings.iter().filter(blocking).count();
        result.findings.retain(|finding| !is_scope(finding));
        println!("{SCOPE_NOT_CHECKED}");
    }
    print_implementation_findings(&result.findings);

    let exit_code = result.exit_code();
    if exit_code == 0 {
        Ok(())
    } else {
        Err(CommandFailure::status(String::new(), exit_code))
    }
}

fn parse_implementation_contract_options(
    args: &[String],
) -> Result<(PathBuf, PathBuf), CommandFailure> {
    if args.len() != 4 {
        return Err(implementation_contract_diagnostic(
            "requires --issue-body-file <PATH> and --diff-file <PATH>",
            2,
        ));
    }
    let mut issue_body_file = None;
    let mut diff_file = None;
    for pair in args.chunks_exact(2) {
        let option = pair[0].as_str();
        let slot = match option {
            "--issue-body-file" => &mut issue_body_file,
            "--diff-file" => &mut diff_file,
            _ => {
                return Err(implementation_contract_diagnostic(
                    &format!("unknown option: {option}"),
                    2,
                ));
            }
        };
        if pair[1].starts_with('-') {
            return Err(implementation_contract_diagnostic(
                &format!("{option} requires an argument"),
                2,
            ));
        }
        if slot.replace(PathBuf::from(&pair[1])).is_some() {
            return Err(implementation_contract_diagnostic(
                &format!("{option} accepts exactly one path"),
                2,
            ));
        }
    }
    match (issue_body_file, diff_file) {
        (Some(issue_body_file), Some(diff_file)) => Ok((issue_body_file, diff_file)),
        _ => Err(implementation_contract_diagnostic(
            "requires --issue-body-file <PATH> and --diff-file <PATH>",
            2,
        )),
    }
}

fn read_implementation_contract_file(
    path: &Path,
    description: &str,
) -> Result<String, CommandFailure> {
    fs::read_to_string(path).map_err(|error| {
        implementation_contract_failure(format!(
            "could not read {description} file {}: {error}",
            path.display()
        ))
    })
}

fn print_implementation_contract_help() {
    println!(
        "autospec lint implementation-contract\n\nUSAGE:\n    autospec lint implementation-contract --issue-body-file <PATH> --diff-file <PATH>\n\nINPUTS:\n    --issue-body-file <PATH>  Read issue policy from a literal body file\n    --diff-file <PATH>        Read an offline unified-diff file\n\nOPTIONS:\n    -h, --help                Print help\n\nEXIT STATUS:\n    0                         No blocking findings\n    1                         Input failure or one blocking finding\n    2                         Option/usage error or two blocking findings\n    3..64                     Blocking-finding count, capped at 64\n    200                       Scope explosion"
    );
}

fn implementation_contract_failure(message: String) -> CommandFailure {
    implementation_contract_diagnostic(&message, 1)
}

fn implementation_contract_diagnostic(message: &str, exit_code: i32) -> CommandFailure {
    CommandFailure::status(
        format!("autospec lint implementation-contract: {message}"),
        exit_code,
    )
}

#[cfg(test)]
mod tests {
    use super::names_a_scope;

    #[test]
    fn only_a_body_without_any_scope_heading_names_no_scope() {
        assert!(!names_a_scope(
            "## Goal\nThe files touched by the sweep are lost.\n## Defect\n"
        ));
        for heading in [
            "## Implementation outline",
            "## Implementation Scope",
            "## Files touched",
            "### files touched:",
            "**Files touched**",
        ] {
            assert!(
                names_a_scope(&format!("## Goal\nx\n\n{heading}\n")),
                "{heading}"
            );
        }
    }
}
