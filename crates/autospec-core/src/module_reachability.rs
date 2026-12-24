//! Which public modules does anything call? (issue #4092)
//!
//! Two findings were implemented, merged and closed while their symptoms went
//! unchanged: a heartbeat module with zero callers, a reproducibility check
//! with zero references outside its own `pub mod` line. The code was good. It
//! landed in a layer the symptom does not come from, and nothing said so.
//! **Code that exists but is called by nothing is a check that cannot fail,
//! spelled differently.**
//!
//! An uncalled public module is not necessarily wrong -- a library grows
//! before its consumer -- but it has to be a stated decision rather than an
//! unnoticed outcome. So this module reports it: `reachability: none`, per
//! module, with the total, so unreachable capability accumulates visibly.
//!
//! The survey is **textual**, not semantic: a caller is a source file, other
//! than the module's own files and test files, that names the module in a path
//! (`name::`, `::name`) or on a `use` line. That can miss an unreachable module
//! whose name also appears as an unrelated path segment; it does not report a
//! module as uncalled when such a reference exists. Everything here is pure --
//! the caller reads the files.

use serde::Serialize;

/// One source file handed to the survey: its repository-relative path with
/// `/` separators, and its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFile {
    pub path: String,
    pub text: String,
}

/// One public module and how many files call it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModuleReachability {
    /// The crate directory, e.g. `crates/autospec-core`.
    pub krate: String,
    pub module: String,
    /// Non-test source files outside the module's own files that name it.
    pub callers: usize,
}

impl ModuleReachability {
    pub fn is_unreachable(&self) -> bool {
        self.callers == 0
    }

    /// The report line. An uncalled module reads `reachability: none`.
    pub fn line(&self) -> String {
        let reach = match self.callers {
            0 => "none".to_string(),
            callers => format!("{callers} caller file(s)"),
        };
        format!("reachability: {reach} — {}::{}", self.krate, self.module)
    }
}

/// The names a crate root declares with `pub mod <name>;`.
pub fn public_modules(lib_rs: &str) -> Vec<String> {
    lib_rs.lines().filter_map(declared_public_module).map(str::to_string).collect()
}

/// The public modules a unified diff adds to a crate root (`+pub mod <name>;`).
pub fn modules_added_by_patch(diff: &str) -> Vec<String> {
    diff.lines()
        .filter(|line| !line.starts_with("+++"))
        .filter_map(|line| line.strip_prefix('+'))
        .filter_map(declared_public_module)
        .map(str::to_string)
        .collect()
}

fn declared_public_module(line: &str) -> Option<&str> {
    let name = line.trim().strip_prefix("pub mod ")?.strip_suffix(';')?.trim();
    (!name.is_empty() && name.chars().all(is_identifier)).then_some(name)
}

fn is_identifier(character: char) -> bool {
    character.is_ascii_alphanumeric() || character == '_'
}

/// Survey every public module `lib_rs` declares for the crate at `krate`
/// (e.g. `crates/autospec-core`) against `sources`, in declaration order.
pub fn survey(krate: &str, lib_rs: &str, sources: &[SourceFile]) -> Vec<ModuleReachability> {
    public_modules(lib_rs)
        .into_iter()
        .map(|module| {
            let callers = sources
                .iter()
                .filter(|file| !is_own_file(krate, &module, &file.path) && !is_test_file(&file.path))
                .filter(|file| names_module(&file.text, &module))
                .count();
            ModuleReachability { krate: krate.to_string(), module, callers }
        })
        .collect()
}

/// The module's own files: `src/<m>.rs`, anything under `src/<m>/`, and the
/// crate root, whose `pub mod` line is the declaration rather than a call.
fn is_own_file(krate: &str, module: &str, path: &str) -> bool {
    let Some(inside) = path.strip_prefix(krate).and_then(|rest| rest.strip_prefix("/src/")) else {
        return false;
    };
    inside == "lib.rs"
        || inside.strip_prefix(module).is_some_and(|rest| rest == ".rs" || rest.starts_with('/'))
}

/// A file that only tests: an integration-test tree or a test-only module.
fn is_test_file(path: &str) -> bool {
    path.split('/').any(|part| part == "tests" || part == "benches")
        || path.ends_with("/tests.rs")
        || path.ends_with("_tests.rs")
}

