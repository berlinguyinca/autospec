//! One pass at a time in the shared build cache.
//!
//! Cargo names a workspace crate's artifacts by package, version and path
//! *within* the workspace, so the same crate in two worktrees has the same
//! artifact, and it rebuilds one only when a source is newer than it. Within a
//! pass that is safe: each patch's worktree is written after the previous
//! patch was built. Two passes that overlap break it both ways. A worktree
//! written before the other pass's build looks up to date, and a test binary
//! can be replaced between its build and its run; either way a patch is judged
//! on another worktree's code.
//!
//! So a pass locks the cache before it creates a worktree, and one that finds
//! it locked builds in a folder of its own: colder, and correct.

use std::fs::{File, OpenOptions, TryLockError};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const LOCK_NAME: &str = ".autospec-pass.lock";

/// The folder this process's pass claimed; unset until a pass claims one.
static CLAIMED: OnceLock<Option<PathBuf>> = OnceLock::new();

/// Where the gate builds: what the pass claimed, or the configured cache.
pub(super) fn target_dir() -> Option<PathBuf> {
    CLAIMED
        .get()
        .cloned()
        .unwrap_or_else(super::gate_target_dir)
}

/// A pass's hold on its build folder. Dropping it releases the shared cache or
/// deletes the private folder.
pub(in crate::commands::convert) struct CacheClaim {
    dir: Option<PathBuf>,
    lock: Option<File>,
}

/// Claim the build folder for this pass. Call it before creating a worktree.
pub(in crate::commands::convert) fn claim() -> CacheClaim {
    let remote = !super::gate_wrapper().is_empty();
    // Outside the worktree, whose whole content the pass commits.
    let private = std::env::temp_dir().join(format!("autospec-conv-target-{}", std::process::id()));
    let claim = claim_dir(super::gate_target_dir(), remote, private);
    let _ = CLAIMED.set(claim.dir.clone());
    claim
}

fn claim_dir(shared: Option<PathBuf>, remote: bool, private: PathBuf) -> CacheClaim {
    let Some(shared) = shared else {
        return CacheClaim {
            dir: None,
            lock: None,
        };
    };
    let reason = match lock_cache(&shared, remote) {
        Ok(lock) => {
            return CacheClaim {
                dir: Some(shared),
                lock: Some(lock),
            }
        }
        Err(TryLockError::WouldBlock) => "in use by another pass".to_string(),
        Err(TryLockError::Error(error)) => format!("not lockable ({error})"),
    };
    eprintln!(
        "gate: the build cache at {} is {reason}; this pass builds in {}",
        shared.display(),
        private.display()
    );
    // Only a dead process with this pid can have left one behind.
    let _ = std::fs::remove_dir_all(&private);
    CacheClaim {
        dir: Some(private),
        lock: None,
    }
}

/// The lock lives in the cache. With a gate wrapper the cache may exist only on
/// the execution host; the lock is then a file here, named after the cache.
fn lock_cache(cache: &Path, remote: bool) -> Result<File, TryLockError> {
    if !remote {
        std::fs::create_dir_all(cache).map_err(TryLockError::Error)?;
    }
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock_path(cache))
        .map_err(TryLockError::Error)?;
    file.try_lock()?;
    Ok(file)
}

fn lock_path(cache: &Path) -> PathBuf {
    if cache.is_dir() {
        return cache.join(LOCK_NAME);
    }
    let mut hasher = DefaultHasher::new();
    cache.hash(&mut hasher);
    std::env::temp_dir().join(format!("autospec-gate-cache-{:016x}.lock", hasher.finish()))
}

impl Drop for CacheClaim {
    fn drop(&mut self) {
        if let Some(lock) = &self.lock {
            // Closing is not enough: a child forked by another thread shares the
            // lock through its copy of the descriptor until it execs.
            let _ = lock.unlock();
        } else if let Some(private) = &self.dir {
            let _ = std::fs::remove_dir_all(private);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(label: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "autospec-cache-claim-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    #[test]
    fn overlapping_passes_never_share_a_folder_and_the_next_one_gets_the_cache_back() {
        let root = fixture("overlap");
        let (shared, private) = (root.join("shared"), root.join("private"));

        let first = claim_dir(Some(shared.clone()), false, root.join("unused"));
        let second = claim_dir(Some(shared.clone()), false, private.clone());
        assert_eq!(first.dir.as_ref(), Some(&shared));
        assert_eq!(second.dir.as_ref(), Some(&private));

        std::fs::create_dir_all(private.join("debug")).expect("second pass builds");
        drop(second);
        assert!(
            !private.exists(),
            "a private folder is deleted with its pass"
        );
        // What a child forked at this moment holds until it execs.
        let inherited = first.lock.as_ref().map(File::try_clone);
        drop(first);
        assert!(shared.is_dir(), "the shared cache outlives its pass");
        let third = claim_dir(Some(shared.clone()), false, private);
        assert_eq!(third.dir.as_ref(), Some(&shared));
        drop(third);
        drop(inherited);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_cache_on_the_execution_host_is_locked_here_without_being_created() {
        let root = fixture("remote");
        let (shared, private) = (root.join("shared"), root.join("private"));

        let first = claim_dir(Some(shared.clone()), true, root.join("unused"));
        let second = claim_dir(Some(shared.clone()), true, private.clone());

        assert_eq!(first.dir.as_ref(), Some(&shared));
        assert_eq!(second.dir, Some(private));
        assert!(!shared.exists());
        std::fs::remove_file(lock_path(&shared)).expect("the lock is a local file");
    }

    #[test]
    fn a_cache_that_cannot_be_locked_is_not_used() {
        let root = fixture("unlockable");
        std::fs::create_dir_all(&root).expect("fixture root");
        std::fs::write(root.join("file"), b"").expect("a file where the cache should be");

        let claim = claim_dir(Some(root.join("file")), false, root.join("private"));

        assert_eq!(claim.dir, Some(root.join("private")));
        drop(claim);
        let _ = std::fs::remove_dir_all(root);
    }
}
