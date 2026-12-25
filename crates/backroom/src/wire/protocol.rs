//! What the protocol directory reads from the crate besides the reply types: the `/schema`
//! conventions, the MCP server's instructions and built-in tools, and the default mounts and
//! limits. Each item is the crate's own value, re-exported, never retyped.

use crate::wire::manifest::Conventions;

/// The `conventions` object `/schema` sends.
pub fn conventions() -> Conventions {
    crate::http::endpoints::conventions()
}

/// The name the MCP server gives itself on `initialize`.
pub const MCP_SERVER: &str = crate::mcp::handler::SERVER_NAME;

/// The instructions the MCP server sends on `initialize`.
pub const MCP_INSTRUCTIONS: &str = crate::tools::instructions::MCP;

/// The tools every panel's MCP server offers, whatever its resources.
pub const BUILTIN_TOOLS: &[&str] = &crate::tools::BUILTIN_TOOLS;

/// The default panel's Bearer API.
pub const MAIN_API: &str = crate::panels::MAIN_API;

/// The default panel's previous Bearer API, which answers `404 api_version`.
pub const PREVIOUS_MAIN_API: &str = crate::panels::PREVIOUS_MAIN_API;

/// The default panel's MCP endpoint.
pub const MAIN_MCP: &str = crate::panels::MAIN_MCP;

/// The session API below a panel's web path.
pub const SESSION_API: &str = crate::http::SESSION_API;

/// The previous session API below a panel's web path, which answers `404 api_version`.
pub const PREVIOUS_SESSION_API: &str = crate::http::PREVIOUS_SESSION_API;

/// The most rows a list page holds.
pub const MAX_PER_PAGE: u64 = crate::security::enforce::MAX_PER_PAGE;

/// The extension kit's ABI.
pub const KIT_ABI: u32 = crate::extension::ABI;

/// backroom's release: the version the generated protocol files describe.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The top-level arguments the MCP tool `name` takes, as its call checks them, whoever calls.
/// `None` for a tool without a fixed set (a create or update, `whoami`, `audit_list`, `notify`) or
/// no such tool.
pub fn tool_arguments(rt: &crate::PanelRuntime, name: &str) -> Option<&'static [&'static str]> {
    crate::tools::tool_arguments(rt, name)
}
