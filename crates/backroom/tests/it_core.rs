//! Core kernel, CRUD, lists, views, exports, routes, SPA, MCP basics, metrics and widgets integration tests.
//! Modules live in `tests/it/` and share `backroom-test-support` (`common`) so `migrations!()` has
//! one build fingerprint across all split binaries.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/approvals.rs"]
pub mod approvals;
#[path = "it/commands.rs"]
pub mod commands;
#[path = "it/filter_within.rs"]
pub mod filter_within;
#[path = "it/hardening.rs"]
pub mod hardening;
#[path = "it/kernel.rs"]
pub mod kernel;
#[path = "it/m10.rs"]
pub mod m10;
#[path = "it/m11.rs"]
pub mod m11;
#[path = "it/m12.rs"]
pub mod m12;
#[path = "it/m12_boot.rs"]
pub mod m12_boot;
#[path = "it/m12_columns.rs"]
pub mod m12_columns;
#[path = "it/m12_export.rs"]
pub mod m12_export;
#[path = "it/m12_lists.rs"]
pub mod m12_lists;
#[path = "it/m12_named.rs"]
pub mod m12_named;
#[path = "it/m12_review.rs"]
pub mod m12_review;
#[path = "it/m12_views.rs"]
pub mod m12_views;
#[path = "it/m35_boot.rs"]
pub mod m35_boot;
#[path = "it/m7.rs"]
pub mod m7;
#[path = "it/m76b_schema_slices.rs"]
pub mod m76b_schema_slices;
#[path = "it/m8.rs"]
pub mod m8;
#[path = "it/m9.rs"]
pub mod m9;
#[path = "it/mcp.rs"]
pub mod mcp;
#[path = "it/quick_filters.rs"]
pub mod quick_filters;
#[path = "it/review_m3.rs"]
pub mod review_m3;
#[path = "it/review_m4.rs"]
pub mod review_m4;
#[path = "it/review_m5.rs"]
pub mod review_m5;
#[path = "it/review_m6.rs"]
pub mod review_m6;
#[path = "it/routes.rs"]
pub mod routes;
#[path = "it/spa.rs"]
pub mod spa;
#[path = "it/storage_schema.rs"]
pub mod storage_schema;
#[path = "it/surfaces.rs"]
pub mod surfaces;
