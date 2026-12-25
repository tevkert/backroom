use laravel::db::Transaction;

/// Governed bulk imports (`tests/it/m39_*.rs`).
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m39_customers", |table| {
            table.id();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("m39_orders", |table| {
            table.id();
            table.string("number").unique();
            table.string("status");
            table.big_integer("quantity");
            table.decimal("total", 10, 2).nullable();
            table.string("note").nullable();
            table.boolean("paid").default(false);
            table.timestamp("shipped_at").nullable();
            table.string("secret").nullable();
            table.string("region");
            table.string("pin").nullable();
            table.json("meta").nullable();
            table.timestamp("deleted_at").nullable();
            table.big_integer("customer_id").nullable();
            table.big_integer("team_id").default(0);
        })
        .await?;
    tx.schema()
        .create("m39_grants", |table| {
            table.id();
            table.string("actor").unique();
        })
        .await?;
    tx.schema()
        .create("m39_wide", |table| {
            table.id();
            table.string("code").unique();
            table.string("file").nullable();
            table.text("c01").nullable();
            table.text("c02").nullable();
            table.text("c03").nullable();
            table.text("c04").nullable();
            table.text("c05").nullable();
            table.text("c06").nullable();
            table.text("c07").nullable();
            table.text("c08").nullable();
            table.text("c09").nullable();
            table.text("c10").nullable();
            table.text("c11").nullable();
            table.text("c12").nullable();
            table.text("c13").nullable();
            table.text("c14").nullable();
            table.text("c15").nullable();
            table.text("c16").nullable();
            table.text("c17").nullable();
            table.text("c18").nullable();
            table.text("c19").nullable();
            table.text("c20").nullable();
            table.text("c21").nullable();
            table.text("c22").nullable();
            table.text("c23").nullable();
            table.text("c24").nullable();
            table.text("c25").nullable();
            table.text("c26").nullable();
            table.text("c27").nullable();
            table.text("c28").nullable();
            table.text("c29").nullable();
            table.text("c30").nullable();
            table.text("c31").nullable();
            table.text("c32").nullable();
        })
        .await?;
    Ok(())
}
