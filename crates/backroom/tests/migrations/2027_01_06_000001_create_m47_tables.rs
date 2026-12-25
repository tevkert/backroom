use laravel::db::Transaction;

/// Tenant-bound docs with inline parts, both linking to tenant-bound targets, and global tags
/// (`tests/it/m47_fixtures.rs`): what a save's preview shows.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m47_targets", |table| {
            table.id();
            table.integer("team_id");
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("m47_tags", |table| {
            table.id();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("m47_docs", |table| {
            table.id();
            table.integer("team_id");
            table.string("title");
            table.integer("qty").default(0);
            table.integer("total").default(0);
            table.integer("target_id").nullable();
            table.integer("seed_id").nullable();
            table.string("secret").nullable();
            table.string("note").nullable();
        })
        .await?;
    tx.schema()
        .create("m47_doc_tag", |table| {
            table.foreign_id("doc_id");
            table.foreign_id("tag_id");
            table.unique(["doc_id", "tag_id"]);
        })
        .await?;
    tx.schema()
        .create("m47_parts", |table| {
            table.id();
            table.integer("team_id");
            table.integer("doc_id").nullable();
            table.integer("target_id").nullable();
            table.string("label");
            table.integer("qty").default(0);
            table.string("secret").nullable();
            table.integer("position").nullable();
        })
        .await?;
    Ok(())
}
