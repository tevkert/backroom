//! The list's shape: row tones, grouping and column summaries, declared on a resource and computed
//! on each list page.

pub(crate) mod eval;
pub(crate) mod groups;
pub(crate) mod summaries;

pub use groups::{GroupOption, GroupValue, ListGroup, ListGroups};
pub use summaries::{SummaryBy, SummaryRow, SummarySpec, SummaryValue};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::i18n::Text;
use crate::resource::ErasedResource;
use crate::schema::{FieldDef, FieldType};
use crate::security::FilterExpr;
use crate::widget::Tone;

/// The most row tone rules a resource declares.
pub const MAX_ROW_TONES: usize = 8;
/// The most columns a list may be grouped by.
pub const MAX_GROUP_COLUMNS: usize = 8;
/// The most column summaries a resource declares.
pub const MAX_SUMMARIES: usize = 8;
/// The longest row tone label, in characters (its English).
pub const MAX_TONE_LABEL: usize = 60;

/// One row tone: the list rows `clause` matches are tinted `tone` and labelled `label`
/// (`o.row_tone(..)`; a hand-written resource returns them from `Resource::row_tones`).
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct RowToneRule {
    pub(crate) clause: Result<FilterExpr, String>,
    pub(crate) tone: Tone,
    pub(crate) label: Text,
}

impl RowToneRule {
    /// The rule tinting the rows `clause` matches.
    pub fn new(clause: FilterExpr, tone: Tone, label: impl Into<Text>) -> Self {
        Self {
            clause: Ok(clause),
            tone,
            label: label.into(),
        }
    }

    /// The rule from a typed clause (its own error kept for boot).
    pub(crate) fn of<M>(clause: crate::policy::Clause<M>, tone: Tone, label: Text) -> Self {
        Self {
            clause: clause.into_expr(),
            tone,
            label,
        }
    }

    /// The clause.
    pub fn clause(&self) -> Option<&FilterExpr> {
        self.clause.as_ref().ok()
    }

    /// The tone.
    pub fn tone(&self) -> Tone {
        self.tone
    }

    /// The label.
    pub fn label(&self) -> &Text {
        &self.label
    }
}

/// A list row's tone on the wire.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct RowTone {
    /// The tone.
    pub tone: Tone,
    /// The label, in the requester's language.
    pub label: String,
}

/// What a date column is grouped by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum GroupUnit {
    /// Days on the panel's clock.
    Day,
    /// ISO weeks on the panel's clock, keyed by their Monday.
    Week,
    /// Months on the panel's clock, keyed by their first day.
    Month,
}

impl GroupUnit {
    /// Every unit, in order.
    pub const ALL: [Self; 3] = [Self::Day, Self::Week, Self::Month];

    /// The request's spelling (`day`, `week`, `month`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
        }
    }

    /// The unit `text` spells.
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|unit| unit.as_str() == text)
    }

    pub(crate) const fn bucketing(self) -> crate::metric::Bucketing {
        match self {
            Self::Day => crate::metric::Bucketing::Daily,
            Self::Week => crate::metric::Bucketing::Weekly,
            Self::Month => crate::metric::Bucketing::Monthly,
        }
    }

    pub(crate) const fn bucket_unit(self) -> crate::resource::BucketUnit {
        match self {
            Self::Day => crate::resource::BucketUnit::Day,
            Self::Week => crate::resource::BucketUnit::Week,
            Self::Month => crate::resource::BucketUnit::Month,
        }
    }
}

/// What a column's footer shows, over every row the list selects.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SummaryOp {
    /// The sum (exact for integers and decimals).
    Sum,
    /// The average, as a float.
    Avg,
    /// How many rows have a value.
    Count,
    /// The smallest value.
    Min,
    /// The largest value.
    Max,
}

impl SummaryOp {
    /// Whether the operation needs a number column.
    pub const fn numeric(self) -> bool {
        matches!(self, Self::Sum | Self::Avg | Self::Min | Self::Max)
    }
}

/// A resource's list shape: its row tones, the columns its list may be grouped by, and the
/// grouping the panel opens it with.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct ListShape {
    /// Row tones, tried in order.
    pub tones: Vec<RowToneRule>,
    /// The columns `group_by` may name.
    pub group_by: Vec<String>,
    /// The panel's grouping, as the request spells it (`status`, `placed_on:month`).
    pub default_group_by: Option<String>,
}

