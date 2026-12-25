use laravel::db::Transaction;

/// The time fixtures (`tests/it/m20_time.rs`): ticks at day edges.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m20_ticks", |table| {
            table.id();
            table.string("label");
            table.timestamp("at");
            table.timestamps();
        })
        .await
}
