//! A hermetic copy of the installer, for tests that must run `install.sh` for
//! real (issues #4615, #4616).
//!
//! `install.sh` resolves everything from the directory it lives in, so a copy
//! of it beside copies of the trees it reads is a complete, independent
//! "repository". The one step replaced is `scripts/autospec-runtime-install.sh`,
//! which would otherwise spend minutes on a release build that no installer
//! test here is about. `HOME` is a fresh directory, so nothing reaches the
//! machine running the test.

#![allow(dead_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Trees `install.sh` reads from its own directory.
const COPIED_TREES: &[&str] = &["templates", "scripts", "config", "schemas"];
/// One real skill is enough to exercise every per-harness install path;
/// `autospec-run` is here for the runtime scripts the root installer ships
/// from it.
const COPIED_SKILLS: &[&str] = &["autospec", "autospec-shared", "autospec-run"];
/// Commands the installer requires but that a build host may lack. The stubs
/// go LAST on `PATH`, so a real one always wins.
const STUBBED_TOOLS: &[&str] = &[
    "gh",
    "npm",
    "gitleaks",
    "semgrep",
    "trivy",
    "license-checker",
];
/// Variables that would redirect an install root out of the sandbox `HOME`.
const REDIRECTS: &[&str] = &[
    "CLAUDE_CONFIG_DIR",
    "CODEX_HOME",
    "OPENCODE_CONFIG_DIR",
    "PI_SKILLS_DIR",
    "AUTOSPEC_SCRIPTS_DIR",
    "AUTOSPEC_SCHEMAS_DIR",
];

pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

pub struct InstallSandbox {
    root: PathBuf,
}

impl InstallSandbox {
    pub fn new(tag: &str) -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "autospec-install-sandbox-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&root);
        let sandbox = InstallSandbox { root };
        let source = repo_root();
        fs::create_dir_all(sandbox.repo().join("skills")).unwrap();
        fs::create_dir_all(sandbox.home()).unwrap();
        fs::copy(source.join("install.sh"), sandbox.repo().join("install.sh")).unwrap();
        for tree in COPIED_TREES {
            copy_tree(&source.join(tree), &sandbox.repo().join(tree));
        }
        for skill in COPIED_SKILLS {
            copy_tree(
                &source.join("skills").join(skill),
                &sandbox.repo().join("skills").join(skill),
            );
        }
        write_executable(
            &sandbox.repo().join("scripts/autospec-runtime-install.sh"),
            "#!/bin/sh\necho stub-runtime\n",
        );
        for tool in STUBBED_TOOLS {
            write_executable(
                &sandbox.root.join("stub-bin").join(tool),
                "#!/bin/sh\nexit 0\n",
            );
        }
        // FIRST on `PATH`: the installer probes the real Codex sandbox, which
        // cannot start inside an unprivileged CI container.
        write_executable(&sandbox.root.join("first-bin/codex"), "#!/bin/sh\nexit 0\n");
        sandbox
    }

    /// The independent copy of the repository the installer runs from.
    pub fn repo(&self) -> PathBuf {
        self.root.join("repo")
    }

    pub fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    /// `bash <script> <args>` with the sandbox environment: the fresh `HOME`,
    /// no prompts, no network bootstrap, no redirected install roots.
    pub fn bash(&self, script: &Path, args: &[&str]) -> Output {
        let path = format!(
            "{}:{}:{}",
            self.root.join("first-bin").display(),
            std::env::var("PATH").unwrap_or_default(),
            self.root.join("stub-bin").display()
        );
        let mut command = Command::new("bash");
        command.arg(script).args(args).current_dir(self.repo());
        command
            .env("HOME", self.home())
            .env("PATH", path)
            .env("CI", "1");
        for name in [
            "AUTOSPEC_SKIP_RUNTIME_BINARY",
            "AUTOSPEC_SKIP_SYSTEM_TOOLS",
            "AUTOSPEC_SKIP_ECOSYSTEM_BOOTSTRAP",
            "AUTOSPEC_SKIP_SUPERPOWERS",
            "AUTOSPEC_NO_STAR_PROMPT",
            "AUTOSPEC_AUTO_YES",
        ] {
            command.env(name, "1");
        }
        for name in REDIRECTS {
            command.env_remove(name);
        }
        command.stdin(std::process::Stdio::null()).output().unwrap()
    }

    /// Runs the sandbox copy of `install.sh` for the `autospec` skill.
    pub fn install(&self, harness: &str) -> Output {
        self.bash(
            &self.repo().join("install.sh"),
            &["--skill", "autospec", "--harness", harness],
        )
    }
}

impl Drop for InstallSandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub fn describe(output: &Output) -> String {
    format!(
        "status: {}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// Every regular file under `dir`, recursively.
pub fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in fs::read_dir(&next).unwrap() {
            let path = entry.unwrap().path();
            let kind = fs::symlink_metadata(&path).unwrap().file_type();
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_file() {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

fn copy_tree(from: &Path, to: &Path) {
    for file in files_under(from) {
        let dest = to.join(file.strip_prefix(from).unwrap());
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        fs::copy(&file, &dest).unwrap();
    }
}

fn write_executable(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}
