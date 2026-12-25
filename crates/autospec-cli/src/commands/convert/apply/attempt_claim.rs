//! One pass at a time on an issue.
//!
//! A pass deletes whatever is at the attempt's worktree path before it creates
//! the worktree, and a branch that is checked out without a pull request reads
//! as interrupted. So a second pass that selected the same issue took a live
//! attempt for a dead one and deleted its worktree while its gate was running.
//! The lock is what tells the two apart: a killed pass no longer holds it.

use std::fs::{File, OpenOptions, TryLockError};

use super::super::{attempt_state, Attempt};

/// A pass's hold on one attempt. Dropping it lets the next pass in.
pub(super) struct AttemptClaim(File);

/// Claim the attempt before touching its worktree, or say why it is not ours.
pub(super) fn claim(repo: &str, branch_prefix: &str, issue: u64) -> Result<AttemptClaim, String> {
    let branch = format!("{branch_prefix}{issue}");
    let path = std::env::temp_dir().join(format!("autospec-conv-{branch}.lock"));
    let open = || {
        // A branch prefix can hold a slash, which makes the parent a folder.
        path.parent().map_or(Ok(()), std::fs::create_dir_all)?;
        OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
    };
    let file = open().map_err(|error| format!("{} not lockable: {error}", path.display()))?;
    match file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Err("another pass is converting it".to_string()),
        Err(TryLockError::Error(error)) => {
            return Err(format!("{} not lockable: {error}", path.display()))
        }
    }
    let claim = AttemptClaim(file);
    // The other pass may have finished since this one made its selection.
    if attempt_state(Some(repo), &branch, None) == Attempt::Live {
        return Err("another pass opened its pull request".to_string());
    }
    Ok(claim)
}

impl Drop for AttemptClaim {
    fn drop(&mut self) {
        // Closing is not enough: a child forked by another thread shares the
        // lock through its copy of the descriptor until it execs.
        let _ = self.0.unlock();
    }
}
