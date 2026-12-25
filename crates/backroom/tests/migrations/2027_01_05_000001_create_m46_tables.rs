use laravel::db::Transaction;

/// Tickets explained by `inspect --explain`, a table whose create is off for three different
/// reasons, assignments that read their team's name, shelves with labels and bins, and tenant-bound tasks beside global notices (`tests/it/m46_fixtures.rs`).
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m46_tickets", |table| {
            table.id();
            table.string("title");
            table.string("status");
            table.string("team");
            table.string("author_id").nullable();
            table.string("note").nullable();
            table.string("secret").nullable();
            table.string("pin").nullable();
            table.timestamp("deleted_at").nullable();
        })
        .await?;
    tx.schema()
        .create("m46_gaps", |table| {
            table.id();
            table.string("title");
            table.string("code");
        })
        .await?;
    tx.schema()
        .create("m46_teams", |table| {
            table.id();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("m46_assignments", |table| {
            table.id();
            table.string("title");
            table.integer("team_id");
        })
        .await?;
    for table in ["m46_shelves", "m46_labels", "m46_bins"] {
        tx.schema()
            .create(table, |t| {
                t.id();
                if table == "m46_shelves" {
                    t.string("title");
                    t.timestamp("stocked_at").nullable();
                    t.timestamp("deleted_at").nullable();
                    t.string("author_id").nullable();
                } else {
                    t.string("name");
                }
            })
            .await?;
    }
    tx.schema()
        .create("m46_label_shelf", |table| {
            table.foreign_id("shelf_id");
            table.foreign_id("label_id");
            table.unique(["shelf_id", "label_id"]);
        })
        .await?;
    tx.schema()
        .create("m46_label_rack", |table| {
            table.foreign_id("rack_id");
            table.foreign_id("label_id");
            table.unique(["rack_id", "label_id"]);
        })
        .await?;
    tx.schema()
        .create("m46_bin_shelf", |table| {
            table.foreign_id("shelf_id");
            table.foreign_id("bin_id");
            table.unique(["shelf_id", "bin_id"]);
        })
        .await?;
    tx.schema()
        .create("m46_slots", |table| {
            table.id();
            table.integer("shelf_id");
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("m46_notices", |table| {
            table.id();
            table.string("title");
        })
        .await?;
    tx.schema()
        .create("m46_tasks", |table| {
            table.id();
            table.string("title");
            table.integer("team_id");
        })
        .await
}
