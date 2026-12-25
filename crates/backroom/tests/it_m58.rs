//! Extension authoring: form element and screen starters, a resource's TypeScript declarations
//! for its extensions (`backroom:extension --types`), and the panel they are read from.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m58_generator.rs"]
pub mod m58_generator;
#[path = "it/m58_types.rs"]
pub mod m58_types;
