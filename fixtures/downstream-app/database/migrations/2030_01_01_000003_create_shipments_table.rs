use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("shipments", |table| {
            table.id();
            table.string("reference").unique();
            table.foreign_id("carrier_id").nullable();
            table.string("status");
            table.integer("deliveries").default(0);
            table.integer("route_version").default(0);
            table.integer("recalculations").default(0);
            table.string("label").nullable();
            table.timestamps();
            table.timestamp("deleted_at").nullable();
        })
        .await
}
