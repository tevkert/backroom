//! The portal's home page: the customer's figures, then their latest orders, each a link to its
//! page with its status, and a link to all of them, so the first page a customer (or someone
//! viewing as them) sees leads somewhere.

use backroom::Sort;
use backroom::prelude::*;

use crate::models::{Order, OrderStatus, RefundRequest};

/// The customer's five newest orders, read through the tenant rule. Reading the key lets each row
/// name its order by number, as a link; the status is the one thing a customer checks, in the
/// words and colours of their order list.
#[backroom::widget(
    roles("customer"),
    reads(Order::id, Order::status, Order::placed_on, Order::total_cents),
    size(full, 2)
)]
pub async fn recent_orders(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<TableData> {
    let rows = q
        .data::<Order>(ctx)
        .rows(
            &["status", "placed_on", "total_cents"],
            None,
            Sort::desc("placed_on"),
            5,
        )
        .await?;
    Ok(TableData::new()
        .record("Order", "orders")
        .badge(
            "Status",
            [
                ("Pending", Tone::Info),
                ("Paid", Tone::Positive),
                ("On its way", Tone::Neutral),
                ("Refunded", Tone::Critical),
            ],
        )
        .date("Placed")
        .number("Total", Format::currency("EUR").minor_units())
        .rows(rows.iter().map(|row| {
            cells![
                row.key(),
                row.get(Order::status).map(status_label),
                row.get(Order::placed_on),
                row.get(Order::total_cents).map(Num::from)
            ]
        }))
        .empty_text("No orders yet.")
        .more("View all orders", "/portal/resources/orders"))
}

/// A status as the customer's order list words it ("On its way" for shipped).
fn status_label(status: OrderStatus) -> &'static str {
    match status {
        OrderStatus::Pending => "Pending",
        OrderStatus::Paid => "Paid",
        OrderStatus::Shipped => "On its way",
        OrderStatus::Refunded => "Refunded",
    }
}

/// Home: what waits for the customer and three figures in one row (what's on its way, what waits
/// for a refund, what they've spent), their latest orders across the page below.
pub fn dashboard(d: DashboardBuilder) -> DashboardBuilder {
    d.columns(4)
        .governance()
        .metric::<Order>("on_their_way")
        .metric::<RefundRequest>("open_refund_requests")
        .metric::<Order>("total_spent")
        .widget(recent_orders)
        .span(Full)
        .rest()
}
