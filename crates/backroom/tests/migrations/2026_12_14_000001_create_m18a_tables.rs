use laravel::db::Transaction;

/// The i18n fixtures (`tests/it/m18a_i18n.rs`): people with a language, keyed like the session users.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m18a_people", |table| {
            table.id();
            table.string("name");
            table.string("locale").nullable();
        })
        .await
}
