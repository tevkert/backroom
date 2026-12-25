use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("authors", |table| {
            table.id();
            table.string("name");
            table.string("email");
            table.string("password");
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("books", |table| {
            table.id();
            table.string("title");
            table.decimal("price", 10, 2);
            table.time("opens_at").nullable();
            table.date_time("launch_at").nullable();
            table.big_integer("author_id").nullable();
            table.string("status");
            table.timestamp("published_at").nullable();
            table.timestamps();
        })
        .await
}
