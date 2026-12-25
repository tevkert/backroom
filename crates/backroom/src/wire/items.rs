//! Dashboard items' envelopes. The item is `crate::data::ItemResult`, whose own schema (used by
//! MCP) leaves out `actors`, so the contract crate describes the item with its own type: each
//! envelope takes the item's type as a parameter and keeps one schema name.

use serde::Serialize;

use crate::data::ItemResult;

/// A board, strip or record's items: `GET /widgets`, `/resources/{slug}/list-widgets`,
/// `/resources/{slug}/records/{id}/widgets`, `/pages/{page}/items` and `/metrics/{slug}`. Each item has its
/// data or its own error.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "wire-contract", schemars(rename = "ItemsReply"))]
pub struct ItemsReply<I = ItemResult> {
    /// The items.
    pub data: Vec<I>,
}

/// One item with its data, at `200`.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "wire-contract", schemars(rename = "ItemReply"))]
pub struct ItemReply<I = ItemResult> {
    /// The item, with its data.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(extend(
            "properties" = { "data": { "$ref": "#/$defs/WidgetData" } },
            "required" = ["data"],
        ))
    )]
    pub data: I,
}

/// One item's own failure, at the status of its error's code: the item's envelope, with `error`
/// in place of `data`.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "wire-contract", schemars(rename = "ItemErrorReply"))]
pub struct ItemErrorReply<I = ItemResult> {
    /// The item, with its error.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(extend(
            "properties" = { "error": { "$ref": "#/$defs/ErrorBody" } },
            "required" = ["error"],
        ))
    )]
    pub data: I,
}
