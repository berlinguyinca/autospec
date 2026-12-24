//! Picks the lines of a failed check's output that say why it failed.

const MAX_LINES: usize = 6;
const MAX_CHARS: usize = 400;

/// A short reason, or `None` when the command wrote nothing.
///
/// A test report names its failure at the failing test, not at the top: the
/// first lines of a bats run are the tests that passed. So a line that reports a
/// failure wins wherever it is; without one, stderr comes before stdout, since
/// not every tool writes diagnostics to stderr (#3734).
pub(super) fn failure_reason(stdout: &[u8], stderr: &[u8]) -> Option<String> {
    let stdout = String::from_utf8_lossy(stdout);
    let stderr = String::from_utf8_lossy(stderr);
    let lines = |text: &str| -> Vec<String> {
        text.lines()
            .filter(|line| !line.trim().is_empty())
            .map(str::to_owned)
            .collect()
    };
    let (out, err) = (lines(&stdout), lines(&stderr));
    let from_failure = |lines: &[String]| {
        let first = lines
            .iter()
            .position(|line| line.starts_with("not ok ") || line.starts_with("FAIL"))?;
        Some(lines[first..].to_vec())
    };
    let chosen = from_failure(&out)
        .or_else(|| from_failure(&err))
        .unwrap_or(if err.is_empty() { out } else { err });
    let reason = chosen
        .into_iter()
        .take(MAX_LINES)
        .collect::<Vec<_>>()
        .join(" | ");
    (!reason.is_empty()).then(|| reason.chars().take(MAX_CHARS).collect())
}

#[cfg(test)]
mod tests {
    use super::failure_reason;

    #[test]
    fn a_failing_bats_test_is_named_although_passing_tests_come_first() {
        let report = "1..8\nok 1 a\nok 2 b\nok 3 c\nok 4 d\nok 5 e\nok 6 f\nnot ok 7 g\n# (line 9)\nok 8 h\n";
        assert_eq!(
            failure_reason(report.as_bytes(), b"sh: noise\n").as_deref(),
            Some("not ok 7 g | # (line 9) | ok 8 h")
        );
    }

    #[test]
    fn stderr_comes_first_when_no_line_reports_a_failure() {
        assert_eq!(
            failure_reason(b"progress\n", b"\nboom\n").as_deref(),
            Some("boom")
        );
        assert_eq!(
            failure_reason(b"only stdout\n", b" \n").as_deref(),
            Some("only stdout")
        );
        assert_eq!(failure_reason(b"\n", b""), None);
    }
}
