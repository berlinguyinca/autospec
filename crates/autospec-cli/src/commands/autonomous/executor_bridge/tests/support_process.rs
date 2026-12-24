//! Whether a process a test expects to be cleaned up is gone.

use std::fmt::Display;

/// True when `pid` has no process, or only an exited orphan some other process
/// has yet to reap.
///
/// Cleanup kills orphans but cannot reap them; init does, at its own pace, and
/// until then `/proc/<pid>` exists with state `Z`. A test that asks for the
/// entry to be gone fails whenever init is slower. An exited child of this very
/// process is different: reaping it is the job of the code under test, so it
/// still counts as left behind.
#[cfg(target_os = "linux")]
pub(super) fn process_is_gone(pid: impl Display) -> bool {
    let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return true;
    };
    // State and parent follow the command name, which may itself contain ") ".
    let fields = stat.rsplit_once(") ").map_or("", |(_, fields)| fields);
    let mut fields = fields.split(' ');
    let exited = matches!(fields.next(), Some("Z" | "X"));
    exited && fields.next() != Some(std::process::id().to_string().as_str())
}

#[cfg(not(target_os = "linux"))]
pub(super) fn process_is_gone(pid: impl Display) -> bool {
    super::super::observe_process_birth(pid.to_string().parse().expect("pid"))
        .expect("observe process")
        .is_none()
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::process_is_gone;
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};
    use std::time::Duration;

    fn exited(pid: u32) -> bool {
        std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| s.contains(") Z "))
    }

    #[test]
    fn an_unreaped_child_of_this_process_is_not_gone() {
        let mut child = Command::new("true").spawn().expect("child");
        while !exited(child.id()) {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(!process_is_gone(child.id()));
        child.wait().expect("reap");
        assert!(process_is_gone(child.id()));
    }

    #[test]
    fn a_process_another_parent_has_not_reaped_is_gone_once_it_exits() {
        // The shell becomes a sleep, which never reaps the child it inherits.
        let mut parent = Command::new("sh")
            .args(["-c", "sleep 2 & echo $!; exec sleep 30"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("parent");
        let mut line = String::new();
        BufReader::new(parent.stdout.take().expect("stdout"))
            .read_line(&mut line)
            .expect("grandchild pid");
        let grandchild: u32 = line.trim().parse().expect("pid");
        assert!(!process_is_gone(grandchild));
        while !exited(grandchild) {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(process_is_gone(grandchild));
        parent.kill().expect("kill parent");
        parent.wait().expect("reap parent");
    }
}
