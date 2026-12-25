use laravel::db::Transaction;

/// The structured field fixtures (`tests/it/m19a_shapes.rs`): a product with one column per shape, the
/// columns that stay raw JSON, and a resource whose `sort_by_path` reads a typed JSON column.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m19a_products", |table| {
            table.id();
            table.string("name");
            table.big_integer("stock").default(0);
            table.json("variants");
            table.json("attributes");
            table.json("counts");
            table.json("channels");
            table.json("routes");
            table.json("labels");
            table.json("words");
            table.json("specs").nullable();
            table.json("seo").nullable();
        })
        .await?;
    tx.schema()
        .create("m19a_oddities", |table| {
            table.id();
            table.json("flag").nullable();
            table.json("mood").nullable();
            table.json("either").nullable();
            table.json("nested").nullable();
            table.json("coded").nullable();
            table.json("extended").nullable();
            table.json("big").nullable();
            table.json("totals").nullable();
            table.json("forced").nullable();
            table.json("opaque").nullable();
        })
        .await?;
    Ok(())
}
