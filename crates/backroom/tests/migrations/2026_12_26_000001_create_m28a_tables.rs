use laravel::db::Transaction;

/// Resource ergonomics (`tests/it/m28a_*.rs`).
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // Batch agent flags, `write.old`.
    tx.schema()
        .create("m28a_notes", |table| {
            table.id();
            table.string("title");
            table.text("body").nullable();
            table.string("status");
            table.string("secret").nullable();
        })
        .await?;
    // Presentation and forms.
    tx.schema()
        .create("m28a_teams", |table| {
            table.id();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("m28a_items", |table| {
            table.id();
            table.string("name");
            table.string("image");
            table.big_integer("size");
            table.big_integer("views");
            table.timestamp("seen_at").nullable();
            table.big_integer("stock");
            table.string("code");
            table.text("note").nullable();
            table.string("site").nullable();
            table.text("payload").nullable();
            table.string("status");
            table.string("number");
            table.string("secret_note").nullable();
            table.big_integer("team_id").nullable();
        })
        .await?;
    // Actor keys.
    tx.schema()
        .create("m28a_claims", |table| {
            table.id();
            table.string("title");
            table.big_integer("created_by");
            table.big_integer("updated_by").nullable();
            table.big_integer("assignee").nullable();
        })
        .await?;
    // Actor stamps on foreign keys to a resource.
    tx.schema()
        .create("m28a_members", |table| {
            table.id();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("m28a_tickets", |table| {
            table.id();
            table.string("title");
            table.big_integer("opened_by");
            table.big_integer("touched_by").nullable();
            table.big_integer("owner_id").nullable();
        })
        .await?;
    // Configuration sugar.
    tx.schema()
        .create("m28a_posts", |table| {
            table.id();
            table.string("title");
            table.big_integer("score");
            table.json("flags").nullable();
        })
        .await?;
    tx.schema()
        .create("m28a_tags", |table| {
            table.id();
            table.string("name");
            table.string("color");
            table.string("slug");
        })
        .await?;
    tx.schema()
        .create("m28a_post_tag", |table| {
            table.foreign_id("post_id");
            table.foreign_id("tag_id");
            table.unique(["post_id", "tag_id"]);
        })
        .await?;
    tx.schema()
        .create("m28a_comments", |table| {
            table.id();
            table.foreign_id("post_id");
            table.string("body");
        })
        .await?;
    // Actions.
    tx.schema()
        .create("m28a_tasks", |table| {
            table.id();
            table.string("title");
            table.boolean("done").default(false);
        })
        .await?;
    tx.schema()
        .create("m28a_chores", |table| {
            table.id();
            table.string("title");
            table.boolean("done").default(false);
        })
        .await
}
