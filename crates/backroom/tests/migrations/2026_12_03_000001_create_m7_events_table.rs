use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("events", |table| {
            table.id();
            table.string("type");
            table.string("kind").nullable();
            table.string("secret").nullable();
            table.integer("priority").default(0);
            table.string("note").nullable();
        })
        .await
}
