//! `inspect --explain`: why each decision about an actor came out the way it did, on which
//! surface, against which record, and that it agrees with the panel.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m46_fixtures.rs"]
pub mod m46_fixtures;

#[path = "it/m46_tenant.rs"]
pub mod m46_tenant;

#[path = "it/m46_support.rs"]
pub mod m46_support;

#[path = "it/m46_explain.rs"]
pub mod m46_explain;

#[path = "it/m46_explain_relations.rs"]
pub mod m46_explain_relations;

#[path = "it/m46_explain_record.rs"]
pub mod m46_explain_record;

#[path = "it/m46_build_gaps.rs"]
pub mod m46_build_gaps;

#[path = "it/m46_explain_cost.rs"]
pub mod m46_explain_cost;

#[path = "it/m46_inspect_cli.rs"]
pub mod m46_inspect_cli;

#[path = "it/m46_details.rs"]
pub mod m46_details;

#[path = "it/m46_parity.rs"]
pub mod m46_parity;

#[path = "it/m46_traced_source.rs"]
pub mod m46_traced_source;

#[path = "it/m46_hypothetical_record.rs"]
pub mod m46_hypothetical_record;

#[path = "it/unlisted_writes.rs"]
pub mod unlisted_writes;
