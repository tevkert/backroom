//! Client contracts: the protocol's exchanges played against the real server, the shared fact
//! vectors, and MCP's check of a tool's arguments against its listed schema.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m53_mcp_arguments.rs"]
pub mod m53_mcp_arguments;

#[path = "it/m53_exchanges.rs"]
pub mod m53_exchanges;
