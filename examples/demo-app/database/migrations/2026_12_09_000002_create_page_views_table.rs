use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("page_views", |table| {
            table.id();
            table.string("path");
            table.string("referrer").nullable();
            table.integer("status");
            table.integer("duration_ms");
            table.big_integer("user_id").nullable();
            table.timestamp("created_at");
        })
        .await
}