/// True when `text` names `module` in a path or on a `use` line.
fn names_module(text: &str, module: &str) -> bool {
    text.lines().any(|line| {
        let trimmed = line.trim_start();
        let on_use_line = trimmed.starts_with("use ") || trimmed.starts_with("pub use ");
        whole_word_positions(line, module).any(|start| {
            let end = start + module.len();
            on_use_line || line[end..].starts_with("::") || line[..start].ends_with("::")
        })
    })
}

/// Byte offsets at which `word` occurs in `line` as a whole identifier.
fn whole_word_positions<'a>(line: &'a str, word: &'a str) -> impl Iterator<Item = usize> + 'a {
    line.match_indices(word).map(|(start, _)| start).filter(move |&start| {
        let before = line[..start].chars().next_back();
        let after = line[start + word.len()..].chars().next();
        !before.is_some_and(is_identifier) && !after.is_some_and(is_identifier)
    })
}

/// The total line: how many public modules, and how many nothing calls.
pub fn summary_line(report: &[ModuleReachability]) -> String {
    let unreachable = report.iter().filter(|module| module.is_unreachable()).count();
    format!(
        "module reachability: {} public module(s), {unreachable} with no caller outside their \
         own files and tests (evidence: textual)",
        report.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const KRATE: &str = "crates/demo";
    const LIB: &str = "//! demo\npub mod pulse;\npub mod seal;\nmod private;\n";

    fn file(path: &str, text: &str) -> SourceFile {
        SourceFile { path: path.to_string(), text: text.to_string() }
    }

    /// The module's own file, its own unit tests, and an integration test:
    /// the #3995 shape, a capability nothing is wired to.
    fn uncalled() -> Vec<SourceFile> {
        vec![
            file("crates/demo/src/lib.rs", LIB),
            file("crates/demo/src/pulse.rs", "pub fn beat() {}\n// pulse::beat\n"),
            file("crates/demo/tests/pulse.rs", "use demo::pulse::beat;\n"),
            file("crates/demo/src/seal.rs", "pub fn close() {}\n"),
            file("crates/demo/src/backlog.rs", "use crate::seal::close;\n"),
        ]
    }

    #[test]
    fn a_public_module_with_no_caller_is_reported_reachability_none() {
        let report = survey(KRATE, LIB, &uncalled());
        assert_eq!(report.len(), 2, "private modules are not surveyed");
        assert_eq!(report[0].line(), "reachability: none — crates/demo::pulse");
        assert!(report[0].is_unreachable());
        assert_eq!(report[1].callers, 1, "seal is wired to backlog");
        assert!(summary_line(&report).contains("2 public module(s), 1 with no caller"));
    }

    #[test]
    fn a_module_gaining_a_caller_clears_the_report() {
        let mut sources = uncalled();
        sources.push(file("crates/cli/src/topup.rs", "fn tick() { demo::pulse::beat(); }\n"));
        let report = survey(KRATE, LIB, &sources);
        assert_eq!(report[0].line(), "reachability: 1 caller file(s) — crates/demo::pulse");
        assert!(summary_line(&report).contains("0 with no caller"));
    }

    #[test]
    fn a_grouped_use_is_a_caller_and_a_lookalike_identifier_is_not() {
        let grouped = file("crates/cli/src/a.rs", "use demo::{seal, pulse};\n");
        assert_eq!(survey(KRATE, LIB, &[grouped])[0].callers, 1);
        let lookalike = file("crates/cli/src/b.rs", "let pulse_at = last_pulse::now();\n");
        assert_eq!(survey(KRATE, LIB, &[lookalike])[0].callers, 0);
        let prose = file("crates/cli/src/c.rs", "// the pulse is stale\n");
        assert_eq!(survey(KRATE, LIB, &[prose])[0].callers, 0);
    }

    #[test]
    fn a_patch_names_the_public_modules_it_adds() {
        let diff = "--- a/crates/demo/src/lib.rs\n+++ b/crates/demo/src/lib.rs\n@@ -1,2 +1,4 @@\n \
                    pub mod seal;\n+pub mod drift_check;\n+mod helper;\n-pub mod gone;\n";
        assert_eq!(modules_added_by_patch(diff), vec!["drift_check".to_string()]);
    }
}
