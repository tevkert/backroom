//! Headless panels: a panel without a web path, its routes, links, boot refusals and owner
//! confirmations.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m49_fixtures.rs"]
pub mod m49_fixtures;

#[path = "it/m49_routes.rs"]
pub mod m49_routes;

#[path = "it/m49_links.rs"]
pub mod m49_links;

#[path = "it/m49_boot.rs"]
pub mod m49_boot;

#[path = "it/m49_confirm.rs"]
pub mod m49_confirm;
