//! Production manifest declarations and the action placement discriminator.
pub use backroom::__wire::manifest::*;
pub use backroom::__wire::manifest::{
    PageTabEntry as PageTab, RelationAggregateOp as AggregateOp, ServerValueCode as ServerValue,
};
pub use backroom::NavStyle;
pub use backroom::acting::Limits;
pub use backroom::acting::WhoToken as OwnToken;
pub use backroom::action::ActionTarget;
pub use backroom::fields::layout::FormPanel;
pub use backroom::fields::layout::FormTab;
pub use backroom::fields::layout::RowPlace;
pub use backroom::impersonation::ManifestImpersonation;
pub use backroom::layout::Flow;
pub use backroom::layout::Span;
pub use backroom::link::LinkPlacement;
pub use backroom::metric::MetricKind;
pub use backroom::resource::StoreCapabilities;
pub use backroom::schema::CellHints;
pub use backroom::schema::Display;
pub use backroom::schema::ManyMode;
pub use backroom::schema::RelationDef as RelationTarget;
pub use backroom::schema::SearchMode;
pub use backroom::security::enforce::Abilities;
pub use backroom::security::enforce::RelatedView;
use schemars::JsonSchema;
/// Where the SPA offers an action (`backroom::action::Placement`).
#[derive(JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ActionPlacement {
    /// The bulk bar over selected rows.
    Bulk,
    /// A row's menu.
    Row,
    /// The record page.
    Detail,
    /// The list's header.
    Index,
}
