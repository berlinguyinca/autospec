//! The initiative contract gate's registration in the validation catalog.
//!
//! Its own file rather than another block in `validation_catalog.rs`, which is
//! 1819 lines and so may be edited but not lengthened under the file-size
//! ratchet.
//!
//! Three properties are what make this a gate rather than a dormant catalog
//! slot, and each fails quietly on its own: a wrong owner runs the wrong thing,
//! `InternalComponent` reachability means it is never invoked at all, and a
//! check that is not `required` cannot fail the run.

use autospec_core::validation::{
    CheckOwner, CheckReachability, ExternalCheck, ValidationCatalog, ValidationOptions,
    ValidationPlan,
};

#[test]
fn catalog_runs_the_initiative_contract_gate_at_top_level() {
    let catalog = ValidationCatalog::standard();

    let check = catalog
        .checks()
        .iter()
        .find(|check| check.id == "check_autospec_initiative_contract")
        .expect("the initiative contract gate is registered");

    assert_eq!(
        check.owner,
        CheckOwner::ExternalBatch(ExternalCheck::InitiativeContract)
    );
    assert_eq!(check.reachability, CheckReachability::TopLevel);
    assert!(check.required, "a drift gate that cannot fail is not a gate");
}

#[test]
fn the_initiative_contract_gate_is_planned_in_both_full_and_fast() {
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

    // The script only greps tracked files, so unlike the Bats-suite owners it
    // carries no suite cost and stays in the fast plan.
    assert!(full.ids().contains(&"check_autospec_initiative_contract"));
    assert!(fast.ids().contains(&"check_autospec_initiative_contract"));
}
