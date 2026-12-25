use laravel::db::Transaction;

/// The structured, Markdown, toggle and conditional columns the demo shows.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("products", |table| {
            table.json("variants").default("[]");
            table.json("attributes").default("{}");
            table.json("channels").default("[]");
            table.json("labels").default("[]");
            table.date("discontinued_on").nullable();
        })
        .await?;
    tx.schema()
        .alter("articles", |table| {
            table.json("seo").nullable();
            table.timestamp("featured_since").nullable();
            table.text("review_note").nullable();
        })
        .await?;
    tx.schema()
        .alter("orders", |table| {
            table.string("gift_message").nullable();
            table.string("refund_reason").nullable();
        })
        .await?;
    tx.schema()
        .alter("suppliers", |table| {
            table.date("verified_on").nullable();
        })
        .await
}
