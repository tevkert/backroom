//! Integration tests for list cursors: null-aware keyset predicates, sealed and bound cursors, and
//! their surfaces.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m61_fixtures.rs"]
pub mod m61_fixtures;

#[path = "it/m61_keyset.rs"]
pub mod m61_keyset;

#[path = "it/m61_cursors.rs"]
pub mod m61_cursors;

#[path = "it/m61_surfaces.rs"]
pub mod m61_surfaces;

#[path = "it/m61_binding.rs"]
pub mod m61_binding;

#[path = "it/m61_stored.rs"]
pub mod m61_stored;

#[path = "it/m61_bounds.rs"]
pub mod m61_bounds;

#[path = "it/m61_bench.rs"]
pub mod m61_bench;
