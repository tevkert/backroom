//! Files, pages, record links, record widgets, and dashboard pin integration tests.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m17_dashboard_pin.rs"]
pub mod m17_dashboard_pin;
#[path = "it/m17_files_acting.rs"]
pub mod m17_files_acting;
#[path = "it/m17_files_boot.rs"]
pub mod m17_files_boot;
#[path = "it/m17_files_contracts.rs"]
pub mod m17_files_contracts;
#[path = "it/m17_files_dest.rs"]
pub mod m17_files_dest;
#[path = "it/m17_files_fixtures.rs"]
pub mod m17_files_fixtures;
#[path = "it/m17_files_history.rs"]
pub mod m17_files_history;
#[path = "it/m17_files_mcp.rs"]
pub mod m17_files_mcp;
#[path = "it/m17_files_quota.rs"]
pub mod m17_files_quota;
#[path = "it/m17_files_serve.rs"]
pub mod m17_files_serve;
#[path = "it/m17_files_sweep.rs"]
pub mod m17_files_sweep;
#[path = "it/m17_files_upload.rs"]
pub mod m17_files_upload;
#[path = "it/m17_files_values.rs"]
pub mod m17_files_values;
#[path = "it/m17_files_writes.rs"]
pub mod m17_files_writes;
#[path = "it/m17_list_page.rs"]
pub mod m17_list_page;
#[path = "it/m17_pages.rs"]
pub mod m17_pages;
#[path = "it/m17_pages_boot.rs"]
pub mod m17_pages_boot;
#[path = "it/m17_pages_sections.rs"]
pub mod m17_pages_sections;
#[path = "it/m17_record_links.rs"]
pub mod m17_record_links;
#[path = "it/m17_record_links_boot.rs"]
pub mod m17_record_links_boot;
#[path = "it/m17_record_widgets.rs"]
pub mod m17_record_widgets;
#[path = "it/m17_record_widgets_boot.rs"]
pub mod m17_record_widgets_boot;
