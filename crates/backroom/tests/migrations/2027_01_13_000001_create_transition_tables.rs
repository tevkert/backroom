use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema().create("m65_queues", |table| {
        table.id();
        table.string("name");
        table.big_integer("team_id");
    }).await?;
    tx.schema().create("m65_tickets", |table| {
        table.id();
        table.string("title");
        table.string("status").default("pending");
        table.big_integer("assignee_id").nullable();
        table.big_integer("queue_id").nullable();
        table.big_integer("team_id").default(1);
    }).await?;
    Ok(())
}
