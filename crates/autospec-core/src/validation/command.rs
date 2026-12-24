use std::cell::Cell;
use std::ffi::{OsStr, OsString};
use std::io::Write;
#[cfg(unix)]
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Instant;

use super::results::{output_digest, CheckResult};
use super::stall_report;

thread_local! {
    static FAST_VALIDATION_MODE: Cell<bool> = const { Cell::new(false) };
}

/// Restores the validation execution mode when an external batch finishes.
pub(crate) struct FastValidationModeGuard {
    previous: bool,
}

pub(crate) fn enter_fast_validation_mode(fast: bool) -> FastValidationModeGuard {
    let previous = FAST_VALIDATION_MODE.with(|mode| mode.replace(fast));
    FastValidationModeGuard { previous }
}

impl Drop for FastValidationModeGuard {
    fn drop(&mut self) {
        FAST_VALIDATION_MODE.with(|mode| mode.set(self.previous));
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCommand {
    program: PathBuf,
    args: Vec<OsString>,
    environment: Vec<(OsString, OsString)>,
    removed_environment: Vec<OsString>,
}

pub(crate) struct CapturedCheckResult {
    pub result: CheckResult,
    pub stdout: Vec<u8>,
}

impl ToolCommand {
    pub fn new<P, I, A>(program: P, args: I) -> Result<Self, String>
    where
        P: Into<PathBuf>,
        I: IntoIterator<Item = A>,
        A: Into<OsString>,
    {
        let program = program.into();
        let args = args.into_iter().map(Into::into).collect::<Vec<_>>();

        if program.as_os_str().is_empty() {
            return Err("validation tool command program must not be empty".to_string());
        }
        if is_launcher_executable(&program) {
            return Err("validation tool commands must not use launcher executables".to_string());
        }
        if invokes_shell_command_string(&program, &args) {
            return Err(
                "validation tool commands must not execute shell command strings".to_string(),
            );
        }

        Ok(Self {
            program,
            args,
            environment: Vec::new(),
            removed_environment: Vec::new(),
        })
    }

    pub fn with_env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        let key = key.into();
        self.removed_environment.retain(|removed| removed != &key);
        self.environment.push((key, value.into()));
        self
    }

    pub fn with_isolated_pytest(self, pythonpath: impl Into<OsString>) -> Self {
        self.with_env("PYTHONPATH", pythonpath)
            .with_env("PYTHONDONTWRITEBYTECODE", "1")
            .with_env("PYTEST_DISABLE_PLUGIN_AUTOLOAD", "1")
    }

    pub fn without_env(mut self, key: impl Into<OsString>) -> Self {
        let key = key.into();
        self.environment
            .retain(|(configured, _)| configured != &key);
        self.removed_environment.push(key);
        self
    }

    /// The environment overrides this command will apply, so a caller that must *prove*
    /// an override is present can assert on it without spawning the process.
    pub fn environment(&self) -> &[(OsString, OsString)] {
        &self.environment
    }

    pub fn program(&self) -> &Path {
        &self.program
    }

    pub fn args(&self) -> &[OsString] {
        &self.args
    }

    pub fn working_directory(&self) -> PathBuf {
        repository_root()
    }

    pub fn working_directory_for(&self, root: &Path) -> PathBuf {
        root.to_path_buf()
    }

    pub fn execute(&self, id: impl Into<String>, required: bool) -> CheckResult {
        self.execute_in(id, required, &self.working_directory())
    }

    pub fn execute_in(&self, id: impl Into<String>, required: bool, root: &Path) -> CheckResult {
        self.execute_in_capturing(id, required, root).result
    }

    pub(crate) fn execute_in_capturing(
        &self,
        id: impl Into<String>,
        required: bool,
        root: &Path,
    ) -> CapturedCheckResult {
        let id = id.into();
        if should_skip_bats_in_fast_mode(&self.program) {
            return skipped_result(id, required);
        }
        let started = Instant::now();
        let mut command = Command::new(&self.program);
        command
            .args(&self.args)
            .envs(self.environment.iter().map(|(key, value)| (key, value)));
        for key in &self.removed_environment {
            command.env_remove(key);
        }
        apply_process_group_isolation(&mut command);
        let output = command
            .current_dir(self.working_directory_for(root))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let output = match output {
            Ok(child) => {
                let _group_guard = register_live_group(child.id());
                stall_report::wait_with_output(child, &id, &self.display())
            }
            Err(error) => Err(error),
        };

        captured_result(id, required, &self.program, started, output)
    }

    pub(crate) fn execute_in_with_stdin_capturing(
        &self,
        id: impl Into<String>,
        required: bool,
        root: &Path,
        stdin_bytes: &[u8],
    ) -> CapturedCheckResult {
        let id = id.into();
        if should_skip_bats_in_fast_mode(&self.program) {
            return skipped_result(id, required);
        }
        let started = Instant::now();
        let mut command = Command::new(&self.program);
        command
            .args(&self.args)
            .envs(self.environment.iter().map(|(key, value)| (key, value)));
        for key in &self.removed_environment {
            command.env_remove(key);
        }
        apply_process_group_isolation(&mut command);
        command
            .current_dir(self.working_directory_for(root))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let output = match command.spawn() {
            Ok(mut child) => {
                let _group_guard = register_live_group(child.id());
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = stdin.write_all(stdin_bytes);
                }
                stall_report::wait_with_output(child, &id, &self.display())
            }
            Err(error) => Err(error),
        };

        captured_result(id, required, &self.program, started, output)
    }
}

