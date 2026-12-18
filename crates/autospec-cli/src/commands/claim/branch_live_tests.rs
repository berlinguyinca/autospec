use super::super::CommandFailureKind;
use super::*;

#[test]
fn liveness_reasons_separate_live_and_abandoned_facts() {
    assert!(AttemptLiveness::Worktree.is_live());
    assert!(AttemptLiveness::OpenPr.is_live());
    assert!(AttemptLiveness::MergedPr.is_live());
    assert!(!AttemptLiveness::NoBranch.is_live());
    assert!(!AttemptLiveness::Abandoned.is_live());

    assert_eq!(AttemptLiveness::OpenPr.reason(), "open-pr");
    assert_eq!(AttemptLiveness::MergedPr.reason(), "merged-pr");
    assert_eq!(AttemptLiveness::Worktree.reason(), "worktree-checked-out");
    assert_eq!(AttemptLiveness::NoBranch.reason(), "branch-missing");
    assert_eq!(AttemptLiveness::Abandoned.reason(), "no-open-or-merged-pr");
}

#[test]
fn an_empty_branch_is_abandoned_without_any_lookup() {
    let liveness = attempt_liveness("example/repo", "   ")
        .expect("no git or gh call is made for an empty branch");
    assert_eq!(liveness, AttemptLiveness::NoBranch);
    assert!(!liveness.is_live());
}

#[test]
fn branch_live_requires_a_branch_positional() {
    let failure = branch_live(&[]).expect_err("no branch given");
    assert_eq!(failure.kind, CommandFailureKind::Diagnostic);
    assert!(failure
        .message
        .contains("usage: autospec claim branch-live"));
}

#[test]
fn branch_live_rejects_flags() {
    let failure = branch_live(&["--branch".to_string(), "feat/issue-1".to_string()])
        .expect_err("flags are rejected");
    assert!(failure
        .message
        .contains("unknown autospec claim branch-live option"));
}

#[test]
fn branch_live_rejects_extra_positionals() {
    let failure = branch_live(&["a".into(), "b".into(), "c".into()])
        .expect_err("at most a branch and a repo");
    assert!(failure
        .message
        .contains("usage: autospec claim branch-live"));
}

#[test]
fn branch_live_help_never_fails() {
    branch_live(&["--help".to_string()]).expect("help never fails");
}
