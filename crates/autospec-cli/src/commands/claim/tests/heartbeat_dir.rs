// claim tests: the guarded AUTOSPEC_HEARTBEAT_DIR override.

use std::ffi::OsString;
use std::path::Path;
use std::sync::MutexGuard;

/// `AUTOSPEC_HEARTBEAT_DIR` pointed at a fixture until dropped, under the lock.
pub(super) struct HeartbeatDir<'lock> {
    previous: Option<OsString>,
    _lock: &'lock MutexGuard<'static, ()>,
}

impl<'lock> HeartbeatDir<'lock> {
    pub(super) fn set(lock: &'lock MutexGuard<'static, ()>, root: &Path) -> Self {
        let previous = std::env::var_os("AUTOSPEC_HEARTBEAT_DIR");
        // SAFETY: the borrowed guard proves the environment lock is held, and std guards its reads.
        unsafe { std::env::set_var("AUTOSPEC_HEARTBEAT_DIR", root) };
        let _lock = lock;
        Self { previous, _lock }
    }
}

impl Drop for HeartbeatDir<'_> {
    fn drop(&mut self) {
        match self.previous.take() {
            // SAFETY: the guard is borrowed for as long as this value lives.
            Some(value) => unsafe { std::env::set_var("AUTOSPEC_HEARTBEAT_DIR", value) },
            // SAFETY: as above.
            None => unsafe { std::env::remove_var("AUTOSPEC_HEARTBEAT_DIR") },
        }
    }
}
