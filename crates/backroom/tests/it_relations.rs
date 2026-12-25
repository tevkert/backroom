//! Relations, pivots, plans, predicates, reads, writes, and runs integration tests.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m16_fixtures/mod.rs"]
mod m16_fixtures;

#[path = "it/m16_approvals.rs"]
pub mod m16_approvals;
#[path = "it/m16_boot.rs"]
pub mod m16_boot;
#[path = "it/m16_builtins.rs"]
pub mod m16_builtins;
#[path = "it/m16_compile.rs"]
pub mod m16_compile;
#[path = "it/m16_declarations.rs"]
pub mod m16_declarations;
#[path = "it/m16_latest_audit.rs"]
pub mod m16_latest_audit;
#[path = "it/m16_many.rs"]
pub mod m16_many;
#[path = "it/m16_pivots.rs"]
pub mod m16_pivots;
#[path = "it/m16_plans.rs"]
pub mod m16_plans;
#[path = "it/m16_predicate_boot.rs"]
pub mod m16_predicate_boot;
#[path = "it/m16_predicates.rs"]
pub mod m16_predicates;
#[path = "it/m16_races.rs"]
pub mod m16_races;
#[path = "it/m16_reads.rs"]
pub mod m16_reads;
#[path = "it/m16_runs.rs"]
pub mod m16_runs;
#[path = "it/m16_writes.rs"]
pub mod m16_writes;
#[path = "it/r_detach_referenced.rs"]
pub mod r_detach_referenced;
