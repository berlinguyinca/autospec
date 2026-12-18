use super::*;

/// Classify the outcome of `git apply --3way` from what git actually reports.
///
/// Issue #4675. This function used to search six strings — `already applied`,
/// `patch does not apply`, `no diff`, `conflict`, `could not apply`,
/// `unmerged`. Probed against a real repository, four of them are unreachable
/// through the one command the pass runs:
///
/// - `already applied` is never printed. Re-applying an applied patch prints
///   "Applied patch to '<path>' cleanly." with rc 0, so the `rc == Some(0)`
///   arm won and `AlreadyDelivered` was dead. That variant exists to tell
///   "delivered once" from "delivered again" (#4501), and the two branches
///   differ: `AlreadyDelivered` archives and reports, `Applied` runs the
///   eleven-minute gate.
/// - `patch does not apply` is printed only *without* `--3way`; with it, a
///   diverged base reports "does not match index".
/// - `no diff` has zero occurrences in the git binary.
/// - `could not apply` belongs to `git am`/cherry-pick, `unmerged` to
///   `git status`/`ls-files`.
///
/// The delivered state is now asked of git rather than guessed from prose, by
/// the same primitive `delivered::detect_delivered` already uses: `git apply
/// --reverse --check` succeeds exactly when the tree carries the patch's
/// changes. It is a test, not a pattern, so it cannot be fooled by git rewording
/// a message. `CONFLICT` stays string-matched because it is the one real
/// signature `--3way` prints, and the resolution pass below needs to know a
/// conflict happened.
pub(super) fn classify_apply(delivered: bool, output: &str, rc: Option<i32>) -> ApplyLifecycle {
    // Delivered first, and from the exit code rather than from a message:
    // `--reverse --check` is the test, so a reworded git message cannot turn a
    // delivered patch into an applied one.
    if delivered {
        return ApplyLifecycle::AlreadyDelivered;
    }
    if rc == Some(0) {
        return ApplyLifecycle::Applied;
    }
    if output.to_ascii_lowercase().contains("conflict") {
        return ApplyLifecycle::Conflict;
    }
    // A nonzero apply with no conflict signature: fail closed as a conflict
    // (hold it), never read as applied. This is the shape a diverged base
    // takes — "does not match index" — and holding is right: the pass cannot
    // prove what the base intended.
    ApplyLifecycle::Conflict
}

/// True when the worktree already carries the patch's changes.
///
/// `git apply --reverse --check` applies the patch backwards against the tree;
/// it succeeds exactly when the tree is in the patch's post-image. Any check
/// failure reads as *not delivered* — fail-closed, so the patch goes on to the
/// gate, which measures it the usual way.
pub(super) fn base_carries_patch(worktree: &std::path::Path, patch_path: &std::path::Path) -> bool {
    match run_capture_in(
        worktree,
        &["apply", "--reverse", "--check", patch_path.to_str().unwrap_or_default()],
    ) {
        Some(output) => output.status.success(),
        // A spawn failure is not evidence of delivery: let the gate decide.
        None => false,
    }
}
