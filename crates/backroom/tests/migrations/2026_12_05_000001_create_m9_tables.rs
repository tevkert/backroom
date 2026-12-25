use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("teams", |table| {
            table.id();
            table.string("name");
            table.string("motto").nullable();
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("members", |table| {
            table.id();
            table.string("name");
            table.big_integer("team_id").nullable();
            table.big_integer("mentor_team_id").nullable();
            table.string("notes").nullable();
            table.string("password").nullable();
            table.timestamps();
        })
        .await
}
