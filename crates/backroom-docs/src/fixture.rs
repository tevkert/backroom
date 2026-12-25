//! Names the guides call but never define. Each is a signature: the guides' blocks only have to
//! type-check against it. `build.rs` refuses a stub with the same path as a definition in a
//! compiled block, so a caller binds to the guide's own definition whenever there is one.

use backroom::ResolvedHuman;
use backroom::import::ImportSummary;
use backroom::prelude::*;
use laravel::time::civil::Date;
use serde_json::Value;

use crate::models::OrderStatus;

/// An actor resolver for the support panel's people.
pub async fn support_people(_user_id: Value) -> laravel::Result<Option<ResolvedHuman>> {
    todo!()
}

/// An actor resolver that admits customers only.
pub async fn customer(_user_id: Value) -> laravel::Result<Option<ResolvedHuman>> {
    todo!()
}

/// A provider of an order's warehouses.
pub async fn warehouses(_: &AdminContext) -> backroom::Result<Vec<(String, String)>> {
    todo!()
}

/// A provider of a board filter's suppliers.
pub async fn supplier_choices(_: &AdminContext) -> backroom::Result<Vec<Choice>> {
    todo!()
}

/// What runs after an import commits.
pub async fn digest(_ctx: AdminContext, _summary: ImportSummary) -> backroom::Result<()> {
    todo!()
}

/// Builds a spreadsheet.
pub async fn build_workbook() -> backroom::Result<Vec<u8>> {
    todo!()
}

/// A report's rows, one per day, and its totals.
pub async fn daily_rows(_ctx: &AdminContext, _q: &WidgetQuery) -> backroom::Result<(Vec<Vec<Value>>, i64, i64, i64)> {
    todo!()
}

/// A computed field's value: a shop's area from its bounds.
pub fn area((_bounds,): (String,)) -> f64 {
    todo!()
}

/// A computed field's value: how far an order has come.
pub fn progress((_status, _placed_on): (OrderStatus, Date)) -> i64 {
    todo!()
}

/// The struct form of an action's input.
#[derive(serde::Deserialize, schemars::JsonSchema)]
pub struct MoveInput {
    pub location: String,
}

/// A page's own action.
#[backroom::action(standalone, read_only, roles("admin"))]
pub async fn check_stores() -> backroom::Result<ActionResponse> {
    todo!()
}

/// The app's widgets the guides name but don't show.
pub mod widgets {
    use backroom::prelude::*;

    use crate::models::Order;

    /// A board widget.
    #[backroom::widget(roles("admin"), reads(Order::id))]
    pub async fn latest_orders(_ctx: &AdminContext, _q: WidgetQuery) -> backroom::Result<TableData> {
        todo!()
    }

    /// A board widget.
    #[backroom::widget(roles("admin"))]
    pub async fn runtime_health(_ctx: &AdminContext, _q: WidgetQuery) -> backroom::Result<KeyValueData> {
        todo!()
    }

    /// A board widget.
    #[backroom::widget(roles("admin"))]
    pub async fn recent_audit_events(_ctx: &AdminContext, _q: WidgetQuery) -> backroom::Result<TableData> {
        todo!()
    }
}

/// The app's mail.
pub mod mail {
    use backroom::ApprovalEvent;

    /// Mails the holders of an approver role.
    pub async fn approvers(_roles: &[String], _event: &ApprovalEvent) -> laravel::Result<()> {
        todo!()
    }

    /// Mails the person who asked.
    pub async fn requester(_id: &str, _event: &ApprovalEvent) -> laravel::Result<()> {
        todo!()
    }
}

/// A supplier's portal.
pub mod portal {
    /// Rotates a supplier's API key; the request key makes a repeat return the same key.
    pub async fn rotate(_supplier: i64, _request_key: &str) -> backroom::Result<String> {
        todo!()
    }
}

/// A supplier's website.
pub mod supplier {
    use crate::models::Product;

    /// Scrapes a product's page.
    pub async fn scrape(_product: &Product, _images: bool) -> Result<serde_json::Value, std::io::Error> {
        todo!()
    }
}
