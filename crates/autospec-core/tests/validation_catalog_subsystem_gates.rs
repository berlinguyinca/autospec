//! The subsystem contract gates' registration in the validation catalog.
//!
//! Its own file rather than another block in `validation_catalog.rs`, which is
//! 1819 lines and so may be edited but not lengthened under the file-size
//! ratchet.
//!
//! Each subsystem that landed with its own `scripts/validate-*.sh` had that
//! script wired to nothing. Three properties are what make one a gate rather
//! than a dormant catalog slot, and each fails quietly on its own: a wrong
//! owner runs the wrong thing, `InternalComponent` reachability means it is
//! never invoked at all, and a check that is not `required` cannot fail the run.

use autospec_core::validation::{
    CheckOwner, CheckReachability, ExternalCheck, ValidationCatalog, ValidationOptions,
    ValidationPlan,
};

/// The gates this file covers, with the owner each must resolve to.
fn gates() -> Vec<(&'static str, ExternalCheck)> {
    vec![
        (
            "check_autospec_initiative_contract",
            ExternalCheck::InitiativeContract,
        ),
        ("check_aar_contract", ExternalCheck::AarContract),
        (
            "check_agentic_rag_contract",
            ExternalCheck::AgenticRagContract,
        ),
    ]
}

#[test]
fn the_catalog_runs_every_subsystem_gate_at_top_level() {
    let catalog = ValidationCatalog::standard();

    for (id, owner) in gates() {
        let check = catalog
            .checks()
            .iter()
            .find(|check| check.id == id)
            .unwrap_or_else(|| panic!("{id} is registered"));

        assert_eq!(check.owner, CheckOwner::ExternalBatch(owner), "{id} owner");
        assert_eq!(
            check.reachability,
            CheckReachability::TopLevel,
            "{id} is invoked"
        );
        assert!(
            check.required,
            "{id}: a gate that cannot fail is not a gate"
        );
    }
}

#[test]
fn only_the_grep_only_gate_stays_in_the_fast_plan() {
    let catalog = ValidationCatalog::standard();
    let full = ValidationPlan::build(
        &catalog,
        &ValidationOptions::parse(["--jobs=1"]).expect("full options parse"),
    )
    .expect("full plan builds");
    let fast = ValidationPlan::build(
        &catalog,
        &ValidationOptions::parse(["--fast"]).expect("fast options parse"),
    )
    .expect("fast plan builds");

    for (id, _) in gates() {
        assert!(full.ids().contains(&id), "{id} is in the full plan");
    }

    // The initiative gate only greps tracked files, so it costs nothing in
    // --fast. The other two run cargo suites and leave it, like the other
    // suite owners.
    assert!(fast.ids().contains(&"check_autospec_initiative_contract"));
    assert!(!fast.ids().contains(&"check_aar_contract"));
    assert!(!fast.ids().contains(&"check_agentic_rag_contract"));
}
