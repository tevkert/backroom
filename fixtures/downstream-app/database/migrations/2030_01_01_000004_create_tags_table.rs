use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("tags", |table| {
            table.id();
            table.string("name");
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("shipment_tag", |table| {
            table.foreign_id("shipment_id");
            table.foreign_id("tag_id");
            table.primary(["shipment_id", "tag_id"]);
        })
        .await
}
