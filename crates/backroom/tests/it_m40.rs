//! Integration tests for Explore: governed ad-hoc aggregates over a resource's list.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m40_fixtures.rs"]
pub mod m40_fixtures;

#[path = "it/m40_explore_cost.rs"]
pub mod m40_explore_cost;
#[path = "it/m40_explore_gate.rs"]
pub mod m40_explore_gate;
#[path = "it/m40_explore_shapes.rs"]
pub mod m40_explore_shapes;
#[path = "it/m40_explore_surfaces.rs"]
pub mod m40_explore_surfaces;
#[path = "it/m40_explore_timeout.rs"]
pub mod m40_explore_timeout;
