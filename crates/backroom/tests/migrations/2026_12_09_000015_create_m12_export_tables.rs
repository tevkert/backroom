use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("entries", |table| {
            table.id();
            table.string("path");
            table.big_integer("status");
            table.string("note").nullable();
            table.timestamps();
        })
        .await
}
