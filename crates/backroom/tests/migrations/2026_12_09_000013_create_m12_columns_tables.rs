use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("issues", |table| {
            table.id();
            table.string("number");
            table.string("status");
            table.string("priority").nullable();
            table.string("customer_email");
            table.big_integer("quantity");
            table.boolean("gift");
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("gizmos", |table| {
            table.id();
            table.string("name");
            table.string("kind");
            table.string("state");
            table.boolean("on");
            table.boolean("off");
            table.timestamp("x_at");
            table.timestamp("y_at");
            table.timestamps();
        })
        .await
}
