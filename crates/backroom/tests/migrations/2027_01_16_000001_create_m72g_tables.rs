use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema().create("m72g_memos", |table| {
        table.id();
        table.string("title");
        table.string("status").default("draft");
        table.decimal("price", 12, 2).nullable();
        table.string("internal").nullable();
        table.string("hidden").nullable();
        table.string("masked").nullable();
        table.string("attachment").nullable();
        table.timestamps();
        table.timestamp("deleted_at").nullable();
    }).await?;
    Ok(())
}
