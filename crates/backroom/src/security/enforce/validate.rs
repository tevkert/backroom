//! Validating a list request: its conditions, filters, sorts and fields, against what the actor may
//! read and what the store supports.

use super::*;

/// Default rows per page.
pub const DEFAULT_PER_PAGE: u64 = 25;
/// Maximum rows per page.
pub const MAX_PER_PAGE: u64 = 100;

/// An unvalidated list request, as parsed from a surface.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct ListRequest {
    /// 1-based page.
    pub page: Option<u64>,
    /// Rows per page (capped at [`MAX_PER_PAGE`]).
    pub per_page: Option<u64>,
    /// `field` or `-field`.
    pub sort: Option<String>,
    /// Free-text search term.
    pub search: Option<String>,
    /// User filter.
    pub filter: Option<FilterExpr>,
    /// Filter conditions as a surface parsed them, ANDed with `filter`. The kernel checks their
    /// fields before their operators and values, so hidden and unknown fields answer alike.
    pub conditions: Vec<Condition>,
    /// The fields to return (`fields=`); the key and the title stay when readable.
    pub fields: Option<Vec<String>>,
    /// Whether to include a total (default `true`).
    pub count: Option<bool>,
    /// A preset view (`view=`).
    pub view: Option<String>,
    /// Named-filter inputs as typed JSON: MCP's non-object `filters` entries.
    pub inputs: Vec<(String, Value)>,
    /// Trashed records too (`with`) or only (`only`), on a soft-deleting resource.
    pub trashed: Option<crate::context::Trashed>,
    /// Whether a person's main list reply carries each row's `version` (`versions=1`); agents
    /// and services always get them.
    pub versions: bool,
    /// Whether the page carries each live row's actions (`with=row_actions`), beside the trashed
    /// rows' built-ins it always carries.
    pub with_row_actions: bool,
    /// The field to group the list by (`group_by=status`, `group_by=placed_on:month`): only the
    /// list itself reads it (the REST list, MCP `{slug}_list`, `enforce::list`); counts, exports
    /// and widget reads ignore it.
    pub group_by: Option<String>,
    /// Whether the reply carries the column summaries (`with=summaries`), computed when the total
    /// is exact.
    pub with_summaries: bool,
    /// An opaque `next_cursor` from a previous page of the same list, to read the page after it;
    /// never with `page`. Only the list itself reads it (the REST list, MCP `{slug}_list`,
    /// `enforce::list`); counts, exports and widget reads ignore it.
    pub cursor: Option<String>,
    /// Whether the surface saw a `page` beside the cursor, which it then doesn't parse (a malformed
    /// one mustn't answer before the cursor's own refusal).
    pub(crate) page_sent: bool,
    /// The day the request's relative dates resolve on: one read of the panel's clock per
    /// request, or the one a widget pass already holds.
    pub(crate) today: Option<jiff::civil::Date>,
}

/// One filter condition as a surface parsed it: `filter[field][op]=value` or MCP `filters`.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Condition {
    /// The field (or named filter).
    pub field: String,
    /// The operator; `None` when the caller named the field with no operators (an empty MCP
    /// operator object), which checks the field and filters nothing.
    pub op: Option<String>,
    /// The operand: a string from a query string, any JSON from MCP.
    pub value: Value,
    /// Whether the caller named the operator (`filter[x][op]=v`, MCP `{x: {op: v}}`) rather than
    /// a bare value (`filter[x]=v`).
    pub explicit_op: bool,
}

/// Splits a URL list on unescaped commas: inside an element `\` is written `\\` and `,` is
/// written `\,`, so `ACME\, Inc.,Other` is `["ACME, Inc.", "Other"]`.
pub fn split_list(text: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut current = String::new();
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => {
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            }
            ',' => items.push(std::mem::take(&mut current)),
            other => current.push(other),
        }
    }
    items.push(current);
    items
}

/// [`split_list`] for a list of at most `max` items, counted before any is built: `None` past it.
/// A list can come in one JSON string, which the request's value count sees as a single value, so
/// its items are bounded here instead.
pub(crate) fn split_list_at_most(text: &str, max: usize) -> Option<Vec<String>> {
    let mut items = 1_usize;
    let mut bytes = text.bytes();
    while let Some(byte) = bytes.next() {
        match byte {
            // An escaped byte is never a separator (a multi-byte character's other bytes never
            // look like `,` or `\`).
            b'\\' => {
                bytes.next();
            }
            b',' => {
                items += 1;
                if items > max {
                    return None;
                }
            }
            _ => {}
        }
    }
    Some(split_list(text))
}

