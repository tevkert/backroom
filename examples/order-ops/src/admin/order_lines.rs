//! An order's extra products, written only through their order's form, so the order's total
//! always sees every change.

use backroom::prelude::*;

use crate::models::{Order, OrderLine};

#[backroom::resource]
impl ModelResource for OrderLine {
    fn options(o: &mut Options<Self>) {
        o.navigation(false).title(OrderLine::product_id);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(OrderLine::product_id).label("Product");
        f.field(OrderLine::quantity).rules(rules![min(1), max(50)]);
        f.field(OrderLine::position).hide_on_index().hide_on_detail();
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["sales"], Ops::READ | Ops::CREATE | Ops::UPDATE | Ops::DELETE)
            .allow(["supervisor", "dispatcher"], Ops::READ)
    }

    /// Lines change only through their order (`orders`' inline field).
    async fn access(ctx: &AdminContext, op: Op, decided: Access) -> Result<Access, BackroomError> {
        let writes = matches!(op, Op::Create | Op::Update | Op::Delete);
        Ok(if writes && ctx.inline_parent() != Some("orders") {
            Access::Deny
        } else {
            decided
        })
    }

    /// A line written on its own path never repeats its order's product either. The order's own
    /// check is the one that sees every case; this one is a second line of defence.
    async fn validate(_ctx: &AdminContext, write: &Write<'_, Self>) -> backroom::Result<()> {
        let (Some(order_id), Some(product_id)) = (write.get(OrderLine::order_id), write.get(OrderLine::product_id))
        else {
            return Ok(());
        };
        let order = Order::query().filter(Order::id.eq(order_id)).first().await?;
        if order.is_some_and(|order| order.product_id == product_id) {
            return Err(BackroomError::Validation {
                message: "The line is invalid.".into(),
                fields: std::iter::once((
                    "product_id".to_owned(),
                    vec!["Add more of the same product to the quantity instead.".into()],
                ))
                .collect(),
            });
        }
        Ok(())
    }
}
