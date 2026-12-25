use laravel::db::Transaction;

/// Explore aggregates (`tests/it/m40_*.rs`).
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m40_customers", |table| {
            table.id();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("m40_orders", |table| {
            table.id();
            table.string("title");
            table.string("status").nullable();
            table.boolean("rush").default(false);
            table.string("country").nullable();
            table.decimal("total", 12, 2);
            table.big_integer("qty");
            table.string("email");
            table.timestamp("placed_at");
            table.date("placed_on");
            table.string("owner");
            table.big_integer("secret");
            table.big_integer("internal");
            table.string("note").nullable();
            table.string("code").nullable();
            table.string("size").nullable();
            table.string("grade").nullable();
            table.json("payload").nullable();
            table.big_integer("customer_id").nullable();
            table.timestamp("deleted_at").nullable();
        })
        .await?;
    tx.schema()
        .create("m40_ledger", |table| {
            table.id();
            table.string("kind");
            table.big_integer("amount");
            table.timestamp("booked_at");
        })
        .await?;
    tx.schema()
        .create("m40_probes", |table| {
            table.id();
            table.string("label");
            table.big_integer("amount");
            table.timestamp("seen_at");
            table.string("token").nullable();
            table.string("secret").nullable();
            table.string("opened").nullable();
            table.json("blob").nullable();
            table.big_integer("customer_id").nullable();
        })
        .await?;
    Ok(())
}
