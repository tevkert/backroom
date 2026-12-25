use laravel::db::Transaction;

/// The relation read fixtures (`tests/m16_reads.rs`): shipments of a tenant, pointing at a good, with
/// parcels (a decimal weight) and labels through `shipment_label`.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m16_shipments", |table| {
            table.id();
            table.string("title");
            table.big_integer("tenant_id");
            table.big_integer("good_id").nullable();
        })
        .await?;
    tx.schema()
        .create("m16_parcels", |table| {
            table.id();
            table.big_integer("shipment_id").nullable();
            table.decimal("weight", 10, 2);
        })
        .await?;
    tx.schema()
        .create("shipment_label", |table| {
            table.foreign_id("shipment_id");
            table.foreign_id("label_id");
            table.unique(["shipment_id", "label_id"]);
        })
        .await
}
