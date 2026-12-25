use laravel::db::Transaction;

/// The columns the demo's displays, hints, actor keys and feature flags show.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("products", |table| {
            table.string("photo_url").nullable();
            table.big_integer("manual_bytes").nullable();
            table.big_integer("views").default(0);
            table.json("flags").default("{}");
        })
        .await?;
    tx.schema()
        .alter("orders", |table| {
            table.text("note").nullable();
            table.text("payload").nullable();
            table.big_integer("owner_id").nullable();
            table.big_integer("assigned_to").nullable();
        })
        .await
}
