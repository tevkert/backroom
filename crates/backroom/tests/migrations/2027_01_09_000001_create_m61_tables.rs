use laravel::db::{Driver, Transaction};

/// List cursors over nullable sorts (`tests/it/m61_*.rs`).
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m61_vendors", |table| {
            table.id();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("m61_items", |table| {
            table.id();
            table.string("label");
            table.big_integer("rank").nullable();
            table.big_integer("alt_rank").nullable();
            table.string("color").nullable();
            table.big_integer("vendor_id").nullable();
            table.timestamp("stamped_at");
            table.json("meta").nullable();
            table.date("day").nullable();
            table.date_time("local_at").nullable();
            table.time("opens").nullable();
            table.uuid("code").nullable();
            table.decimal("amount", 30, 20).nullable();
            table.boolean("flag").nullable();
            // Single precision where the database has it (`real`, MySQL's `FLOAT`); SQLite keeps
            // a double.
            table.float("ratio").precision(24).nullable();
            table.double("score").nullable();
            // Microseconds whatever precision the connection binds times with.
            table.timestamp("fine_at").precision(6).nullable();
            table.big_integer("serial").unsigned().nullable();
            // Declared out of alphabetical order: MySQL's `ENUM` sorts by the declaration.
            table.enumeration("tone", ["warm", "cold", "mild"]).nullable();
            // JSON a model reads as a string; `jsonb` on PostgreSQL, whose `json` has no order.
            table.jsonb("note").nullable();
            // Named like a column a page could select beside the model's own.
            table.string("backroom_bound_stamped_at").nullable();
            table.timestamp("deleted_at").nullable();
        })
        .await?;
    // Keyed by UUID text, as stored: SQLite and a case-sensitive MySQL collation compare it as
    // spelled, so a key in upper case sorts before every lower-case one.
    let mysql = matches!(tx.driver(), Driver::MySql | Driver::MariaDb);
    tx.schema()
        .create("m61_codes", |table| {
            table.uuid("id").primary();
            table.string("label");
            table.big_integer("tier").nullable();
            let binary = table.uuid("bin_code").nullable();
            if mysql {
                binary.collation("utf8mb4_bin");
            }
        })
        .await?;
    Ok(())
}
