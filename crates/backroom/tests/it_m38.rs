//! Integration tests for belongs-to title sorts, portable null placement, `before_save`, action
//! input ergonomics and prefill, action freshness, per-target outcomes and panel links.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m38_nulls.rs"]
pub mod m38_nulls;

#[path = "it/m38_boot.rs"]
pub mod m38_boot;

#[path = "it/m38_belongs_to.rs"]
pub mod m38_belongs_to;

#[path = "it/m17_files_fixtures.rs"]
pub mod m17_files_fixtures;
#[path = "it/m38_before_save.rs"]
pub mod m38_before_save;
#[path = "it/m38_freshness.rs"]
pub mod m38_freshness;
#[path = "it/m38_inputs.rs"]
pub mod m38_inputs;
#[path = "it/m38_outcomes.rs"]
pub mod m38_outcomes;
#[path = "it/m38_panel_links.rs"]
pub mod m38_panel_links;
#[path = "it/m38_prefill.rs"]
pub mod m38_prefill;
#[path = "it/m38_prefill_guards.rs"]
pub mod m38_prefill_guards;
#[path = "it/m38_reverify_race.rs"]
pub mod m38_reverify_race;
#[path = "it/m38_title_fallbacks.rs"]
pub mod m38_title_fallbacks;
