use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m13_tags", |table| {
            table.id();
            table.string("name").unique();
            table.boolean("archived");
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("m13_pages", |table| {
            table.id();
            table.string("title");
            table.string("slug");
            table.string("owner");
            table.string("handle");
            table.timestamps();
        })
        .await
}
