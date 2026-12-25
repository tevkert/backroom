use laravel::db::Transaction;

/// The markdown and layout fixtures (`tests/it/m19a_markdown.rs`, `tests/it/m19a_layout.rs`): posts
/// with a Markdown body and presence toggles, and a laid-out catalog item.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("md_posts", |table| {
            table.id();
            table.string("title");
            table.text("body");
            table.text("summary").nullable();
            table.timestamp("featured_since").nullable();
            table.date("verified_on").nullable();
        })
        .await?;
    tx.schema()
        .create("l_items", |table| {
            table.id();
            table.string("name");
            table.string("sku");
            table.text("description").nullable();
            table.string("note").nullable();
            table.string("secret").nullable();
            table.boolean("active").default(true);
            table.integer("cost_cents").nullable();
        })
        .await?;
    Ok(())
}
