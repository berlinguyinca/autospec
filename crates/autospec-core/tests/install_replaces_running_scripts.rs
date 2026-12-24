//! An install never rewrites a script a shell may still be interpreting
//! (issue #4616).
//!
//! The startup self-update preflight runs from its installed path and then
//! runs the installer, which copied a new version over that very file. `cp`
//! rewrites the existing inode, and bash reads a script incrementally: after
//! the installer returned, the preflight resumed at its old byte offset in the
//! new bytes. It died on a syntax error in a line it never contained -- or
//! simply ran off the end and exited 0 -- and never published
//! `installed-version`, so every later trigger re-ran the whole install.
//!
//! The installer now publishes each script by rename. The old inode stays
//! intact for whoever holds it open and the path gets a new one.

mod install_sandbox;

use install_sandbox::{describe, InstallSandbox};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// One installed script per copy step that lands in the scripts directory,
/// relative to `~/.autospec`.
const INSTALLED_SCRIPTS: &[&str] = &[
    // copy_repo_scripts -- the preflight itself
    "scripts/autospec-startup-self-update.sh",
    // copy_shared_scripts
    "scripts/auto-init-memory.sh",
    // copy_runtime_subdirs: runtime libs, then explore-research
    "scripts/lib/autospec-loop.sh",
    "scripts/explore-research/codebase-signals.sh",
    // copy_runtime_skill_scripts: per-skill manifest, then the shared mirror
    "scripts/autospec-run-status.sh",
    "skills/autospec-shared/scripts/auto-init-memory.sh",
];

fn installed(sandbox: &InstallSandbox, relative: &str) -> PathBuf {
    sandbox.home().join(".autospec").join(relative)
}

fn inode(path: &Path) -> u64 {
    fs::metadata(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        .ino()
}

#[test]
fn a_reinstall_gives_every_installed_script_a_new_inode() {
    let sandbox = InstallSandbox::new("inode");
    let first = sandbox.install("pi");
    assert!(first.status.success(), "{}", describe(&first));
    let before: Vec<u64> = INSTALLED_SCRIPTS
        .iter()
        .map(|script| inode(&installed(&sandbox, script)))
        .collect();

    let second = sandbox.install("pi");
    assert!(second.status.success(), "{}", describe(&second));

    let rewritten_in_place: Vec<&str> = INSTALLED_SCRIPTS
        .iter()
        .zip(&before)
        .filter(|(script, old)| inode(&installed(&sandbox, script)) == **old)
        .map(|(script, _)| *script)
        .collect();
    assert!(
        rewritten_in_place.is_empty(),
        "rewritten in place rather than replaced by rename: {rewritten_in_place:?}"
    );
    for script in INSTALLED_SCRIPTS {
        let mode = fs::metadata(installed(&sandbox, script)).unwrap().mode();
        assert_ne!(mode & 0o111, 0, "{script} lost its executable bit");
    }
}

#[test]
fn a_script_that_runs_the_installer_over_itself_still_reaches_its_last_line() {
    let sandbox = InstallSandbox::new("self-replace");
    // The victim sits where the installer publishes a shipped file, as the
    // preflight does. `memory-tags.yml` is used rather than a real script so
    // that when the defect is present the stale-offset shell is fed YAML, not
    // somebody's `rm`. The padding pushes the install command past bash's
    // 8 KiB read buffer, the shape reported in the issue.
    let victim = installed(&sandbox, "scripts/memory-tags.yml");
    let published = sandbox.home().join("published");
    let padding = "# padding so the script outgrows one read buffer\n".repeat(200);
    let body = format!(
        "#!/usr/bin/env bash\n{padding}bash \"$1\" --skill autospec --harness pi >/dev/null 2>&1\n\
         rc=$?\nforked=$(echo forked)\nprintf '%s rc=%s\\n' \"$forked\" \"$rc\" > \"$2\"\n"
    );
    assert!(body.len() > 8192);
    fs::create_dir_all(victim.parent().unwrap()).unwrap();
    fs::write(&victim, body).unwrap();

    let installer = sandbox.repo().join("install.sh");
    let output = sandbox.bash(
        &victim,
        &[installer.to_str().unwrap(), published.to_str().unwrap()],
    );

    let shipped = fs::read_to_string(sandbox.repo().join("scripts/memory-tags.yml")).unwrap();
    assert_eq!(
        fs::read_to_string(&victim).unwrap(),
        shipped,
        "the installer did not replace the victim, so this test proved nothing\n{}",
        describe(&output)
    );
    let line = fs::read_to_string(&published).unwrap_or_else(|error| {
        panic!(
            "the script never reached its post-install lines ({error})\n{}",
            describe(&output)
        )
    });
    assert_eq!(line, "forked rc=0\n", "{}", describe(&output));
    assert!(output.status.success(), "{}", describe(&output));
}
