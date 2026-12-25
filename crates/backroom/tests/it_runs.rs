//! Runs, approvals, ledger, dry-run, notifications, MCP, links, and options integration tests.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m15_all_matching.rs"]
pub mod m15_all_matching;
#[path = "it/m15_all_matching_boot.rs"]
pub mod m15_all_matching_boot;
#[path = "it/m15_approvals.rs"]
pub mod m15_approvals;
#[path = "it/m15_contracts.rs"]
pub mod m15_contracts;
#[path = "it/m15_dry_run.rs"]
pub mod m15_dry_run;
#[path = "it/m15_links.rs"]
pub mod m15_links;
#[path = "it/m15_mcp.rs"]
pub mod m15_mcp;
#[path = "it/m15_notifications.rs"]
pub mod m15_notifications;
#[path = "it/m15_options.rs"]
pub mod m15_options;
#[path = "it/m15_options_boot.rs"]
pub mod m15_options_boot;
#[path = "it/m15_r1_kernel.rs"]
pub mod m15_r1_kernel;
#[path = "it/m15_r1_ledger.rs"]
pub mod m15_r1_ledger;
#[path = "it/m15_r1_races.rs"]
pub mod m15_r1_races;
#[path = "it/m15_r2_approvals.rs"]
pub mod m15_r2_approvals;
#[path = "it/m15_r2_kernel.rs"]
pub mod m15_r2_kernel;
#[path = "it/m15_results.rs"]
pub mod m15_results;
#[path = "it/m15_reveal.rs"]
pub mod m15_reveal;
#[path = "it/m15_runs.rs"]
pub mod m15_runs;
#[path = "it/m15_runs_boot.rs"]
pub mod m15_runs_boot;
#[path = "it/m15_runs_worker.rs"]
pub mod m15_runs_worker;
