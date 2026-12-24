//! Every harness `install.sh` accepts gets its skill-block markers expanded
//! (issue #4615).
//!
//! The D2 block-expansion pass named three harnesses. `pi` was added to the
//! `--harness` validator afterwards and got no branch, so a pi install kept the
//! literal `<!-- autospec-block:startup-self-update ... -->` marker: the one
//! block that makes the suite refresh itself was never installed there, and pi
//! stopped self-updating with nothing reporting it.
//!
//! This runs the real installer against a hermetic copy of the repository and
//! reads what it installed, so a harness added to the validator later is held
//! to the same result without anyone remembering a second list.

mod install_sandbox;

use install_sandbox::{describe, files_under, repo_root, InstallSandbox};
use std::fs;
use std::path::PathBuf;

const MARKER: &str = "<!-- autospec-block:";
const SELF_UPDATE: &str = "autospec-startup-self-update.sh";

/// The harness names the `--harness` validator accepts, minus `all`, read from
/// the one `case` arm that lists them.
fn accepted_harnesses() -> Vec<String> {
    let text = fs::read_to_string(repo_root().join("install.sh")).unwrap();
    let arm = text
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("all|") && line.ends_with(") ;;"))
        .expect("install.sh no longer has an `all|...) ;;` --harness validator arm");
    arm.trim_end_matches(") ;;")
        .split('|')
        .filter(|name| *name != "all")
        .map(str::to_string)
        .collect()
}

/// Installed skill bodies: every file under the sandbox `HOME` outside
/// `.autospec`, whose scripts and templates mention the marker legitimately.
fn installed_skill_bodies(sandbox: &InstallSandbox) -> Vec<(PathBuf, String)> {
    let home = sandbox.home();
    files_under(&home)
        .into_iter()
        .filter(|path| !path.strip_prefix(&home).unwrap().starts_with(".autospec"))
        .filter(|path| path.extension().is_some_and(|ext| ext == "md"))
        .map(|path| {
            let text = fs::read_to_string(&path).unwrap();
            (path, text)
        })
        .collect()
}

#[test]
fn the_validator_still_names_the_harnesses_this_test_is_about() {
    // A scan that silently finds nothing would pass forever.
    let harnesses = accepted_harnesses();
    assert!(harnesses.len() >= 4, "harness list shrank to {harnesses:?}");
    assert!(harnesses.iter().any(|name| name == "pi"), "{harnesses:?}");
}

#[test]
fn an_install_for_every_harness_leaves_no_unexpanded_block_marker() {
    let sandbox = InstallSandbox::new("all-harnesses");
    let output = sandbox.install("all");
    assert!(output.status.success(), "{}", describe(&output));

    let bodies = installed_skill_bodies(&sandbox);
    let unexpanded: Vec<_> = bodies
        .iter()
        .filter(|(_, text)| text.contains(MARKER))
        .map(|(path, _)| path)
        .collect();
    assert!(
        unexpanded.is_empty(),
        "installed with a literal block marker: {unexpanded:?}"
    );

    // One self-updating copy per accepted harness at the least; codex installs two.
    let updating = bodies
        .iter()
        .filter(|(_, text)| text.contains(SELF_UPDATE))
        .count();
    let harnesses = accepted_harnesses();
    assert!(
        updating >= harnesses.len(),
        "{updating} installed copies invoke {SELF_UPDATE}, for harnesses {harnesses:?}"
    );
}

#[test]
fn a_pi_only_install_expands_the_self_update_block() {
    let sandbox = InstallSandbox::new("pi");
    let output = sandbox.install("pi");
    assert!(output.status.success(), "{}", describe(&output));

    let installed = sandbox.home().join(".agents/skills/autospec/SKILL.md");
    let text = fs::read_to_string(&installed)
        .unwrap_or_else(|error| panic!("{}: {error}\n{}", installed.display(), describe(&output)));
    assert!(
        !text.contains(MARKER),
        "{} kept a literal block marker",
        installed.display()
    );
    assert!(
        text.contains(SELF_UPDATE),
        "{} never invokes {SELF_UPDATE}",
        installed.display()
    );
}
