//! Resource ergonomics.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m28a_actions.rs"]
pub mod m28a_actions;
#[path = "it/m28a_actors.rs"]
pub mod m28a_actors;
#[path = "it/m28a_boot.rs"]
pub mod m28a_boot;
#[path = "it/m28a_config.rs"]
pub mod m28a_config;
#[path = "it/m28a_fields.rs"]
pub mod m28a_fields;
#[path = "it/m28a_i18n.rs"]
pub mod m28a_i18n;
#[path = "it/m28a_present.rs"]
pub mod m28a_present;
