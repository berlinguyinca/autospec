//! #4105: `run_gate` must not pass a green test stage that ran no test.
//!
//! Two non-compiling patches were merged on the evidence `0 passed, 0
//! failing`. The count was accurate; it described a suite that never existed.
//! The gate decides on the stage's exit status first. These tests pin the
//! companion rule for the exit-0 case, against the real toolchain and a
//! throwaway crate: no stand-in for `cargo`.

use std::fs;
use std::path::PathBuf;

use autospec_core::gate_registry::GateSet;

use super::{run_gate, GateResult};

/// A one-crate workspace whose `lib.rs` is `source`; removed on drop. The gate builds
/// in a shared cache where cargo tells crates apart by name, so each has its own:
/// tests that run at the same time would otherwise get each other's binary.
struct Fixture(PathBuf, String);

impl Fixture {
    fn new(name: &str, source: &str) -> Fixture {
        let dir = std::env::temp_dir().join(format!("autospec-zero-tests-gate-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("src")).expect("fixture dir");
        fs::write(
            dir.join("Cargo.toml"),
            format!("[package]\nname = \"fixture-{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n"),
        )
        .expect("manifest");
        fs::write(dir.join("src/lib.rs"), source).expect("source");
        Fixture(dir, format!("fixture-{name}"))
    }

    /// The verdict of a gate that is the test stage alone, at the crate's scope.
    fn gate(&self) -> GateResult {
        let gate = GateSet {
            base_ref: "main".to_string(),
            toolchain: None,
            stages: vec![vec!["test".to_string(), "--no-fail-fast".to_string(), "@scope".to_string()]],
        };
        let scope = vec!["-p".to_string(), self.1.clone()];
        run_gate(4105, &self.0, &scope, 0, None, &gate)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_green_test_stage_that_ran_no_test_is_held() {
    let fixture = Fixture::new("none", "pub fn one() -> u32 {\n    1\n}\n");
    match fixture.gate() {
        GateResult::Contradiction(reason) => {
            assert!(reason.contains("0 of 0 is not a pass"), "{reason}");
            assert!(reason.contains("gate scope: -p fixture-none"), "{reason}");
        }
        GateResult::Pass => panic!("a scope that ran no test must not pass the gate"),
        _ => panic!("the stage exits 0: this is a hold on missing evidence, not a stage failure"),
    }
}

/// The control: the same gate over a crate with a real passing test passes.
/// Without it the test above would also be satisfied by a gate that held
/// everything.
#[test]
fn a_green_test_stage_with_a_real_passing_test_passes() {
    let source = "pub fn one() -> u32 {\n    1\n}\n\n#[test]\nfn the_test() {\n    assert_eq!(one(), 1);\n}\n";
    let fixture = Fixture::new("real", source);
    assert!(matches!(fixture.gate(), GateResult::Pass), "a measured scope passes");
}
