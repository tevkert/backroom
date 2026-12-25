//! Version safety: deferred work (pending approvals, queued runs, import checks) runs only under
//! the action contract it was requested against, and only while it fits the action's limits.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m39_fixtures.rs"]
pub mod m39_fixtures;

#[path = "it/m48_fixtures.rs"]
pub mod m48_fixtures;

#[path = "it/m48_contract.rs"]
pub mod m48_contract;

#[path = "it/m48_contract_paths.rs"]
pub mod m48_contract_paths;

#[path = "it/m48_revision.rs"]
pub mod m48_revision;

#[path = "it/m48_limits.rs"]
pub mod m48_limits;

#[path = "it/m48_clock.rs"]
pub mod m48_clock;

#[path = "it/m48_notices.rs"]
pub mod m48_notices;
