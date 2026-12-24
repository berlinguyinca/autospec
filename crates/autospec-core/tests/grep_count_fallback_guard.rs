//! No shell script counts with `grep -c ... || echo 0` (issue #4593).
//!
//! `grep -c` prints `0` AND exits 1 when nothing matches. So
//! `n=$(grep -c PATTERN file || echo 0)` yields `"0\n0"`, and the next numeric
//! test dies with `integer expression expected` -- or, printed into a report,
//! the count becomes two lines. The fallback was written for the case where
//! grep cannot read the file, and it fires in the case where grep answered.
//!
//! A parser's own failure modes are part of the check. The forms that keep the
//! two cases apart:
//!
//! ```sh
//! n=$(grep -c PATTERN file 2>/dev/null) || n=${n:-0}     # assignment
//! grep -c PATTERN file 2>/dev/null || [ "$?" -eq 1 ] || echo 0   # printed
//! ```
//!
//! Where a producer writes a structured artifact (a JSON ledger, `--json`
//! output), read that instead of counting lines of its log at all.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// Whether `words` begins a `grep` invocation that counts: a short-option
/// cluster containing `c`, or `--count`, before the first non-option word.
fn counts(words: &[&str]) -> bool {
    words
        .iter()
        .take_while(|word| word.starts_with('-'))
        .any(|word| *word == "--count" || (!word.starts_with("--") && word.contains('c')))
}

/// Whether `word` is the command name `grep`, bare or opening a substitution
/// (`$(grep`, `n=$(grep`, `"$(grep`).
fn is_grep(word: &str) -> bool {
    word == "grep" || word.ends_with("(grep")
}

/// Whether `line` answers a counting grep's non-zero exit with a printed zero:
/// the command directly before the last `||` is the grep, and what follows is
/// `echo 0` / `printf 0`, quoted or not.
fn prints_zero_after_counting_grep(line: &str) -> bool {
    if line.trim_start().starts_with('#') {
        return false;
    }
    let Some((before, after)) = line.rsplit_once("||") else {
        return false;
    };
    let fallback: String = after
        .chars()
        .filter(|c| !matches!(c, '\'' | '"' | ')' | ' ' | '\t'))
        .collect();
    if fallback != "echo0" && fallback != "printf0" {
        return false;
    }
    let guarded = before.rsplit("||").next().unwrap_or(before);
    let words: Vec<&str> = guarded.split_whitespace().collect();
    words
        .iter()
        .enumerate()
        .any(|(at, word)| is_grep(word) && counts(&words[at + 1..]))
}

fn shell_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            // `fixtures` hold inputs to other lints, this idiom among them.
            if !matches!(
                name.as_str(),
                "target" | ".git" | "node_modules" | "fixtures"
            ) {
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
fn the_double_zero_idiom_is_recognised() {
    for bad in [
        "n=$(grep -c PATTERN file || echo 0)",
        "count=$(grep -ci -E \"$p\" \"$f\" 2>/dev/null || echo 0)",
        "_n=\"$(grep -c '^@test' \"$t\" 2>/dev/null || printf '0')\"",
        "    echo \"$raw\" | tr ',' '\\n' | grep -c '[^[:space:]]' || echo 0",
        "n=$(grep --count x f || echo \"0\")",
    ] {
        assert!(prints_zero_after_counting_grep(bad), "{bad}");
    }
}

#[test]
fn the_idiom_really_does_yield_two_lines() {
    // The premise, measured rather than assumed.
    let output = Command::new("bash")
        .args(["-c", "printf 'a\\n' | grep -c zzz || echo 0"])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&output.stdout), "0\n0\n");
}

#[test]
fn the_corrected_forms_and_unrelated_fallbacks_pass() {
    for good in [
        "n=$(grep -c PATTERN file 2>/dev/null) || n=${n:-0}",
        "grep -c PATTERN \"$raw\" 2>/dev/null || [ \"$?\" -eq 1 ] || echo 0",
        "echo \"$raw\" | grep -c PATTERN || true",
        "n=$(wc -l < file || echo 0)",
        "n=$(grep -q PATTERN file || echo 0)",
        "n=$(jq -r '.count' ledger.json || echo 0)",
        "# n=$(grep -c PATTERN file || echo 0) prints two lines",
    ] {
        assert!(!prints_zero_after_counting_grep(good), "{good}");
    }
}

#[test]
fn the_repository_scan_reads_the_scripts_it_is_meant_to() {
    // A scan that silently matches nothing passes forever and protects nothing.
    let files = repository_shell_files();
    assert!(files.len() >= 500, "only {} shell files found", files.len());
    let once_wrong = repo_root().join("scripts/autospec-write-run-summary.sh");
    assert!(files.contains(&once_wrong), "{}", once_wrong.display());
}

#[test]
fn no_shell_script_in_the_repository_uses_the_double_zero_idiom() {
    let root = repo_root();
    let mut findings = Vec::new();
    for file in repository_shell_files() {
        let Ok(text) = fs::read_to_string(&file) else {
            continue;
        };
        for (index, line) in text.lines().enumerate() {
            if prints_zero_after_counting_grep(line) {
                findings.push(format!(
                    "{}:{}",
                    file.strip_prefix(&root).unwrap().display(),
                    index + 1
                ));
            }
        }
    }
    assert!(
        findings.is_empty(),
        "`grep -c` prints 0 and exits 1 on no match, so `|| echo 0` yields two lines; \
         use `n=$(grep -c ...) || n=${{n:-0}}`: {findings:?}"
    );
}

#[test]
fn the_run_summary_reports_an_empty_list_as_one_zero() {
    let dir = std::env::temp_dir().join(format!("autospec-grep-count-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let empty = dir.join("prs.txt");
    let summary = dir.join("run-summary.md");
    fs::write(&empty, "").unwrap();

    let output = Command::new("bash")
        .arg(repo_root().join("scripts/autospec-write-run-summary.sh"))
        .arg("--prs")
        .arg(&empty)
        .arg("--issues")
        .arg(" , ")
        .arg("--output")
        .arg(&summary)
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "status: {}\nstderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    let text = fs::read_to_string(&summary).unwrap();
    let _ = fs::remove_dir_all(&dir);
    assert!(
        text.contains("- Total PRs merged: 0\n- Issues closed: 0\n- Elapsed:"),
        "{text}"
    );
}
