//! Conditions on an action's inputs.
//!
//! `#[backroom::action(.., visible_when(detail, When::input("mode").eq("full")))]` shows the
//! `detail` input only while `mode` is `full`. The condition uses field conditions' wire form
//! (`x-admin.visible_when`) and evaluator ([`crate::fields::when`]), over inputs whose domains both
//! the kernel and the SPA decode exactly: enum and bool inputs compared by value, any optional
//! input tested for presence.
//!
//! One presence rule holds everywhere: a hidden input must be absent (`null` counts as sent). A
//! run or dry run refuses one (`422`), and deferred work (an approval, a queued run's start)
//! refuses a stored one (`403` "An input is no longer valid."), never stripping the payload.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::BackroomError;
use crate::action::ErasedAction;
use crate::fields::when;
use crate::schema::{FieldDef, FieldType, OptionLabel};
use crate::security::{FilterExpr, FilterValue};

/// The most leaves, and the deepest nesting, an input condition may have (as field conditions).
const MAX_LEAVES: usize = 16;
const MAX_DEPTH: usize = 3;

/// A condition on an action's other inputs: `When::input("mode").eq("full")`, combined with
/// [`and`](Self::and) / [`or`](Self::or).
#[derive(Clone, Debug, PartialEq)]
pub struct When(pub(crate) FilterExpr);

/// One input of a [`When`] condition, before its comparison.
#[derive(Clone, Copy, Debug)]
pub struct WhenInput(&'static str);

/// A literal an input is compared with: an enum input's value or a bool.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum WhenValue {
    /// An enum input's serde value.
    Text(String),
    /// A bool input's value.
    Bool(bool),
}

impl From<&str> for WhenValue {
    fn from(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}

impl From<String> for WhenValue {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl From<bool> for WhenValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<WhenValue> for FilterValue {
    fn from(value: WhenValue) -> Self {
        match value {
            WhenValue::Text(text) => Self::Str(text),
            WhenValue::Bool(flag) => Self::Bool(flag),
        }
    }
}

impl When {
    /// The input `name` (another property of the action's input).
    pub const fn input(name: &'static str) -> WhenInput {
        WhenInput(name)
    }

    /// Both conditions.
    #[must_use]
    pub fn and(self, other: Self) -> Self {
        Self(match self.0 {
            FilterExpr::And(mut items) => {
                items.push(other.0);
                FilterExpr::And(items)
            }
            expr => FilterExpr::And(vec![expr, other.0]),
        })
    }

    /// Either condition.
    #[must_use]
    pub fn or(self, other: Self) -> Self {
        Self(match self.0 {
            FilterExpr::Or(mut items) => {
                items.push(other.0);
                FilterExpr::Or(items)
            }
            expr => FilterExpr::Or(vec![expr, other.0]),
        })
    }
}

impl WhenInput {
    /// Before today's start in the panel time zone.
    pub fn lt_today(self) -> When {
        When(FilterExpr::Lt {
            col: self.0.into(),
            val: FilterValue::Relative(crate::policy::RelativeDate::today()),
        })
    }
    /// Before tomorrow's start in the panel time zone.
    pub fn lte_today(self) -> When {
        When(FilterExpr::Lt {
            col: self.0.into(),
            val: FilterValue::Relative(crate::policy::RelativeDate::days_ahead(1)),
        })
    }
    /// On today's civil day in the panel time zone.
    pub fn eq_today(self) -> When {
        When(FilterExpr::Eq {
            col: self.0.into(),
            val: FilterValue::Relative(crate::policy::RelativeDate::today()),
        })
    }
    /// At or after today's start in the panel time zone.
    pub fn gte_today(self) -> When {
        When(FilterExpr::Gte {
            col: self.0.into(),
            val: FilterValue::Relative(crate::policy::RelativeDate::today()),
        })
    }
    /// At or after tomorrow's start in the panel time zone.
    pub fn gt_today(self) -> When {
        When(FilterExpr::Gte {
            col: self.0.into(),
            val: FilterValue::Relative(crate::policy::RelativeDate::days_ahead(1)),
        })
    }

    /// The input is `value`.
    pub fn eq(self, value: impl Into<WhenValue>) -> When {
        When(FilterExpr::Eq {
            col: self.0.to_owned(),
            val: value.into().into(),
        })
    }

    /// The input is set and isn't `value`.
    pub fn ne(self, value: impl Into<WhenValue>) -> When {
        When(FilterExpr::Ne {
            col: self.0.to_owned(),
            val: value.into().into(),
        })
    }

    /// The input is one of `values`.
    pub fn is_in<V: Into<WhenValue>>(self, values: impl IntoIterator<Item = V>) -> When {
        When(FilterExpr::In {
            col: self.0.to_owned(),
            vals: values.into_iter().map(|value| value.into().into()).collect(),
        })
    }

