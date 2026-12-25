use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("vendors", |table| {
            table.id();
            table.string("name");
            table.string("code");
            table.timestamp("archived_at").nullable();
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("parts", |table| {
            table.id();
            table.string("name");
            table.string("sku");
            table.string("status");
            table.decimal("price", 10, 2);
            table.big_integer("stock");
            table.boolean("active");
            table.string("owner_email");
            table.string("secret").nullable();
            table.json("specs").nullable();
            table.uuid("tracking").nullable();
            table.big_integer("vendor_id").nullable();
            table.string("vendor_code").nullable();
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("hits", |table| {
            table.id();
            table.string("path");
            table.big_integer("status");
            table.timestamps();
        })
        .await
}
