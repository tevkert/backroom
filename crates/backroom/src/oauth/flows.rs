//! One-time authorization codes and download grants (`backroom_oauth_flows`),
//! found by the hash of their secret, never by the secret.

/// The table.
pub(crate) const TABLE: &str = "backroom_oauth_flows";

/// The table's columns; the migration adds its indexes.
pub(crate) fn define(table: &mut laravel::db::schema::Blueprint) {
    table.string("id").length(64).primary();
    table.string("panel").length(128).default("main");
    table.string("kind").length(16);
    table.string("secret_hash").length(64);
    table.string("client_id").length(64).nullable();
    table.text("redirect_uri").nullable();
    table.string("code_challenge").length(64).nullable();
    table.string("resource").length(16).nullable();
    table.string("owner_id").length(128).nullable();
    table.string("access_mode").length(16).nullable();
    table.big_integer("ttl_seconds").nullable();
    table.string("label").length(100).nullable();
    table.string("token_id").length(64).nullable();
    table.text("target_json").nullable();
    table.timestamp("expires_at");
    table.timestamp("consumed_at").nullable();
    table.timestamp("created_at");
}

/// A row of `backroom_oauth_flows`: a code (`kind = 'code'`) or a download grant
/// (`kind = 'download'`).
#[laravel::model::model(table = "backroom_oauth_flows")]
pub(crate) struct Flow {
    pub(crate) id: String,
    pub(crate) kind: String,
    pub(crate) secret_hash: String,
    pub(crate) client_id: Option<String>,
    pub(crate) redirect_uri: Option<String>,
    pub(crate) code_challenge: Option<String>,
    pub(crate) resource: Option<String>,
    pub(crate) owner_id: Option<String>,
    pub(crate) access_mode: Option<String>,
    pub(crate) ttl_seconds: Option<i64>,
    pub(crate) label: Option<String>,
    pub(crate) token_id: Option<String>,
    pub(crate) target_json: Option<String>,
    pub(crate) expires_at: laravel::time::Timestamp,
    pub(crate) consumed_at: Option<laravel::time::Timestamp>,
    pub(crate) created_at: laravel::time::Timestamp,
    /// The panel that issued it.
    pub(crate) panel: String,
}

/// An authorization code's kind.
pub(crate) const CODE: &str = "code";
/// A download grant's kind.
pub(crate) const DOWNLOAD: &str = "download";

/// On SQLite, which has no row locks, a write that matches nothing takes the writer lock before
/// the reads that follow (as `approvals::lock_row` does); elsewhere nothing: the caller's
/// `lock_for_update` read locks the row.
pub(crate) async fn writer_lock(table: &str) -> crate::context::BackroomResult<()> {
    if crate::relations::plan::driver(None)? == laravel::db::Driver::Sqlite {
        laravel::db::table(table)
            .filter(laravel::db::raw!("0"))
            .update(laravel::db::Values::new().set("id", laravel::db::col("id")))
            .await?;
    }
    Ok(())
}

/// Whether client `id` holds an unexpired code (such a client is never evicted). A plain
/// read, so it takes no gap locks: callers make it the first consistent read of a transaction
/// that already holds the client's row, so MySQL's snapshot starts behind that lock.
pub(crate) async fn client_has_live_code(panel: &str, client_id: &str) -> crate::context::BackroomResult<bool> {
    Ok(Flow::query()
        .filter(
            Flow::panel.eq(panel)
                & Flow::client_id.eq(client_id)
                & Flow::kind.eq(CODE)
                & Flow::expires_at.gt(crate::clock::timestamp()),
        )
        .exists()
        .await?)
}
