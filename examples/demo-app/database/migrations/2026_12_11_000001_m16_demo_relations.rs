use laravel::db::Transaction;

/// The demo's relation tables: tags and the two article pivots, products in categories, and trashed
/// products. Every pivot has an unconditional unique index on its two key columns, which a
/// writable relation needs (and the read-only ones keep clean).
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("tags", |table| {
            table.id();
            table.string("name").unique();
            table.boolean("featured").default(false);
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("article_tag", |table| {
            table.foreign_id("article_id");
            table.foreign_id("tag_id").index();
            table.unique(["article_id", "tag_id"]);
        })
        .await?;
    tx.schema()
        .create("article_related", |table| {
            table.foreign_id("article_id");
            table.foreign_id("related_id").index();
            table.unique(["article_id", "related_id"]);
        })
        .await?;
    // A data-holding pivot: a position (filled in by default), when the product was placed, and
    // the tenant the placement belongs to (the demo has one).
    tx.schema()
        .create("category_product", |table| {
            table.foreign_id("product_id");
            table.foreign_id("category_id").index();
            table.integer("position").default(0);
            table.timestamp("created_at");
            table.big_integer("tenant_id").default(1);
            table.unique(["product_id", "category_id"]);
        })
        .await?;
    tx.schema()
        .alter("products", |table| {
            table.soft_deletes();
        })
        .await
}
