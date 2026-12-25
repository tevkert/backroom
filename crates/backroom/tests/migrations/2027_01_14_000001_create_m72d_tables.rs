use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema().create("m72d_entries", |table| {
        table.id();
        table.string("title");
        table.timestamps();
    }).await?;
    tx.schema().create("m72d_ledgers", |table| {
        table.id();
        table.string("title");
        table.timestamp("inserted_at").nullable();
        table.timestamp("updated_at").nullable();
    }).await?;
    tx.schema().create("m72d_slots", |table| {
        table.id();
        table.string("provider");
        table.big_integer("placement");
        table.string("note").nullable();
        table.big_integer("secret");
        table.string("label");
    }).await?;
    tx.schema().create("m72d_documents", |table| {
        table.id();
        table.string("title");
        table.boolean("linked").default(false);
        table.string("attachment").nullable();
        table.string("attachment_name").nullable();
        table.big_integer("attachment_size").nullable();
        table.string("contract").nullable();
        table.string("contract_name").nullable();
        table.big_integer("contract_size").nullable();
        table.timestamp("deleted_at").nullable();
    }).await?;
    tx.schema().create("m72d_contracts", |table| {
        table.id();
        table.string("title");
        table.string("contract");
        table.string("contract_name");
        table.big_integer("contract_size");
    }).await?;
    tx.schema().create("m72d_sealed", |table| {
        table.id();
        table.string("title");
        table.string("attachment").nullable();
        table.string("attachment_name").nullable();
        table.big_integer("attachment_size").nullable();
    }).await?;
    Ok(())
}
