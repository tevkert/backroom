use laravel::db::Transaction;

/// Belongs-to title sorts, null placement, `before_save`, action inputs, freshness and per-target
/// outcomes (`tests/it/m38_*.rs`).
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m38_vendors", |table| {
            table.id();
            table.string("name");
            table.string("region");
            table.boolean("active").default(true);
        })
        .await?;
    tx.schema()
        .create("m38_items", |table| {
            table.id();
            table.string("label");
            table.big_integer("vendor_id").nullable();
            table.timestamp("published_at").nullable();
            table.big_integer("rank").nullable();
            table.json("meta").nullable();
        })
        .await?;
    tx.schema()
        .create("m38_bookings", |table| {
            table.id();
            table.string("guest");
            table.big_integer("nights");
            table.big_integer("rate");
            table.big_integer("total").nullable();
            table.string("status");
            table.string("closed_by").nullable();
            table.string("code").nullable();
            table.big_integer("vendor_id").nullable();
            table.big_integer("stamp").nullable();
            table.boolean("noted").default(false);
            table.string("memo").nullable();
            table.string("pin").nullable();
        })
        .await?;
    tx.schema()
        .create("m38_booking_vendor", |table| {
            table.big_integer("booking_id");
            table.big_integer("vendor_id");
            table.unique(["booking_id", "vendor_id"]);
        })
        .await?;
    tx.schema()
        .create("m38_marks", |table| {
            table.id();
            table.string("note");
        })
        .await?;
    tx.schema()
        .create("m38_tasks", |table| {
            table.id();
            table.string("title");
            table.string("status");
            table.big_integer("vendor_id").nullable();
            table.string("note").nullable();
        })
        .await?;
    tx.schema()
        .create("m38_parcels", |table| {
            table.id();
            table.string("name");
            table.string("status");
            table.string("owner");
            table.timestamp("deleted_at").nullable();
        })
        .await?;
    Ok(())
}
