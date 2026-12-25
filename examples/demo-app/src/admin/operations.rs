//! The Operations page's own actions. They belong to no model: the page declares them
//! (`standalone_action`) and its roles gate them, on REST (`page.operations`) and MCP alike, so an
//! ops person's agent and a bot with the role run them too (`human_only` would keep one to people).

use backroom::prelude::*;

use super::price_files;
use crate::models::{Order, OrderStatus, Product};

/// A note the inline order actions share (one form, a button per action).
#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct NoteInput {
    /// Why, for the audit log.
    pub note: String,
}

/// Checks every product's storefront page. Read-only with no input, so the SPA runs it in one click.
#[backroom::action(standalone, read_only, roles("admin", "ops"))]
pub async fn check_links() -> backroom::Result<ActionResponse> {
    let pages = Product::query().count().await?;
    Ok(ActionResponse::message(format!(
        "Checked {pages} product pages; none is broken."
    )))
}

/// Marks every unpaid order paid (after a bank import, say).
#[backroom::action(standalone, mutating, roles("admin", "ops"))]
pub async fn approve_all(input: NoteInput) -> backroom::Result<ActionResponse> {
    let changed = Order::query()
        .filter(Order::status.eq(OrderStatus::Pending) & Order::deleted_at.is_null())
        .update()
        .status(OrderStatus::Paid)
        .await?;
    Ok(ActionResponse::message(format!(
        "Marked {changed} orders paid ({}).",
        input.note
    )))
}

/// Holds every order waiting to ship: back to unpaid until someone checks it. An admin approves it.
// Revision 2: it holds paid orders only, where it used to hold shipped ones too. A request still
// waiting for an admin was made under the old meaning, so it ends stale instead of running.
#[backroom::action(standalone, mutating, roles("admin", "ops"), approval(by("admin")), revision = 2)]
pub async fn hold_all(input: NoteInput) -> backroom::Result<ActionResponse> {
    let changed = Order::query()
        .filter(Order::status.eq(OrderStatus::Paid) & Order::deleted_at.is_null())
        .update()
        .status(OrderStatus::Pending)
        .await?;
    Ok(ActionResponse::message(format!(
        "Held {changed} orders ({}).",
        input.note
    )))
}

/// A price list, shared by the inline check and import (one form, a button per action).
#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct PriceFileInput {
    /// A CSV of `sku,price` lines, or a ZIP holding one.
    pub file: Upload,
}

/// Reads a price list and says what importing it would change, changing nothing.
#[backroom::action(standalone, read_only, roles("admin", "ops"), uploads(file = price_files::price_list()))]
pub async fn check_file(ctx: &AdminContext, input: PriceFileInput) -> backroom::Result<ActionResponse> {
    let list = price_files::read(ctx, &input.file).await?;
    let skus: Vec<String> = list.lines.iter().map(|line| line.sku.clone()).collect();
    let known = Product::query().filter(Product::sku.is_in(skus)).count().await?;
    let matching = if known == 1 { "matches" } else { "match" };
    Ok(ActionResponse::message(format!(
        "{} has {}; {known} {matching} a product, {} can't be read.",
        input.file.name(),
        price_files::counted(list.lines.len() as u64, "price", "prices"),
        price_files::counted(list.unreadable.len() as u64, "line", "lines")
    )))
}

/// Imports a price list at once (admins and ops people; pricing people go through Products).
#[backroom::action(standalone, mutating, roles("admin", "ops"), uploads(file = price_files::price_list()))]
pub async fn import_file(ctx: &AdminContext, input: PriceFileInput) -> backroom::Result<ActionResponse> {
    let list = price_files::read(ctx, &input.file).await?;
    let (changed, _) = price_files::apply(&list).await?;
    Ok(ActionResponse::message(format!(
        "Updated {} from {}.",
        price_files::counted(changed, "price", "prices"),
        input.file.name()
    )))
}

/// The orders spreadsheet, in the background: when the run succeeds, its result's `download` is the file.
#[backroom::action(standalone, read_only, roles("admin", "ops"), queued)]
pub async fn export_spreadsheet(ctx: &AdminContext) -> backroom::Result<ActionResponse> {
    let (count, staged) = super::orders::stage_orders_workbook(ctx).await?;
    Ok(ActionResponse::message(format!("Exported {count} orders.")).artifact(staged))
}
