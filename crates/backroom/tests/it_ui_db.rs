//! i18n, rich forms, dashboards, database compat, and notices/tokens integration tests.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m18a_i18n.rs"]
pub mod m18a_i18n;
#[path = "it/m19a_boot.rs"]
pub mod m19a_boot;
#[path = "it/m19a_conditions.rs"]
pub mod m19a_conditions;
#[path = "it/m19a_layout.rs"]
pub mod m19a_layout;
#[path = "it/m19a_markdown.rs"]
pub mod m19a_markdown;
#[path = "it/m19a_masking.rs"]
pub mod m19a_masking;
#[path = "it/m19a_shapes.rs"]
pub mod m19a_shapes;
#[path = "it/m19b_boot.rs"]
pub mod m19b_boot;
#[path = "it/m19b_dashboards.rs"]
pub mod m19b_dashboards;
#[path = "it/m20_binding.rs"]
pub mod m20_binding;
#[path = "it/m20_busy.rs"]
pub mod m20_busy;
#[path = "it/m20_claims.rs"]
pub mod m20_claims;
#[path = "it/m20_large.rs"]
pub mod m20_large;
#[path = "it/m20_mysql.rs"]
pub mod m20_mysql;
#[path = "it/m20_time.rs"]
pub mod m20_time;
#[path = "it/m21_approval_notices.rs"]
pub mod m21_approval_notices;
#[path = "it/m21_approval_sql.rs"]
pub mod m21_approval_sql;
#[path = "it/m21_live_tokens.rs"]
pub mod m21_live_tokens;
#[path = "it/m21_snapshots.rs"]
pub mod m21_snapshots;
#[path = "it/m55_layout.rs"]
pub mod m55_layout;
#[path = "it/m72h_languages.rs"]
pub mod m72h_languages;
