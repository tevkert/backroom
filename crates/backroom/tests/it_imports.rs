//! Integration tests for governed bulk imports: the check and the commit, their requests and
//! authorization, the codec, the commit loop, reports, artifacts and redaction.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m39_fixtures.rs"]
pub mod m39_fixtures;

#[path = "it/m39_check.rs"]
pub mod m39_check;

#[path = "it/m39_commit.rs"]
pub mod m39_commit;

#[path = "it/m39_locks.rs"]
pub mod m39_locks;
#[path = "it/m39_matching.rs"]
pub mod m39_matching;

#[path = "it/m39_unchanged.rs"]
pub mod m39_unchanged;

#[path = "it/m39_chunks.rs"]
pub mod m39_chunks;

#[path = "it/m39_requests.rs"]
pub mod m39_requests;

#[path = "it/m39_approvals.rs"]
pub mod m39_approvals;

#[path = "it/m39_budget.rs"]
pub mod m39_budget;

#[path = "it/m39_access.rs"]
pub mod m39_access;

#[path = "it/m39_hooks.rs"]
pub mod m39_hooks;

#[path = "it/m39_parity.rs"]
pub mod m39_parity;

#[path = "it/m39_redaction.rs"]
pub mod m39_redaction;

#[path = "it/m39_boot.rs"]
pub mod m39_boot;

#[path = "it/m39_identity.rs"]
pub mod m39_identity;

#[path = "it/m64_imports.rs"]
pub mod m64_imports;

#[path = "it/m64_boot.rs"]
pub mod m64_boot;
