//! Relation filters, conditional writes, pickers and action inputs.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m28b_actions.rs"]
pub mod m28b_actions;
#[path = "it/m28b_boot.rs"]
pub mod m28b_boot;
#[path = "it/m28b_conditions.rs"]
pub mod m28b_conditions;
#[path = "it/m28b_eligibility.rs"]
pub mod m28b_eligibility;
#[path = "it/m28b_filters.rs"]
pub mod m28b_filters;
#[path = "it/m28b_options.rs"]
pub mod m28b_options;
#[path = "it/m28b_tabs.rs"]
pub mod m28b_tabs;
#[path = "it/m28b_unlocked.rs"]
pub mod m28b_unlocked;
