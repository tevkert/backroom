use laravel::db::Transaction;

/// The latest-panel and audit-projection fixtures (`tests/m16_latest_audit.rs`): shops and their
/// sales of a tenant; bins of a tenant ↔ things of a tenant through `bin_thing` and `bin_secret`.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m16_shops", |table| {
            table.id();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("m16_sales", |table| {
            table.id();
            table.foreign_id("shop_id");
            table.timestamp("placed_at");
            table.big_integer("total");
            table.big_integer("tenant_id");
            table.string("note");
            table.string("code");
        })
        .await?;
    tx.schema()
        .create("m16_bins", |table| {
            table.id();
            table.string("name");
            table.big_integer("tenant_id");
        })
        .await?;
    tx.schema()
        .create("m16_things", |table| {
            table.id();
            table.string("name");
            table.big_integer("tenant_id");
        })
        .await?;
    for pivot in ["bin_thing", "bin_secret"] {
        tx.schema()
            .create(pivot, |table| {
                table.foreign_id("bin_id");
                table.foreign_id("thing_id");
                table.unique(["bin_id", "thing_id"]);
            })
            .await?;
    }
    Ok(())
}
