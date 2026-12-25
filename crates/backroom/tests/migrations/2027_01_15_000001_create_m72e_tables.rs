use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema().create("m72e_notes", |table| {
        table.id();
        table.string("title");
        table.string("status").default("open");
        table.string("idempotency_key").nullable();
        table.timestamps();
        table.timestamp("deleted_at").nullable();
    }).await?;
    Ok(())
}