/// The most items a list in one string takes where nothing smaller applies: as many as a request
/// may hold JSON values.
pub(crate) const MAX_LIST_ITEMS: usize = crate::MAX_JSON_VALUES as usize;

/// Joins a list into the URL encoding [`split_list`] reads.
pub fn join_list<S: AsRef<str>>(items: &[S]) -> String {
    items
        .iter()
        .map(|item| item.as_ref().replace('\\', "\\\\").replace(',', "\\,"))
        .collect::<Vec<_>>()
        .join(",")
}

/// A condition's filter expression (after its field passed the field check). An `in` list given
/// as text takes at most `max_in` items.
pub(crate) fn condition_expr(condition: &Condition, max_in: usize) -> BackroomResult<FilterExpr> {
    use crate::security::FilterValue;

    let invalid = |message: String| BackroomError::invalid_field(format!("filter.{}", condition.field), message);
    let scalar = |value: &Value| -> BackroomResult<FilterValue> {
        Ok(match value {
            Value::String(text) => FilterValue::Str(text.clone()),
            Value::Bool(flag) => FilterValue::Bool(*flag),
            Value::Number(number) => match (number.as_i64(), number.as_f64()) {
                (Some(int), _) => FilterValue::Int(int),
                (None, Some(float)) => FilterValue::Float(float),
                _ => return Err(invalid("Numbers must be finite.".to_owned())),
            },
            Value::Null => FilterValue::Null,
            _ => return Err(invalid("Operands are scalars (arrays only for `in`).".to_owned())),
        })
    };
    let col = condition.field.clone();
    let value = &condition.value;
    let op = condition
        .op
        .as_deref()
        .ok_or_else(|| invalid("Give an operator, such as `eq`.".to_owned()))?;
    Ok(match op {
        "eq" => FilterExpr::Eq {
            col,
            val: scalar(value)?,
        },
        "ne" => FilterExpr::Ne {
            col,
            val: scalar(value)?,
        },
        "gt" => FilterExpr::Gt {
            col,
            val: scalar(value)?,
        },
        "gte" => FilterExpr::Gte {
            col,
            val: scalar(value)?,
        },
        "lt" => FilterExpr::Lt {
            col,
            val: scalar(value)?,
        },
        "lte" => FilterExpr::Lte {
            col,
            val: scalar(value)?,
        },
        "contains" => FilterExpr::Contains {
            col,
            val: value
                .as_str()
                .ok_or_else(|| invalid("`contains` takes text.".to_owned()))?
                .to_owned(),
        },
        "in" => {
            let vals: Vec<FilterValue> = match value {
                Value::Array(items) => items.iter().map(scalar).collect::<BackroomResult<_>>()?,
                Value::String(text) if !text.is_empty() => split_list_at_most(text, max_in)
                    .ok_or_else(|| {
                        BackroomError::invalid_field(
                            format!("filter.{}", condition.field),
                            msg!("filter.in_values", max = max_in),
                        )
                    })?
                    .into_iter()
                    .map(FilterValue::Str)
                    .collect(),
                _ => return Err(invalid("`in` takes a non-empty list.".to_owned())),
            };
            if vals.is_empty() {
                return Err(invalid("`in` takes a non-empty list.".to_owned()));
            }
            FilterExpr::In { col, vals }
        }
        "null" => FilterExpr::IsNull {
            col,
            is_null: match value {
                Value::Bool(flag) => *flag,
                _ => return Err(invalid("`null` takes true or false.".to_owned())),
            },
        },
        other => return Err(invalid(format!("`{other}` isn't an operator."))),
    })
}

/// A `within` condition as the `gte` / `lt` bounds of its period on the panel's clock (after its
/// field passed the field check).
///
/// The field's type is checked here, before the bounds exist: the bounds are plain `gte` / `lt`,
/// which a number or a time of day also takes, so checking them afterwards would let `within`
/// through on any field that compares.
fn within_expr(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    condition: &Condition,
    today: jiff::civil::Date,
) -> BackroomResult<FilterExpr> {
    let name = &condition.field;
    let invalid = |message: crate::i18n::Text| BackroomError::invalid_field(format!("filter.{name}"), message);
    let allowed = res.field(name).map_or(&[][..], field_filter_operators);
    if !allowed.contains(&"within") {
        return Err(invalid(msg!("filter.within_operators", operators = allowed.join(", "))));
    }
    let tz = ctx.timezone();
    let period = condition
        .value
        .as_str()
        .and_then(Within::parse)
        .and_then(|within| within.period(today))
        .ok_or_else(|| invalid(msg!("filter.within_value")))?;
    Ok(crate::metric::period_filter(res, name, period, tz))
}

