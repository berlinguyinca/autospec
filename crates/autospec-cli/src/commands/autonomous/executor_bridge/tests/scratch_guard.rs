// executor_bridge tests: executor scratch space is removed by RAII (issue #4148).
//
// The executor provisions issue worktrees under one shared root,
// `<tmp>/autospec-executor/<scope>/issue-N`. Tests that provisioned one through
// the production entry point never registered the scope with their fixture, so
// nothing removed it: 2,981 directories accumulated in ten days, three tests
// accounting for 2,228 of them. A cleanup written as the last statement of a
// test also leaks exactly when the test fails.
//
// The remedy here is structural rather than per-test. A fixture's repository
// knows every worktree attached to it, so the fixture's `Drop` asks git and
// removes each executor scope it finds -- on the failure path too, and for a
// test nobody remembered to register. Tests that own no fixture repository
// hold a `ScopeGuard` for the scope they name.

use crate::commands::autonomous::executor_bridge as bridge;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The executor scope directories that hold a worktree of `repo`.
///
/// Read from `git worktree list --porcelain`, which still lists a worktree
/// whose directory was deleted by hand, so a half-torn-down test is covered.
pub(crate) fn executor_scopes_of(repo: &Path) -> Vec<PathBuf> {
    let Ok(root) = bridge::executor_worktree_root() else {
        return Vec::new();
    };
    let Ok(output) = Command::new("git")
        .args(["worktree", "list", "--porcelain"])
        .current_dir(repo)
        .output()
    else {
        return Vec::new();
    };
    let mut scopes: Vec<PathBuf> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.strip_prefix("worktree "))
        .filter_map(|worktree| scope_root_of(&root, Path::new(worktree)))
        .collect();
    scopes.sort();
    scopes.dedup();
    scopes
}

/// The scope directory -- the first component below the executor root -- that
/// contains `worktree`, or `None` when the worktree lives elsewhere.
fn scope_root_of(executor_root: &Path, worktree: &Path) -> Option<PathBuf> {
    let scope = worktree.strip_prefix(executor_root).ok()?.components().next()?;
    Some(executor_root.join(scope))
}

/// Remove every executor scope a fixture is responsible for: the ones it
/// registered, and the ones its repository still has worktrees in.
pub(crate) fn remove_executor_scopes(repo: &Path, registered: &[PathBuf]) {
    for scope_root in registered.iter().cloned().chain(executor_scopes_of(repo)) {
        let _ = fs::remove_dir_all(scope_root);
    }
}

/// Removes one executor scope directory when dropped.
pub(crate) struct ScopeGuard(Option<PathBuf>);

impl ScopeGuard {
    /// Guard the scope the executor derives for `repository_scope`.
    pub(crate) fn for_repository(repository_scope: &str) -> Self {
        let scope_root = bridge::executor_worktree_root()
            .ok()
            .zip(bridge::safe_scope(repository_scope).ok())
            .map(|(root, scope)| root.join(scope));
        Self(scope_root)
    }

    pub(crate) fn path(&self) -> Option<&Path> {
        self.0.as_deref()
    }
}

impl Drop for ScopeGuard {
    fn drop(&mut self) {
        if let Some(scope_root) = &self.0 {
            let _ = fs::remove_dir_all(scope_root);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::resolve_base;
    use super::super::support_base::{GitFixture, TEST_SEQUENCE};
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::atomic::Ordering;

    fn unique_scope(label: &str) -> String {
        format!(
            "{label}_{}_{}",
            std::process::id(),
            TEST_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        )
    }

    /// Provision through the production entry point, exactly as the leaking
    /// tests did, and return the scope directory it created.
    fn provision_unregistered(fixture: &GitFixture, scope: &str) -> PathBuf {
        let base = resolve_base(&fixture.repo, &BTreeMap::new()).expect("resolve base");
        let worktree = bridge::provision_issue_worktree_for_claim(
            &fixture.repo,
            scope,
            42,
            &base,
            Some(("claim", "invocation")),
        )
        .expect("provision worktree");
        worktree.path.parent().expect("scope root").to_path_buf()
    }

    #[test]
    fn a_fixture_removes_an_executor_scope_it_was_never_told_about() {
        let fixture = GitFixture::new("scratch-guard-unregistered");
        let scope_root = provision_unregistered(&fixture, &unique_scope("scratch_guard_drop"));
        assert!(scope_root.is_dir(), "the scope exists while the test runs");
        assert_eq!(executor_scopes_of(&fixture.repo), vec![scope_root.clone()]);

        drop(fixture);
        assert!(
            !scope_root.exists(),
            "dropping the fixture must remove {}: a test that creates a directory removes it",
            scope_root.display()
        );
    }

    #[test]
    fn a_fixture_removes_its_executor_scope_when_the_test_panics() {
        // A cleanup that only runs on success leaks exactly when a test fails.
        let scope = unique_scope("scratch_guard_panic");
        let expected = ScopeGuard::for_repository(&scope);
        let scope_root = expected.path().expect("scope path").to_path_buf();
        let outcome = std::panic::catch_unwind(|| {
            let fixture = GitFixture::new("scratch-guard-panic");
            provision_unregistered(&fixture, &scope);
            panic!("the test body fails after provisioning");
        });
        assert!(outcome.is_err(), "the body panicked");
        assert!(!scope_root.exists(), "unwinding removed the scope");
    }

    #[test]
    fn a_scope_guard_removes_the_scope_it_names() {
        let guard = ScopeGuard::for_repository(&unique_scope("owner/scratch-guard"));
        let scope_root = guard.path().expect("scope path").to_path_buf();
        fs::create_dir_all(scope_root.join("issue-42")).expect("create scope");
        drop(guard);
        assert!(!scope_root.exists(), "the guard removed its scope");
    }

    #[test]
    fn only_paths_below_the_executor_root_are_scopes() {
        let root = Path::new("/tmp/autospec-executor");
        assert_eq!(
            scope_root_of(root, Path::new("/tmp/autospec-executor/scope-a/issue-42")),
            Some(PathBuf::from("/tmp/autospec-executor/scope-a"))
        );
        assert_eq!(scope_root_of(root, Path::new("/home/user/repo")), None);
        assert_eq!(scope_root_of(root, root), None);
    }
}
