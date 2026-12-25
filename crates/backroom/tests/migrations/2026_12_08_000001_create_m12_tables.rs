use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("gadgets", |table| {
            table.id();
            table.string("name");
            table.decimal("price", 10, 2);
            table.big_integer("stock");
            table.big_integer("discount").nullable();
            table.string("code").nullable();
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("bins", |table| {
            table.id();
            table.string("name");
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("vouchers", |table| {
            table.id();
            table.string("title");
            table.timestamps();
        })
        .await
}
