use laravel::db::Transaction;

/// Inline child rows (`tests/it/m43_*.rs`).
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m43_invoices", |table| {
            table.id();
            table.string("title");
            table.big_integer("total_cents").default(0);
            table.string("seen").nullable();
        })
        .await?;
    tx.schema()
        .create("m43_invoice_product", |table| {
            table.foreign_id("invoice_id");
            table.foreign_id("product_id");
            table.unique(["invoice_id", "product_id"]);
        })
        .await?;
    tx.schema()
        .create("m43_products", |table| {
            table.id();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("m43_lines", |table| {
            table.id();
            table.big_integer("invoice_id").nullable();
            table.big_integer("product_id").nullable();
            table.string("sku").nullable();
            table.big_integer("quantity").default(1);
            table.big_integer("unit_cents").default(0);
            table.big_integer("position").nullable();
            table.string("secret").nullable();
            table.string("code").nullable();
        })
        .await?;
    tx.schema()
        .create("m43_memos", |table| {
            table.id();
            table.big_integer("invoice_id").nullable();
            table.string("body");
            table.timestamp("deleted_at").nullable();
        })
        .await?;
    tx.schema()
        .create("m43_binders", |table| {
            table.id();
            table.string("title");
            table.timestamp("deleted_at").nullable();
        })
        .await?;
    tx.schema()
        .create("m43_sheets", |table| {
            table.id();
            table.big_integer("binder_id").nullable();
            table.string("body");
            table.big_integer("rank").nullable();
        })
        .await?;
    tx.schema()
        .create("m43_team_invoices", |table| {
            table.id();
            table.big_integer("team_id");
            table.string("title");
        })
        .await?;
    tx.schema()
        .create("m43_team_products", |table| {
            table.id();
            table.big_integer("team_id");
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("m43_team_lines", |table| {
            table.id();
            table.big_integer("team_id");
            table.big_integer("invoice_id").nullable();
            table.big_integer("product_id").nullable();
            table.string("sku").nullable();
            table.big_integer("position").nullable();
        })
        .await?;
    Ok(())
}
