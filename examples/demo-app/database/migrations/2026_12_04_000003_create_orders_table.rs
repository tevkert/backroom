use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("orders", |table| {
            table.uuid("id").primary();
            table.string("number").unique();
            table.big_integer("product_id").index();
            table.string("customer_email");
            table.integer("quantity");
            table.big_integer("total_cents");
            table.string("status");
            table.date("placed_on");
            table.date_time("pickup_at").nullable();
            table.boolean("gift").default(false);
            table.timestamps();
        })
        .await
}
