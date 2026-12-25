//! The wire contract: the route table against the router, and the harness that checks every JSON
//! reply against it.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m36_direct_apps.rs"]
pub mod m36_direct_apps;
#[path = "it/m36_routes.rs"]
pub mod m36_routes;
#[path = "it/m36_self_test.rs"]
pub mod m36_self_test;
