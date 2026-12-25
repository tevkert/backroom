//! The portal's orders: a customer's own, by their `email` claim. No product column: the portal
//! registers no `Product` (its managed image column belongs to `main`).

use backroom::prelude::*;

use super::Portal;
use crate::models::{Order, OrderStatus, RefundRequest};

/// "Ask for a refund" on a paid or shipped order: the refund form, with the order filled in. The
/// form's own checks still apply.
fn ask_refund(_: &AdminContext, order: Picked<'_, Order>) -> Option<Link> {
    match order.get(Order::status)? {
        OrderStatus::Paid | OrderStatus::Shipped => Some(Link::path(format!(
            "/portal/resources/refund-requests/new?fill[order_id]={}",
            order.get(Order::id)?
        ))),
        OrderStatus::Pending | OrderStatus::Refunded => None,
    }
}

#[backroom::resource]
impl ModelResource<Portal> for Order {
    fn options(o: &mut Options<Self>) {
        o.icon("shopping-cart")
            .label("Order")
            .plural_label("My orders")
            // One "Orders" menu in the portal's top bar.
            .group("Orders")
            .title(Order::number)
            .subtitle(Order::status)
            .default_sort(Order::placed_on, Direction::Desc)
            .global_search(false)
            .related(RefundRequest::order_id);
        o.link("Ask for a refund", ask_refund, (Order::id, Order::status))
            .detail_only();
    }

    fn fields(f: &mut Fields<Self>) {
        f.list((
            Order::number,
            Order::quantity,
            Order::total_cents,
            Order::status,
            Order::placed_on,
        ));
        f.field(Order::number).label("Order");
        f.field(Order::total_cents).label("Total").currency_minor_units("EUR");
        f.field(Order::status)
            .labels([(OrderStatus::Shipped, "On its way")])
            .badge([
                (OrderStatus::Pending, Tone::Info),
                (OrderStatus::Paid, Tone::Positive),
                (OrderStatus::Shipped, Tone::Neutral),
                (OrderStatus::Refunded, Tone::Critical),
            ]);
        f.field(Order::placed_on).label("Placed on");
        f.remove(Order::id);
        f.remove(Order::product_id);
        // The tenant rule's column: kept, never shown.
        f.field(Order::customer_email).hidden();
        f.remove(Order::pickup_at);
        f.remove(Order::gift);
        f.remove(Order::gift_message);
        f.remove(Order::refund_reason);
        f.remove(Order::created_by);
        f.remove(Order::archived_at);
        // The shop's own notes, the provider's payload and who handles the order.
        f.remove(Order::note);
        f.remove(Order::payload);
        f.remove(Order::owner_id);
        f.remove(Order::assigned_to);
        // The shop's shipping details stay inside; the customer sees the tracking number.
        f.field(Order::tracking_number).label("Tracking number");
        f.remove(Order::shipping_note);
        f.remove(Order::ship_country_id);
        f.remove(Order::ship_city_id);
        f.remove(Order::warehouse);
        f.remove(Order::priority);
        f.remove(Order::customer_id);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().tenant(["customer"], Ops::READ, Order::customer_email, "email")
    }

    /// The customer's own figures, read through the tenant rule: on their list and their home page.
    fn metrics() -> Metrics<Self> {
        metrics![
            // On their list only: home shows what's on its way and what waits for a refund.
            Metric::count("Orders placed"),
            Metric::count("On their way")
                .filter(field(Order::status).eq(OrderStatus::Shipped))
                .on_dashboard(),
            Metric::sum("Total spent", Order::total_cents)
                .filter(field(Order::status).ne(OrderStatus::Refunded))
                .on_dashboard(),
        ]
    }
}
