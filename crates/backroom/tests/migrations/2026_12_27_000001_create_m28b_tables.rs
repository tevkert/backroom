use laravel::db::Transaction;

/// Relation filters, conditional writes, pickers and action inputs (`tests/it/m28b_*.rs`).
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // Action inputs.
    tx.schema()
        .create("m28b_jobs", |table| {
            table.id();
            table.string("title");
            table.string("mode").nullable();
        })
        .await?;
    // Options.
    tx.schema()
        .create("m28b_tickets", |table| {
            table.id();
            table.string("title");
            table.big_integer("priority");
            table.string("warehouse").nullable();
            table.big_integer("owner_id").nullable();
        })
        .await?;
    // Relation filters.
    tx.schema()
        .create("m28b_suppliers", |table| {
            table.id();
            table.string("name");
            table.string("country");
            table.string("city");
            table.boolean("active").default(true);
            table.string("secret").nullable();
        })
        .await?;
    tx.schema()
        .create("m28b_products", |table| {
            table.id();
            table.string("name");
            table.big_integer("supplier_id").nullable();
        })
        .await?;
    tx.schema()
        .create("m28b_tags", |table| {
            table.id();
            table.string("slug");
        })
        .await?;
    tx.schema()
        .create("m28b_product_tag", |table| {
            table.foreign_id("product_id");
            table.foreign_id("tag_id");
            table.unique(["product_id", "tag_id"]);
        })
        .await?;
    tx.schema()
        .create("m28b_orders", |table| {
            table.id();
            table.string("ref");
            table.big_integer("product_id").nullable();
        })
        .await?;
    // Related tabs: polymorphic notes (a text id column) and an order's refunds.
    tx.schema()
        .create("m28b_notes", |table| {
            table.id();
            table.string("subject_type");
            table.string("subject_id");
            table.string("body");
            table.boolean("internal").default(false);
        })
        .await?;
    tx.schema()
        .create("m28b_refunds", |table| {
            table.id();
            table.big_integer("order_id").nullable();
            table.string("status");
            table.big_integer("seq");
        })
        .await?;
    // Conditional writes: shipments, with tags for a relation-only write.
    tx.schema()
        .create("m28b_shipments", |table| {
            table.id();
            table.string("title");
            table.big_integer("tenant_id").default(1);
            table.string("status");
            table.boolean("signed").default(false);
            table.string("shipping_note").nullable();
            table.string("tracking").nullable();
            table.string("signature").nullable();
        })
        .await?;
    tx.schema()
        .create("m28b_shipment_tag", |table| {
            table.foreign_id("shipment_id");
            table.foreign_id("tag_id");
            table.unique(["shipment_id", "tag_id"]);
        })
        .await?;
    // Relation eligibility: deliveries scoped to a country's cities, active suppliers and
    // unarchived labels.
    for name in ["m28b_countries", "m28b_labels"] {
        tx.schema()
            .create(name, |table| {
                table.id();
                table.string("name");
                table.boolean("archived").default(false);
            })
            .await?;
    }
    tx.schema()
        .create("m28b_cities", |table| {
            table.id();
            table.string("name");
            table.big_integer("country_id");
        })
        .await?;
    tx.schema()
        .create("m28b_deliveries", |table| {
            table.id();
            table.string("ref");
            table.big_integer("country_id").nullable();
            table.big_integer("city_id").nullable();
            table.big_integer("supplier_id").nullable();
        })
        .await?;
    tx.schema()
        .create("m28b_delivery_city", |table| {
            table.foreign_id("delivery_id");
            table.foreign_id("city_id");
            table.unique(["delivery_id", "city_id"]);
        })
        .await?;
    for name in ["m28b_delivery_label", "m28b_held_label"] {
        tx.schema()
            .create(name, |table| {
                table.foreign_id("delivery_id");
                table.foreign_id("label_id");
                table.unique(["delivery_id", "label_id"]);
            })
            .await?;
    }
    Ok(())
}
