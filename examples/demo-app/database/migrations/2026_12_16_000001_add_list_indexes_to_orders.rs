use laravel::db::Transaction;

/// The indexes the orders list and its dashboard read, as an example to copy. The default
/// sort (`placed_on`, then the key) and every date-ranged metric read `(placed_on, id)`; the views
/// and the status filter read `(status, placed_on, id)`, which keeps their sort; the customer filter
/// reads `customer_email`.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("orders", |table| {
            table.index(["placed_on", "id"]).name("idx_orders_placed");
            table.index(["status", "placed_on", "id"]).name("idx_orders_status_placed");
            table.index(["customer_email"]).name("idx_orders_customer");
        })
        .await
}
