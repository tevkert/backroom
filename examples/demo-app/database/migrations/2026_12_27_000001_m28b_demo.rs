use laravel::db::Transaction;

/// Countries and their cities (an order ships to a city of its country), notes on
/// orders and products (a polymorphic subject, its key as text), a supplier's country, and the
/// order columns the conditions, options and eligibility show.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("countries", |table| {
            table.id();
            table.string("code").unique();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("cities", |table| {
            table.id();
            table.foreign_id("country_id").index();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("notes", |table| {
            table.id();
            table.string("subject_type");
            table.string("subject_id");
            table.text("body");
            table.timestamps();
            table.index(["subject_type", "subject_id"]);
        })
        .await?;
    tx.schema()
        .alter("suppliers", |table| {
            table.string("country").nullable();
        })
        .await?;
    tx.schema()
        .alter("orders", |table| {
            table.text("shipping_note").nullable();
            table.string("tracking_number").nullable();
            table.big_integer("ship_country_id").nullable();
            table.big_integer("ship_city_id").nullable();
            table.string("warehouse").nullable();
            table.integer("priority").default(1);
            table.big_integer("customer_id").nullable();
        })
        .await
}
