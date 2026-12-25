//! The demo's integration tests, in one binary: each former `tests/<name>.rs` is the module
//! `<name>` here, so a test keeps its name (`walkthrough::some_test`). One binary links the demo,
//! backroom, laravel and every dependency once instead of once per file.

// `pub`, as when each file was its own crate root: a file's `pub` items stay exempt from the
// dead-code lint.
pub mod agent_ergonomics;
pub mod capabilities;
pub mod common;
pub mod contract;
pub mod custom_store;
pub mod explain;
pub mod latency;
pub mod m13;
pub mod m15;
pub mod m17;
pub mod m18a;
pub mod m18b;
pub mod m25;
pub mod m26b;
pub mod m27a;
pub mod m28a;
pub mod m28b;
pub mod m29;
pub mod m30;
pub mod m31;
pub mod m32;
pub mod m33;
pub mod m38;
pub mod m39;
pub mod m40;
pub mod m42;
pub mod m43;
pub mod m45;
pub mod m47;
pub mod m50;
pub mod m51;
pub mod m53;
pub mod m56;
pub mod m57;
pub mod m58;
pub mod m73b;
pub mod m73c;
pub mod mcp_golden;
pub mod showcase;
pub mod snapshots;
pub mod walkthrough;
