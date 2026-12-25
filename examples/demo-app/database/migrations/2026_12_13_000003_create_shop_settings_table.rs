use laravel::db::Transaction;

/// The shop's settings, one row (id 1), which the Shop settings page edits.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("shop_settings", |table| {
            table.id();
            table.string("shop_name");
            table.string("support_email").nullable();
            table.string("logo").nullable();
            table.string("currency").default("EUR");
            table.boolean("maintenance").default(false);
            table.text("checkout_note").nullable();
        })
        .await?;
    tx.query("insert into shop_settings (id, shop_name, support_email, currency) values (1, 'Backroom demo shop', 'help@example.com', 'EUR')")
        .statement()
        .await?;
    Ok(())
}
