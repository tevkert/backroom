//! Grouped queries, analytics and list KPIs.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m27b_aggregates.rs"]
pub mod m27b_aggregates;
#[path = "it/m27b_buckets.rs"]
pub mod m27b_buckets;
#[path = "it/m27b_civil.rs"]
pub mod m27b_civil;
#[path = "it/m27b_groups.rs"]
pub mod m27b_groups;
#[path = "it/m27b_helpers.rs"]
pub mod m27b_helpers;
#[path = "it/m27b_list_boot.rs"]
pub mod m27b_list_boot;
#[path = "it/m27b_lists.rs"]
pub mod m27b_lists;
#[path = "it/m27b_ranges.rs"]
pub mod m27b_ranges;
#[path = "it/m27b_summaries_boot.rs"]
pub mod m27b_summaries_boot;
#[path = "it/m27b_widgets.rs"]
pub mod m27b_widgets;
