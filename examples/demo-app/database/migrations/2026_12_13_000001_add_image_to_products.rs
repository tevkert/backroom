use laravel::db::Transaction;

/// A product's image (a storage key backroom manages; the panel never shows the key).
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("products", |table| {
            table.string("image").nullable();
        })
        .await
}
