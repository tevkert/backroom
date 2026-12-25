//! Choosing the tools an agent sees (`Toolset::only`), and inspecting an actor as a mode, on
//! behalf of an owner and against a trashed record; narrowing an MCP connection with its headers.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m46_fixtures.rs"]
pub mod m46_fixtures;

#[path = "it/m63_tools_only.rs"]
pub mod m63_tools_only;

#[path = "it/m63_inspect_mode.rs"]
pub mod m63_inspect_mode;

#[path = "it/m63_inspect_trashed.rs"]
pub mod m63_inspect_trashed;

#[path = "it/m76b_mcp_narrowing.rs"]
pub mod m76b_mcp_narrowing;
