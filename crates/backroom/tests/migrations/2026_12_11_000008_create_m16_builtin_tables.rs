use laravel::db::Transaction;

/// The relation built-in fixtures (`tests/m16_builtins.rs`): folders that go to trash, linked to
/// `m16_many`'s topics through `folder_topic`, which has an unconditional unique index on its two
/// keys.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m16_folders", |table| {
            table.id();
            table.string("title");
            table.timestamp("deleted_at").nullable();
        })
        .await?;
    tx.schema()
        .create("folder_topic", |table| {
            table.foreign_id("folder_id");
            table.foreign_id("topic_id");
            table.unique(["folder_id", "topic_id"]);
        })
        .await
}
