use laravel::db::Transaction;

/// A customer's scoped list (`customer_email = ?`, sorted by `placed_on`, then the key)
/// reads `(customer_email, placed_on, id)` in order, so a customer with many orders never sorts
/// them. It replaces the plain `customer_email` index, which it covers. Guarded: MySQL commits each
/// DDL statement, so a partial run completes on the next.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_index("orders", "idx_orders_customer_placed").await? {
        tx.schema()
            .alter("orders", |table| {
                table
                    .index(["customer_email", "placed_on", "id"])
                    .name("idx_orders_customer_placed");
            })
            .await?;
    }
    if tx.schema().has_index("orders", "idx_orders_customer").await? {
        tx.schema()
            .alter("orders", |table| table.drop_index("idx_orders_customer"))
            .await?;
    }
    Ok(())
}
