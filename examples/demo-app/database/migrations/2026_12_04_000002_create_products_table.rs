use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("products", |table| {
            table.id();
            table.string("name");
            table.string("sku").unique();
            table.big_integer("supplier_id").nullable();
            table.text("description").nullable();
            table.decimal("price", 10, 2);
            table.big_integer("cost_cents");
            table.integer("stock").default(0);
            table.double("weight_kg").nullable();
            table.boolean("active").default(false);
            table.date("launch_on").nullable();
            table.time("restock_cutoff").nullable();
            table.date_time("next_delivery_at").nullable();
            table.uuid("supplier_ref").nullable();
            table.string("page_url").nullable();
            table.json("specs").nullable();
            table.timestamps();
        })
        .await
}
