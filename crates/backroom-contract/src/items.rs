//! Dashboard items: widgets and metrics, one at a time or as a board, a strip or a record's.

use std::collections::BTreeMap;

use backroom::data::{ItemKind, ItemOutcome, ItemPeriod, RecordTitle};
use backroom::{IsoTimestamp, Range};
use schemars::JsonSchema;

use crate::mirrors::ActorNames;

/// One dashboard item, resolved (`backroom::data::ItemResult`, whose own schema leaves out
/// `actors`): `data` or `error`, flattened in.
#[derive(JsonSchema)]
pub struct ItemResult {
    /// `widget-id`, or `metric:{slug}:{name}`.
    pub id: String,
    /// Widget or metric.
    pub kind: ItemKind,
    /// The title.
    pub title: String,
    /// A metric's resource.
    pub resource: Option<String>,
    /// A metric's name.
    pub metric: Option<String>,
    /// On a page, the id of the tab whose board holds the item.
    #[serde(skip_serializing_if = "crate::omitted")]
    pub tab: String,
    /// The range shown.
    pub range: Option<Range>,
    /// The ranges offered.
    pub ranges: Vec<Range>,
    /// The resolved period of a ranged or date-bound item, both ends inclusive.
    #[serde(skip_serializing_if = "crate::omitted")]
    pub period: ItemPeriod,
    /// When the data was computed.
    pub computed_at: IsoTimestamp,
    /// The data came from the cache.
    pub cached: bool,
    /// `data`, or `error`.
    #[serde(flatten)]
    pub outcome: ItemOutcome,
    /// Display names of the actors in the item's tables (the session SPA only).
    #[serde(skip_serializing_if = "crate::omitted")]
    pub actors: ActorNames,
    /// Titles of the records in the item's tables, by resource and key.
    #[serde(skip_serializing_if = "crate::omitted")]
    pub records: BTreeMap<String, BTreeMap<String, RecordTitle>>,
    /// The widget wrote its data in the viewer's language (present only when it did).
    #[serde(skip_serializing_if = "crate::omitted")]
    #[schemars(extend("const" = true))]
    pub localized: bool,
}

/// A board, strip or record's items, over the item above.
pub type ItemsReply = backroom::__wire::items::ItemsReply<ItemResult>;

/// One item with its data, over the item above.
pub type ItemReply = backroom::__wire::items::ItemReply<ItemResult>;

/// One item's own failure, over the item above.
pub type ItemErrorReply = backroom::__wire::items::ItemErrorReply<ItemResult>;