impl ListShape {
    /// The empty shape.
    pub(crate) fn empty() -> &'static Self {
        static EMPTY: std::sync::OnceLock<ListShape> = std::sync::OnceLock::new();
        EMPTY.get_or_init(Self::default)
    }

    /// Whether `column` may be grouped by.
    pub(crate) fn groups_by(&self, column: &str) -> bool {
        self.group_by.iter().any(|declared| declared == column)
    }
}

/// Whether a grouping by `field` takes a unit (a date column does).
pub(crate) fn dated(field: &FieldDef) -> bool {
    matches!(field.kind, FieldType::Date | FieldType::DateTime | FieldType::Timestamp)
}

/// Whether `field`'s kind may be grouped by: an enum, a bool, a belongs-to key, or a date.
fn groupable_kind(field: &FieldDef) -> bool {
    matches!(
        field.kind,
        FieldType::Enum(_) | FieldType::Bool | FieldType::Relation(_)
    ) || dated(field)
}

/// Why a row tone's clause can't evaluate in memory with the meaning SQL gives it, or `None`.
fn tone_clause_problem(res: &dyn ErasedResource, expr: &FilterExpr) -> Option<String> {
    let text = |col: &str| {
        res.field(col)
            .is_some_and(|field| matches!(field.kind, FieldType::String | FieldType::Text))
    };
    let column = |col: &str| -> Option<String> {
        match res.field(col) {
            None => Some(format!("`{col}` isn't a field")),
            Some(field) if !crate::security::columns::stored_scalar(field) => {
                Some(format!("`{col}` isn't a stored value of the row"))
            }
            Some(_) if text(col) => Some(format!(
                "`{col}` is text, which databases compare differently, so a tone can't match it"
            )),
            Some(_) => None,
        }
    };
    // Databases order enums (by declaration or by text), bools, UUIDs and keys differently, so a
    // tone orders only numbers and dates and times, whose order every database shares.
    let ordered = |col: &str| -> Option<String> {
        column(col).or_else(|| match res.field(col).map(|field| &field.kind) {
            Some(kind)
                if crate::security::columns::numeric(kind)
                    || matches!(
                        kind,
                        FieldType::Date | FieldType::DateTime | FieldType::Timestamp | FieldType::Time
                    ) =>
            {
                None
            }
            _ => Some(format!(
                "`{col}` orders differently on each database, so a tone compares it only for equality"
            )),
        })
    };
    match expr {
        FilterExpr::Eq { col, .. } | FilterExpr::Ne { col, .. } | FilterExpr::In { col, .. } => column(col),
        FilterExpr::Gt { col, .. }
        | FilterExpr::Gte { col, .. }
        | FilterExpr::Lt { col, .. }
        | FilterExpr::Lte { col, .. } => ordered(col),
        FilterExpr::IsNull { col, .. } => match res.field(col) {
            None => Some(format!("`{col}` isn't a field")),
            Some(field) if !crate::security::columns::stored_scalar(field) => {
                Some(format!("`{col}` isn't a stored value of the row"))
            }
            Some(_) => None,
        },
        FilterExpr::Columns { left, right, .. } => column(left).or_else(|| column(right)),
        FilterExpr::And(items) | FilterExpr::Or(items) => {
            if items.is_empty() {
                return Some("an empty `and` / `or` group".to_owned());
            }
            items.iter().find_map(|item| tone_clause_problem(res, item))
        }
        FilterExpr::Contains { .. } => Some("`contains` matches text, which a tone can't".to_owned()),
        FilterExpr::Sql(_) => Some("an opaque `Clause::sql` can't be evaluated on the page".to_owned()),
        FilterExpr::Related { .. } => Some("a relation predicate reads other rows".to_owned()),
    }
}