/// A many field's `has` / `has_none` condition as a bound relation predicate: any (or
/// none) of the target rows whose key `key` is one of the operand's 1–100 keys. The operand is a
/// list (MCP) or the URL's comma encoding; its shape is `schema::operand_schema`'s.
/// The most values a via field's `in` takes.
const MAX_VIA_VALUES: usize = 100;

/// A condition on the filterable via field `condition.field` as a relation predicate
/// on its belongs-to: `column eq v` or `column in (..)` on the target (1 to 100 values, no `null`).
/// The operands must fit the target column (`422` on `filter.<name>`).
fn via_condition(
    rt: Option<&PanelRuntime>,
    res: &dyn ErasedResource,
    condition: &Condition,
    column: &str,
) -> BackroomResult<Option<FilterExpr>> {
    use crate::security::FilterValue;

    let name = &condition.field;
    let invalid = |message: crate::i18n::Text| BackroomError::invalid_field(format!("filter.{name}"), message);
    let Some(op) = condition.op.as_deref() else {
        return Ok(None);
    };
    // Only `eq` and `in` compare a via field's target column; the operand of any other is never
    // parsed.
    if !matches!(op, "eq" | "in") {
        return Err(invalid(msg!("filter.via_operators", op = op)));
    }
    let refused = || BackroomError::Forbidden(msg!("refusal.filter_by", name = name.as_str()));
    let rt = rt.ok_or_else(refused)?;
    let decl = crate::relations::eligible::decl(rt, res, name).ok_or_else(refused)?;
    let id = crate::relations::paths::via_predicate(decl).ok_or_else(refused)?;
    let inner = match condition_expr(condition, MAX_VIA_VALUES)? {
        FilterExpr::Eq {
            val: FilterValue::Null, ..
        } => {
            return Err(invalid(msg!("filter.compare_with_value")));
        }
        FilterExpr::Eq { val, .. } if op == "eq" => FilterExpr::Eq {
            col: column.to_owned(),
            val,
        },
        FilterExpr::In { vals, .. } if op == "in" => {
            if vals.is_empty() || vals.len() > MAX_VIA_VALUES || vals.contains(&FilterValue::Null) {
                return Err(invalid(msg!("filter.in_values", max = MAX_VIA_VALUES)));
            }
            FilterExpr::In {
                col: column.to_owned(),
                vals,
            }
        }
        _ => return Err(invalid(msg!("filter.via_operators", op = op))),
    };
    let node = FilterExpr::Related {
        decl: id,
        negate: false,
        inner: Some(Box::new(inner)),
    };
    let fits = crate::relations::read::bind(rt, &node, res.slug())
        .map_err(|error| error.to_string())
        .and_then(|bound| crate::relations::plan::check_nested(rt, &bound));
    if fits.is_err() {
        return Err(invalid(msg!("filter.value_doesnt_fit")));
    }
    Ok(Some(node))
}

/// A `has` / `has_none` operand as its keys: a list, a comma list given as text (`None` past `max`
/// items, before they exist), or one key.
fn keys_operand(value: &Value, max: usize) -> Option<Vec<Value>> {
    Some(match value {
        Value::Array(items) => items.clone(),
        Value::String(text) if !text.is_empty() => {
            split_list_at_most(text, max)?.into_iter().map(Value::String).collect()
        }
        Value::String(_) => Vec::new(),
        other => vec![other.clone()],
    })
}

