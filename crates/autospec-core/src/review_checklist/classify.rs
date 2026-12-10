//! File-type classification and the per-type review checks.
//!
//! The checklist maps each changed file to a small, fixed set of the checks
//! that apply to it. The mapping is a table — one row per file type, one row
//! per check — so adding a type or a check is a data change, not a code change.
//! Types with nothing mechanical to check (prose, or a format we do not model)
//! yield no checks and are flagged so the caller can report them honestly
//! instead of silently skipping them.

use serde::Serialize;

/// The kinds of files the checklist knows how to review.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub enum FileType {
    TypeScript,
    Containerfile,
    Workflow,
    Rust,
    Python,
    Shell,
    Markdown,
    Config,
    Other,
}

impl FileType {
    pub(crate) fn label(self) -> &'static str {
        match self {
            FileType::TypeScript => "typescript",
            FileType::Containerfile => "containerfile",
            FileType::Workflow => "workflow",
            FileType::Rust => "rust",
            FileType::Python => "python",
            FileType::Shell => "shell",
            FileType::Markdown => "markdown",
            FileType::Config => "config",
            FileType::Other => "other",
        }
    }
}

/// One row of the checks table: a file type and the checks that apply to it,
/// in the order a reviewer should run them.
type CheckRow = (FileType, &'static [&'static str]);

/// The table of per-type checks, ordered by file type. A type with no
/// mechanical checks gets an empty slice; the checklist flags that separately.
const CHECKS: &[CheckRow] = &[
    (
        FileType::TypeScript,
        &[
            "typecheck: every config key must exist in the resolved schema (no unknown-key error)",
            "typecheck: no new object is typed as a catch-all that swallows unknown fields",
        ],
    ),
    (
        FileType::Containerfile,
        &[
            "build: each shell step must not abort the build",
            "build: every path a step references must exist after that step runs",
        ],
    ),
    (
        FileType::Workflow,
        &[
            "gate: every needs entry names a job that exists in this workflow",
            "gate: no job needs a job it cannot reach",
        ],
    ),
    (
        FileType::Rust,
        &[
            "compiles: build is green with no new warnings",
            "tests: new behavior has a test",
        ],
    ),
    (
        FileType::Python,
        &[
            "compiles: no syntax errors and the linter is clean",
            "tests: new behavior has a test",
        ],
    ),
    (
        FileType::Shell,
        &[
            "shell: strict mode is respected and no expansion is left unquoted",
            "shell: every referenced file and variable exists",
        ],
    ),
    (FileType::Markdown, &[]),
    (
        FileType::Config,
        &[
            "config: every key exists in the schema the consumer validates against",
            "config: no removed key is still referenced elsewhere",
        ],
    ),
    (FileType::Other, &[]),
];

fn row(file_type: FileType) -> &'static [&'static str] {
    CHECKS
        .iter()
        .find(|(kind, _)| *kind == file_type)
        .expect("every file type has a checks row")
        .1
}

/// Classify a file path into the checklist's file types.
///
/// Special names (a file that IS the build or workflow definition) are decided
/// by their basename before any extension, because a `Dockerfile` or a CI file
/// carries no extension to read.
pub fn classify_file_type(path: &str) -> FileType {
    // The .github/workflows/ directory is canonical for CI gate files. Matched
    // on path segments, not on the substring "/.github/workflows/": a
    // repo-root workflow has no leading slash, so the substring test missed
    // every file at the top level and the name table below had to catch
    // `ci.yml` by accident (#4686).
    if is_workflow_dir(path) {
        return FileType::Workflow;
    }
    // A well-known name beats its extension, because the definition carries no
    // meaningful extension to read. Decided on the basename.
    if let Some(kind) = well_known_file_type(file_name_of(path)) {
        return kind;
    }

    match extension_of(path) {
        Some("ts") | Some("tsx") | Some("mts") | Some("cts") => FileType::TypeScript,
        Some("rs") => FileType::Rust,
        Some("py") | Some("pyi") => FileType::Python,
        Some("sh") | Some("bash") | Some("zsh") | Some("fish") => FileType::Shell,
        Some("md") | Some("markdown") => FileType::Markdown,
        Some("yaml") | Some("yml") => FileType::Config,
        Some("json") | Some("toml") | Some("ini") | Some("conf") | Some("cfg") => FileType::Config,
        _ => FileType::Other,
    }
}

/// True when any path segment pair is `.github` followed by `workflows`.
fn is_workflow_dir(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower
        .split('/')
        .collect::<Vec<_>>()
        .windows(2)
        .any(|pair| pair[0] == ".github" && pair[1] == "workflows")
}

