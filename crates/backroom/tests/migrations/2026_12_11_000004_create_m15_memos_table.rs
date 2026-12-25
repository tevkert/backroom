use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m15_memos", |table| {
            table.id();
            table.string("title");
            table.string("team");
            table.timestamps();
        })
        .await
}
