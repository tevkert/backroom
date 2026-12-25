use laravel::db::Transaction;

/// List shape (`tests/it/m42_*.rs`).
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m42_customers", |table| {
            table.id();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("m42_orders", |table| {
            table.id();
            table.string("title");
            table.string("status").default("new");
            table.boolean("paid").default(false);
            table.big_integer("customer_id").nullable();
            table.date("placed_on").nullable();
            table.date_time("placed_local").nullable();
            table.timestamp("placed_at").nullable();
            table.decimal("total", 12, 2).default(0);
            table.decimal("budget", 12, 2).nullable();
            table.big_integer("qty").default(0);
            table.big_integer("cap").nullable();
            table.double("weight").nullable();
            table.big_integer("risk").nullable();
            table.time("opens").nullable();
            table.string("note").nullable();
        })
        .await?;
    tx.schema()
        .create("m42_amounts", |table| {
            table.id();
            table.decimal("amount", 20, 2);
        })
        .await?;
    tx.schema()
        .create("m42_brands", |table| {
            table.string("code").primary();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("m42_goods", |table| {
            table.id();
            table.string("title");
            table.string("brand_code").nullable();
        })
        .await?;
    Ok(())
}
