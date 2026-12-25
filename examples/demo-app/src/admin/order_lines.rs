//! An order's lines: a product, a quantity and a unit price each. They are edited inline on the
//! order's form, in the order's own write, and only there: an order's total is their sum, so a
//! line written on its own would leave the total behind. This list shows them all, read-only, and
//! each order's page lists its own. The lines follow the orders' rules: the same people and
//! agents read and change them, and a customer reads none.

use backroom::prelude::*;

use crate::models::OrderLine;

#[backroom::resource]
impl ModelResource for OrderLine {
    fn options(o: &mut Options<Self>) {
        o.icon("list")
            .group("Shop")
            .label("Order line")
            .plural_label("Order lines")
            .default_sort(OrderLine::id, Direction::Desc)
            .global_search(false);
    }

    fn fields(f: &mut Fields<Self>) {
        f.list((
            OrderLine::order_id,
            OrderLine::product_id,
            OrderLine::quantity,
            OrderLine::unit_price_cents,
        ));
        f.field(OrderLine::order_id)
            .label("Order")
            .filterable(true)
            .read_only_on_update();
        f.field(OrderLine::product_id).label("Product");
        f.field(OrderLine::quantity).default(1).rules(rules![min(1), max(99)]);
        // Admins set prices; a line added by someone else takes the product's price.
        f.field(OrderLine::unit_price_cents)
            .label("Unit price")
            .currency_minor_units("EUR")
            .default(0_i64)
            .write_roles(["admin"]);
        f.field(OrderLine::position).label("Position").hide_on_index();
        f.field(OrderLine::updated_at).hide_on_index();
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["ops"], Ops::READ | Ops::CREATE | Ops::UPDATE | Ops::DELETE)
            .allow(["pricing"], Ops::LIST)
    }

    /// Lines are written through their order only.
    async fn access(ctx: &AdminContext, op: Op, decided: Access) -> Result<Access, BackroomError> {
        let writes = matches!(op, Op::Create | Op::Update | Op::Delete);
        let direct = ctx.inline_parent() != Some("orders");
        Ok(if writes && direct { Access::Deny } else { decided })
    }

    /// A line without a price takes its product's.
    async fn before_save(_ctx: &AdminContext, save: &mut Save<'_, Self>) -> backroom::Result<()> {
        if save.get(OrderLine::unit_price_cents).unwrap_or(0) != 0 || !save.changed(OrderLine::product_id) {
            return Ok(());
        }
        let Some(product_id) = save.get(OrderLine::product_id) else {
            return Ok(());
        };
        if let Some(cents) = crate::admin::orders::unit_cents(product_id).await? {
            save.set(OrderLine::unit_price_cents, cents);
        }
        Ok(())
    }
}

/// Whether `order` has stored lines.
pub async fn has_lines(order: laravel::str::Uuid) -> laravel::Result<bool> {
    Ok(OrderLine::query()
        .filter(OrderLine::order_id.eq(order))
        .first()
        .await?
        .is_some())
}