fn many_condition(res: &dyn ErasedResource, condition: &Condition, key: &str) -> BackroomResult<Option<FilterExpr>> {
    use crate::security::FilterValue;

    let name = &condition.field;
    let invalid = |message: String| BackroomError::invalid_field(format!("filter.{name}"), message);
    // No operator (an empty MCP operator object) checks the field and filters nothing.
    let Some(op) = condition.op.as_deref() else {
        return Ok(None);
    };
    let negate = match op {
        "has" => false,
        "has_none" => true,
        other => {
            let allowed = res.field(name).map_or(&[][..], |field| filter_operators(&field.kind));
            return Err(invalid(format!(
                "`{other}` isn't available here; use one of: {}.",
                allowed.join(", ")
            )));
        }
    };
    // The bounds are the shared operand schema's (`schema::operand_schema`).
    let schema = res
        .field(name)
        .and_then(|field| crate::schema::operand_schema(field, op));
    let bound = |key: &str, default: usize| {
        schema
            .as_ref()
            .and_then(|schema| schema[key].as_u64())
            .and_then(|bound| usize::try_from(bound).ok())
            .unwrap_or(default)
    };
    let (min, max) = (bound("minItems", 1), bound("maxItems", crate::schema::MAX_HAS_KEYS));
    let wrong_count = || invalid(format!("`{op}` takes {min} to {max} keys of the related records."));
    let items = keys_operand(&condition.value, max).ok_or_else(wrong_count)?;
    if items.len() < min.max(1) || items.len() > max {
        return Err(wrong_count());
    }
    let vals = items
        .iter()
        .map(|item| match item {
            Value::String(text) => Ok(FilterValue::Str(text.clone())),
            Value::Number(number) => number
                .as_i64()
                .map(FilterValue::Int)
                .ok_or_else(|| invalid("Keys are integers or text.".to_owned())),
            _ => Err(invalid("Keys are integers or text.".to_owned())),
        })
        .collect::<BackroomResult<Vec<_>>>()?;
    Ok(Some(FilterExpr::Related {
        decl: crate::relations::DeclId::new(res.slug(), name.clone()),
        negate,
        inner: Some(Box::new(FilterExpr::In {
            col: key.to_owned(),
            vals,
        })),
    }))
}

pub(crate) fn check_filter(res: &dyn ErasedResource, actor: &Actor, filter: &FilterExpr) -> BackroomResult<()> {
    filter.validate()?;
    // Relation predicates come from named filters, views and `has` / `has_none` only, each
    // checked by its own availability; never from a caller's raw filter.
    if filter.has_related() {
        return Err(BackroomError::Forbidden(
            "You can't filter by a relation predicate.".into(),
        ));
    }
    if filter.is_opaque() {
        return Err(BackroomError::Forbidden(
            "You can't filter by an opaque condition.".into(),
        ));
    }
    // A caller's filter is a literal one: `within` or a resolved bound says "relative to today".
    if filter.has_relative() {
        return Err(BackroomError::Forbidden(crate::i18n::msg!("refusal.relative_date")));
    }
    for column in filter.columns() {
        usable_field(res, actor, column, |field| field.filterable, "filter")?;
    }
    check_operators(res, filter)
}

/// The filter operators a field type takes (the API's names).
pub fn filter_operators(kind: &crate::schema::FieldType) -> &'static [&'static str] {
    match kind {
        FieldType::String | FieldType::Text => &["eq", "ne", "contains", "in", "null"],
        FieldType::Integer | FieldType::Float | FieldType::Decimal => {
            &["eq", "ne", "gt", "gte", "lt", "lte", "in", "null"]
        }
        // `within` is a period of whole days, so a time of day never takes it.
        FieldType::Date => &["eq", "gt", "gte", "lt", "lte", "within", "null"],
        FieldType::Time => &["eq", "gt", "gte", "lt", "lte", "null"],
        FieldType::Timestamp | FieldType::DateTime => &["gt", "gte", "lt", "lte", "within", "null"],
        FieldType::Enum(_) => &["eq", "ne", "in", "null"],
        FieldType::Bool => &["eq", "null"],
        FieldType::Relation(_) | FieldType::Uuid => &["eq", "in", "null"],
        FieldType::RawJson | FieldType::Password | FieldType::Inline(_) => &[],
        // A file field is never filtered.
        FieldType::File(_) => &[],
        // Any of these keys, none of them (operands: `schema::operand_schema`).
        FieldType::Many(_) => &["has", "has_none"],
        // Shaped values are never filtered.
        FieldType::Tags(_)
        | FieldType::MultiSelect(_)
        | FieldType::KeyValue(_)
        | FieldType::Struct(_)
        | FieldType::Repeater(_) => &[],
    }
}

/// The operators a caller's filter on `field` takes: a filterable via field compares its target
/// column with `eq` and `in`; every other field takes its type's ([`filter_operators`]).
pub fn field_filter_operators(field: &FieldDef) -> &'static [&'static str] {
    if field.is_relation_derived() && !matches!(field.kind, FieldType::Many(_)) {
        &["eq", "in"]
    } else {
        filter_operators(&field.kind)
    }
}

/// The most values a text field's `in` takes: each one is a bound parameter, and text values can
/// be long.
pub const MAX_TEXT_IN_VALUES: usize = 100;

