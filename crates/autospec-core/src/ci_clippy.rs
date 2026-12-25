//! The clippy standard a repository's own CI enforces (#3753).
//!
//! A gate that denies warnings where CI allows them rejects work the repository accepts,
//! and the rejection reads as a defect in the patch. So the lint arguments every gate
//! passes to clippy are read from the CI definition: the workflow files, and the scripts
//! and Makefile they run.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

/// What a gate enforces when CI runs no clippy it can read.
const DEFAULT_LINTS: &str = "-D warnings";

/// `base` with the lint arguments CI passes to clippy.
pub fn clippy_command(root: &Path, base: &str) -> String {
    let lints = ci_lints(root).unwrap_or_else(|| DEFAULT_LINTS.to_string());
    if lints.is_empty() {
        base.to_string()
    } else {
        format!("{base} -- {lints}")
    }
}

/// The lint arguments of the clippy runs in CI: empty when CI accepts warnings, `None`
/// when no run could be read. Of several runs, the strictest counts.
pub fn ci_lints(root: &Path) -> Option<String> {
    let mut queue = ci_files(root);
    let mut seen = BTreeSet::new();
    let mut found: Vec<String> = Vec::new();
    while let Some(path) = queue.pop() {
        if !seen.insert(path.clone()) {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let lines = logical_lines(&text);
        let denied_by_env = lines.iter().any(|line| {
            (line.contains("RUSTFLAGS") || line.contains("CARGO_BUILD_WARNINGS"))
                && (denies_warnings(line) || line.contains("deny"))
        });
        for line in &lines {
            queue.extend(referenced_files(root, &path, line));
            for arguments in clippy_runs(line) {
                let lints = arguments.split_once(" -- ").map_or("", |(_, lints)| lints);
                let lints = lints.split_whitespace().collect::<Vec<_>>().join(" ");
                if !lints.chars().all(is_lint_character) || arguments.contains("${{") {
                    return None;
                }
                found.push(if denied_by_env && !denies_warnings(&lints) {
                    format!("{DEFAULT_LINTS} {lints}").trim_end().to_string()
                } else {
                    lints
                });
            }
        }
    }
    found
        .into_iter()
        .max_by_key(|lints| (denies_warnings(lints), lints.len(), lints.clone()))
}

fn ci_files(root: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = [
        ".woodpecker.yml",
        ".woodpecker.yaml",
        ".gitlab-ci.yml",
        ".circleci/config.yml",
        "azure-pipelines.yml",
    ]
    .iter()
    .map(|name| root.join(name))
    .collect();
    for directory in [".github/workflows", ".woodpecker"] {
        let entries = fs::read_dir(root.join(directory)).into_iter().flatten();
        files.extend(entries.flatten().map(|entry| entry.path()).filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "yml" || extension == "yaml")
        }));
    }
    files
}

/// Lines without comments, each joined with the lines that continue it.
fn logical_lines(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut continued = false;
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continued = false;
            continue;
        }
        let body = line.strip_suffix('\\').unwrap_or(line).trim_end();
        match lines.last_mut() {
            // A folded YAML scalar continues a command without a backslash.
            Some(last) if continued || line.starts_with("--") => {
                last.push(' ');
                last.push_str(body);
            }
            _ => lines.push(body.to_string()),
        }
        continued = line.ends_with('\\');
    }
    lines
}

/// The scripts in the repository that `line` names, and the Makefile when it runs `make`.
fn referenced_files(root: &Path, from: &Path, line: &str) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for word in line.split(|c: char| c.is_whitespace() || "'\"`;()".contains(c)) {
        if word == "make" {
            files.push(root.join("Makefile"));
        } else if word.ends_with(".sh") && !word.contains("..") {
            files.push(root.join(word.trim_start_matches("./").trim_start_matches('/')));
            // `. "$HERE/other.sh"` names a file next to this one.
            if let (Some(directory), Some((_, name))) = (from.parent(), word.rsplit_once('/')) {
                files.push(directory.join(name));
            }
        }
    }
    files.retain(|path| path.is_file());
    files
}

/// The text after `cargo clippy` for each time `line` runs it. A quoted command is data
/// in a script, so only a YAML value may start with a quote.
fn clippy_runs(line: &str) -> Vec<String> {
    line.split("&&")
        .flat_map(|part| part.split(';'))
        .filter_map(|part| {
            let mut command = part.trim();
            let mut yaml = false;
            for prefix in ["- ", "run:", "command:", "script:"] {
                if let Some(rest) = command.strip_prefix(prefix) {
                    command = rest.trim_start();
                    yaml = true;
                }
            }
            if yaml {
                command = command.trim_matches(|c| c == '\'' || c == '"');
            }
            let command = command.trim_start_matches(['@', '!']).trim_start();
            let mut words = command.split_whitespace();
            let starts_with_cargo = words
                .by_ref()
                .find(|word| !is_assignment(word))
                .is_some_and(|word| word == "cargo");
            let subcommand = words.find(|word| !word.starts_with('+'));
            if !starts_with_cargo || subcommand != Some("clippy") {
                return None;
            }
            let arguments = words
                .take_while(|word| !word.contains(['>', '|']))
                .collect::<Vec<_>>()
                .join(" ");
            let prefix = command.split("cargo").next().unwrap_or_default();
            // `RUSTFLAGS=-Dwarnings cargo clippy` denies them too.
            Some(if denies_warnings(prefix) {
                format!(" {arguments} -- {DEFAULT_LINTS}")
            } else {
                format!(" {arguments}")
            })
        })
        .collect()
}

fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

fn is_lint_character(c: char) -> bool {
    c.is_ascii_alphanumeric() || " -_:=,".contains(c)
}

fn denies_warnings(text: &str) -> bool {
    [
        "-D warnings",
        "-Dwarnings",
        "--deny warnings",
        "--deny=warnings",
    ]
    .iter()
    .any(|form| text.contains(form))
}
