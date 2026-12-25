//! What the keyword examples (`macros_fixed.rs` and the generated ones) call: guards, a preview
//! plan, providers and input structs over the demo's `Order`.

use crate::docs_prelude::*;

/// The input most keyword examples take.
#[derive(serde::Deserialize, schemars::JsonSchema)]
pub struct KeywordInput {
    pub mode: String,
    pub note: Option<String>,
    pub region: Option<String>,
    pub regions: Vec<String>,
}

/// An input with one file.
#[derive(serde::Deserialize, schemars::JsonSchema)]
pub struct UploadInput {
    pub file: Upload,
}

pub fn still_open(_: &AdminContext, row: &Row) -> Option<String> {
    (row.get("status").and_then(Value::as_str) == Some("shipped")).then(|| "Already shipped.".to_owned())
}

pub fn is_open(_: &AdminContext, row: &Row) -> bool {
    row.get("status").and_then(Value::as_str) != Some("shipped")
}

pub fn plan_hold(_: &AdminContext, _: &Row, _: &Value) -> Value {
    json!({ "status": "pending" })
}

pub async fn region_choices(_ctx: &AdminContext) -> backroom::Result<Vec<Choice>> {
    Ok(vec![Choice::new("eu", "Europe"), Choice::new("us", "United States")])
}

pub async fn suggest_hold(_ctx: &AdminContext, _order: Picked<'_, Order>) -> backroom::Result<Prefill> {
    Ok(Prefill::new().set("mode", "full"))
}

pub async fn sees_revenue(_ctx: &AdminContext) -> backroom::Result<bool> {
    Ok(true)
}
