//! The lookups: picker and filter options, view counts, badges and global search.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::action::Choice;
use crate::filters::{Badge, ViewCount};
use crate::provider::Offered;
use crate::security::enforce::{RelationOption, SearchHit};

/// `GET /resources/{slug}/options`: a relation picker's options.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct RelationOptions {
    /// The options.
    pub data: Vec<RelationOption>,
}

/// A filter's options: `GET /resources/{slug}/filters/{name}/options`, and the page and board
/// filter routes.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct FilterOptions {
    /// The options.
    pub data: Vec<Offered>,
}

/// `GET /resources/{slug}/actions/{name}/options/{input}`: a computed option input's choices.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ChoiceOptions {
    /// The choices.
    pub data: Vec<Choice>,
}

/// `GET /resources/{slug}/actions/{name}/prefill/{id}`: the input values an action suggests for
/// one record.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ActionPrefill {
    /// Values by input name: a subset of the action's input schema (published in `/schema`).
    pub data: serde_json::Map<String, serde_json::Value>,
}

/// `GET /resources/{slug}/views`: each available view's count.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ViewCounts {
    /// The counts, one per view.
    pub data: Vec<ViewCount>,
}

/// `GET /badges`: the sidebar's badges, by resource slug and by page ID.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct Badges {
    /// By resource slug.
    pub data: BTreeMap<String, Badge>,
    /// By page ID.
    pub pages: BTreeMap<String, Badge>,
}

/// `GET /search`: global search's hits.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct SearchReply {
    /// The hits, in manifest order.
    pub data: Vec<SearchHit>,
}
