use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("orders", |table| {
            table.timestamp("archived_at").nullable();
        })
        .await
}
