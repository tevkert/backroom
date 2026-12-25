use laravel::db::Transaction;

/// Record widgets (`tests/it/m17_record_widgets.rs`): soft-deleting products, and their
/// orders, owned by a team (the orders' own list scope).
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m17_rw_products", |table| {
            table.id();
            table.string("name");
            table.string("status");
            table.big_integer("stock");
            table.big_integer("price_cents");
            table.string("secret");
            table.timestamp("deleted_at").nullable();
        })
        .await?;
    tx.schema()
        .create("m17_rw_orders", |table| {
            table.id();
            table.foreign_id("product_id");
            table.string("owner");
            table.big_integer("quantity");
        })
        .await
}
