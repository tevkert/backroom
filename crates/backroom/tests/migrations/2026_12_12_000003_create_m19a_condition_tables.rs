use laravel::db::{Transaction, Driver};

/// The condition fixtures (`tests/it/m19a_conditions.rs`): orders with conditional fields, their tags,
/// the grants a database-backed policy reads, and triggers that change a controller or restore a
/// cleared value (the write pipeline's final re-read).
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("c_orders", |table| {
            table.id();
            table.string("title");
            table.big_integer("tenant_id").default(1);
            table.boolean("gift").default(false);
            table.string("gift_message").nullable();
            table.string("extra_note").nullable();
            table.string("status").default("pending");
            table.string("refund_reason").nullable();
            table.double("weight").nullable();
            table.string("handling").nullable();
            table.boolean("wrapped").nullable().default(true);
            table.string("wrap_note").nullable();
            table.integer("priority").nullable();
            table.string("rush_note").nullable();
            table.boolean("vip").nullable();
            table.string("vip_note").nullable();
            table.big_integer("serial").nullable();
            table.string("serial_note").nullable();
        })
        .await?;
    tx.schema()
        .create("c_tags", |table| {
            table.id();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("c_order_tag", |table| {
            table.foreign_id("order_id");
            table.foreign_id("tag_id");
            table.unique(["order_id", "tag_id"]);
        })
        .await?;
    // A text controller with a declared default and a required dependent.
    tx.schema()
        .create("c_codes", |table| {
            table.id();
            table.string("title");
            table.string("code").default("abc");
            table.string("code_note").nullable();
        })
        .await?;
    tx.schema()
        .create("c_grants", |table| {
            table.string("actor");
            table.string("mode");
        })
        .await?;
    if tx.driver() == Driver::Sqlite {
        // An unrelated edit whose trigger flips the `gift` controller.
        tx.query(
            "CREATE TRIGGER c_orders_flip AFTER UPDATE ON c_orders WHEN NEW.title = 'flip' \
             BEGIN UPDATE c_orders SET gift = 1 - gift WHERE id = NEW.id; END",
        )
        .statement()
        .await?;
        // A trigger that restores a cleared `gift_message`, and one that also moves the row to
        // tenant 2 (out of a tenant-1 reader's scope).
        tx.query(
            "CREATE TRIGGER c_orders_restore AFTER UPDATE ON c_orders \
             WHEN NEW.title LIKE 'restore%' AND NEW.gift_message IS NULL \
             BEGIN UPDATE c_orders SET gift_message = 'restored' WHERE id = NEW.id; END",
        )
        .statement()
        .await?;
        tx.query(
            "CREATE TRIGGER c_orders_restore_away AFTER UPDATE ON c_orders WHEN NEW.title = 'restore-away' \
             BEGIN UPDATE c_orders SET tenant_id = 2 WHERE id = NEW.id; END",
        )
        .statement()
        .await?;
    }
    if tx.driver() == Driver::Postgres {
        // The same three as BEFORE triggers that set the new row: an AFTER trigger that updates
        // its own table would fire itself again on PostgreSQL. MySQL has no way to (a trigger
        // can't update its own table there), so those tests skip it.
        tx.query(
            "CREATE FUNCTION c_orders_rewrite() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN \
             IF NEW.title = 'flip' THEN NEW.gift := NOT NEW.gift; END IF; \
             IF NEW.title LIKE 'restore%' AND NEW.gift_message IS NULL THEN \
             NEW.gift_message := 'restored'; END IF; \
             IF NEW.title = 'restore-away' THEN NEW.tenant_id := 2; END IF; \
             RETURN NEW; END $$",
        )
        .statement()
        .await?;
        tx.query(
            "CREATE TRIGGER c_orders_rewrite BEFORE UPDATE ON c_orders \
             FOR EACH ROW EXECUTE FUNCTION c_orders_rewrite()",
        )
        .statement()
        .await?;
    }
    Ok(())
}
