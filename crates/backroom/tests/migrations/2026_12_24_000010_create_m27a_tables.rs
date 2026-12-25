use laravel::db::Transaction;

/// Data presentation (`tests/it/m27a_presentation.rs`): accounts with a region (an export
/// scope) and a decimal balance, and memos naming an account.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m27a_accounts", |table| {
            table.id();
            table.string("name");
            table.string("region");
            table.string("balance");
        })
        .await?;
    tx.schema()
        .create("m27a_memos", |table| {
            table.id();
            table.foreign_id("account_id");
            table.string("body");
        })
        .await
}