    /// The input is empty (absent, `null` or `""`).
    pub fn is_null(self) -> When {
        When(FilterExpr::IsNull {
            col: self.0.to_owned(),
            is_null: true,
        })
    }

    /// The input is set.
    pub fn is_not_null(self) -> When {
        When(FilterExpr::IsNull {
            col: self.0.to_owned(),
            is_null: false,
        })
    }
}

/// The input schema's properties as fields, for the condition evaluator and its sentences: an enum
/// (with its `oneOf` titles), a bool, or anything else (read for presence only).
fn input_fields(schema: &Value) -> Vec<FieldDef> {
    let empty = Map::new();
    let properties = schema.get("properties").and_then(Value::as_object).unwrap_or(&empty);
    properties
        .iter()
        .map(|(name, property)| {
            let kind = if let Some(values) = property.get("enum").and_then(Value::as_array) {
                FieldType::Enum(values.iter().filter_map(Value::as_str).map(str::to_owned).collect())
            } else if types(property).contains(&"boolean") {
                FieldType::Bool
            } else if types(property).contains(&"string") {
                match property.get("format").and_then(Value::as_str) {
                    Some("date") => FieldType::Date,
                    Some("date-time") => FieldType::Timestamp,
                    _ => FieldType::String,
                }
            } else {
                FieldType::String
            };
            let mut field = FieldDef::new(name.clone(), kind);
            if let Some(title) = property.get("title").and_then(Value::as_str) {
                field.label = title.to_owned();
            }
            for branch in property.get("oneOf").and_then(Value::as_array).into_iter().flatten() {
                if let (Some(value), Some(title)) = (
                    branch.get("const").and_then(Value::as_str),
                    branch.get("title").and_then(Value::as_str),
                ) {
                    field.option_labels.push(OptionLabel {
                        value: value.to_owned(),
                        label: Some(title.to_owned()),
                        description: None,
                    });
                }
            }
            field
        })
        .collect()
}

/// A property's JSON types (`"type": "x"` or `"type": ["x", "null"]`).
fn types(property: &Value) -> Vec<&str> {
    match property.get("type") {
        Some(Value::String(kind)) => vec![kind.as_str()],
        Some(Value::Array(kinds)) => kinds.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    }
}

/// Publishes each condition on its property: `x-admin.visible_when` and the "Only used when …"
/// sentence after its description. Names that aren't properties are left to [`problem`].
pub(crate) fn publish(schema: &mut Value, conditions: &[(&'static str, When)]) {
    if conditions.is_empty() {
        return;
    }
    let fields = input_fields(schema);
    let field = |name: &str| fields.iter().find(|field| field.name == name);
    let Some(properties) = schema.get_mut("properties").and_then(Value::as_object_mut) else {
        return;
    };
    for (name, when) in conditions {
        let Some(property) = properties.get_mut(*name).and_then(Value::as_object_mut) else {
            continue;
        };
        let sentence = when::hidden_message(&when.0, &field);
        let description = match property.get("description").and_then(Value::as_str) {
            Some(text) if !text.is_empty() => format!("{text} {sentence}"),
            _ => sentence,
        };
        property.insert("description".to_owned(), Value::String(description));
        if when.0.has_relative() {
            continue;
        }
        let admin = property.entry("x-admin").or_insert_with(|| Value::Object(Map::new()));
        if let Some(admin) = admin.as_object_mut() {
            admin.insert(
                "visible_when".to_owned(),
                serde_json::to_value(&when.0).unwrap_or_default(),
            );
        }
    }
}

// Only the canonical schema distinguishes a civil date from an instant.
fn expand(expr: &mut FilterExpr, fields: &[FieldDef]) {
    match expr {
        FilterExpr::Eq {
            col,
            val: FilterValue::Relative(_),
        } if fields.iter().any(|f| f.name == *col && f.kind == FieldType::Timestamp) => {
            *expr = FilterExpr::And(vec![
                FilterExpr::Gte {
                    col: col.clone(),
                    val: FilterValue::Relative(crate::policy::RelativeDate::today()),
                },
                FilterExpr::Lt {
                    col: col.clone(),
                    val: FilterValue::Relative(crate::policy::RelativeDate::days_ahead(1)),
                },
            ]);
        }
        FilterExpr::And(items) | FilterExpr::Or(items) => items.iter_mut().for_each(|item| expand(item, fields)),
        _ => (),
    }
}

fn resolve(ctx: &crate::AdminContext, fields: &[FieldDef], when: &mut When) {
    if !when.0.has_relative() {
        return;
    }
    expand(&mut when.0, fields);
    when.0 = crate::security::relative::resolve_with(
        &|name| fields.iter().find(|f| f.name == name).map(|f| &f.kind),
        when.0.clone(),
        ctx.today(),
        ctx.timezone(),
    );
}

pub(crate) fn project(action: &dyn ErasedAction, schema: &Value, ctx: &crate::AdminContext) -> Value {
    let mut schema = schema.clone();
    let mut relative = action.input_conditions();
    relative.retain(|(_, c)| c.0.has_relative());
    if relative.is_empty() {
        return schema;
    }
    let fields = input_fields(&schema);
    for (name, condition) in &mut relative {
        let sentence = when::hidden_message(&condition.0, &|name| fields.iter().find(|f| f.name == name));
        if let Some(Value::String(text)) = schema["properties"][*name].get_mut("description")
            && let Some(prefix) = text.strip_suffix(&sentence)
        {
            *text = prefix.trim_end().to_owned();
        }
        resolve(ctx, &fields, condition);
    }
    publish(&mut schema, &relative);
    schema
}

/// Why `action`'s input conditions can't boot, naming the input: a
/// name that isn't an input or is named twice, an input that can't be omitted, a controller that
/// isn't another input or is itself conditional, a value comparison on a controller that isn't an
/// enum or a bool, a literal that isn't one of its values, or too many leaves or levels.
pub(crate) fn problem(action: &dyn ErasedAction) -> Option<String> {
    let conditions = action.input_conditions();
    if conditions.is_empty() {
        return None;
    }
    let schema = action.input_schema().ok()?;
    let fields = input_fields(schema);
    let required: Vec<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .map(|names| names.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let conditional: Vec<&str> = conditions.iter().map(|(name, _)| *name).collect();
    for (index, (name, when)) in conditions.iter().enumerate() {
        if conditional[..index].contains(name) {
            return Some(format!(
                "`visible_when` names the input `{name}` twice; give it one condition"
            ));
        }
        if !fields.iter().any(|field| field.name == *name) {
            return Some(format!("`visible_when` names `{name}`, which isn't an input"));
        }
        if required.contains(name) {
            return Some(format!(
                "the input `{name}` is hidden at times, so it must be possible to leave it out: make it an \
                 `Option<T>` or give it `#[serde(default)]`"
            ));
        }
        let mut when = when.clone();
        expand(&mut when.0, &fields);
        if leaves(&when.0) > MAX_LEAVES || depth(&when.0) > MAX_DEPTH {
            return Some(format!(
                "the condition on `{name}` has more than {MAX_LEAVES} comparisons or {MAX_DEPTH} levels"
            ));
        }
        if let Some(problem) = leaf_problem(name, &when.0, &fields, &conditional) {
            return Some(problem);
        }
    }
    None
}

/// The first leaf of `expr` that can't be evaluated exactly (see [`problem`]).
fn leaf_problem(name: &str, expr: &FilterExpr, fields: &[FieldDef], conditional: &[&str]) -> Option<String> {
    let controller = |col: &str| -> Result<&FieldDef, String> {
        if col == name {
            return Err(format!("the condition on `{name}` reads `{name}` itself"));
        }
        if conditional.contains(&col) {
            return Err(format!(
                "the condition on `{name}` reads `{col}`, which has a condition of its own; conditions don't chain"
            ));
        }
        fields
            .iter()
            .find(|field| field.name == col)
            .ok_or_else(|| format!("the condition on `{name}` reads `{col}`, which isn't an input"))
    };
    let compared = |col: &str, vals: &[&FilterValue]| -> Option<String> {
        let field = match controller(col) {
            Ok(field) => field,
            Err(problem) => return Some(problem),
        };
        if !matches!(field.kind, FieldType::Enum(_) | FieldType::Bool) {
            return Some(format!(
                "the condition on `{name}` compares `{col}` by value; compare enum or bool inputs, or test \
                 `is_null`"
            ));
        }
        let valid = |val: &FilterValue| match (&field.kind, val) {
            (FieldType::Enum(values), FilterValue::Str(text)) => values.contains(text),
            (FieldType::Bool, FilterValue::Bool(_)) => true,
            _ => false,
        };
        vals.iter().find(|val| !valid(val)).map(|val| {
            format!("the condition on `{name}` compares `{col}` with {val:?}, which isn't one of its values")
        })
    };
    match expr {
        FilterExpr::Lt {
            col,
            val: FilterValue::Relative(_),
        }
        | FilterExpr::Gte {
            col,
            val: FilterValue::Relative(_),
        }
        | FilterExpr::Eq {
            col,
            val: FilterValue::Relative(_),
        } => match controller(col) {
            Ok(f) if when::date_kind(&f.kind) => None,
            Ok(_) => Some(format!(
                "the condition on `{name}` needs a date or date-time input `{col}`"
            )),
            Err(e) => Some(e),
        },
        FilterExpr::Eq { col, val } | FilterExpr::Ne { col, val } => compared(col, &[val]),
        FilterExpr::In { col, vals } => {
            if vals.is_empty() {
                return Some(format!("the condition on `{name}` compares `{col}` with no values"));
            }
            compared(col, &vals.iter().collect::<Vec<_>>())
        }
        FilterExpr::IsNull { col, .. } => controller(col).err(),
        FilterExpr::And(items) | FilterExpr::Or(items) => {
            if items.is_empty() {
                return Some(format!("the condition on `{name}` has an empty `and` / `or`"));
            }
            items
                .iter()
                .find_map(|item| leaf_problem(name, item, fields, conditional))
        }
        _ => Some(format!("the condition on `{name}` uses an operator inputs don't take")),
    }
}

fn leaves(expr: &FilterExpr) -> usize {
    match expr {
        FilterExpr::And(items) | FilterExpr::Or(items) => items.iter().map(leaves).sum(),
        _ => 1,
    }
}

fn depth(expr: &FilterExpr) -> usize {
    match expr {
        FilterExpr::And(items) | FilterExpr::Or(items) => 1 + items.iter().map(depth).max().unwrap_or(0),
        _ => 0,
    }
}

/// The hidden inputs `input` holds (present, `null` included), each with its "Only used when …"
/// message. A controller outside its domain counts as hiding (the schema check reports it first).
fn hidden(ctx: &crate::AdminContext, action: &dyn ErasedAction, input: &Value) -> Vec<(String, String)> {
    let conditions = action.input_conditions();
    if conditions.is_empty() {
        return Vec::new();
    }
    let Some(object) = input.as_object() else {
        return Vec::new();
    };
    let Ok(schema) = action.input_schema() else {
        return Vec::new();
    };
    let fields = input_fields(schema);
    let field = |name: &str| fields.iter().find(|field| field.name == name);
    let mut conditions = conditions;
    for (_, when) in &mut conditions {
        resolve(ctx, &fields, when);
    }
    conditions
        .iter()
        .filter(|(name, _)| object.contains_key(*name))
        .filter(|(_, when)| !when::holds(&when.0, &field, object).unwrap_or(false))
        .map(|(name, when)| ((*name).to_owned(), when::hidden_message(&when.0, &field)))
        .collect()
}

/// A run or dry run: each submitted hidden input is a `422` on it, "Only used when …".
pub(crate) fn check(
    ctx: &crate::AdminContext,
    action: &dyn ErasedAction,
    input: &Value,
    anchor: Option<&str>,
) -> Result<(), BackroomError> {
    if let Some(old) = ctx.reviewed_day(anchor)?
        && let Some(row) = input.as_object()
        && let Ok(schema) = action.input_schema()
    {
        let fields = input_fields(schema);
        let lookup = |n: &str| fields.iter().find(|f| f.name == n);
        for (_, mut rule) in action.input_conditions() {
            expand(&mut rule.0, &fields);
            old.check_form_bounds(&rule.0)?;
        }
        let states = |day: &crate::AdminContext| {
            action
                .input_conditions()
                .into_iter()
                .filter(|(_, w)| w.0.has_relative())
                .map(|(name, mut w)| {
                    resolve(day, &fields, &mut w);
                    crate::wire::evaluation::ConditionState {
                        field: name.to_owned(),
                        visible_when: Some((&w.0).into()),
                        visible: when::holds(&w.0, &lookup, row).unwrap_or(false),
                        readonly_when: None,
                        required_when: None,
                        readonly: false,
                        required: false,
                    }
                })
                .collect()
        };
        crate::security::enforce::evaluate::compare_days(ctx, states(&old), states(ctx))?;
    }
    let hidden = hidden(ctx, action, input);
    if hidden.is_empty() {
        return Ok(());
    }
    let mut fields: BTreeMap<String, Vec<crate::i18n::Text>> = BTreeMap::new();
    for (name, message) in hidden {
        fields.entry(name).or_default().push(message.into());
    }
    Err(BackroomError::Validation {
        message: crate::i18n::msg!("error.validation_failed"),
        fields,
    })
}

/// Deferred work (an approval's apply, a queued run's start): a stored input that holds an input
/// the current rules hide is refused, `403` "An input is no longer valid.", never stripped.
pub(crate) fn still_shown(
    ctx: &crate::AdminContext,
    action: &dyn ErasedAction,
    input: &Value,
) -> Result<(), BackroomError> {
    if hidden(&ctx.fresh_form(), action, input).is_empty() {
        Ok(())
    } else {
        Err(BackroomError::Forbidden(crate::approvals::INPUT_GONE.into()))
    }
}
