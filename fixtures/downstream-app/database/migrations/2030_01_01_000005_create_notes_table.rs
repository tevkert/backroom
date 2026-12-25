use laravel::db::Transaction;

/// The custom store's rows: the store writes them with plain SQL, not through a model.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("notes", |table| {
            table.string("id").length(64).primary();
            table.string("body");
        })
        .await
}
