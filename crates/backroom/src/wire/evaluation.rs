//! Draft evaluation plans and replies.
use super::manifest::Condition;
use serde::Serialize;

/// Draft plans visible to the caller.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct Evaluation {
    /// Create.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "EvaluationPlan"))]
    pub create: Option<EvaluationPlan>,
    /// Update.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "EvaluationPlan"))]
    pub update: Option<EvaluationPlan>,
}

/// Triggers and outputs for one operation.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct EvaluationPlan {
    /// Fields whose changes trigger a new evaluation.
    pub evaluates_on: Vec<String>,
    /// Choices.
    pub choices: Vec<ChoicePlan>,
    /// Derived.
    pub derived: Vec<DisplayPlan>,
}

/// A select whose choices depend on the current draft.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ChoicePlan {
    /// The target field.
    pub field: String,
    /// Readable draft inputs.
    pub depends_on: Vec<String>,
}

/// A form-only calculation and its placement.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct DisplayPlan {
    /// Name.
    pub name: String,
    /// Label.
    pub label: String,
    /// Readable draft inputs.
    pub depends_on: Vec<String>,
    /// Tab.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub tab: Option<String>,
    /// Panel.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub panel: Option<String>,
}

/// Projected results for one draft snapshot.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct EvaluationReply {
    /// The civil day in the panel time zone.
    pub today: String,
    /// Choices.
    pub choices: Vec<DraftChoices>,
    /// Derived.
    pub derived: Vec<DraftDisplay>,
    /// Conditions.
    pub conditions: Vec<ConditionState>,
}

/// The offered values for a draft select.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct DraftChoices {
    /// The target field.
    pub field: String,
    /// Allowed values in display order.
    pub options: Vec<crate::provider::Offered>,
}

/// Calculated plain text or null for an incomplete draft.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct DraftDisplay {
    /// Name.
    pub name: String,
    /// The formatted result, if available.
    pub value: Option<String>,
}

/// Literal rules and their current decisions.
#[derive(Clone, Debug, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ConditionState {
    /// The target field.
    pub field: String,
    /// Visible when.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Condition"))]
    pub visible_when: Option<Condition>,
    /// Readonly when.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Condition"))]
    pub readonly_when: Option<Condition>,
    /// Required when.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Condition"))]
    pub required_when: Option<Condition>,
    /// Visible.
    pub visible: bool,
    /// Whether the stored read-only gate holds.
    pub readonly: bool,
    /// Required.
    pub required: bool,
}