/// The most items an `in` list given as text takes on `field`: a text field's own limit, else
/// [`MAX_LIST_ITEMS`].
fn max_in(res: &dyn ErasedResource, field: &str) -> usize {
    match res.field(field).map(|field| &field.kind) {
        Some(FieldType::String | FieldType::Text) => MAX_TEXT_IN_VALUES,
        _ => MAX_LIST_ITEMS,
    }
}

/// Whether free-text search can match a field of `kind`.
pub fn searchable_kind(kind: &FieldType) -> bool {
    matches!(
        kind,
        FieldType::String
            | FieldType::Text
            | FieldType::Integer
            | FieldType::Decimal
            | FieldType::Uuid
            | FieldType::Relation(_)
            | FieldType::Enum(_)
    )
}

/// Fails with `422` for an operator the field's type can't take. Runs after the field check, so
/// only usable fields reach it.
fn check_operators(res: &dyn ErasedResource, filter: &FilterExpr) -> BackroomResult<()> {
    let (column, op) = match filter {
        FilterExpr::And(items) | FilterExpr::Or(items) => {
            return items.iter().try_for_each(|item| check_operators(res, item));
        }
        FilterExpr::Sql(_) => {
            return Err(BackroomError::Forbidden(
                "You can't filter by an opaque condition.".into(),
            ));
        }
        // A relation predicate's operators and inner columns are checked by its plan.
        FilterExpr::Related { .. } => return Ok(()),
        FilterExpr::Columns { left, op, right } => {
            return match crate::security::columns::incomparable(res.field(left), *op, res.field(right)) {
                None => Ok(()),
                Some(problem) => Err(BackroomError::invalid_field(
                    format!("filter.{left}"),
                    crate::i18n::msg!("refusal.columns_compare", problem = problem),
                )),
            };
        }
        FilterExpr::Eq { col, .. } => (col, "eq"),
        FilterExpr::Ne { col, .. } => (col, "ne"),
        FilterExpr::In { col, .. } => (col, "in"),
        FilterExpr::Gt { col, .. } => (col, "gt"),
        FilterExpr::Gte { col, .. } => (col, "gte"),
        FilterExpr::Lt { col, .. } => (col, "lt"),
        FilterExpr::Lte { col, .. } => (col, "lte"),
        FilterExpr::Contains { col, .. } => (col, "contains"),
        FilterExpr::IsNull { col, .. } => (col, "null"),
    };
    let field = res.field(column);
    let allowed = field.map_or(&[][..], |field| filter_operators(&field.kind));
    if allowed.contains(&op) {
        let text = field.is_some_and(|field| matches!(field.kind, FieldType::String | FieldType::Text));
        match filter {
            FilterExpr::In { vals, .. } if text && vals.len() > MAX_TEXT_IN_VALUES => {
                Err(BackroomError::invalid_field(
                    format!("filter.{column}"),
                    msg!("filter.in_values", max = MAX_TEXT_IN_VALUES),
                ))
            }
            _ => Ok(()),
        }
    } else {
        Err(BackroomError::invalid_field(
            format!("filter.{column}"),
            format!("`{op}` isn't available here; use one of: {}.", allowed.join(", ")),
        ))
    }
}

/// Whether `actor` may sort by `name`: the field is sortable, the actor reads it, and the actor
/// reads **every** column its sort reads. The only sort gate: explicit, default, view, and picker
/// sorts, the manifest's `sortable`, MCP's `sort` enum, `inspect`, and export all use it.
///
/// A belongs-to field that sorts by its target's title isn't sortable here: that sort reads the
/// target through a relation plan, which the relation-aware gate (`Availability::can_sort`) holds.
pub fn can_sort(res: &dyn ErasedResource, actor: &Actor, name: &str) -> bool {
    can_sort_key(res, actor, name) && res.field(name).is_some_and(|field| !field.by_title.title_sort())
}

/// [`can_sort`] by the field's own stored value, a belongs-to field's key included: what a default
/// sort by a belongs-to field orders by.
pub(crate) fn can_sort_key(res: &dyn ErasedResource, actor: &Actor, name: &str) -> bool {
    res.field(name)
        .is_some_and(|field| field.sortable && reads_order(res, actor, field))
}

/// Whether `actor` reads the field and every column an order by it reads
/// ([`FieldDef::order_columns`]): the one read check of a sort, primary or tie-breaker.
fn reads_order(res: &dyn ErasedResource, actor: &Actor, field: &crate::schema::FieldDef) -> bool {
    can_read_field(actor, field)
        && field
            .order_columns()
            .into_iter()
            .all(|column| res.field(column).is_some_and(|source| can_read_field(actor, source)))
}

