use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("crews", |table| {
            table.id();
            table.string("name");
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("shipments", |table| {
            table.id();
            table.string("number");
            table.string("status");
            table.big_integer("quantity");
            table.string("customer_email");
            table.big_integer("crew_id").nullable();
            table.boolean("active");
            table.json("specs").nullable();
            table.timestamps();
        })
        .await
}
