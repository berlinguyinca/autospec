//! The final quality gate gets its clippy command from the repository's CI (#3753).
#![cfg(unix)]

use std::fs;
use std::path::Path;
use std::process::Command;

#[test]
fn the_quality_gate_denies_warnings_only_where_ci_does() {
    let repo = std::env::temp_dir().join(format!("autospec-ci-clippy-{}", std::process::id()));
    let _ = fs::remove_dir_all(&repo);
    fs::create_dir_all(repo.join(".github/workflows")).expect("fixture");
    fs::write(repo.join("Cargo.toml"), "").expect("manifest");
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/discover-quality-commands.sh")
        .canonicalize()
        .expect("script");
    let discover = |binary: &str| {
        let output = Command::new("bash")
            .arg(&script)
            .arg("--repo-root")
            .arg(&repo)
            .env("AUTOSPEC_BIN", binary)
            .env_remove("AUTOSPEC_FINAL_QUALITY_COMMAND")
            .output()
            .expect("script runs");
        assert!(output.status.success(), "{output:?}");
        String::from_utf8_lossy(&output.stdout).into_owned()
    };
    let (strict, lenient) = (
        "Cargo.toml\tcargo clippy --workspace --all-targets -- -D warnings\n",
        "Cargo.toml\tcargo clippy --workspace --all-targets\n",
    );
    let autospec = env!("CARGO_BIN_EXE_autospec");

    assert_eq!(discover(autospec), strict, "no CI");
    let workflow = repo.join(".github/workflows/ci.yml");
    fs::write(&workflow, "- run: cargo clippy\n").expect("workflow");
    assert_eq!(discover(autospec), lenient, "CI accepts warnings");
    assert_eq!(discover("/nonexistent"), strict, "autospec is missing");
    fs::write(&workflow, "- run: cargo clippy -- -D warnings\n").expect("workflow");
    assert_eq!(discover(autospec), strict, "CI denies warnings");
    let _ = fs::remove_dir_all(&repo);
}
