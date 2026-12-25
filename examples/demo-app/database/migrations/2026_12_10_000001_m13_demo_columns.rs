use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("orders", |table| {
            table.soft_deletes();
            table.string("created_by").nullable();
        })
        .await?;
    tx.schema()
        .alter("articles", |table| {
            table.string("last_edited_by").nullable();
        })
        .await?;
    tx.schema()
        .alter("products", |table| {
            table.decimal("sale_price", 10, 2).nullable();
        })
        .await
}
