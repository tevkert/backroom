//! Refund requests customers file in the portal (`/portal`). Admins and ops read them here
//! and decide: Approve refunds the order, Decline says why not, and the customer gets a notice in
//! the portal either way. A decided request is final.

use backroom::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::{Order, OrderStatus, RefundRequest, RefundStatus, User};

#[backroom::resource]
impl ModelResource for RefundRequest {
    fn options(o: &mut Options<Self>) {
        o.icon("receipt")
            .group("Shop")
            .label("Refund request")
            .plural_label("Refund requests")
            // What the customer wrote tells two requests apart; a number doesn't.
            .title(RefundRequest::reason)
            .subtitle(RefundRequest::status)
            .default_sort(RefundRequest::created_at, Direction::Desc)
            .global_search(false);
    }

    fn fields(f: &mut Fields<Self>) {
        f.list((
            RefundRequest::order_id,
            RefundRequest::status,
            RefundRequest::reason,
            RefundRequest::created_at,
        ));
        f.field(RefundRequest::order_id).label("Order");
        f.field(RefundRequest::user_id).label("Customer");
        f.field(RefundRequest::reason).rules(rules![max_length(2000)]);
        f.field(RefundRequest::status).badge(status_tones());
        f.field(RefundRequest::decision_note).label("Answer");
        // The order's status, toned like the orders list.
        f.via("order_status", RefundRequest::order_id, Order::status)
            .label("Order status")
            .badge([
                (OrderStatus::Pending, Tone::Info),
                (OrderStatus::Paid, Tone::Positive),
                (OrderStatus::Shipped, Tone::Neutral),
                (OrderStatus::Refunded, Tone::Critical),
            ]);
        f.remove(RefundRequest::open_order_id);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["ops"], Ops::READ | Ops::ACTIONS)
            .deny(["admin", "ops"], Ops::CREATE | Ops::UPDATE | Ops::DELETE)
    }

    fn actions() -> Actions<Self> {
        actions![approve, decline, decide_request]
    }

    fn views() -> Views<Self> {
        views![
            View::new("pending", "Waiting")
                .filter(field(RefundRequest::status).eq(RefundStatus::Pending))
                .badge(Tone::Warning)
                .default(),
        ]
    }
}

/// The status badge's tones, on `main` and in the portal. "Pending" is blue here as on orders: one
/// word, one colour.
pub fn status_tones() -> [(RefundStatus, Tone); 3] {
    [
        (RefundStatus::Pending, Tone::Info),
        (RefundStatus::Approved, Tone::Positive),
        (RefundStatus::Declined, Tone::Critical),
    ]
}

/// A decided request is final: Approve and Decline refuse it with this reason.
fn undecided(_: &AdminContext, row: &Row) -> Option<String> {
    match row.get("status").and_then(Value::as_str) {
        Some("pending") | None => None,
        Some(_) => Some("Already decided.".to_owned()),
    }
}

/// Previews the status change when approving a refund request.
fn approve_preview(_: &AdminContext, _: &Row, _: &Value) -> Value {
    json!({ "status": "approved" })
}

// In the action's transaction: the order is refunded only while it is still paid or shipped, not
// trashed, and still the requester's.
/// Approves the refund: the order is refunded and the customer is told.
#[backroom::action(
    destructive,
    roles("admin", "ops"),
    confirm = "Approve this refund? The order is refunded and the customer gets the money back; this can't be undone.",
    button = "Approve",
    show(row, detail),
    can_run(undecided, RefundRequest::status),
    preview(approve_preview, RefundRequest::status)
)]
pub async fn approve(request: One<RefundRequest>) -> backroom::Result<ActionResponse> {
    approve_filed(&request.model().await?, None).await
}

/// Approves `filed` (with an answer for the customer, when given) and refunds its order.
async fn approve_filed(filed: &RefundRequest, note: Option<String>) -> backroom::Result<ActionResponse> {
    decide(filed, RefundStatus::Approved, note).await?;
    let email = User::find(filed.user_id).await?.map(|user| user.email);
    // An order trashed, refunded or reassigned since the request was filed is never refunded on
    // it: the whole decision rolls back.
    let refunded = match email {
        Some(email) => super::orders::refund_order(filed.order_id, Some(&email)).await?,
        None => 0,
    };
    if refunded == 0 {
        return Err(Invalid::record(
            "The order can't be refunded any more: it was refunded, removed or moved to another customer since the request was filed.",
        )
        .into());
    }
    let number = order_number(filed.order_id).await?;
    Notice::new(format!("Your refund for order {number} was approved"))
        .panel("portal")
        .to_user(filed.user_id)
        .link(Link::record::<RefundRequest>(filed.id))
        .send()
        .await?;
    Ok(ActionResponse::message(format!(
        "Approved. Order {number} is refunded."
    )))
}

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct DeclineInput {
    /// Why the refund is declined: the customer reads it.
    pub note: String,
}

