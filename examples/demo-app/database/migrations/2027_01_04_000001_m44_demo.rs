use laravel::db::Transaction;

/// The categories' hand-picked order: the list sorts by `position` and admins drag rows into
/// place. Existing categories keep their id order, 1,024 apart so moves rarely respace.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("categories", |table| {
            table.integer("position").default(0);
        })
        .await?;
    tx.query("update categories set position = id * 1024").statement().await?;
    Ok(())
}
