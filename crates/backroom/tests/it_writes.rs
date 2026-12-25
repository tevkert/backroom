//! Actions/writes/trash/undo/rules, metrics, and write-pipeline integration tests.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m13_actions.rs"]
pub mod m13_actions;
#[path = "it/m13_agent_api.rs"]
pub mod m13_agent_api;
#[path = "it/m13_boot.rs"]
pub mod m13_boot;
#[path = "it/m13_lifecycle.rs"]
pub mod m13_lifecycle;
#[path = "it/m13_review_boot.rs"]
pub mod m13_review_boot;
#[path = "it/m13_row_actions.rs"]
pub mod m13_row_actions;
#[path = "it/m13_rules.rs"]
pub mod m13_rules;
#[path = "it/m13_snapshots.rs"]
pub mod m13_snapshots;
#[path = "it/m13_tool_titles.rs"]
pub mod m13_tool_titles;
#[path = "it/m13_trash.rs"]
pub mod m13_trash;
#[path = "it/m13_trash_excluded.rs"]
pub mod m13_trash_excluded;
#[path = "it/m13_trash_reads.rs"]
pub mod m13_trash_reads;
#[path = "it/m13_undo.rs"]
pub mod m13_undo;
#[path = "it/m13_writes.rs"]
pub mod m13_writes;
#[path = "it/m14.rs"]
pub mod m14;
#[path = "it/w_pipeline.rs"]
pub mod w_pipeline;
#[path = "it/w_still_referenced.rs"]
pub mod w_still_referenced;
