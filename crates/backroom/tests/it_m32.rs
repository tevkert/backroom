//! Extensions, Custom Elements on the field, widget and page seams.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m32_assets.rs"]
pub mod m32_assets;
#[path = "it/m32_boot.rs"]
pub mod m32_boot;
#[path = "it/m32_inspect.rs"]
pub mod m32_inspect;
#[path = "it/m32_manifest.rs"]
pub mod m32_manifest;
#[path = "it/m32_mcp.rs"]
pub mod m32_mcp;
#[path = "it/m32_mentions.rs"]
pub mod m32_mentions;
#[path = "it/m32_refs.rs"]
pub mod m32_refs;
#[path = "it/m32_shell.rs"]
pub mod m32_shell;
