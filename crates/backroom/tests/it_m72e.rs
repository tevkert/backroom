//! Idempotency keys for record create.
pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m17_files_fixtures.rs"]
pub mod m17_files_fixtures;
#[path = "it/m39_fixtures.rs"]
pub mod m39_fixtures;
#[path = "it/m43_fixtures.rs"]
pub mod m43_fixtures;

#[path = "it/m72e_create_keys.rs"]
pub mod m72e_create_keys;
#[path = "it/m72e_create_tools.rs"]
pub mod m72e_create_tools;
