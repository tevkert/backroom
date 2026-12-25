//! Reorderable lists, related tabs through an intermediate resource, record sections keyed per
//! request, and scatter charts.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m44_fixtures.rs"]
pub mod m44_fixtures;
#[path = "it/m44_reorder.rs"]
pub mod m44_reorder;
#[path = "it/m44_reorder_boot.rs"]
pub mod m44_reorder_boot;
#[path = "it/m44_reorder_kernel.rs"]
pub mod m44_reorder_kernel;
#[path = "it/m44_reorder_races.rs"]
pub mod m44_reorder_races;
#[path = "it/m44_reorder_security.rs"]
pub mod m44_reorder_security;
#[path = "it/m44_reorder_surfaces.rs"]
pub mod m44_reorder_surfaces;
#[path = "it/m44_reorder_view_as.rs"]
pub mod m44_reorder_view_as;
#[path = "it/m44_scatter.rs"]
pub mod m44_scatter;
#[path = "it/m44_sections.rs"]
pub mod m44_sections;
#[path = "it/m44_through.rs"]
pub mod m44_through;
