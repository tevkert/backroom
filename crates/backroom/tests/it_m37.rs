//! Integration tests for replies that keep their content while they move onto typed DTOs, and
//! for the public API and runtime hygiene fixes: constructors, replica reads, bounded batches.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m37_etags.rs"]
pub mod m37_etags;

#[path = "it/m37_changes_hidden.rs"]
pub mod m37_changes_hidden;

#[path = "it/m37_constructors.rs"]
pub mod m37_constructors;

#[path = "it/m37_replica.rs"]
pub mod m37_replica;

#[path = "it/m43_fixtures.rs"]
pub mod m43_fixtures;

#[path = "it/m37_batches.rs"]
pub mod m37_batches;
