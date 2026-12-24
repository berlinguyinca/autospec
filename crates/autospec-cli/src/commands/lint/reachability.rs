//! `autospec lint reachability` — list public modules nothing calls (#4092).
//!
//! A capability that landed in a module with no caller is believed to be in
//! force and is not. This command makes that visible instead of leaving it to
//! be found by accident: every `pub mod` of every `crates/*/src/lib.rs` under
//! the root is surveyed, each uncalled one is printed as `reachability: none`,
//! and the total is reported on every run. With `--diff-file`, only the public
//! modules that patch adds are reported, for review.
//!
//! Report-only: an uncalled module may be a stated decision, so the exit is 0
//! unless the survey itself could not run. The evidence is textual; see
//! `autospec_core::module_reachability`.

use std::fs;
use std::path::{Path, PathBuf};

use autospec_core::module_reachability::{
    modules_added_by_patch, summary_line, survey, ModuleReachability, SourceFile,
};

use super::CommandFailure;

const HELP: &str = "autospec lint reachability\n\nUSAGE:\n    autospec lint reachability [--root <DIR>] [--diff-file <PATH>] [--json]\n\nOPTIONS:\n    --root <DIR>        Repository root holding crates/*/src/lib.rs (default: current directory)\n    --diff-file <PATH>  Report only the public modules this unified diff adds\n    --json              Write the report as JSON\n    -h, --help          Print help\n\nEXIT STATUS:\n    0  Report written (an uncalled module is reported, not refused)\n    2  The survey could not run";

/// Dispatch `reachability`; any other name is the unknown-subcommand error
/// `autospec lint` has always reported.
pub(super) fn run_or_unknown(command: &str, args: &[String]) -> Result<(), CommandFailure> {
    if command != "reachability" {
        return Err(CommandFailure::diagnostic(format!(
            "unknown autospec lint command: {command}"
        )));
    }
    let mut root = PathBuf::from(".");
    let mut diff_file = None;
    let mut json = false;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{HELP}");
                return Ok(());
            }
            "--json" => json = true,
            "--root" => root = PathBuf::from(value_of(&mut rest, "--root")?),
            "--diff-file" => diff_file = Some(PathBuf::from(value_of(&mut rest, "--diff-file")?)),
            other => {
                return Err(CommandFailure::diagnostic(format!(
                    "unknown autospec lint reachability option: {other}"
                )))
            }
        }
    }

    let mut report = survey_root(&root)?;
    if let Some(path) = diff_file {
        let diff = fs::read_to_string(&path).map_err(|error| {
            CommandFailure::diagnostic(format!("cannot read diff {}: {error}", path.display()))
        })?;
        let added = modules_added_by_patch(&diff);
        report.retain(|module| added.contains(&module.module));
    }

    if json {
        let unreachable = report.iter().filter(|module| module.is_unreachable()).count();
        let value = serde_json::json!({
            "evidence": "textual",
            "public_modules": report.len(),
            "unreachable": unreachable,
            "modules": report,
        });
        println!("{}", serde_json::to_string_pretty(&value).unwrap_or_default());
    } else {
        for module in report.iter().filter(|module| module.is_unreachable()) {
            println!("{}", module.line());
        }
        println!("{}", summary_line(&report));
    }
    Ok(())
}

fn value_of<'a>(
    rest: &mut impl Iterator<Item = &'a String>,
    flag: &str,
) -> Result<&'a String, CommandFailure> {
    rest.next()
        .ok_or_else(|| CommandFailure::diagnostic(format!("{flag} requires a value")))
}

/// Survey every crate under `<root>/crates`. A root with no crate root to
/// read is an error: zero modules surveyed is not a clean report.
fn survey_root(root: &Path) -> Result<Vec<ModuleReachability>, CommandFailure> {
    let crates_dir = root.join("crates");
    let mut sources = Vec::new();
    collect_rust_sources(root, &crates_dir, &mut sources);
    sources.sort_by(|a, b| a.path.cmp(&b.path));

    let mut report = Vec::new();
    for lib in sources.iter().filter(|file| file.path.ends_with("/src/lib.rs")) {
        let krate = lib.path.trim_end_matches("/src/lib.rs");
        report.extend(survey(krate, &lib.text, &sources));
    }
    if report.is_empty() {
        return Err(CommandFailure::diagnostic(format!(
            "no public module found under {}: nothing was surveyed",
            crates_dir.display()
        )));
    }
    Ok(report)
}

/// Every `.rs` file under `dir`, skipping build output.
fn collect_rust_sources(root: &Path, dir: &Path, sources: &mut Vec<SourceFile>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if is_dir && entry.file_name() != "target" {
            collect_rust_sources(root, &path, sources);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            let (Ok(relative), Ok(text)) = (path.strip_prefix(root), fs::read_to_string(&path))
            else {
                continue;
            };
            let path = relative.to_string_lossy().replace('\\', "/");
            sources.push(SourceFile { path, text });
        }
    }
}
