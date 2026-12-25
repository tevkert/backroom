use laravel::db::Transaction;

/// Row affordances (`tests/it/m41_*.rs`).
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m41_tasks", |table| {
            table.id();
            table.string("title");
            table.string("status");
            table.string("secret").nullable();
            table.big_integer("team_id").default(1);
            table.boolean("featured").default(false);
            table.string("priority").default("normal");
            table.string("color").nullable();
            table.timestamp("deleted_at").nullable();
        })
        .await?;
    tx.schema()
        .create("m41_tenant_tasks", |table| {
            table.id();
            table.string("title");
            table.string("status");
            table.big_integer("team_id");
        })
        .await?;
    Ok(())
}
