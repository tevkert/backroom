//! Impersonation, tenancy/surfaces, agent tools/golden, delegation/tokens,
//! OAuth, panels, view-as, presentation, impersonated uploads and the
//! panel switcher integration tests, the JSON value budget on the impersonation stop, and the
//! session API's identity and CSRF rules for clients other than the SPA.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

// Zero-test helper module shared with `it_files_pages`.
#[path = "it/m17_files_fixtures.rs"]
pub mod m17_files_fixtures;

#[path = "it/agent_authority.rs"]
pub mod agent_authority;
#[path = "it/m18b_impersonation.rs"]
pub mod m18b_impersonation;
#[path = "it/m22_boot.rs"]
pub mod m22_boot;
#[path = "it/m22_claims.rs"]
pub mod m22_claims;
#[path = "it/m22_scopes.rs"]
pub mod m22_scopes;
#[path = "it/m22b_boot.rs"]
pub mod m22b_boot;
#[path = "it/m22b_reads.rs"]
pub mod m22b_reads;
#[path = "it/m22b_records.rs"]
pub mod m22b_records;
#[path = "it/m22b_surfaces.rs"]
pub mod m22b_surfaces;
#[path = "it/m23_golden.rs"]
pub mod m23_golden;
#[path = "it/m23_tools.rs"]
pub mod m23_tools;
#[path = "it/m24_delegation.rs"]
pub mod m24_delegation;
#[path = "it/m24_dry_run.rs"]
pub mod m24_dry_run;
#[path = "it/m24_personal_tokens.rs"]
pub mod m24_personal_tokens;
#[path = "it/m25_oauth.rs"]
pub mod m25_oauth;
#[path = "it/m26a_panels.rs"]
pub mod m26a_panels;
#[path = "it/m26b_view_as.rs"]
pub mod m26b_view_as;
#[path = "it/m27a_boot.rs"]
pub mod m27a_boot;
#[path = "it/m27a_presentation.rs"]
pub mod m27a_presentation;
#[path = "it/m29_impersonation.rs"]
pub mod m29_impersonation;
#[path = "it/m30_switcher.rs"]
pub mod m30_switcher;
#[path = "it/m33_impersonation.rs"]
pub mod m33_impersonation;
#[path = "it/m50_impersonation.rs"]
pub mod m50_impersonation;
#[path = "it/m72_session_api.rs"]
pub mod m72_session_api;
#[path = "it/m72g_changes.rs"]
pub mod m72g_changes;
#[path = "it/m72g_fixtures.rs"]
pub mod m72g_fixtures;
#[path = "it/m72g_races.rs"]
pub mod m72g_races;
#[path = "it/m72g_reasons.rs"]
pub mod m72g_reasons;
#[path = "it/m72g_withdraw.rs"]
pub mod m72g_withdraw;
#[path = "it/m73a_ai.rs"]
pub mod m73a_ai;
#[path = "it/m73c_assistant.rs"]
pub mod m73c_assistant;
#[path = "it/m76a_progressive.rs"]
pub mod m76a_progressive;
#[path = "it/shell_schema_etag.rs"]
pub mod shell_schema_etag;
