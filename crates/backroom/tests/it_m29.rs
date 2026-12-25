//! Action file uploads and managed downloadable artifacts.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m17_files_fixtures.rs"]
pub mod m17_files_fixtures;
#[path = "it/m29_accept.rs"]
pub mod m29_accept;
#[path = "it/m29_artifact_disk.rs"]
pub mod m29_artifact_disk;
#[path = "it/m29_artifacts.rs"]
pub mod m29_artifacts;
#[path = "it/m29_authorize.rs"]
pub mod m29_authorize;
#[path = "it/m29_boot.rs"]
pub mod m29_boot;
#[path = "it/m29_coverage.rs"]
pub mod m29_coverage;
#[path = "it/m29_fixtures.rs"]
pub mod m29_fixtures;
#[path = "it/m29_grants.rs"]
pub mod m29_grants;
#[path = "it/m29_lease.rs"]
pub mod m29_lease;
#[path = "it/m29_lifecycle.rs"]
pub mod m29_lifecycle;
#[path = "it/m29_named.rs"]
pub mod m29_named;
#[path = "it/m29_page_artifacts.rs"]
pub mod m29_page_artifacts;
#[path = "it/m29_publish.rs"]
pub mod m29_publish;
#[path = "it/m29_race.rs"]
pub mod m29_race;
#[path = "it/m29_run_response.rs"]
pub mod m29_run_response;
#[path = "it/m29_schema.rs"]
pub mod m29_schema;
#[path = "it/m29_stale.rs"]
pub mod m29_stale;
#[path = "it/m29_sweep.rs"]
pub mod m29_sweep;
