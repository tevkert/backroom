//! List shape: relative dates and column comparisons in clauses, row tones, list grouping and
//! column summaries.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m42_boot.rs"]
pub mod m42_boot;
#[path = "it/m42_columns.rs"]
pub mod m42_columns;
#[path = "it/m42_fixtures.rs"]
pub mod m42_fixtures;
#[path = "it/m42_groups.rs"]
pub mod m42_groups;
#[path = "it/m42_relative.rs"]
pub mod m42_relative;
#[path = "it/m42_stores.rs"]
pub mod m42_stores;
#[path = "it/m42_summaries.rs"]
pub mod m42_summaries;
#[path = "it/m42_surfaces.rs"]
pub mod m42_surfaces;
#[path = "it/m42_tones.rs"]
pub mod m42_tones;