/// The well-known names, keyed on the lower-cased basename.
///
/// This is the table the ladder used to be: seven arms that all began with
/// `lower ==`, so the repeated-structure rule saw one shape five times
/// (#4686). A name is now a row.
///
/// Order does not matter here — the keys are distinct — but the build-variant
/// suffixes are matched separately below, because `Dockerfile.prod` is not a
/// key and must not become one.
const WELL_KNOWN_FILE_TYPES: &[(&str, FileType)] = &[
    ("dockerfile", FileType::Containerfile),
    ("containerfile", FileType::Containerfile),
    ("docker-compose.yml", FileType::Config),
    ("docker-compose.yaml", FileType::Config),
    ("ci.yml", FileType::Workflow),
    ("ci.yaml", FileType::Workflow),
    ("makefile", FileType::Other),
    ("justfile", FileType::Other),
];

/// The stem before the first dot of a basename, lower-cased.
///
/// `Dockerfile.prod` yields `dockerfile`; `ci.yml` yields `ci`.
fn basename_stem(path: &str) -> String {
    file_name_of(path)
        .split('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

/// A well-known definition name, including a build-variant suffix.
///
/// The ladder accepted `dockerfile` and `dockerfile.<anything>`; the stem
/// covers both, and the stem is only consulted for the two names that carry a
/// variant, so `ci.txt` does not become a Workflow.
fn well_known_file_type(name: &str) -> Option<FileType> {
    let lower = name.to_ascii_lowercase();
    if let Some(kind) = WELL_KNOWN_FILE_TYPES
        .iter()
        .find(|(key, _)| *key == lower)
        .map(|(_, kind)| *kind)
    {
        return Some(kind);
    }
    match basename_stem(name).as_str() {
        "dockerfile" | "containerfile" => Some(FileType::Containerfile),
        _ => None,
    }
}

/// The review checks that apply to a file type, empty when there is nothing
/// mechanical to check for it.
pub fn checks_for(file_type: FileType) -> &'static [&'static str] {
    row(file_type)
}

/// True when a file type carries no mechanical checks; the checklist surfaces
/// such files so they are reported as uncheckable rather than dropped.
pub fn has_no_applicable_check(file_type: FileType) -> bool {
    row(file_type).is_empty()
}

/// The last path segment; an empty path yields an empty name.
fn file_name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or("")
}

/// The extension after the final dot, or none.
fn extension_of(path: &str) -> Option<&str> {
    let name = file_name_of(path);
    name.rsplit_once('.').map(|(_, ext)| ext)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn special_names_win_over_extensions() {
        assert_eq!(
            classify_file_type("app/Dockerfile"),
            FileType::Containerfile
        );
        assert_eq!(
            classify_file_type("service/containerfile.prod"),
            FileType::Containerfile
        );
        assert_eq!(
            classify_file_type(".github/workflows/ci.yml"),
            FileType::Workflow
        );
        assert_eq!(classify_file_type("infra/ci.yaml"), FileType::Workflow);
    }

    #[test]
    fn extensions_map_to_their_types() {
        assert_eq!(classify_file_type("src/config.ts"), FileType::TypeScript);
        assert_eq!(classify_file_type("src/ui.tsx"), FileType::TypeScript);
        assert_eq!(classify_file_type("crates/x/src/lib.rs"), FileType::Rust);
        assert_eq!(classify_file_type("tools/gen.py"), FileType::Python);
        assert_eq!(classify_file_type("scripts/run.sh"), FileType::Shell);
        assert_eq!(classify_file_type("README.md"), FileType::Markdown);
        assert_eq!(classify_file_type("settings.yaml"), FileType::Config);
        assert_eq!(classify_file_type("config.json"), FileType::Config);
        assert_eq!(classify_file_type("Cargo.toml"), FileType::Config);
    }

    #[test]
    fn unknown_and_extensionless_files_are_other() {
        assert_eq!(classify_file_type("assets/logo.png"), FileType::Other);
        assert_eq!(classify_file_type("binary"), FileType::Other);
    }

    #[test]
    fn every_type_resolves_to_a_checks_row() {
        for file_type in [
            FileType::TypeScript,
            FileType::Containerfile,
            FileType::Workflow,
            FileType::Rust,
            FileType::Python,
            FileType::Shell,
            FileType::Markdown,
            FileType::Config,
            FileType::Other,
        ] {
            let _ = checks_for(file_type);
            let _ = has_no_applicable_check(file_type);
        }
    }

    #[test]
    fn code_types_have_checks_and_prose_does_not() {
        assert!(!has_no_applicable_check(FileType::TypeScript));
        assert!(!has_no_applicable_check(FileType::Rust));
        assert!(has_no_applicable_check(FileType::Markdown));
        assert!(has_no_applicable_check(FileType::Other));
        assert!(checks_for(FileType::TypeScript)
            .iter()
            .all(|c| !c.is_empty()));
    }
}