/// The boot problems of `res`'s list shape: its row tones, its grouping, its column summaries,
/// and the column comparisons and relative days of its views and base clause.
pub(crate) fn problems(res: &dyn ErasedResource) -> Vec<String> {
    let mut problems = Vec::new();
    let shape = res.list_shape();
    // Row tones.
    if shape.tones.len() > MAX_ROW_TONES {
        problems.push(format!(
            "row_tone: at most {MAX_ROW_TONES} rules, not {}",
            shape.tones.len()
        ));
    }
    for (index, rule) in shape.tones.iter().enumerate() {
        let at = |problem: String| format!("row_tone #{}: {problem}", index + 1);
        let label = rule.label.english();
        if label.trim().is_empty() {
            problems.push(at("its label is empty".to_owned()));
        } else if label.chars().count() > MAX_TONE_LABEL {
            problems.push(at(format!("its label is over {MAX_TONE_LABEL} characters")));
        }
        match &rule.clause {
            Err(error) => problems.push(at(error.clone())),
            Ok(expr) => {
                if let Some(problem) = tone_clause_problem(res, expr)
                    .or_else(|| crate::security::columns::memory_clause_problem(res, expr))
                {
                    problems.push(at(problem));
                }
            }
        }
    }
    // Grouping.
    let supports = res.store().supports_grouping();
    if shape.group_by.len() > MAX_GROUP_COLUMNS {
        problems.push(format!(
            "group_by: at most {MAX_GROUP_COLUMNS} columns, not {}",
            shape.group_by.len()
        ));
    }
    if !shape.group_by.is_empty() && !supports {
        problems.push("group_by: the resource's store can't group a list".to_owned());
    }
    for (index, column) in shape.group_by.iter().enumerate() {
        if shape.group_by[..index].contains(column) {
            problems.push(format!("group_by: `{column}` is listed twice"));
            continue;
        }
        match res.field(column) {
            None => problems.push(format!("group_by: `{column}` isn't a field")),
            Some(field) if !crate::security::columns::stored_scalar(field) || !groupable_kind(field) => {
                problems.push(format!(
                    "group_by: `{column}` isn't an enum, a bool, a belongs-to key or a date stored on the row"
                ));
            }
            Some(field) if !field.filterable => {
                problems.push(format!("group_by: `{column}` isn't filterable"));
            }
            Some(_) => {}
        }
    }
    if let Some(choice) = &shape.default_group_by {
        match groups::parse(choice) {
            Err(_) | Ok(None) => problems.push(format!("default_group_by: `{choice}` isn't `field` or `field:unit`")),
            Ok(Some(asked)) => {
                if !shape.groups_by(&asked.field) {
                    problems.push(format!(
                        "default_group_by: `{}` isn't one of the list's `group_by` columns",
                        asked.field
                    ));
                } else if let Some(field) = res.field(&asked.field) {
                    if dated(field) && asked.unit.is_none() {
                        problems.push(format!(
                            "default_group_by: `{}` is a date, so give it a unit (day, week or month)",
                            asked.field
                        ));
                    } else if !dated(field) && asked.unit.is_some() {
                        problems.push(format!(
                            "default_group_by: `{}` isn't a date, so it takes no unit",
                            asked.field
                        ));
                    }
                }
            }
        }
    }
    // Column summaries.
    let summarized: Vec<&FieldDef> = res.fields().iter().filter(|field| field.summary.is_some()).collect();
    if summarized.len() > MAX_SUMMARIES {
        problems.push(format!(
            "summary: at most {MAX_SUMMARIES} columns, not {}",
            summarized.len()
        ));
    }
    if !summarized.is_empty() && !supports {
        problems.push("summary: the resource's store can't summarize a list".to_owned());
    }
    if !summarized.is_empty() && res.totals() == crate::resource::Totals::Off {
        problems.push(
            "summary: footers show when the list's total is exact, and a `Totals::Off` resource never counts one"
                .to_owned(),
        );
    }
    for field in summarized {
        let op = field.summary.unwrap_or(SummaryOp::Count);
        if !crate::security::columns::stored_scalar(field) {
            problems.push(format!(
                "field `{}`: a summary reads a value stored on the row",
                field.name
            ));
        } else if op.numeric() && !crate::security::columns::numeric(&field.kind) {
            problems.push(format!(
                "field `{}`: `{op:?}` needs a number column; `Count` counts any column",
                field.name
            ));
        }
    }
    // Views and the base clause: comparable column comparisons, relative days on dates.
    if let Some(base) = res.base_query()
        && let Some(problem) = crate::security::columns::clause_problem(res, &base)
    {
        problems.push(format!("base_query: {problem}"));
    }
    for view in res.views() {
        if let crate::filters::ViewClause::Static(Some(Ok(expr))) = &view.clause
            && let Some(problem) = crate::security::columns::clause_problem(res, expr)
        {
            problems.push(format!("view `{}`: {problem}", view.name));
        }
    }
    problems
}
