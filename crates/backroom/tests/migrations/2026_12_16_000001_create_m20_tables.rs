use laravel::db::Transaction;

/// The binding fixtures (`tests/it/m20_binding.rs`): dossiers with columns their resources don't expose, and
/// zones keyed by text.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m20_zones", |table| {
            table.string("code").primary();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("m20_dossiers", |table| {
            table.id();
            table.string("title");
            table.big_integer("owner_id");
            table.string("ref_code");
            table.string("zone_code");
        })
        .await
}
