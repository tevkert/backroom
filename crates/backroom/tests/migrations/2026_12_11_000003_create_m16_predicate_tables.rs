use laravel::db::Transaction;

/// The relation predicate fixtures (`tests/m16_predicates.rs`): shelves and the items on them, each with a
/// `hidden` flag the `clerk` role's scopes exclude, and items with no shelf at all.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m16_shelves", |table| {
            table.id();
            table.string("name");
            table.boolean("hidden");
        })
        .await?;
    tx.schema()
        .create("m16_items", |table| {
            table.id();
            table.string("name");
            table.big_integer("stock");
            table.boolean("hidden");
            table.big_integer("shelf_id").nullable();
        })
        .await
}