/// Declines the refund, with a note the customer reads.
#[backroom::action(
    mutating,
    roles("admin", "ops"),
    button = "Decline",
    show(row, detail),
    can_run(undecided, RefundRequest::status)
)]
pub async fn decline(request: One<RefundRequest>, input: DeclineInput) -> backroom::Result<ActionResponse> {
    decline_filed(&request.model().await?, &input.note).await
}

/// Declines `filed` with `note`, which the customer reads.
async fn decline_filed(filed: &RefundRequest, note: &str) -> backroom::Result<ActionResponse> {
    let note = note.trim();
    if note.is_empty() {
        return Err(BackroomError::invalid_field("note", "Say why, for the customer."));
    }
    if note.chars().count() > 2000 {
        return Err(BackroomError::invalid_field("note", "At most 2,000 characters."));
    }
    decide(filed, RefundStatus::Declined, Some(note.to_owned())).await?;
    let number = order_number(filed.order_id).await?;
    Notice::new(format!("Your refund for order {number} was declined"))
        .body(note.to_owned())
        .panel("portal")
        .to_user(filed.user_id)
        .link(Link::record::<RefundRequest>(filed.id))
        .send()
        .await?;
    Ok(ActionResponse::message("Declined. The customer is notified."))
}

/// Marks a pending request decided (`can_run` already saw it pending under the lock; the
/// condition is a safety net).
/// What to answer a refund request, by its order's state: approve a paid or shipped order's,
/// decline the rest with why.
async fn suggest_decision(_ctx: &AdminContext, request: Picked<'_, RefundRequest>) -> backroom::Result<Prefill> {
    let Some(order_id) = request.get(RefundRequest::order_id) else {
        return Ok(Prefill::new());
    };
    let status = Order::query()
        .filter(Order::id.eq(order_id))
        .first()
        .await?
        .map(|order| order.status);
    Ok(match status {
        Some(OrderStatus::Paid | OrderStatus::Shipped) => Prefill::new()
            .set("refund", true)
            .set("note", "Your money is on its way back."),
        Some(OrderStatus::Pending) => Prefill::new()
            .set("refund", false)
            .set("note", "The order isn't paid yet, so there is nothing to refund."),
        _ => Prefill::new()
            .set("refund", false)
            .set("note", "This order was already refunded."),
    })
}

/// Previews the request status change from the chosen refund decision.
fn decide_preview(_: &AdminContext, _: &Row, input: &Value) -> Value {
    let status = if input.get("refund").and_then(Value::as_bool) == Some(true) {
        "approved"
    } else {
        "declined"
    };
    json!({ "status": status })
}

/// Approves or declines a refund request in one step. The form starts from a suggestion for the
/// order's state, and an agent sends the version of the request it read: a request that changed
/// since is refused, to be read again.
#[backroom::action(
    destructive,
    roles("admin", "ops"),
    confirm = "Send this decision? If you approve the refund, the customer gets the money back; this can't be undone.",
    button = "Decide",
    show(detail),
    prefill = suggest_decision,
    freshness = required,
    can_run(undecided, RefundRequest::status),
    preview(decide_preview, RefundRequest::status)
)]
pub async fn decide_request(
    request: One<RefundRequest>,
    #[input(label = "Approve the refund")] refund: bool,
    #[input(long_text, label = "Answer", help = "The customer reads it; a decline needs one.")] note: Option<String>,
) -> backroom::Result<ActionResponse> {
    let filed = request.model().await?;
    let note = note.filter(|note| !note.trim().is_empty());
    match (refund, note) {
        (true, note) => approve_filed(&filed, note).await,
        (false, Some(note)) => decline_filed(&filed, &note).await,
        (false, None) => Err(BackroomError::invalid_field("note", "Say why, for the customer.")),
    }
}

async fn decide(filed: &RefundRequest, status: RefundStatus, note: Option<String>) -> backroom::Result<()> {
    let changed = RefundRequest::query()
        .filter(RefundRequest::id.eq(filed.id) & RefundRequest::status.eq(RefundStatus::Pending))
        .update()
        .status(status)
        .open_order_id(None::<Uuid>)
        .decision_note(note)
        .decided_at(Some(Timestamp::now()))
        .await?;
    if changed == 0 {
        return Err(Invalid::record("Already decided.").into());
    }
    Ok(())
}

async fn order_number(id: Uuid) -> backroom::Result<String> {
    Ok(Order::query()
        .filter(Order::id.eq(id))
        .first()
        .await?
        .map(|order| order.number)
        .unwrap_or_default())
}
