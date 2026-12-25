use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("carriers", |table| {
            table.id();
            table.string("name");
            table.timestamps();
        })
        .await
}
