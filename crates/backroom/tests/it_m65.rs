//! Transitions through the public action, approval and worker entry points.
pub(crate) use backroom_test_support as common;

#[path = "it/m39_fixtures.rs"]
pub mod m39_fixtures;
#[path = "it/m65_boot.rs"]
pub mod m65_boot;
#[path = "it/m65_claims.rs"]
pub mod m65_claims;
#[path = "it/m65_contract.rs"]
pub mod m65_contract;
#[path = "it/m65_fixtures.rs"]
pub mod m65_fixtures;
#[path = "it/m65_imports.rs"]
pub mod m65_imports;
#[path = "it/m65_races.rs"]
pub mod m65_races;
#[path = "it/m65_tenancy.rs"]
pub mod m65_tenancy;
#[path = "it/m65_transitions.rs"]
pub mod m65_transitions;
