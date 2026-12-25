use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("m13_posts", |table| {
            table.id();
            table.string("title");
            table.string("slug").unique();
            table.string("handle").nullable();
            table.string("status");
            table.string("category").nullable();
            table.big_integer("author_id").nullable();
            table.big_integer("owner");
            table.string("edited_by").nullable();
            table.string("created_by").nullable();
            table.string("website").nullable();
            table.string("code").nullable();
            table.string("secret").nullable();
            table.string("notes").nullable();
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("m13_parts", |table| {
            table.id();
            table.big_integer("vendor");
            table.string("sku");
            table.string("label").unique();
            table.timestamps();
            table.unique(["vendor", "sku"]);
        })
        .await?;
    tx.schema()
        .create("m13_vendors", |table| {
            table.id();
            table.string("name");
            table.timestamps();
            table.soft_deletes();
        })
        .await?;
    tx.schema()
        .create("m13_orders", |table| {
            table.id();
            table.string("number");
            table.string("status");
            table.big_integer("vendor_id").nullable();
            table.timestamps();
            table.soft_deletes();
        })
        .await?;
    tx.schema()
        .create("m13_accounts", |table| {
            table.id();
            table.string("name");
            table.string("password");
            table.string("pin").nullable();
            table.timestamps();
        })
        .await
}
