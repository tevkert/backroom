//! The portal's refund requests: a customer files one for a paid or shipped order of theirs and
//! follows its answer. `main`'s admins and ops decide them (`admin/refund_requests.rs`).

use backroom::prelude::*;

use super::Portal;
use crate::models::{Order, OrderStatus, RefundRequest, RefundStatus};

#[backroom::resource]
impl ModelResource<Portal> for RefundRequest {
    fn options(o: &mut Options<Self>) {
        o.icon("receipt")
            .label("Refund request")
            .plural_label("Refund requests")
            .group("Orders")
            .subtitle(RefundRequest::status)
            .default_sort(RefundRequest::created_at, Direction::Desc)
            .global_search(false);
    }

    fn fields(f: &mut Fields<Self>) {
        f.list((
            RefundRequest::order_id,
            RefundRequest::status,
            RefundRequest::created_at,
        ));
        f.field(RefundRequest::order_id).label("Order");
        f.field(RefundRequest::reason)
            .help("What went wrong with the order.")
            .rules(rules![min_length(3), max_length(2000)]);
        f.field(RefundRequest::status)
            .read_only()
            .default(RefundStatus::Pending)
            .badge(crate::admin::status_tones());
        f.field(RefundRequest::decision_note)
            .label("Answer")
            .read_only()
            .hide_on_create();
        f.field(RefundRequest::decided_at)
            .label("Decided")
            .read_only()
            .hide_on_create();
        f.field(RefundRequest::user_id)
            .set_on_create(|ctx| ctx.actor.user_key::<i64>())
            .hidden();
        f.remove(RefundRequest::id);
        f.remove(RefundRequest::open_order_id);
        f.remove(RefundRequest::updated_at);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().owner(["customer"], Ops::READ | Ops::CREATE, RefundRequest::user_id)
    }

    /// The customer's requests still waiting for a decision: a figure only their home page shows
    /// beside their orders' (its list has the "Waiting" tab).
    fn metrics() -> Metrics<Self> {
        metrics![
            Metric::count("Open refund requests")
                .filter(field(RefundRequest::status).eq(RefundStatus::Pending))
                .on_dashboard(),
        ]
    }

    /// The customer's open requests; its badge puts a dot on the top bar's Orders menu.
    fn views() -> Views<Self> {
        views![
            View::new("pending", "Waiting")
                .filter(field(RefundRequest::status).eq(RefundStatus::Pending))
                .badge(Tone::Info),
        ]
    }

    /// The order must be the customer's, not trashed, paid or shipped, and without a pending
    /// request. It is read locked: a direct Refund, a trash or a reassignment of that order waits
    /// for this create, or this create sees its result.
    async fn validate(ctx: &AdminContext, write: &Write<'_, Self>) -> backroom::Result<()> {
        if write.op() != WriteOp::Create {
            return Ok(());
        }
        let Some(order_id) = write.get(RefundRequest::order_id) else {
            return Ok(());
        };
        let email = match ctx.actor.claim("email") {
            Some(backroom::ClaimValue::Str(email)) => Some(email.clone()),
            _ => None,
        };
        let order = Order::query()
            .filter(Order::id.eq(order_id))
            .lock_for_update()
            .first()
            .await?;
        let refusal = match order {
            Some(order) if email.as_deref() == Some(order.customer_email.as_str()) => {
                if order.deleted_at.is_some() {
                    Some("This order was removed.")
                } else if !matches!(order.status, OrderStatus::Paid | OrderStatus::Shipped) {
                    Some("Only paid or shipped orders can be refunded.")
                } else if pending_for(order.id).await? {
                    Some("This order already has a refund request waiting for an answer.")
                } else {
                    None
                }
            }
            _ => Some("Choose one of your orders."),
        };
        match refusal {
            Some(message) => Err(Invalid::field(RefundRequest::order_id, message).into()),
            None => Ok(()),
        }
    }

    /// Holds the order while the request is pending (its unique index closes the race between
    /// two creates), and tells `main`'s admins and ops.
    async fn after_create(_ctx: &AdminContext, record: &Self) -> backroom::Result<()> {
        let held = RefundRequest::query()
            .filter(RefundRequest::id.eq(record.id))
            .update()
            .open_order_id(Some(record.order_id))
            .await;
        if let Err(error) = held {
            if laravel::db::is_unique_violation(&error) {
                return Err(Invalid::field(
                    RefundRequest::order_id,
                    "This order already has a refund request waiting for an answer.",
                )
                .into());
            }
            return Err(error.into());
        }
        let number = Order::query()
            .filter(Order::id.eq(record.order_id))
            .first()
            .await?
            .map(|order| order.number)
            .unwrap_or_default();
        Notice::new(format!("Refund requested for order {number}"))
            .panel("main")
            .to_roles(["admin", "ops"])
            .link(Link::record::<RefundRequest>(record.id))
            .send()
            .await?;
        Ok(())
    }
}

/// Whether the order has a pending request.
async fn pending_for(order_id: laravel::str::Uuid) -> backroom::Result<bool> {
    Ok(RefundRequest::query()
        .filter(RefundRequest::order_id.eq(order_id) & RefundRequest::status.eq(RefundStatus::Pending))
        .first()
        .await?
        .is_some())
}
