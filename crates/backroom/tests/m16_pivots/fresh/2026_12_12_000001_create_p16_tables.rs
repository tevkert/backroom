use laravel::db::Transaction;

/// `tests/m16_pivots.rs`'s fresh database: items and marks, and the read-only self-relation's
/// pivot `item_links` (with no unique index, which a read-only relation doesn't need). The
/// writable `items.marks` pivot, `item_mark`, is missing: each test creates its own shape.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("p16_items", |table| {
            table.id();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("p16_marks", |table| {
            table.id();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("item_links", |table| {
            table.foreign_id("item_id");
            table.foreign_id("linked_id");
        })
        .await?;
    Ok(())
}
