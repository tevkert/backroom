use laravel::db::Transaction;

/// The relation approval fixtures (`tests/m16_approvals.rs`): marks (in teams, some shared, some
/// in trash) linked to chests (a declared rule), hoppers (a join row with data: the default rule),
/// racks (data, `.no_approval()`) and trays (a rule for bots only). Every pivot has an
/// unconditional unique index on its two keys.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m16_marks", |table| {
            table.id();
            table.string("name");
            table.string("team");
            table.boolean("shared").default(false);
            table.timestamp("deleted_at").nullable();
        })
        .await?;
    for parent in ["m16_chests", "m16_hoppers", "m16_racks", "m16_trays"] {
        tx.schema()
            .create(parent, |table| {
                table.id();
                table.string("title");
            })
            .await?;
    }
    tx.schema()
        .create("chest_mark", |table| {
            table.foreign_id("chest_id");
            table.foreign_id("mark_id");
            table.unique(["chest_id", "mark_id"]);
        })
        .await?;
    tx.schema()
        .create("hopper_mark", |table| {
            table.foreign_id("hopper_id");
            table.foreign_id("mark_id");
            table.integer("slot").default(0);
            table.unique(["hopper_id", "mark_id"]);
        })
        .await?;
    tx.schema()
        .create("mark_rack", |table| {
            table.foreign_id("rack_id");
            table.foreign_id("mark_id");
            table.integer("slot").default(0);
            table.unique(["rack_id", "mark_id"]);
        })
        .await?;
    tx.schema()
        .create("mark_tray", |table| {
            table.foreign_id("tray_id");
            table.foreign_id("mark_id");
            table.unique(["tray_id", "mark_id"]);
        })
        .await
}
