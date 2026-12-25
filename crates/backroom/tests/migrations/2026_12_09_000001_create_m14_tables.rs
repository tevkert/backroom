use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("sales", |table| {
            table.id();
            table.string("tenant");
            table.string("stage");
            table.boolean("vip").nullable();
            table.big_integer("amount");
            table.decimal("price", 20, 2);
            table.string("hidden_stage").nullable();
            table.date("sold_on");
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("tags", |table| {
            table.id();
            table.string("name");
            table.timestamps();
        })
        .await
}
