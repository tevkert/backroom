use laravel::db::Transaction;

/// Per-actor relation aggregate filters (`tests/it/m27b_aggregates.rs`).
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m27b_agg_customers", |table| {
            table.id();
            table.string("name");
            table.string("region");
        })
        .await?;
    tx.schema()
        .create("m27b_agg_products", |table| {
            table.id();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("m27b_agg_orders", |table| {
            table.id();
            table.big_integer("product_id").nullable();
            table.big_integer("customer_id").nullable();
            table.string("created_by");
            table.string("status");
            table.big_integer("qty");
            table.string("note");
        })
        .await
}