/// The sorts `actor` may use by the resource's own columns, as `field` / `-field`.
///
/// It reads no relation plan, so a belongs-to field that sorts by its target's title is never
/// listed; the MCP list tool builds its `sort` enum from the actor's relation availability
/// instead, which includes them.
pub fn sort_specs(res: &dyn ErasedResource, actor: &Actor) -> Vec<String> {
    res.fields()
        .iter()
        .filter(|field| can_sort(res, actor, &field.name))
        .flat_map(|field| [field.name.clone(), format!("-{}", field.name)])
        .collect()
}

/// Refuses, before any query, a request the store can't apply: a filter (views and named filters
/// included) on a store that can't filter, an opaque operand on one without opaque conditions, a
/// search on one that can't search, a sort on one that can't sort, and a keyset bound on one
/// without keysets. A store never silently counts or exports its whole dataset.
///
/// # Errors
///
/// `403` naming what can't be applied.
pub fn check_store(res: &dyn ErasedResource, query: &ListQuery) -> BackroomResult<()> {
    let store = res.store();
    let capabilities = store.capabilities();
    let refuse = |what: &str| {
        Err(BackroomError::Forbidden(
            format!("This resource can't apply that {what}.").into(),
        ))
    };
    if let Some(filter) = &query.filter {
        if !capabilities.filterable || !store.supports_filter_expr() {
            return refuse("filter");
        }
        if filter.is_opaque() && !store.supports_sql_conditions() {
            return refuse("filter");
        }
        if filter.has_columns() && !store.supports_column_compare() {
            return refuse("filter");
        }
        crate::security::relative::refuse_unresolved(Some(filter))?;
    }
    if query.search.is_some() && !capabilities.searchable {
        return refuse("search");
    }
    if query.sort.is_some() && !capabilities.sortable {
        return refuse("sort");
    }
    if query.after.is_some() && !store.supports_keyset() {
        return refuse("keyset");
    }
    Ok(())
}

/// A validated list request: the store query, the fields to keep, and whether to count.
#[derive(Clone, Debug)]
pub(crate) struct Validated {
    /// The view accepted for this actor, used to place row actions.
    pub(crate) view: Option<String>,
    pub(crate) query: ListQuery,
    pub(crate) fields: Option<Vec<String>>,
    pub(crate) count: bool,
    /// The relation-derived fields the search also matches (the store gets them as relation
    /// terms; `query.search.fields` names own fields only).
    pub(crate) related_search: Vec<String>,
    /// The day the request's relative dates resolved on (row tones and date groups use it too).
    pub(crate) today: jiff::civil::Date,
    /// The named filters' inputs as their closures received them (a list cursor binds them).
    pub(crate) named_inputs: Vec<(String, Value)>,
}

/// Validates a list request against the actor's field permissions and the store's abilities.
///
/// # Errors
///
/// `403` for anything the actor can't use or the store can't apply, `422` for malformed input.
pub fn validate_list(res: &dyn ErasedResource, ctx: &AdminContext, request: ListRequest) -> BackroomResult<ListQuery> {
    Ok(validate(res, ctx, request)?.query)
}

/// [`validate_list`] with the requested fields and count flag. `S`-local: every relation-derived
/// field is unavailable; relation-aware callers use [`validate_list_query`].
pub(crate) fn validate(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    request: ListRequest,
) -> BackroomResult<Validated> {
    validate_with(None, res, ctx, request, &crate::relations::Availability::none())
}

