use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("suppliers", |table| {
            table.id();
            table.string("name").unique();
            table.string("website").nullable();
            table.string("contact_email").nullable();
            table.text("notes").nullable();
            table.timestamps();
        })
        .await
}
