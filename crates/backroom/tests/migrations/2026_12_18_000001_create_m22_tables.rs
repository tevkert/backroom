use laravel::db::Transaction;

/// The scope fixtures (`tests/it/m22_scopes.rs`): notes with an owner, a customer and a region, and links that
/// belong to a note.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m22_notes", |table| {
            table.id();
            table.string("title");
            table.big_integer("author_id");
            table.string("customer_email");
            table.string("region");
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("m22_note_links", |table| {
            table.id();
            table.string("label");
            table.big_integer("note_id");
            table.timestamps();
        })
        .await
}
