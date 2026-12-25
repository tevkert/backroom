use laravel::db::Transaction;

/// Grouped analytics (`tests/it/m27b_*.rs`).
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // Ranges.
    tx.schema()
        .create("m27b_range_sales", |table| {
            table.id();
            table.big_integer("amount");
            table.date("sold_on");
        })
        .await?;
    tx.schema()
        .create("m27b_range_boot", |table| {
            table.id();
            table.date("made_on");
        })
        .await?;
    // Buckets.
    tx.schema()
        .create("m27b_visits", |table| {
            table.id();
            table.string("visitor");
            table.decimal("price", 12, 2);
            table.timestamp("at");
        })
        .await?;
    // Civil columns on a zoned panel.
    tx.schema()
        .create("m27b_civil_sales", |table| {
            table.id();
            table.big_integer("amount");
            table.date("sold_on");
            table.date_time("sold_at");
        })
        .await?;
    // Grouping.
    tx.schema()
        .create("m27b_hits", |table| {
            table.id();
            table.string("channel").nullable();
            table.big_integer("amount");
            table.timestamp("at");
            table.json("meta").nullable();
            table.boolean("flagged").default(false);
        })
        .await?;
    // List widgets.
    tx.schema()
        .create("m27b_tickets", |table| {
            table.id();
            table.string("title");
            table.string("status");
            table.big_integer("points");
            table.timestamp("opened_at");
            table.timestamp("created_at").nullable();
            table.timestamp("updated_at").nullable();
            table.timestamp("deleted_at").nullable();
        })
        .await
}
