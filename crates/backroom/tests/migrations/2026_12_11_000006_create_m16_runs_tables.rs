use laravel::db::Transaction;

/// The run-seam fixtures (`tests/m16_runs.rs`): dossiers of a tenant with an owner (a via
/// column) and tags (`m16_fixtures`' tags) through `dossier_tag`, which has an unconditional unique
/// index on its two keys.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m16_owners", |table| {
            table.id();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("m16_dossiers", |table| {
            table.id();
            table.string("title");
            table.big_integer("tenant");
            table.string("status");
            table.big_integer("owner_id").nullable();
        })
        .await?;
    tx.schema()
        .create("dossier_tag", |table| {
            table.foreign_id("dossier_id");
            table.foreign_id("tag_id");
            table.unique(["dossier_id", "tag_id"]);
        })
        .await
}
