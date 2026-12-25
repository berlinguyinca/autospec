//! `autospec lint ci-clippy`: print the clippy command that matches the repository's CI
//! (#3753), for the gates that are shell or prose.

use std::path::PathBuf;

use autospec_core::ci_clippy::clippy_command;

use super::CommandFailure;

const HELP: &str = "autospec lint ci-clippy\n\nPrint the clippy command whose lint level matches the repository's CI.\n\nUSAGE:\n    autospec lint ci-clippy [--repo-root <DIR>]\n\nWithout a clippy run in CI that can be read, warnings are denied.";

pub(super) fn run(args: &[String]) -> Result<(), CommandFailure> {
    let root = match args {
        [] => PathBuf::from("."),
        [flag, root] if flag == "--repo-root" => PathBuf::from(root),
        [flag] if flag == "--help" || flag == "-h" => {
            println!("{HELP}");
            return Ok(());
        }
        _ => {
            return Err(CommandFailure::diagnostic(
                "autospec lint ci-clippy accepts only --repo-root <DIR>",
            ))
        }
    };
    if !root.is_dir() {
        return Err(CommandFailure::diagnostic(format!(
            "autospec lint ci-clippy: no such directory: {}",
            root.display()
        )));
    }
    println!(
        "{}",
        clippy_command(&root, "cargo clippy --workspace --all-targets")
    );
    Ok(())
}
