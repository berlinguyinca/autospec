//! The small `gh` script that sends commands to `autospec gh-rest`.

use std::io::Read;
use std::path::{Path, PathBuf};

use super::args::{Parsed, Spec};
use super::{fail, CommandFailure, Outcome};

const MARK: &str = "# autospec gh-rest launcher";
const INSTALL: Spec = Spec {
    values: &["dir"],
    switches: &[],
};

pub(super) fn is_launcher(path: &Path) -> bool {
    let mut start = Vec::new();
    let read = std::fs::File::open(path).and_then(|file| file.take(200).read_to_end(&mut start));
    read.is_ok() && String::from_utf8_lossy(&start).contains(MARK)
}

/// The stable link of an installed suite, so the launcher survives updates; else this binary.
fn program() -> Outcome<PathBuf> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let installed = home.join(".autospec/bin/autospec");
    if installed.is_file() {
        return Ok(installed);
    }
    std::env::current_exe()
        .map_err(|error| CommandFailure::status(format!("cannot find this program: {error}"), 1))
}

pub(super) fn install(args: &[String]) -> Outcome {
    let parsed = Parsed::parse(args, &INSTALL)?;
    let Some(dir) = parsed.value("dir").map(PathBuf::from) else {
        return fail("usage: autospec gh-rest install --dir DIR");
    };
    let target = dir.join("gh");
    if target.symlink_metadata().is_ok() && !is_launcher(&target) {
        return fail(format!(
            "{} is another program; choose another --dir",
            target.display()
        ));
    }
    let program = program()?.display().to_string().replace('\'', r"'\''");
    let script = format!("#!/bin/sh\n{MARK}\nexec '{program}' gh-rest \"$@\"\n");
    write(&dir, &target, &script).map_err(|error| {
        CommandFailure::status(format!("cannot write {}: {error}", target.display()), 1)
    })?;
    say!("installed {}", target.display());
    Ok(())
}

fn write(dir: &Path, target: &Path, script: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    // Publish by rename: another process may be starting the old launcher right now.
    let staged = dir.join(format!(".gh-rest-{}", std::process::id()));
    std::fs::write(&staged, script)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))?;
    }
    std::fs::rename(&staged, target)
}
