use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema().create("suppliers", |table| {
        table.id();
        table.string("name");
        table.big_integer("account_number").unique();
        table.boolean("flagged").default(false);
        table.timestamps();
    }).await?;
    tx.schema().create("supplier_contacts", |table| {
        table.id();
        table.foreign_id("supplier_id").constrained().cascade_on_delete();
        table.string("name");
        table.timestamps();
    }).await
}
