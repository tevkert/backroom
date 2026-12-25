use laravel::db::Transaction;

/// The one settings row the settings page edits, seeded here.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("fixture_settings", |table| {
            table.id();
            table.string("greeting");
        })
        .await?;
    tx.query("insert into fixture_settings (id, greeting) values (1, 'Hello')")
        .statement()
        .await?;
    Ok(())
}