/// [`validate`] over `availability`: the relation-derived fields it lets the actor use are readable
/// (`fields=`), sortable and searchable as it says; every other one is an unknown name.
pub(crate) fn validate_with(
    rt: Option<&PanelRuntime>,
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    request: ListRequest,
    availability: &crate::relations::Availability,
) -> BackroomResult<Validated> {
    let actor = &ctx.actor;
    // One read of the panel's clock for everything this request resolves.
    let today = request.today.unwrap_or_else(|| crate::metric::today_in(ctx.timezone()));
    let explicit_sort = match request.sort.as_deref().filter(|sort| !sort.is_empty()) {
        Some(spec) => {
            let sort = Sort::parse(spec).ok_or_else(|| BackroomError::invalid_field("sort", "Invalid sort."))?;
            if !availability.can_sort(res, actor, &sort.field) {
                return Err(BackroomError::Forbidden(
                    format!("You can't sort by `{}`.", sort.field).into(),
                ));
            }
            Some(sort)
        }
        None => None,
    };
    let named = crate::filters::resolve(rt, res, ctx, &request, availability, today)?;
    // `has` / `has_none` on a many field the actor may filter by (its relation planned).
    let many = |name: &str| {
        res.field(name)
            .is_some_and(|field| matches!(field.kind, FieldType::Many(_)) && availability.filters(name))
    };
    // `eq` / `in` on a filterable via field the actor may filter by.
    let via = |name: &str| {
        res.field(name).is_some_and(FieldDef::is_relation_derived) && availability.via_filter(name).is_some()
    };
    let special = |name: &str| many(name) || via(name);
    for condition in request
        .conditions
        .iter()
        .filter(|condition| !named.handled.contains(&condition.field) && !special(&condition.field))
    {
        usable_field(res, actor, &condition.field, |field| field.filterable, "filter")?;
    }
    let mut related = Vec::new();
    for condition in request.conditions.iter().filter(|condition| many(&condition.field)) {
        let key = availability.filter_key(&condition.field).unwrap_or_default();
        related.extend(many_condition(res, condition, key)?);
    }
    for condition in request.conditions.iter().filter(|condition| via(&condition.field)) {
        let column = availability.via_filter(&condition.field).unwrap_or_default();
        related.extend(via_condition(rt, res, condition, column)?);
    }
    let mut parsed = request
        .conditions
        .iter()
        .filter(|condition| {
            condition.op.is_some() && !named.handled.contains(&condition.field) && !special(&condition.field)
        })
        .map(|condition| match condition.op.as_deref() {
            Some("within") => within_expr(res, ctx, condition, today),
            _ => condition_expr(condition, max_in(res, &condition.field)),
        })
        .collect::<BackroomResult<Vec<_>>>()?;
    let conditions = match parsed.len() {
        0 => None,
        1 => parsed.pop(),
        _ => Some(FilterExpr::And(parsed)),
    };
    let filter = FilterExpr::and_opt(request.filter, conditions);
    if let Some(filter) = &filter {
        check_filter(res, actor, filter)?;
    }
    let filter = FilterExpr::and_opt(filter, named.clause);
    let filter = related
        .into_iter()
        .fold(filter, |filter, node| FilterExpr::and_opt(filter, Some(node)));
    let mut related_search = Vec::new();
    let search = match request
        .search
        .map(|term| term.trim().to_owned())
        .filter(|term| !term.is_empty())
    {
        Some(term) => {
            let fields: Vec<String> = readable_fields(res, actor)
                .filter(|field| availability.searches_own(field))
                .map(|field| field.name.clone())
                .collect();
            related_search = availability
                .searched(res)
                .into_iter()
                .map(|field| field.name.clone())
                .collect();
            if fields.is_empty() && related_search.is_empty() {
                return Err(BackroomError::Forbidden(msg!("refusal.no_search")));
            }
            Some(Search { term, fields })
        }
        None => None,
    };
    let fields = match request.fields {
        Some(fields) => Some(check_fields(res, actor, fields, availability)?),
        None => None,
    };
    let sortable = res.store().capabilities().sortable;
    // Only the default sort has tie-breakers: a sort the request or a view names is its one column.
    let (sort, then_sort) = match explicit_sort.clone() {
        Some(sort) => (Some(sort), Vec::new()),
        None => match named.sort.filter(|sort| availability.can_sort(res, actor, &sort.field)) {
            Some(sort) => (Some(sort), Vec::new()),
            None => default_sorts_with(res, actor, availability),
        },
    };
    let (sort, then_sort) = match sortable || explicit_sort.is_some() {
        true => (sort, then_sort),
        false => (None, Vec::new()),
    };
    let query = ListQuery {
        page: request.page.unwrap_or(1).max(1),
        per_page: request
            .per_page
            .or_else(|| res.per_page_options().first().copied())
            .unwrap_or(DEFAULT_PER_PAGE)
            .clamp(1, MAX_PER_PAGE),
        sort,
        then_sort,
        filter,
        search,
        peek: false,
        after: None,
        group: None,
        bounds: false,
    };
    check_store(res, &query)?;
    Ok(Validated {
        view: request.view,
        query,
        fields,
        count: request.count.unwrap_or(true),
        related_search,
        today,
        named_inputs: named.inputs,
    })
}

