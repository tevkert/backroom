use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m15_tickets", |table| {
            table.id();
            table.string("title");
            table.string("team");
            table.big_integer("parent").nullable();
            table.string("site");
            table.string("secret");
            table.timestamps();
        })
        .await
}