impl ToolCommand {
    /// The program and its arguments, for a person reading a log.
    fn display(&self) -> String {
        std::iter::once(self.program.as_os_str())
            .chain(self.args.iter().map(OsString::as_os_str))
            .map(OsStr::to_string_lossy)
            .collect::<Vec<_>>()
            .join(" ")
    }
}

fn should_skip_bats_in_fast_mode(program: &Path) -> bool {
    FAST_VALIDATION_MODE.with(Cell::get)
        && program.file_name().and_then(OsStr::to_str) == Some("bats")
}

/// Puts the child in its own session, and so its own process group, so an
/// interrupt to `validate` never lands on the fixture tree and the interrupt
/// guard can kill every live fixture group (#2568). No-op on platforms without
/// process groups.
///
/// A group alone is not enough: the child would stay a background job of the
/// caller's terminal, and the kernel stops a background job that touches it
/// (SIGTTIN/SIGTTOU). `tests/install/test_star_prompt.sh` does, so `validate`
/// hung without output. A new session has no controlling terminal.
fn apply_process_group_isolation(command: &mut Command) {
    // SAFETY: `pre_exec` runs in the forked child between `fork()` and
    // `exec()`; `setsid()` is async-signal-safe and affects only the calling
    // process, which is never a group leader right after `fork()`.
    // No allocation, no locks, no shared state.
    #[cfg(unix)]
    unsafe {
        command.pre_exec(|| {
            // Raw libc on purpose: the pre_exec closure runs in the forked
            // child before exec, where it must stay allocation-free
            // (async-signal-safe).
            if nix::libc::setsid() != -1 {
                Ok(())
            } else {
                Err(std::io::Error::last_os_error())
            }
        })
    };
}

/// Registers the child's process group (pid == pgid after `setsid()`) so
/// the interrupt guard can terminate it. The returned guard clears the
/// registration when the wait completes.
#[cfg(unix)]
fn register_live_group(child_pid: u32) -> Option<super::interrupt_guard::GroupGuard> {
    super::interrupt_guard::register_group(child_pid as i32)
}

#[cfg(not(unix))]
fn register_live_group(_child_pid: u32) -> Option<()> {
    None
}

fn skipped_result(id: String, required: bool) -> CapturedCheckResult {
    // A skipped check used to be recorded as exit code 0 — indistinguishable from a suite
    // that ran and passed. Fast mode makes validation quicker; it does not make Bats
    // coverage green (#3535).
    CapturedCheckResult {
        result: CheckResult::unmeasured(
            id,
            required,
            "bats suites are skipped in fast validation mode, so nothing was measured",
        ),
        stdout: Vec::new(),
    }
}

fn captured_result(
    id: String,
    required: bool,
    program: &Path,
    started: Instant,
    output: std::io::Result<Output>,
) -> CapturedCheckResult {
    let elapsed_ms = started.elapsed().as_millis();

    match output {
        Ok(output) => {
            let stdout = output.stdout;
            let stderr = output.stderr;
            // Keep a readable snippet of why an external check failed. Previously only
            // the byte COUNTS survived, so `validate` could name a failing check and
            // never its reason -- which is how seven required checks stayed red on main
            // with nobody able to see what to fix (#3734). stderr first, falling back to
            // stdout, since not every tool writes diagnostics to stderr.
            let failure = if output.status.code() == Some(0) {
                None
            } else {
                let text = if stderr.iter().any(|b| !b.is_ascii_whitespace()) {
                    String::from_utf8_lossy(&stderr)
                } else {
                    String::from_utf8_lossy(&stdout)
                };
                let trimmed: String = text
                    .lines()
                    .filter(|line| !line.trim().is_empty())
                    .take(6)
                    .collect::<Vec<_>>()
                    .join(" | ");
                if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.chars().take(400).collect::<String>())
                }
            };
            CapturedCheckResult {
                result: CheckResult {
                    id,
                    required,
                    exit_code: output.status.code(),
                    elapsed_ms,
                    spawn_count: 1,
                    stdout_bytes: stdout.len(),
                    stderr_bytes: stderr.len(),
                    output_digest: output_digest(&stdout, &stderr),
                    unmeasured: None,
                    failure,
                },
                stdout,
            }
        }
        // The process never produced an exit status, so there is nothing to report about
        // it. Naming the program matters: the historical failure was a report that said
        // "0 problems" when the tool it was measuring with had never been installed.
        Err(error) => CapturedCheckResult {
            result: CheckResult::unmeasured(
                id,
                required,
                format!(
                    "{} did not run ({error}), so nothing was measured",
                    program.display()
                ),
            ),
            stdout: Vec::new(),
        },
    }
}

