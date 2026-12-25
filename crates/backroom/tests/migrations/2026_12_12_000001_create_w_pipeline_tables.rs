use laravel::db::{Transaction, Driver};

/// The write pipeline fixtures (`tests/it/w_pipeline.rs`): items with a belongs-to owner and many tags, the
/// grants their database-backed policy reads, and a table whose `UPDATE` triggers change columns.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("w_owners", |table| {
            table.id();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("w_items", |table| {
            table.id();
            table.string("title");
            table.string("note").nullable();
            table.big_integer("tenant_id").default(1);
            table.big_integer("owner_id").nullable();
            table.big_integer("stamp").nullable();
        })
        .await?;
    tx.schema()
        .create("w_tags", |table| {
            table.id();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("w_item_tag", |table| {
            table.foreign_id("item_id");
            table.foreign_id("tag_id");
            table.unique(["item_id", "tag_id"]);
        })
        .await?;
    tx.schema()
        .create("w_grants", |table| {
            table.string("actor");
            table.string("mode");
        })
        .await?;
    tx.schema()
        .create("w_trigs", |table| {
            table.id();
            table.string("title");
            table.big_integer("touched").default(0);
        })
        .await?;
    tx.schema()
        .create("w_trig_tag", |table| {
            table.foreign_id("trig_id");
            table.foreign_id("tag_id");
            table.unique(["trig_id", "tag_id"]);
        })
        .await?;
    tx.schema()
        .create("w_trig_hits", |table| {
            table.id();
            table.big_integer("trig_id");
        })
        .await?;
    // A base clause (`archived` null) and tag hooks that move the parent.
    tx.schema()
        .create("w_bins", |table| {
            table.id();
            table.string("title");
            table.big_integer("archived").nullable();
        })
        .await?;
    tx.schema()
        .create("w_bin_tag", |table| {
            table.foreign_id("bin_id");
            table.foreign_id("tag_id");
            table.unique(["bin_id", "tag_id"]);
        })
        .await?;
    if tx.driver() == Driver::Sqlite {
        // Any `UPDATE` of a trig row counts a hit (BEFORE) and bumps `touched` (AFTER), so a
        // lock that is a real update of the row shows in both.
        tx.query(
            "CREATE TRIGGER w_trigs_before BEFORE UPDATE ON w_trigs \
             BEGIN INSERT INTO w_trig_hits (trig_id) VALUES (OLD.id); END",
        )
        .statement()
        .await?;
        tx.query(
            "CREATE TRIGGER w_trigs_after AFTER UPDATE ON w_trigs \
             BEGIN UPDATE w_trigs SET touched = touched + 1 WHERE id = NEW.id; END",
        )
        .statement()
        .await?;
    }
    if tx.driver() == Driver::Postgres {
        // One BEFORE trigger doing both (an AFTER trigger that updates its own table would fire
        // itself again on PostgreSQL). MySQL can't update a trigger's own table: its tests skip.
        tx.query(
            "CREATE FUNCTION w_trigs_hit() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN \
             INSERT INTO w_trig_hits (trig_id) VALUES (OLD.id); \
             NEW.touched := NEW.touched + 1; RETURN NEW; END $$",
        )
        .statement()
        .await?;
        tx.query(
            "CREATE TRIGGER w_trigs_hit BEFORE UPDATE ON w_trigs \
             FOR EACH ROW EXECUTE FUNCTION w_trigs_hit()",
        )
        .statement()
        .await?;
    }
    Ok(())
}
