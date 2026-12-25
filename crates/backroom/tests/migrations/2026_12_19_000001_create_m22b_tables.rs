use laravel::db::Transaction;

/// The tenancy fixtures (`tests/it/m22b_*.rs`). Projects and clients belong to a team, labels
/// too (linked to projects through a pivot), and countries are global.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m22b_clients", |table| {
            table.id();
            table.big_integer("team_id");
            table.string("name");
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("m22b_projects", |table| {
            table.id();
            table.big_integer("team_id");
            table.big_integer("client_id").nullable();
            table.string("code");
            table.string("title");
            table.timestamps();
            table.unique(["team_id", "code"]);
        })
        .await?;
    tx.schema()
        .create("m22b_labels", |table| {
            table.id();
            table.big_integer("team_id");
            table.string("name");
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("m22b_project_labels", |table| {
            table.big_integer("project_id");
            table.big_integer("label_id");
            table.unique(["project_id", "label_id"]);
        })
        .await?;
    tx.schema()
        .create("m22b_briefs", |table| {
            table.id();
            table.big_integer("team_id");
            table.string("title");
            table.string("doc").nullable();
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("m22b_countries", |table| {
            table.id();
            table.string("name");
            table.timestamps();
        })
        .await
}
