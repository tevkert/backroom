use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("orders", |table| {
            table.id();
            table.string("label");
            table.string("status");
            table.decimal("total", 10, 2);
            table.big_integer("quantity").nullable();
            table.double("rating").nullable();
            table.date("placed_on");
            table.date_time("shipped_at").nullable();
            table.string("secret_note").nullable();
            table.timestamps();
        })
        .await
}
