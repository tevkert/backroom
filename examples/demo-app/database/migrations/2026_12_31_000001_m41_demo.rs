use laravel::db::Transaction;

/// A tag's color, a `#rrggbb` code the tag list shows as a swatch.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("tags", |table| {
            table.string("color").nullable();
        })
        .await
}
