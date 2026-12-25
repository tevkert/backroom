//! Row affordances: live row actions, row buttons, instant actions, inline edits and colors.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m41_affordances.rs"]
pub mod m41_affordances;
#[path = "it/m41_boot.rs"]
pub mod m41_boot;
#[path = "it/m41_row_actions.rs"]
pub mod m41_row_actions;
#[path = "it/m41_row_tenancy.rs"]
pub mod m41_row_tenancy;
