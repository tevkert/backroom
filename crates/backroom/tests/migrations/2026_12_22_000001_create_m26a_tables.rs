use laravel::db::Transaction;

/// The panel fixtures (`tests/it/m26a_panels.rs`): two tables with a managed file column each, one per panel
/// (a table with managed files belongs to one panel).
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    for table in ["m26a_memos", "m26a_documents"] {
        tx.schema()
            .create(table, |blueprint| {
                blueprint.id();
                blueprint.string("title");
                blueprint.string("attachment").nullable();
                blueprint.timestamps();
            })
            .await?;
    }
    Ok(())
}
