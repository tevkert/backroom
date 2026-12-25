//! One identity per operation: import commits that keep to their check's settings, record routes
//! in their own namespace, the generated route catalog, and the MCP tool registry.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m39_fixtures.rs"]
pub mod m39_fixtures;

#[path = "it/m45_import_settings.rs"]
pub mod m45_import_settings;

#[path = "it/m45_catalog.rs"]
pub mod m45_catalog;

#[path = "it/m45_record_routes.rs"]
pub mod m45_record_routes;

#[path = "it/m45_links.rs"]
pub mod m45_links;

#[path = "it/m45_api_version.rs"]
pub mod m45_api_version;
