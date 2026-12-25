use laravel::db::Transaction;

/// A supplier's contract (a private PDF or CSV, kept when replaced).
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("suppliers", |table| {
            table.string("contract").nullable();
        })
        .await
}
