//! No shell script reads `$USER` as though the environment must provide it
//! (issue #4635).
//!
//! cron and Slurm do not export `USER`, and a login shell does not restore it.
//! One unset variable caused three outages in a day: a `set -u` launcher that
//! aborted a second after it had acquired its GPUs, an `squeue -u $USER` whose
//! empty expansion swallowed the next argument, and a single-instance guard
//! that matched every user's jobs. Each was repaired where it surfaced, and the
//! one script that already carried the correct guard propagated it nowhere.
//!
//! So the rule is a test rather than a memory: a value the environment may not
//! provide is resolved (`id -un`), or read with an explicit fallback
//! (`${USER:-...}`, `${USER:?...}`), never read bare.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const VARIABLE: &str = "USER";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn is_identifier(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Whether `line` reads the variable with no fallback: `$USER`, `${USER}`, or a
/// `${USER...}` expansion other than the `:-` `-` `:=` `=` `:?` `?` `:+` `+`
/// family, which all state what happens when it is unset.
fn reads_bare(line: &str) -> bool {
    let bytes = line.as_bytes();
    let plain = format!("${VARIABLE}");
    let braced = format!("${{{VARIABLE}");
    for (at, _) in line.match_indices(&plain) {
        if !bytes
            .get(at + plain.len())
            .is_some_and(|b| is_identifier(*b))
        {
            return true;
        }
    }
    for (at, _) in line.match_indices(&braced) {
        match bytes.get(at + braced.len()) {
            Some(b':' | b'-' | b'=' | b'?' | b'+') => {}
            Some(next) if is_identifier(*next) => {}
            _ => return true,
        }
    }
    false
}

/// Whether `line` gives the variable a value itself, after which a bare read in
/// the same script is a read of that value.
fn resolves(line: &str) -> bool {
    let line = line.trim_start();
    let line = line.strip_prefix("export ").unwrap_or(line);
    line.starts_with(&format!("{VARIABLE}=")) || line.contains(&format!("${{{VARIABLE}:="))
}

/// 1-based numbers of the lines that read the variable bare.
fn bare_reads(script: &str) -> Vec<usize> {
    let mut found = Vec::new();
    for (index, line) in script.lines().enumerate() {
        if line.trim_start().starts_with('#') {
            continue;
        }
        if resolves(line) {
            break;
        }
        if reads_bare(line) {
            found.push(index + 1);
        }
    }
    found
}

fn shell_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            if !matches!(name.as_str(), "target" | ".git" | "node_modules") {
                shell_files(&path, out);
            }
        } else if kind.is_file() && (name.ends_with(".sh") || name.ends_with(".bats")) {
            out.push(path);
        }
    }
}

fn repository_shell_files() -> Vec<PathBuf> {
    let mut files = Vec::new();
    shell_files(&repo_root(), &mut files);
    files.sort();
    files
}

#[test]
fn a_bare_read_is_reported_with_its_line() {
    let script =
        "#!/usr/bin/env bash\nset -u\nscratch=\"/scratch/${USER}-w$$\"\nsqueue -u $USER -o %i\n";
    assert_eq!(bare_reads(script), vec![3, 4]);
    assert_eq!(bare_reads("id=\"dogfood-$USER-$$\"\n"), vec![1]);
    assert_eq!(bare_reads("echo \"${USER%%.*}\"\n"), vec![1]);
}

#[test]
fn a_read_that_states_its_fallback_passes() {
    for guarded in [
        "who=\"${USER:-$(id -un)}\"",
        "who=\"${USER-nobody}\"",
        ": \"${USER:?USER is not set}\"",
        "who=\"${USER:+set}\"",
        "who=\"$(id -un)\"",
    ] {
        assert!(bare_reads(guarded).is_empty(), "{guarded}");
    }
}

#[test]
fn other_variables_comments_and_resolved_scripts_pass() {
    assert!(bare_reads("echo \"$USERNAME $USER_ID ${USER_HOME}\"\n").is_empty());
    assert!(bare_reads("  # squeue -u $USER lists your jobs\n").is_empty());
    assert!(bare_reads("USER=\"$(id -un)\"\nsqueue -u \"$USER\"\n").is_empty());
    assert!(bare_reads(": \"${USER:=$(id -un)}\"\nsqueue -u \"$USER\"\n").is_empty());
    // Resolving it afterwards does not excuse the read before.
    assert_eq!(bare_reads("echo $USER\nUSER=x\n"), vec![1]);
}

#[test]
fn the_repository_scan_reads_the_scripts_it_is_meant_to() {
    // A scan that silently matches nothing passes forever and protects nothing.
    let files = repository_shell_files();
    assert!(files.len() >= 500, "only {} shell files found", files.len());
    let once_bare = repo_root().join("scripts/dogfood-control-plane.sh");
    assert!(files.contains(&once_bare), "{}", once_bare.display());
}

#[test]
fn no_shell_script_in_the_repository_reads_the_variable_bare() {
    let root = repo_root();
    let mut findings = Vec::new();
    for file in repository_shell_files() {
        let Ok(text) = fs::read_to_string(&file) else {
            continue;
        };
        for line in bare_reads(&text) {
            findings.push(format!(
                "{}:{line}",
                file.strip_prefix(&root).unwrap().display()
            ));
        }
    }
    assert!(
        findings.is_empty(),
        "${VARIABLE} is unset under cron and Slurm; resolve it with `id -un` or state a fallback \
         (`${{{VARIABLE}:-...}}`): {findings:?}"
    );
}

#[test]
fn the_dogfood_script_starts_without_the_variable() {
    let output = Command::new("bash")
        .arg(repo_root().join("scripts/dogfood-control-plane.sh"))
        .arg("--help")
        .env_remove(VARIABLE)
        .env_remove("AUTOSPEC_WORKER_ID")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "status: {}\nstderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("--help"));
}
