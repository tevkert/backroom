//! Shell elements and semantic landmarks.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m33_inspect.rs"]
pub mod m33_inspect;
#[path = "it/m33_mcp.rs"]
pub mod m33_mcp;
#[path = "it/m33_shell_elements.rs"]
pub mod m33_shell_elements;
