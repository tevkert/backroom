use laravel::db::Transaction;

/// The file fixtures (`tests/it/m17_*.rs`): products with an image and a manual, and suppliers with a contract;
/// the file columns hold storage keys.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m17_products", |table| {
            table.id();
            table.string("name");
            table.string("status").default("active");
            table.string("image").nullable();
            table.string("manual").nullable();
            table.string("sheet").default("");
            table.timestamp("deleted_at").nullable();
        })
        .await?;
    tx.schema()
        .create("m17_suppliers", |table| {
            table.id();
            table.string("name");
            table.string("contract").nullable();
            table.string("scan").nullable();
        })
        .await?;
    // `m17_files_writes`: a supplier's tags, whose relation hook may clear the contract.
    tx.schema()
        .create("m17_tags", |table| {
            table.id();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("m17_supplier_tag", |table| {
            table.foreign_id("supplier_id");
            table.foreign_id("tag_id");
            table.unique(["supplier_id", "tag_id"]);
        })
        .await?;
    // `m17_record_links`: gadgets whose record links read their columns.
    tx.schema()
        .create("m17_gadgets", |table| {
            table.id();
            table.string("name");
            table.string("sku");
            table.string("team");
            table.string("code");
            table.string("secret");
            table.big_integer("parent").nullable();
            table.timestamp("deleted_at").nullable();
        })
        .await?;
    // `m17_pages_sections`: one settings row behind a page section.
    tx.schema()
        .create("m17_settings", |table| {
            table.id();
            table.string("shop_name");
            table.string("support_email");
            table.boolean("maintenance").default(false);
            table.string("note").default("");
        })
        .await
}
