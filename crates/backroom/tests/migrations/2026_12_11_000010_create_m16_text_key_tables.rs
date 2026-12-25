use laravel::db::Transaction;

/// Text keys for relation built-ins (`tests/m16_builtins.rs`): lockers linked to text-keyed
/// badges through `badge_locker`, which has an unconditional unique index on its two keys.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m16_lockers", |table| {
            table.id();
            table.string("title");
        })
        .await?;
    tx.schema()
        .create("m16_badges", |table| {
            table.string("code").primary();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("badge_locker", |table| {
            table.foreign_id("locker_id");
            table.string("badge_id");
            table.unique(["locker_id", "badge_id"]);
        })
        .await
}
