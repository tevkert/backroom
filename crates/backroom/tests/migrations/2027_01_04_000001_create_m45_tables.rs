use laravel::db::Transaction;

/// Text-keyed notes whose keys are the words collection routes use, with a file, comments for a
/// related tab and a record widget (`tests/it/m45_record_routes.rs`).
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m45_notes", |table| {
            table.string("key").primary();
            table.string("title");
            table.string("attachment").nullable();
        })
        .await?;
    tx.schema()
        .create("m45_comments", |table| {
            table.id();
            table.string("note_id");
            table.string("body");
        })
        .await
}