/// Checks a `fields` list: each name a field the actor reads (unknown and unreadable names are the
/// same `403`, and so is a relation-derived field `availability` doesn't let through), at least one,
/// no repeats.
pub(super) fn check_fields(
    res: &dyn ErasedResource,
    actor: &Actor,
    fields: Vec<String>,
    availability: &crate::relations::Availability,
) -> BackroomResult<Vec<String>> {
    if fields.is_empty() {
        return Err(BackroomError::invalid_field("fields", "Name at least one field."));
    }
    let mut kept: Vec<String> = Vec::new();
    for name in fields {
        if !res.field(&name).is_some_and(|field| availability.reads(actor, field)) {
            return Err(BackroomError::Forbidden(format!("You can't read `{name}`.").into()));
        }
        if !kept.contains(&name) {
            kept.push(name);
        }
    }
    Ok(kept)
}

/// The resource's default sort, when `actor` may sort by its field ([`can_sort`]); a sort is a
/// read of its columns, so a hidden default would leak their order.
///
/// A default sort by a belongs-to field orders by its key, even where explicit sorts by it order by
/// the target's title.
pub fn default_sort(res: &dyn ErasedResource, actor: &Actor) -> Option<Sort> {
    res.default_sort()
        .filter(|sort| can_sort_key(res, actor, &sort.field))
        .map(|sort| by_key(res, sort))
}

/// `sort`, marked to order by the stored key when its field is a belongs-to that sorts by its
/// target's title.
fn by_key(res: &dyn ErasedResource, mut sort: Sort) -> Sort {
    sort.by_key = res.field(&sort.field).is_some_and(|field| field.by_title.title_sort());
    sort
}

/// [`default_sort`] over `availability`: a default sort by a relation-derived field holds
/// when the actor may sort by it.
pub(crate) fn default_sort_with(
    res: &dyn ErasedResource,
    actor: &Actor,
    availability: &crate::relations::Availability,
) -> Option<Sort> {
    let sort = res.default_sort()?;
    if res.field(&sort.field).is_some_and(|field| field.by_title.title_sort()) {
        return can_sort_key(res, actor, &sort.field).then(|| by_key(res, sort));
    }
    availability.can_sort(res, actor, &sort.field).then_some(sort)
}

/// [`default_sort_with`] and the tie-breakers `actor` may order by, in order: one whose
/// columns the actor doesn't read is left out, so the order never tells them apart. Without the
/// default sort itself there are none (the list orders by the key).
pub(crate) fn default_sorts_with(
    res: &dyn ErasedResource,
    actor: &Actor,
    availability: &crate::relations::Availability,
) -> (Option<Sort>, Vec<Sort>) {
    let Some(sort) = default_sort_with(res, actor, availability) else {
        return (None, Vec::new());
    };
    let then = res
        .default_sorts()
        .into_iter()
        .skip(1)
        .filter(|sort| can_order_by(res, actor, &sort.field))
        .map(|sort| by_key(res, sort))
        .collect();
    (Some(sort), then)
}

/// Whether `actor` may order by `name` as a tie-breaker: the same read check as any sort, without
/// needing the field sortable (which governs the sorts a person picks).
fn can_order_by(res: &dyn ErasedResource, actor: &Actor, name: &str) -> bool {
    res.field(name)
        .is_some_and(|field| !field.is_relation_derived() && reads_order(res, actor, field))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_text_list_is_counted_before_it_is_split() {
        assert_eq!(
            split_list_at_most("a,b,c", 3),
            Some(vec!["a".into(), "b".into(), "c".into()])
        );
        assert_eq!(split_list_at_most("a,b,c,d", 3), None);
        assert_eq!(split_list_at_most(&",".repeat(1_000_000), 100), None);
        // An escaped comma separates nothing, and an escaped backslash escapes nothing after it.
        assert_eq!(split_list_at_most("a\\,b\\,c", 1), Some(vec!["a,b,c".into()]));
        assert_eq!(split_list_at_most("a\\\\,b", 1), None);
        assert_eq!(split_list_at_most("", 1), Some(vec![String::new()]));
    }

    #[test]
    fn a_keys_operand_past_its_limit_is_never_split() {
        assert_eq!(keys_operand(&json!("1,2"), 100), Some(vec![json!("1"), json!("2")]));
        assert_eq!(keys_operand(&json!(",".repeat(100)), 100), None);
        assert_eq!(
            keys_operand(&json!(",".repeat(99)), 100).map(|keys| keys.len()),
            Some(100)
        );
        assert_eq!(keys_operand(&json!([1, 2]), 1), Some(vec![json!(1), json!(2)]));
        assert_eq!(keys_operand(&json!(7), 1), Some(vec![json!(7)]));
    }
}
