use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("categories", |table| {
            table.id();
            table.string("name");
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("posts", |table| {
            table.id();
            table.string("headline");
            table.text("body");
            table.string("status");
            table.big_integer("author_id").nullable();
            table.big_integer("category_id").nullable();
            table.json("tags");
            table.string("api_token").nullable();
            table.timestamp("published_at").nullable();
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("settings", |table| {
            table.string("key").primary();
            table.string("value");
        })
        .await?;
    tx.schema()
        .create("ledgers", |table| {
            table.id();
            table.decimal("amount", 10, 2);
            table.string("memo").nullable();
        })
        .await
}
