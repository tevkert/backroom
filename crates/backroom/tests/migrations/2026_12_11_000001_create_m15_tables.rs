use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m15_items", |table| {
            table.id();
            table.string("name");
            table.string("status");
            table.timestamps();
        })
        .await
}
