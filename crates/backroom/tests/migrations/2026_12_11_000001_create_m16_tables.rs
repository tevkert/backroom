use laravel::db::Transaction;

/// The relation fixture tables (`tests/m16_fixtures`): articles ↔ tags, articles ↔ articles (related), and
/// products ↔ categories through the `category_product` join row. Every pivot has an unconditional
/// unique index on its two key columns.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m16_articles", |table| {
            table.id();
            table.string("title");
        })
        .await?;
    tx.schema()
        .create("m16_tags", |table| {
            table.id();
            table.string("name");
            table.boolean("featured").default(false);
        })
        .await?;
    tx.schema()
        .create("article_tag", |table| {
            table.foreign_id("article_id");
            table.foreign_id("tag_id");
            table.unique(["article_id", "tag_id"]);
        })
        .await?;
    tx.schema()
        .create("article_related", |table| {
            table.foreign_id("article_id");
            table.foreign_id("related_id");
            table.unique(["article_id", "related_id"]);
        })
        .await?;
    tx.schema()
        .create("m16_products", |table| {
            table.id();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("m16_categories", |table| {
            table.id();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("category_product", |table| {
            table.foreign_id("product_id");
            table.foreign_id("category_id");
            table.integer("position").default(0);
            table.timestamp("created_at");
            table.unique(["product_id", "category_id"]);
        })
        .await?;
    query_shape_tables(tx).await
}

/// The query-shape fixtures: suppliers ← goods ← orders, docs ↔ labels through a pivot that
/// has its own `tenant_id`, a self-relation on notes, and a source table literally named `__br_r1`.
async fn query_shape_tables(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m16_suppliers", |table| {
            table.id();
            table.string("name");
            table.string("region");
            table.timestamp("deleted_at").nullable();
        })
        .await?;
    tx.schema()
        .create("m16_goods", |table| {
            table.id();
            table.string("name");
            table.string("code");
            table.big_integer("stock");
            table.boolean("hidden");
            table.big_integer("supplier_id").nullable();
            table.timestamp("deleted_at").nullable();
        })
        .await?;
    tx.schema()
        .create("m16_orders", |table| {
            table.id();
            table.string("number");
            table.big_integer("good_id").nullable();
        })
        .await?;
    tx.schema()
        .create("m16_docs", |table| {
            table.id();
            table.string("title");
        })
        .await?;
    tx.schema()
        .create("m16_labels", |table| {
            table.id();
            table.string("name");
            table.big_integer("tenant_id");
            table.boolean("featured");
            table.big_integer("weight");
        })
        .await?;
    tx.schema()
        .create("doc_label", |table| {
            table.foreign_id("doc_id");
            table.foreign_id("label_id");
            table.big_integer("tenant_id");
            table.unique(["doc_id", "label_id"]);
        })
        .await?;
    tx.schema()
        .create("m16_notes", |table| {
            table.id();
            table.string("title");
            table.boolean("hidden");
        })
        .await?;
    tx.schema()
        .create("note_links", |table| {
            table.foreign_id("note_id");
            table.foreign_id("linked_id");
            table.unique(["note_id", "linked_id"]);
        })
        .await?;
    tx.schema()
        .create("__br_r1", |table| {
            table.id();
            table.string("name");
            table.big_integer("good_id").nullable();
        })
        .await?;
    tx.schema()
        .create("m16_slots", |table| {
            table.id();
            table.string("name");
            table.big_integer("bin_id").nullable();
        })
        .await
}
