use laravel::db::Transaction;

/// The field-delta fixtures (`tests/m16_writes.rs`, `tests/m16_races.rs`): the log the relation
/// hooks write inside the write's transaction. Posts and topics are `m16_many`'s tables.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m16_hook_log", |table| {
            table.id();
            table.string("event");
            table.big_integer("parent_id");
            table.string("relation");
            table.string("keys");
        })
        .await
}
