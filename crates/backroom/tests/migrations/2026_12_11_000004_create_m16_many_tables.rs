use laravel::db::Transaction;

/// The many-to-many read fixtures (`tests/m16_many.rs`): posts of a tenant ↔ topics (some hidden,
/// some in trash) through `post_topic`, which has an unconditional unique index on its two keys.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m16_posts", |table| {
            table.id();
            table.string("title");
            table.big_integer("tenant_id");
        })
        .await?;
    tx.schema()
        .create("m16_topics", |table| {
            table.id();
            table.string("name");
            table.boolean("hidden").default(false);
            table.timestamp("deleted_at").nullable();
        })
        .await?;
    tx.schema()
        .create("post_topic", |table| {
            table.foreign_id("post_id");
            table.foreign_id("topic_id");
            table.unique(["post_id", "topic_id"]);
        })
        .await
}
