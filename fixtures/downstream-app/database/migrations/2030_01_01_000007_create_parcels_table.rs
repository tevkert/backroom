use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("parcels", |table| {
            table.id();
            table.string("code").unique();
            table.string("status");
            table.string("depot");
            table.big_integer("barcode").nullable();
            table.string("cost_note");
            table.timestamps();
        })
        .await
}
