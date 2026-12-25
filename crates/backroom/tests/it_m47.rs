//! Authoring and previews: the dry-run reply a save's preview reads, the extension kit's route
//! and the extension generator.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m17_files_fixtures.rs"]
pub mod m17_files_fixtures;
#[path = "it/m39_fixtures.rs"]
pub mod m39_fixtures;
#[path = "it/m47_files.rs"]
pub mod m47_files;
#[path = "it/m47_fixtures.rs"]
pub mod m47_fixtures;
#[path = "it/m47_generator.rs"]
pub mod m47_generator;
#[path = "it/m47_kit_route.rs"]
pub mod m47_kit_route;
#[path = "it/m47_preview.rs"]
pub mod m47_preview;
