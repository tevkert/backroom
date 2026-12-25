use laravel::db::Transaction;

/// The writable pivot with a plain (non-unique) index on its key pair: boot refuses it.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("item_mark", |table| {
            table.foreign_id("item_id");
            table.foreign_id("mark_id");
            table.index(["item_id", "mark_id"]);
        })
        .await?;
    Ok(())
}
