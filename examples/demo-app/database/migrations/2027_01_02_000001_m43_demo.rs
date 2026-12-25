use laravel::db::Transaction;

/// An order's lines (each a product, a quantity and a unit price, in order), edited inline on the
/// order's form. Each existing order gets one line from its own product and quantity.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("order_lines", |table| {
            table.id();
            table.uuid("order_id").index();
            table.foreign_id("product_id").index();
            table.integer("quantity");
            table.big_integer("unit_price_cents");
            table.big_integer("position").nullable();
            table.timestamps();
        })
        .await?;
    tx.query(
        "insert into order_lines (order_id, product_id, quantity, unit_price_cents, position, created_at, updated_at) \
         select orders.id, orders.product_id, orders.quantity, round(products.price * 100), 1, orders.created_at, orders.updated_at \
         from orders join products on products.id = orders.product_id",
    )
    .statement()
    .await?;
    Ok(())
}
