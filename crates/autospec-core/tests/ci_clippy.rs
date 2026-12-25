//! Gates enforce the clippy standard of the repository's CI, no more and no less (#3753).

use autospec_core::ci_clippy::{ci_lints, clippy_command};
use std::fs;
use std::path::{Path, PathBuf};

struct Repo(PathBuf);

impl Repo {
    fn new(name: &str, files: &[(&str, &str)]) -> Self {
        let root = std::env::temp_dir().join(format!("ci-clippy-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("fixture root");
        for (path, text) in files {
            let path = root.join(path);
            fs::create_dir_all(path.parent().expect("parent")).expect("fixture directory");
            fs::write(path, text).expect("fixture file");
        }
        Self(root)
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const WORKFLOW: &str = ".github/workflows/ci.yml";

#[test]
fn a_workflow_decides_whether_warnings_are_denied() {
    for (name, workflow, lints) in [
        (
            "lenient",
            "- run: cargo clippy --workspace --all-targets\n",
            Some(""),
        ),
        (
            "strict",
            "- run: cargo clippy -- -D warnings\n",
            Some("-D warnings"),
        ),
        (
            "quoted",
            "- 'cargo +nightly clippy --all -- -Dwarnings'\n",
            Some("-Dwarnings"),
        ),
        (
            "groups",
            "run: cargo clippy -- -D clippy::all -A clippy::x\n",
            Some("-D clippy::all -A clippy::x"),
        ),
        (
            "env",
            "env:\n  RUSTFLAGS: \"-D warnings\"\nsteps:\n- run: cargo clippy\n",
            Some("-D warnings"),
        ),
        (
            "inline-env",
            "- run: RUSTFLAGS=-Dwarnings cargo clippy\n",
            Some("-D warnings"),
        ),
        (
            "folded",
            "run: >\n  cargo clippy --all\n  -- -D warnings\n",
            Some("-D warnings"),
        ),
        (
            "continued",
            "run: |\n  cargo clippy \\\n    --all -- \\\n    -D warnings\n",
            Some("-D warnings"),
        ),
        (
            "chained",
            "run: cargo fmt && cargo clippy 2>&1 | tee log\n",
            Some(""),
        ),
        (
            "strictest",
            "- run: cargo clippy\n- run: cargo clippy -- -D warnings\n",
            Some("-D warnings"),
        ),
        (
            "comment",
            "# cargo clippy -- -D warnings\n- run: cargo clippy\n",
            Some(""),
        ),
        ("matrix", "- run: cargo clippy ${{ matrix.args }}\n", None),
        ("shell-text", "- run: cargo clippy -- $(cat lints)\n", None),
        ("absent", "- run: cargo test\n", None),
    ] {
        let repo = Repo::new(name, &[(WORKFLOW, workflow)]);
        assert_eq!(ci_lints(&repo.0).as_deref(), lints, "{name}");
    }
}

#[test]
fn the_scripts_and_makefile_ci_runs_are_read_and_no_others() {
    let repo = Repo::new(
        "scripts",
        &[
            (
                ".woodpecker.yml",
                "commands:\n  - 'bash ops/gates.sh lint'\n",
            ),
            (
                "ops/gates.sh",
                ". \"$HERE/rust.sh\"\necho 'cargo clippy -- -D warnings'\n",
            ),
            ("ops/rust.sh", "lint() {\n  cargo clippy --workspace\n}\n"),
            ("scripts/unused.sh", "cargo clippy -- -D warnings\n"),
        ],
    );
    assert_eq!(ci_lints(&repo.0).as_deref(), Some(""));

    let repo = Repo::new(
        "make",
        &[
            (WORKFLOW, "- run: make lint\n"),
            ("Makefile", "lint:\n\t@cargo clippy -- -D warnings\n"),
        ],
    );
    assert_eq!(ci_lints(&repo.0).as_deref(), Some("-D warnings"));
}

#[test]
fn a_repository_whose_ci_runs_no_clippy_keeps_the_default() {
    let repo = Repo::new("none", &[]);
    assert_eq!(
        clippy_command(&repo.0, "cargo clippy --workspace"),
        "cargo clippy --workspace -- -D warnings"
    );
}

/// This repository's CI accepts warnings, and `main` carries hundreds of them.
#[test]
fn this_repository_is_held_to_its_own_ci() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    assert_eq!(
        clippy_command(&root, "cargo clippy --workspace --all-targets"),
        "cargo clippy --workspace --all-targets"
    );
}
