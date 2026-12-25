use laravel::db::Transaction;

/// The dashboard fixtures (`tests/it/m19b_dashboards.rs`): deals of a tenant, in a stage, closed on a day.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m19b_deals", |table| {
            table.id();
            table.string("tenant");
            table.string("stage");
            table.big_integer("amount");
            table.date("closed_on");
            table.timestamps();
        })
        .await
}