fn invokes_shell_command_string(program: &Path, args: &[OsString]) -> bool {
    is_shell_interpreter(program)
        && args
            .iter()
            .filter_map(|argument| argument.to_str())
            .any(is_shell_command_argument)
}

fn is_shell_interpreter(program: &Path) -> bool {
    matches!(
        program.file_name().and_then(OsStr::to_str),
        Some("ash" | "bash" | "csh" | "dash" | "fish" | "ksh" | "sh" | "tcsh" | "zsh")
    )
}

fn is_launcher_executable(program: &Path) -> bool {
    program.file_name().and_then(OsStr::to_str) == Some("env")
}

fn is_shell_command_argument(argument: &str) -> bool {
    argument == "-c"
        || argument == "--command"
        || argument.starts_with("--command=")
        || (argument.starts_with('-') && !argument.starts_with("--") && argument[1..].contains('c'))
}

fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("autospec-core manifest is two directories below the repository root")
        .to_path_buf()
}

/// A Bats invocation with the refine lens pinned to the offline path.
///
/// `scripts/refine-prompt.sh` resolves its lens mode to `auto` by default, and `auto` is
/// LLM-*first*: it dispatches the model each round and only falls back to the template
/// lens when no dispatcher is reachable. With `claude` on PATH — which is the normal
/// state on a developer machine and on any host running autospec — a generic fixture
/// therefore spawned a real, billable model process, and `autospec validate` spent most
/// of an hour waiting on them (#2568).
///
/// Pinning `deterministic` here cannot disable the tests that genuinely exercise the LLM
/// path: `_resolve_lens_mode` gives `--lens-mode` precedence over this environment
/// variable, so a suite that passes the flag still gets the LLM lens.
///
/// Every Bats command validate runs goes through this function. That is the point — the
/// bug was one unset variable across ten construction sites, and a single site missed on
/// the next edit reintroduces it silently, as a slow run rather than a failure.
pub(crate) fn bats_command(suite: &str) -> ToolCommand {
    ToolCommand::new("bats", [suite])
        .expect("Bats validation has a static suite path")
        .with_env("AUTOSPEC_REFINE_LENS_MODE", "deterministic")
}

pub(crate) fn security_artifact_commands() -> Vec<ToolCommand> {
    vec![
        ToolCommand::new(
            "python3",
            ["scripts/validate-security-artifact.py", "--help"],
        )
        .expect("security artifact validator help uses direct arguments"),
        ToolCommand::new(
            "python3",
            [
                "scripts/validate-security-artifact.py",
                "tests/fixtures/security-artifact/valid.yml",
            ],
        )
        .expect("security artifact fixture validation uses direct arguments"),
        bats_command("tests/security-artifact-validator.bats"),
        bats_command("tests/unit/test_security_profile_skill_contract.bats"),
        bats_command("tests/unit/test_autospec_run_security_prerequisites.bats"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    /// A process group alone leaves the caller's controlling terminal attached:
    /// the check is then a background job of it, and the kernel stops the check
    /// at its first terminal access. `validate` waits on it forever.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_check_runs_in_its_own_session_without_a_terminal() {
        let captured = ToolCommand::new("cat", ["/proc/self/stat"])
            .unwrap()
            .execute_in_capturing("session", true, Path::new("/"));
        let stat = String::from_utf8(captured.stdout).unwrap();
        // pid (comm) state ppid pgrp session tty_nr
        let fields = stat.split_whitespace().collect::<Vec<_>>();
        assert_eq!(fields[4], fields[0], "own process group: {stat}");
        assert_eq!(fields[5], fields[0], "own session: {stat}");
        assert_eq!(fields[6], "0", "no controlling terminal: {stat}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_check_does_not_inherit_stdin() {
        let captured = ToolCommand::new("readlink", ["/proc/self/fd/0"])
            .unwrap()
            .execute_in_capturing("stdin", true, Path::new("/"));
        assert_eq!(
            String::from_utf8(captured.stdout).unwrap().trim(),
            "/dev/null"
        );
    }

    #[test]
    fn every_validate_bats_command_pins_the_lens_offline() {
        let command = bats_command("tests/refine/test_refine_path_security.bats");
        assert_eq!(command.program(), std::path::Path::new("bats"));
        assert_eq!(
            command.args(),
            [OsStr::new("tests/refine/test_refine_path_security.bats")]
        );
        let pinned = command
            .environment()
            .iter()
            .find(|(key, _)| key == OsStr::new("AUTOSPEC_REFINE_LENS_MODE"))
            .map(|(_, value)| value.clone());
        assert_eq!(
            pinned.as_deref(),
            Some(OsStr::new("deterministic")),
            "validate would dispatch a real model: refine-prompt.sh defaults to auto, \
             which is LLM-first whenever a dispatcher is on PATH"
        );
    }
}
