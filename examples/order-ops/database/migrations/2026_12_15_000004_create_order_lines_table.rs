use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("order_lines", |table| {
            table.id();
            table.foreign_id("order_id").index().constrained().cascade_on_delete();
            table.foreign_id("product_id").index().constrained().restrict_on_delete();
            table.integer("quantity");
            table.big_integer("position").nullable();
            table.timestamps();
        })
        .await
}
