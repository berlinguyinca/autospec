//! Names a check command that does not finish.
//!
//! `validate` prints its report only when every check is done, so a command that
//! never returns used to leave nothing in a CI log. Every [`INTERVAL`] a command
//! is still running, one line names it on stderr with the processes it started
//! and their states: `T` was stopped, `S` waits, and a command listed as exited
//! while the wait goes on means a descendant still holds its output pipe.

use std::process::{Child, Output};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::{Duration, Instant};

const INTERVAL: Duration = Duration::from_secs(300);

/// Waits for `child` like `Child::wait_with_output`, reporting while it runs.
pub(super) fn wait_with_output(child: Child, id: &str, command: &str) -> std::io::Result<Output> {
    wait_reporting(child, INTERVAL, |pid, elapsed| {
        eprintln!(
            // autospec:allow-output -- a hung check never reaches the report
            "autospec validate: {id} still running after {}s: {command}; {}",
            elapsed.as_secs(),
            describe_processes(pid)
        );
    })
}

fn wait_reporting(
    child: Child,
    interval: Duration,
    report: impl Fn(u32, Duration) + Send,
) -> std::io::Result<Output> {
    let pid = child.id();
    let started = Instant::now();
    std::thread::scope(|scope| {
        let (done, waiting) = channel::<()>();
        scope.spawn(move || {
            while waiting.recv_timeout(interval) == Err(RecvTimeoutError::Timeout) {
                report(pid, started.elapsed());
            }
        });
        let output = child.wait_with_output();
        drop(done);
        output
    })
}

/// The processes in the session `leader` started, from `/proc`.
fn describe_processes(leader: u32) -> String {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return "process states unavailable".to_string();
    };
    let mut found = entries
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
        .filter_map(|pid| {
            let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
            // comm may contain spaces and parentheses; the fields follow the last one.
            let (head, tail) = stat.rsplit_once(") ")?;
            let fields = tail.split(' ').collect::<Vec<_>>();
            (fields.get(3)?.parse::<u32>().ok()? == leader).then(|| {
                let args = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
                let args = String::from_utf8_lossy(&args).replace(['\0', '\n'], " ");
                let shown = match args.trim() {
                    "" => head.split_once('(').map_or("?", |(_, comm)| comm),
                    args => args,
                };
                let shown = shown.chars().take(120).collect::<String>();
                (pid, format!("{pid} {} {shown}", fields[0]))
            })
        })
        .collect::<Vec<_>>();
    found.sort();
    if found.is_empty() {
        return "no process left in its session".to_string();
    }
    let lines = found.into_iter().map(|(_, line)| line).collect::<Vec<_>>();
    format!("processes: {}", lines.join(" | "))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::sync::Mutex;

    #[test]
    fn a_command_that_keeps_running_is_reported_with_its_processes() {
        let mut command = Command::new("sleep");
        command.arg("0.5").stdout(Stdio::piped());
        // SAFETY: setsid is async-signal-safe and touches only the forked child.
        unsafe {
            command.pre_exec(|| match nix::libc::setsid() {
                -1 => Err(std::io::Error::last_os_error()),
                _ => Ok(()),
            })
        };
        let seen = Mutex::new(Vec::new());
        let output = wait_reporting(
            command.spawn().unwrap(),
            Duration::from_millis(100),
            |pid, _| seen.lock().unwrap().push((pid, describe_processes(pid))),
        )
        .unwrap();
        assert!(output.status.success());
        let seen = seen.into_inner().unwrap();
        let (pid, line) = seen.first().expect("a report while it ran");
        assert_eq!(line, &format!("processes: {pid} S sleep 0.5"));
    }

    #[test]
    fn a_command_that_finishes_in_time_is_not_reported() {
        let child = Command::new("true").spawn().unwrap();
        wait_reporting(child, Duration::from_secs(60), |_, _| {
            panic!("reported a finished command")
        })
        .unwrap();
    }
}
