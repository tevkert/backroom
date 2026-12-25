use laravel::db::Transaction;

/// Relative date filters and quick filters (`tests/it/filter_within.rs`, `tests/it/quick_filters.rs`).
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("within_groups", |table| {
            table.id();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("within_events", |table| {
            table.id();
            table.string("title");
            table.big_integer("qty");
            table.date("day").nullable();
            table.date_time("local_at").nullable();
            table.timestamp("at").nullable();
            table.time("opens").nullable();
            table.big_integer("group_id").nullable();
        })
        .await?;
    tx.schema()
        .create("quick_tickets", |table| {
            table.id();
            table.string("title");
            table.string("status");
            table.string("tier");
            table.big_integer("points");
            table.boolean("urgent").default(false);
            table.date("due_on").nullable();
            table.timestamp("opened_at").nullable();
            table.big_integer("group_id").nullable();
            table.string("secret").nullable();
        })
        .await?;
    Ok(())
}
