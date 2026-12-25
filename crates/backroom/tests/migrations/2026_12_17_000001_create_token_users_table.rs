use laravel::db::Transaction;

/// The people test tokens name, for panels without their own actor resolver (`common`'s
/// default resolver reads it): `user:<id>` → comma-separated roles.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("token_users", |table| {
            table.string("actor_id").length(128).primary();
            table.string("roles").length(512);
        })
        .await
}
