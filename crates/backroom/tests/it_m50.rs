//! JSON request limits: the value budget on the session API, the bearer API and MCP, the OAuth
//! endpoints' byte caps, and the routes that read no body.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

// Zero-test helper module shared with `it_files_pages`.
#[path = "it/m17_files_fixtures.rs"]
pub mod m17_files_fixtures;

#[path = "it/m50_json_limits.rs"]
pub mod m50_json_limits;
