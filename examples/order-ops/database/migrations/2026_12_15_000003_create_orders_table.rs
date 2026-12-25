use laravel::db::Transaction;

/// Orders. `seq` and `number` are unique here and nowhere else: two creates that pick the same
/// next number at once make the second fail on the index, and the person saves again.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("orders", |table| {
            table.id();
            table.big_integer("seq").unique();
            table.string("number").unique();
            table.string("customer");
            table.string("reference").nullable();
            table.foreign_id("product_id").index().constrained().restrict_on_delete();
            table.integer("quantity");
            table.string("warehouse");
            table.string("status").index();
            table.date("placed_on");
            table.big_integer("total_cents");
            table.string("delivery_note").nullable();
            table.text("notes").nullable();
            table.timestamps();
        })
        .await
}
