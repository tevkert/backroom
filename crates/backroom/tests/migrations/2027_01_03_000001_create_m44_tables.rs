use laravel::db::Transaction;

/// Reorderable lists, through tabs, per-request record sections and scatter charts
/// (`tests/it/m44_*.rs`).
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m44_books", |table| {
            table.id();
            table.string("title");
        })
        .await?;
    tx.schema()
        .create("m44_chapters", |table| {
            table.id();
            table.big_integer("book_id").nullable();
            table.string("title");
            table.big_integer("position");
        })
        .await?;
    tx.schema()
        .create("m44_categories", |table| {
            table.id();
            table.string("name");
            table.integer("position");
        })
        .await?;
    tx.schema()
        .create("m44_team_brands", |table| {
            table.id();
            table.big_integer("team_id");
            table.string("name");
            table.big_integer("position");
        })
        .await?;
    tx.schema()
        .create("m44_customers", |table| {
            table.id();
            table.string("name");
            table.big_integer("team_id").nullable();
        })
        .await?;
    tx.schema()
        .create("m44_orders", |table| {
            table.id();
            table.big_integer("customer_id").nullable();
            table.string("number");
            table.big_integer("team_id").nullable();
            table.timestamp("deleted_at").nullable();
        })
        .await?;
    tx.schema()
        .create("m44_payments", |table| {
            table.id();
            table.big_integer("order_id").nullable();
            table.big_integer("amount");
            table.string("status");
            table.big_integer("team_id").nullable();
            table.timestamp("deleted_at").nullable();
        })
        .await?;
    // The through path again, keyed and tenant-bound by UUIDs.
    tx.schema()
        .create("m44_uuid_customers", |table| {
            table.uuid("id").primary();
            table.string("name");
            table.uuid("team_id");
        })
        .await?;
    tx.schema()
        .create("m44_uuid_orders", |table| {
            table.id();
            table.uuid("customer_id").nullable();
            table.string("number");
            table.uuid("team_id");
        })
        .await?;
    tx.schema()
        .create("m44_uuid_payments", |table| {
            table.id();
            table.big_integer("order_id").nullable();
            table.big_integer("amount");
            table.uuid("team_id");
        })
        .await?;
    tx.schema()
        .create("m44_profiles", |table| {
            table.id();
            table.string("nickname");
            table.string("bio");
        })
        .await?;
    Ok(())
}
