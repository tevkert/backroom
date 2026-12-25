use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("products", |table| {
            table.id();
            table.string("sku").unique();
            table.string("name");
            table.decimal("price", 10, 2);
            table.decimal("sale_price", 10, 2).nullable();
            table.date("sale_ends_on").nullable();
            table.integer("stock").default(0);
            table.timestamps();
        })
        .await
}
