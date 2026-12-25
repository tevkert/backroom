use laravel::db::Transaction;

/// DX polish: default export columns and conditional fields with role-restricted dependents
/// (`tests/it/dx_*.rs`).
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("dx_employees", |table| {
            table.id();
            table.string("name");
            table.string("email");
            table.string("employment_type").nullable();
            table.big_integer("salary").nullable();
            table.big_integer("hourly_rate").nullable();
        })
        .await?;
    Ok(())
}
