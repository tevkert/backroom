use laravel::db::Transaction;

/// A person's panel language (`en`, `ru`, or none: the browser's).
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("users", |table| {
            table.string("locale").nullable();
        })
        .await
}
