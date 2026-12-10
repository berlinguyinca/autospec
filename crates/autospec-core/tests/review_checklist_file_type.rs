//! The well-known-name table behind `review_checklist::classify_file_type`.
//!
//! Issue #4686. `classify_file_type` decided seven well-known names with a
//! chain of `if lower == "..." || lower.starts_with("...")` tests. Every arm
//! began with the same eight characters — `lower ==` — so the brute-force
//! sweep's repeated-structure rule saw one shape five times and filed it.
//!
//! The rule was right. Those arms are a lookup keyed on the basename, and
//! writing a lookup as a ladder is what made it unreadable: adding a name meant
//! appending an arm, and nothing said where the table ended or whether the
//! order mattered. This test pins every name the ladder accepted, so the table
//! below can replace the ladder without changing what it classifies.
//!
//! The order is part of the contract and the table preserves it: a
//! build-variant suffix (`Dockerfile.prod`) must beat the extension, so the
//! name test runs before `extension_of`. `docker-compose.yml` is the
//! exception that proves the rule — it is a Config by name *and* by extension,
//! but `makefile`/`justfile` are Other by name while `.mk` would say
//! something else, so the name has to win.

use autospec_core::review_checklist::{classify_file_type, FileType};

/// Every basename the ladder accepted, and the type each must resolve to.
///
/// Written as a table because that is what the implementation now is: adding a
/// well-known name is one row, not one more arm.
const WELL_KNOWN: &[(&str, FileType)] = &[
    ("Dockerfile", FileType::Containerfile),
    ("Containerfile", FileType::Containerfile),
    ("docker-compose.yml", FileType::Config),
    ("docker-compose.yaml", FileType::Config),
    ("ci.yml", FileType::Workflow),
    ("ci.yaml", FileType::Workflow),
    ("makefile", FileType::Other),
    ("justfile", FileType::Other),
];

/// Build-variant suffixes the ladder accepted for the container definitions.
const BUILD_VARIANT: &[(&str, FileType)] = &[
    ("Dockerfile.prod", FileType::Containerfile),
    ("Dockerfile.staging", FileType::Containerfile),
    ("Containerfile.dev", FileType::Containerfile),
    ("containerfile.local", FileType::Containerfile),
];

#[test]
fn every_well_known_name_resolves_to_its_type() {
    for (name, expected) in WELL_KNOWN {
        // Nested under a directory, so the basename test is what decides.
        let nested = format!("infra/{name}");
        assert_eq!(
            classify_file_type(&nested),
            *expected,
            "{name} must classify as {expected:?}"
        );
    }
}

#[test]
fn a_build_variant_suffix_still_resolves_to_the_definition() {
    for (name, expected) in BUILD_VARIANT {
        let nested = format!("app/{name}");
        assert_eq!(
            classify_file_type(&nested),
            *expected,
            "{name} must classify as {expected:?}"
        );
    }
}

#[test]
fn the_name_is_decided_without_regard_to_case() {
    // The ladder lower-cased before comparing, so `DOCKERFILE` was
    // a Containerfile. The table keeps that.
    assert_eq!(
        classify_file_type("app/DOCKERFILE"),
        FileType::Containerfile
    );
    assert_eq!(classify_file_type("app/Ci.YAML"), FileType::Workflow);
}

#[test]
fn the_workflow_directory_wins_before_any_name() {
    // `.github/workflows/` is canonical regardless of what the file is called,
    // which is why `ci.yml` under it is a Workflow by directory rather than by
    // the name table. Both routes land on the same type, but the directory
    // route is checked first in the ladder and must stay first.
    assert_eq!(
        classify_file_type(".github/workflows/nightly.yml"),
        FileType::Workflow
    );
    assert_eq!(
        classify_file_type(".github/workflows/Dockerfile"),
        FileType::Workflow
    );
}

#[test]
fn a_name_that_is_not_well_known_falls_through_to_its_extension() {
    // The table must not swallow near misses. `Dockerfilex` shares the prefix
    // but is not a definition; it is an extensionless file.
    assert_eq!(classify_file_type("app/Dockerfilex"), FileType::Other);
    assert_eq!(classify_file_type("app/ci.txt"), FileType::Other);
}

#[test]
fn the_ladder_shape_is_gone() {
    // The point of the change: one table, not seven arms that all begin with
    // `lower ==`. Counting the arms is what the sweep did, so count them here
    // too — a regression back to a ladder fails this.
    let source = include_str!("../src/review_checklist/classify.rs");
    let arms = source
        .lines()
        .filter(|line| {
            let stripped = line.trim_start();
            stripped.starts_with("if ") && stripped.contains("lower ==")
        })
        .count();
    assert!(
        arms <= 1,
        "classify_file_type is a lookup table again: {arms} `if lower ==` arms \
         remain. Add a row to WELL_KNOWN_NAMES instead."
    );
}
