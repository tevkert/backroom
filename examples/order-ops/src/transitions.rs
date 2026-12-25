//! An order's status changes only here: three declared actions, each one conditional update. No
//! field write can change it (the field is read-only and set by the server on create).

use crate::models::Order;
use backroom::prelude::*;

/// Confirms a pending order.
#[backroom::action(
    mutating,
    roles("dispatcher", "supervisor", "admin"),
    button = "Confirm",
    show(row, detail)
)]
pub async fn confirm(_order: One<Order>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::updated(1, 1))
}

/// Dispatches a confirmed order, once a supervisor approves. A supervisor never approves their
/// own request, so supervisors don't ask for it.
#[backroom::action(
    mutating,
    roles("dispatcher", "admin"),
    approval(by("supervisor"), ttl = "24h"),
    button = "Dispatch",
    show(row, detail)
)]
pub async fn dispatch(_order: One<Order>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::updated(1, 1))
}

/// Cancels an order that hasn't left. It can't be undone, so an agent in `Standard` mode asks the
/// person it acts for first.
#[backroom::action(
    destructive,
    roles("dispatcher", "supervisor", "admin"),
    confirm = "Cancel this order? It can't be reopened.",
    button = "Cancel order",
    show(row, detail)
)]
pub async fn cancel(_order: One<Order>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::updated(1, 1))
}
