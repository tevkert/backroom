use laravel::db::Transaction;

/// Parcels and crates (two tables one slug may be pointed at), their tags and labels, and the
/// join table with a second pair of columns a remapped relation reads (`tests/it/m48_*.rs`).
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    for table in ["m48_parcels", "m48_crates"] {
        tx.schema()
            .create(table, |t| {
                t.id();
                t.integer("ref_id").default(0);
                t.string("name");
                t.string("status").default("new");
                t.integer("touched").default(0);
                t.timestamp("deleted_at").nullable();
            })
            .await?;
    }
    for table in ["m48_tags", "m48_labels"] {
        tx.schema()
            .create(table, |t| {
                t.id();
                t.integer("ref_id").default(0);
                t.string("name");
            })
            .await?;
    }
    tx.schema()
        .create("m48_parcel_tag", |t| {
            t.integer("parcel_id").nullable();
            t.integer("tag_id").nullable();
            t.integer("p_ref").nullable();
            t.integer("t_ref").nullable();
            t.unique(["parcel_id", "tag_id"]);
            t.unique(["p_ref", "t_ref"]);
        })
        .await?;
    Ok(())
}
