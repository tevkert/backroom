use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("tickets", |table| {
            table.id();
            table.string("title");
            table.string("status");
            table.string("priority");
            table.string("internal_code").nullable();
            table.string("note").nullable();
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("memos", |table| {
            table.id();
            table.string("title");
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("vaults", |table| {
            table.id();
            table.string("title");
            table.timestamps();
        })
        .await
}
