//! Dependent fields. A field with `visible_when` is *conditional*: it is used only while
//! its clause holds on the record. The clause reads its *controllers*, columns of the same record,
//! and is never compiled to SQL: [`holds`] evaluates it here and `ui/src/forms/when.ts` in the SPA,
//! over the same operand domain ([`decode`], with a shared parity fixture).

use std::collections::BTreeSet;

use serde_json::{Map, Value};

use crate::schema::{FieldDef, FieldType};
use crate::security::{FilterExpr, FilterValue};

/// At most this many leaves in one condition.
pub const MAX_LEAVES: usize = 16;
/// At most this nesting depth of `and` / `or` groups.
pub const MAX_DEPTH: usize = 3;
/// The kernel's answer for an operand outside its controller's domain.
pub const INVALID_OPERAND: &str = "This value can't be used in a condition.";
/// The fix every operator refusal names.
const VALIDATE_HINT: &str = "use `validate` for other cross-field checks";
/// The largest integer JavaScript represents exactly.
const SAFE: i128 = (1 << 53) - 1;

/// A controller's value, decoded into the shared operand domain.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Operand {
    /// `null`, a missing key or `""`.
    Empty,
    /// A bool controller's value.
    Bool(bool),
    /// An enum controller's serde string.
    Text(String),
    /// A narrow integer controller's value, within its range.
    Int(i64),
    /// Civil day, wall time or instant normalized to nanoseconds. Only like kinds are compared.
    Date(i128),
    /// Any other kind's non-empty value (only `is_null` / `is_not_null` read it).
    Set,
}

/// A value outside its controller's domain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Invalid;

/// Decodes `value` (`None`: a missing key) for `controller`: booleans for a bool, strings
/// among the enum's serde values, integer tokens within the column's range (`int_range`, never
/// past ±(2^53 − 1)); `null`, missing and `""` are [`Operand::Empty`].
///
/// # Errors
///
/// [`Invalid`] for anything else: a value past the range, a fraction for an integer, a wrong type,
/// an unknown enum value, or an integer controller with no trusted range.
pub fn decode(controller: &FieldDef, value: Option<&Value>) -> Result<Operand, Invalid> {
    let value = match value {
        None | Some(Value::Null) => return Ok(Operand::Empty),
        Some(Value::String(text)) if text.is_empty() => return Ok(Operand::Empty),
        Some(value) => value,
    };
    match &controller.kind {
        FieldType::Date | FieldType::DateTime | FieldType::Timestamp => {
            date_operand(&controller.kind, value.as_str().ok_or(Invalid)?).map(Operand::Date)
        }
        FieldType::Bool => value.as_bool().map(Operand::Bool).ok_or(Invalid),
        FieldType::Enum(values) => match value {
            Value::String(text) if values.contains(text) => Ok(Operand::Text(text.clone())),
            _ => Err(Invalid),
        },
        FieldType::Integer => {
            let Value::Number(number) = value else {
                return Err(Invalid);
            };
            let int = number
                .as_i64()
                .map(i128::from)
                .or_else(|| number.as_u64().map(i128::from))
                .ok_or(Invalid)?;
            let (min, max) = controller.int_range.ok_or(Invalid)?;
            if int.abs() > SAFE || int < i128::from(min) || int > i128::from(max) {
                return Err(Invalid);
            }
            i64::try_from(int).map(Operand::Int).map_err(|_| Invalid)
        }
        _ => Ok(Operand::Set),
    }
}

/// Restrict the parser to the same grammar as the form. Jiff by itself also accepts
/// annotations, leap seconds, and a time on a civil date.
fn date_operand(kind: &FieldType, text: &str) -> Result<i128, Invalid> {
    static ISO: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^([0-9]{4}-[0-9]{2}-[0-9]{2})(?:T([0-9]{2}:[0-9]{2}(?::[0-5][0-9](?:\.[0-9]{1,9})?)?)(Z|[+-](?:[01][0-9]|2[0-3]):[0-5][0-9])?)?$").unwrap()
    });
    let parts = ISO.captures(text).ok_or(Invalid)?;
    let dt = match (kind, parts.get(2), parts.get(3)) {
        (FieldType::Date, None, None) => text.parse::<jiff::civil::Date>().map_err(|_| Invalid)?.at(0, 0, 0, 0),
        (FieldType::DateTime, Some(_), None) => text.parse::<jiff::civil::DateTime>().map_err(|_| Invalid)?,
        (FieldType::Timestamp, Some(_), Some(_)) => {
            return text
                .parse::<jiff::Timestamp>()
                .map(|t| t.as_nanosecond())
                .map_err(|_| Invalid);
        }
        _ => return Err(Invalid),
    };
    Ok(dt
        .duration_since(jiff::civil::date(1970, 1, 1).at(0, 0, 0, 0))
        .as_nanos())
}

pub(crate) fn date_kind(kind: &FieldType) -> bool {
    matches!(kind, FieldType::Date | FieldType::DateTime | FieldType::Timestamp)
}

/// Resolve only the clauses in use. The original declarations survive midnight and
/// a form with no relative dates never needs to sample a clock.
pub(crate) fn resolved<'f>(
    ctx: &crate::AdminContext,
    fields: &[FieldDef],
    x: &'f FieldDef,
) -> std::borrow::Cow<'f, FieldDef> {
    if !x.conditions().any(|(_, e)| e.has_relative()) {
        return std::borrow::Cow::Borrowed(x);
    }
    let mut field = x.clone();
    for expr in [
        &mut field.visible_when,
        &mut field.readonly_when,
        &mut field.required_when,
    ]
    .into_iter()
    .flatten()
    {
        *expr = crate::security::relative::resolve_with(
            &|name| fields.iter().find(|f| f.name == name).map(|f| &f.kind),
            expr.clone(),
            ctx.today(),
            ctx.timezone(),
        );
    }
    std::borrow::Cow::Owned(field)
}

/// A clause literal as JSON.
fn literal_json(value: &FilterValue) -> Value {
    match value {
        FilterValue::Null => Value::Null,
        FilterValue::Bool(flag) => Value::Bool(*flag),
        FilterValue::Int(int) => Value::from(*int),
        FilterValue::Float(float) => Value::from(*float),
        FilterValue::Str(text) => Value::String(text.clone()),
        FilterValue::Uuid(uuid) => Value::String(uuid.to_string()),
        FilterValue::Relative(day) => Value::String(match day.offset_days() {
            0 => "today".to_owned(),
            n => {
                let days = n.unsigned_abs();
                let unit = if days == 1 { "day" } else { "days" };
                let direction = if n < 0 { "before" } else { "after" };
                format!("{days} {unit} {direction} today")
            }
        }),
    }
}

/// A literal decoded for its controller; `None` when it isn't a value of it (refused at boot).
fn literal(controller: &FieldDef, value: &FilterValue) -> Option<Operand> {
    decode(controller, Some(&literal_json(value)))
        .ok()
        .filter(|operand| *operand != Operand::Empty)
}

/// Whether `value` (`None`: a missing key) is empty: missing, `null` or `""`. Presence clauses read
/// only this, never [`decode`], so any controller kind (a wide integer too) can be tested for
/// presence.
pub fn is_empty(value: Option<&Value>) -> bool {
    matches!(value, None | Some(Value::Null)) || value.and_then(Value::as_str) == Some("")
}

/// Whether `expr` holds on `row`: `eq` / `ne` / `is_in` are false on an empty
/// controller; `is_null` reads "is empty", `is_not_null` "is set" ([`is_empty`], never the range
/// decoder); every comparison operand is evaluated, so an invalid one is always reported.
///
/// # Errors
///
/// The name of the first controller whose value is outside its domain (or isn't a field).
pub fn holds<'a>(
    expr: &FilterExpr,
    field: &impl Fn(&str) -> Option<&'a FieldDef>,
    row: &Map<String, Value>,
) -> Result<bool, String> {
    if expr.has_relative() {
        return Err(controllers(expr).first().copied().unwrap_or_default().to_owned());
    }
    let operand = |name: &str| -> Result<(&'a FieldDef, Operand), String> {
        let controller = field(name).ok_or_else(|| name.to_owned())?;
        let value = decode(controller, row.get(name)).map_err(|Invalid| name.to_owned())?;
        Ok((controller, value))
    };
    Ok(match expr {
        FilterExpr::Gt { col, val }
        | FilterExpr::Gte { col, val }
        | FilterExpr::Lt { col, val }
        | FilterExpr::Lte { col, val } => {
            let (controller, value) = operand(col)?;
            if value == Operand::Empty {
                return Ok(false);
            }
            let (Operand::Date(a), Some(Operand::Date(b))) = (value, literal(controller, val)) else {
                return Err(col.clone());
            };
            match expr {
                FilterExpr::Gt { .. } => a > b,
                FilterExpr::Gte { .. } => a >= b,
                FilterExpr::Lt { .. } => a < b,
                _ => a <= b,
            }
        }
        FilterExpr::Eq { col, val } => {
            let (controller, value) = operand(col)?;
            value != Operand::Empty && literal(controller, val) == Some(value)
        }
        FilterExpr::Ne { col, val } => {
            let (controller, value) = operand(col)?;
            value != Operand::Empty && literal(controller, val) != Some(value)
        }
        FilterExpr::In { col, vals } => {
            let (controller, value) = operand(col)?;
            value != Operand::Empty && vals.iter().any(|val| literal(controller, val).as_ref() == Some(&value))
        }
        FilterExpr::IsNull { col, is_null } => {
            field(col).ok_or_else(|| col.clone())?;
            is_empty(row.get(col.as_str())) == *is_null
        }
        FilterExpr::And(items) => {
            let mut all = true;
            for item in items {
                all &= holds(item, field, row)?;
            }
            all
        }
        FilterExpr::Or(items) => {
            let mut any = false;
            for item in items {
                any |= holds(item, field, row)?;
            }
            any
        }
        // Refused at boot.
        _ => false,
    })
}

/// Recover the calendar wording before projection turns a day into timestamps.
/// An exclusive upper bound at tomorrow's midnight includes all of today.
fn calendar_words(expr: &FilterExpr) -> Option<(&str, &'static str)> {
    use FilterExpr::{And, Eq, Gte, Lt};
    let today = FilterValue::Relative(crate::RelativeDate::today());
    let tomorrow = FilterValue::Relative(crate::RelativeDate::days_ahead(1));
    match expr {
        Lt { col, val } if *val == today => Some((col, "is before today")),
        Lt { col, val } if *val == tomorrow => Some((col, "is on or before today")),
        Gte { col, val } if *val == today => Some((col, "is on or after today")),
        Gte { col, val } if *val == tomorrow => Some((col, "is after today")),
        Eq { col, val } if *val == today => Some((col, "is today")),
        And(bounds)
            if let [Gte { col, val }, Lt { col: end_col, val: end }] = bounds.as_slice()
                && col == end_col
                && *val == today
                && *end == tomorrow =>
        {
            Some((col, "is today"))
        }
        _ => None,
    }
}

/// The clause in words: field labels, enum option titles, Yes / No, "is set" / "is
/// empty", "is one of: A, B", "and" / "or" (a group inside the other kind is parenthesized).
pub fn describe<'a>(expr: &FilterExpr, field: &impl Fn(&str) -> Option<&'a FieldDef>) -> String {
    let label = |col: &str| field(col).map_or_else(|| col.to_owned(), |def| def.label.clone());
    if let Some((col, words)) = calendar_words(expr) {
        return format!("{} {words}", label(col));
    }
    let value = |col: &str, val: &FilterValue| -> String {
        match val {
            FilterValue::Bool(true) => "Yes".to_owned(),
            FilterValue::Bool(false) => "No".to_owned(),
            FilterValue::Str(text) => field(col)
                .and_then(|def| def.option_label(text))
                .map_or_else(|| text.clone(), str::to_owned),
            other => match literal_json(other) {
                Value::String(text) => text,
                json => json.to_string(),
            },
        }
    };
    let group = |items: &[FilterExpr], joiner: &str, other_is_and: bool| -> String {
        items
            .iter()
            .map(|item| {
                let text = describe(item, field);
                let nested = matches!(item, FilterExpr::And(_)) == other_is_and
                    && matches!(item, FilterExpr::And(_) | FilterExpr::Or(_));
                if nested { format!("({text})") } else { text }
            })
            .collect::<Vec<_>>()
            .join(joiner)
    };
    match expr {
        FilterExpr::Lt { col, val } => format!("{} is before {}", label(col), value(col, val)),
        FilterExpr::Lte { col, val } => format!("{} is at or before {}", label(col), value(col, val)),
        FilterExpr::Gt { col, val } => format!("{} is after {}", label(col), value(col, val)),
        FilterExpr::Gte { col, val } if matches!(val, FilterValue::Relative(_)) => {
            format!("{} is on or after {}", label(col), value(col, val))
        }
        FilterExpr::Gte { col, val } => format!("{} is at or after {}", label(col), value(col, val)),
        FilterExpr::Eq { col, val } => format!("{} is {}", label(col), value(col, val)),
        FilterExpr::Ne { col, val } => format!("{} isn't {}", label(col), value(col, val)),
        FilterExpr::In { col, vals } => format!(
            "{} is one of: {}",
            label(col),
            vals.iter().map(|val| value(col, val)).collect::<Vec<_>>().join(", ")
        ),
        FilterExpr::IsNull { col, is_null: true } => format!("{} is empty", label(col)),
        FilterExpr::IsNull { col, is_null: false } => format!("{} is set", label(col)),
        FilterExpr::And(items) => group(items, " and ", false),
        FilterExpr::Or(items) => group(items, " or ", true),
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

/// The clause as `inspect` prints it, in column names and stored values: `status = refunded`,
/// `priority in [1, 2]`, `weight is set`, groups parenthesized inside the other kind.
pub fn plain(expr: &FilterExpr) -> String {
    if let Some((col, words)) = calendar_words(expr) {
        return format!("{col} {words}");
    }
    let value = |val: &FilterValue| match literal_json(val) {
        Value::String(text) => text,
        json => json.to_string(),
    };
    let group = |items: &[FilterExpr], joiner: &str, other_is_and: bool| -> String {
        items
            .iter()
            .map(|item| {
                let text = plain(item);
                let nested = matches!(item, FilterExpr::And(_)) == other_is_and
                    && matches!(item, FilterExpr::And(_) | FilterExpr::Or(_));
                if nested { format!("({text})") } else { text }
            })
            .collect::<Vec<_>>()
            .join(joiner)
    };
    match expr {
        FilterExpr::Lt {
            val: FilterValue::Relative(_),
            ..
        }
        | FilterExpr::Gte {
            val: FilterValue::Relative(_),
            ..
        } => describe(expr, &|_| None),
        FilterExpr::Lt { col, val } => format!("{col} < {}", value(val)),
        FilterExpr::Lte { col, val } => format!("{col} <= {}", value(val)),
        FilterExpr::Gt { col, val } => format!("{col} > {}", value(val)),
        FilterExpr::Gte { col, val } => format!("{col} >= {}", value(val)),
        FilterExpr::Eq { col, val } => format!("{col} = {}", value(val)),
        FilterExpr::Ne { col, val } => format!("{col} != {}", value(val)),
        FilterExpr::In { col, vals } => format!("{col} in [{}]", vals.iter().map(value).collect::<Vec<_>>().join(", ")),
        FilterExpr::IsNull { col, is_null: true } => format!("{col} is empty"),
        FilterExpr::IsNull { col, is_null: false } => format!("{col} is set"),
        FilterExpr::And(items) => group(items, " and ", false),
        FilterExpr::Or(items) => group(items, " or ", true),
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

/// `inspect`'s hint for a port: `ne` is false while its controller is empty, unlike PHP's
/// `!==`, so a clause with `col != v` and no `col is empty` beside it gets "(`col != v` is false
/// while `col` is empty; add `| field(col).is_null()` to include it)". `None` otherwise.
pub fn ne_hint(expr: &FilterExpr) -> Option<String> {
    fn walk<'e>(expr: &'e FilterExpr, ne: &mut Vec<&'e FilterExpr>, empty: &mut Vec<&'e str>) {
        match expr {
            FilterExpr::Ne { .. } => ne.push(expr),
            FilterExpr::IsNull { col, is_null: true } => empty.push(col),
            FilterExpr::And(items) | FilterExpr::Or(items) => items.iter().for_each(|item| walk(item, ne, empty)),
            _ => {}
        }
    }
    let (mut ne, mut empty) = (Vec::new(), Vec::new());
    walk(expr, &mut ne, &mut empty);
    let hints: Vec<String> = ne
        .into_iter()
        .filter_map(|leaf| match leaf {
            FilterExpr::Ne { col, .. } if !empty.contains(&col.as_str()) => Some(format!(
                "`{}` is false while `{col}` is empty; add `| field({col}).is_null()` to include it",
                plain(leaf)
            )),
            _ => None,
        })
        .collect();
    (!hints.is_empty()).then(|| format!("({})", hints.join("; ")))
}

/// "Only used when Gift is Yes.": the `422` for a value sent while the field is hidden.
pub fn hidden_message<'a>(expr: &FilterExpr, field: &impl Fn(&str) -> Option<&'a FieldDef>) -> String {
    format!("Only used when {}.", describe(expr, field))
}

/// "Read-only while Status is one of: Shipped, Delivered.": the `422` for a changed value while
/// `readonly_when` holds.
pub fn readonly_message<'a>(expr: &FilterExpr, field: &impl Fn(&str) -> Option<&'a FieldDef>) -> String {
    format!("Read-only while {}.", describe(expr, field))
}

/// The description sentence of a conditional field: when it is used, then "Cleared when it
/// stops being used." and "Required then." as they apply; "Read-only while …." and
/// "Required when …." for the write conditions. `None` for an unconditional field.
pub fn sentence<'a>(x: &FieldDef, field: &impl Fn(&str) -> Option<&'a FieldDef>) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(when) = &x.visible_when {
        let mut text = hidden_message(when, field);
        if x.clear_when_hidden {
            text.push_str(" Cleared when it stops being used.");
        }
        if x.required {
            text.push_str(" Required then.");
        }
        parts.push(text);
    }
    if let Some(when) = &x.readonly_when {
        parts.push(readonly_message(when, field));
    }
    if let Some(when) = &x.required_when {
        parts.push(format!("Required when {}.", describe(when, field)));
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// The distinct controllers of `expr`, in order.
pub fn controllers(expr: &FilterExpr) -> Vec<&str> {
    let mut seen = BTreeSet::new();
    expr.columns().into_iter().filter(|name| seen.insert(*name)).collect()
}

/// The distinct controllers `expr` compares (`eq`, `ne`, `is_in`), in order: the ones whose values
/// are decoded, so the only ones that publish `x-admin.int_range`.
pub fn compared(expr: &FilterExpr) -> Vec<&str> {
    fn walk<'e>(expr: &'e FilterExpr, out: &mut Vec<&'e str>) {
        match expr {
            FilterExpr::Eq { col, .. }
            | FilterExpr::Ne { col, .. }
            | FilterExpr::Gt { col, .. }
            | FilterExpr::Gte { col, .. }
            | FilterExpr::Lt { col, .. }
            | FilterExpr::Lte { col, .. }
            | FilterExpr::In { col, .. } => {
                if !out.contains(&col.as_str()) {
                    out.push(col);
                }
            }
            FilterExpr::And(items) | FilterExpr::Or(items) => items.iter().for_each(|item| walk(item, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(expr, &mut out);
    out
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

/// Why `c` doesn't read-cover `f` (`read_covers`), naming the audience.
fn coverage_gap(c: &FieldDef, f: &FieldDef) -> Option<String> {
    if crate::model_resource::read_covers(c, f) {
        return None;
    }
    Some(if c.is_write_only() || c.redact_in_audit {
        format!("`{}` is write-only or `redact()`", c.name)
    } else if !c.read_gates.is_empty() {
        format!("`{}` has read gates of its own", c.name)
    } else if !f.is_agent_hidden() && c.is_agent_hidden() {
        format!("agents can read `{}` but not `{}`", f.name, c.name)
    } else if f.read_roles.is_empty() {
        format!(
            "every role can read `{}`, but `{}` only {}",
            f.name,
            c.name,
            c.read_roles.join(", ")
        )
    } else {
        let missing: Vec<&str> = f
            .read_roles
            .iter()
            .filter(|role| !c.read_roles.contains(role))
            .map(String::as_str)
            .collect();
        format!(
            "the role {} can read `{}` but not `{}`",
            missing.join(", "),
            f.name,
            c.name
        )
    })
}

/// Whether every actor who can write `c` (per `can_write_field`) can read `x` (per
/// `can_read_field`).
///
/// A writer of `c` holds no read-only access, reads `c` (so is a person when `c` is human-only),
/// and holds one of `c`'s write roles when it has some. So if every role that unlocks writing
/// `c` (its write roles, else its read roles) is one of `x`'s read roles, every writer reads `x`;
/// an agent writer also needs `x` not to be human-only. Extra read gates on `x` (a hand-written
/// `FieldDef`) aren't covered by roles, so they fail the check.
pub(crate) fn write_covers_read(x: &FieldDef, c: &FieldDef) -> bool {
    if c.read_only {
        return true;
    }
    !x.is_write_only()
        && !x.redact_in_audit
        && x.read_gates.is_empty()
        && (c.is_agent_hidden() || !x.is_agent_hidden())
        && (x.read_roles.is_empty()
            || (!c.write_roles.is_empty() && c.write_roles.iter().all(|role| x.read_roles.contains(role)))
            || (!c.read_roles.is_empty() && c.read_roles.iter().all(|role| x.read_roles.contains(role))))
}

/// Why some writer of `c` can't read `x` ([`write_covers_read`]), naming the audience.
fn write_coverage_gap(x: &FieldDef, c: &FieldDef) -> Option<String> {
    if write_covers_read(x, c) {
        return None;
    }
    Some(if x.is_write_only() || x.redact_in_audit {
        format!("`{}` is write-only or `redact()`", x.name)
    } else if !x.read_gates.is_empty() {
        format!("`{}` has read gates of its own", x.name)
    } else if !c.is_agent_hidden() && x.is_agent_hidden() {
        format!("agents can write `{}` but not read `{}`", c.name, x.name)
    } else {
        // The roles that unlock writing `c`: its write roles, else its read roles.
        let unlocking = if c.write_roles.is_empty() {
            &c.read_roles
        } else {
            &c.write_roles
        };
        if unlocking.is_empty() {
            format!(
                "every role can write `{}`, but `{}` only {}",
                c.name,
                x.name,
                x.read_roles.join(", ")
            )
        } else {
            let missing: Vec<&str> = unlocking
                .iter()
                .filter(|role| !x.read_roles.contains(role))
                .map(String::as_str)
                .collect();
            format!(
                "the role {} can write `{}` but not read `{}`",
                missing.join(", "),
                c.name,
                x.name
            )
        }
    })
}

/// Why a mutual condition needs full read coverage rather than writer coverage.
#[derive(Clone, Copy)]
enum Forced<'a> {
    /// A new record's defaults already make the field required.
    Baseline,
    /// The clause reads the tenant column, which the server stamps on create.
    Tenant(&'a str),
}

/// The conditions of `res`'s fields, each error naming the field and the
/// fix (the caller names the resource).
///
/// # Errors
///
/// The first refusal.
pub(crate) fn check_all(res: &dyn crate::resource::ErasedResource) -> Vec<(Option<String>, String)> {
    let mut problems: Vec<(Option<String>, String)> = Vec::new();
    let fields = res.fields();
    // Who controls whom, over all three conditions: (controller, dependent), so a
    // field's own condition is a self-reference rather than a chain.
    let controlled: BTreeSet<(&str, &str)> = fields
        .iter()
        .flat_map(|field| field.conditions().map(move |(_, when)| (field.name.as_str(), when)))
        .flat_map(|(dependent, when)| controllers(when).into_iter().map(move |c| (c, dependent)))
        .collect();
    let mut conditional = None;
    for x in fields {
        let controlled = &controlled;
        let conditional = &mut conditional;
        let mut one = move || -> Result<(), String> {
            let name = &x.name;
            let fail = |message: String| Err(format!("field `{name}`: {message}"));
            if x.clear_when_hidden && x.visible_when.is_none() {
                return fail("`clear_when_hidden` needs `visible_when`; add a condition or drop it".to_owned());
            }
            let Some((first, _)) = x.conditions().next() else {
                return Ok(());
            };
            conditional.get_or_insert((name, first));
            // A condition goes on a stored column.
            let what = if x.is_write_only() || x.kind == FieldType::Password {
                Some("a password")
            } else if x.is_relation_derived() || matches!(x.kind, FieldType::Many(_)) {
                Some("relation-derived")
            } else if x.computed {
                Some("computed")
            } else {
                None
            };
            if let Some(what) = what {
                return fail(format!(
                    "`{first}` goes on a stored column, and `{name}` is {what}; drop `{first}`"
                ));
            }
            if controlled.iter().any(|(c, dependent)| c == name && dependent != name) {
                return fail(format!(
                    "`{name}` controls another field's condition, so it can't be conditional itself (no chains); \
                 make one of them unconditional"
                ));
            }
            // One way to say "required".
            if x.required && x.required_when.is_some() {
                return fail(
                    "`.required()` and `.required_when(..)` both decide when it is required; keep one (with \
                 `visible_when`, `.required()` already means \"required while used\")"
                        .to_owned(),
                );
            }
            for (which, when) in x.conditions() {
                // The clause's size.
                if leaves(when) > MAX_LEAVES || depth(when) > MAX_DEPTH {
                    return fail(format!(
                        "a condition has at most {MAX_LEAVES} leaves nested at most {MAX_DEPTH} deep; simplify it, or \
                     {VALIDATE_HINT}"
                    ));
                }
                // Its operators, controllers and literals.
                check_clause(res, x, which, when)?;
                // Whoever reads the field reads what decides it; `clear_when_hidden`,
                // `required` and the write conditions decide from both, so both ways.
                let mutual = which != "visible_when" || x.clear_when_hidden || x.required;
                let decided = decides(which);
                let forced = if mutual { forced(res, x, which, when) } else { None };
                for controller in controllers(when) {
                    let Some(c) = res.field(controller) else { continue };
                    if let Some(gap) = coverage_gap(c, x) {
                        return fail(format!(
                            "everyone who can read it must be able to read `{controller}`, which decides {decided} \
                         ({gap}); widen `{controller}`'s read roles or drop its `.human_only()`"
                        ));
                    }
                    if !mutual {
                        continue;
                    }
                    // The other way, the condition decides from both: a write that changes `c` can clear
                    // `x` or make it required, so every writer of `c` must read `x`. Readers of `c` who
                    // can't write it never move it, so they needn't read `x`, unless the server sets
                    // `c` on create (its default, or the tenant column): then every creator meets the
                    // condition, and every reader of `c` must read `x`.
                    let tenant = res.declared_tenancy().column() == Some(controller);
                    match forced.or(tenant.then_some(Forced::Tenant(controller))) {
                        Some(Forced::Baseline) => {
                            if let Some(gap) = coverage_gap(x, c) {
                                return fail(format!(
                                    "a new record starts with `{controller}` at its default (or empty) where `{name}` is \
                                     required, so everyone who can read `{controller}` must be able to read `{name}` \
                                     ({gap}); align their read roles and `.human_only()`, or remove the triggering default"
                                ));
                            }
                        }
                        Some(Forced::Tenant(column)) => {
                            if let Some(gap) = coverage_gap(x, c) {
                                let why = if column == controller {
                                    format!("`{column}` is the tenant column (stamped on create)")
                                } else {
                                    format!(
                                        "`{column}` is the tenant column (stamped on create) and decides it with \
                                         `{controller}`"
                                    )
                                };
                                return fail(format!(
                                    "{why}, so everyone who can read `{controller}` must be able to read `{name}` ({gap}); \
                                     align their read roles and `.human_only()`"
                                ));
                            }
                        }
                        None => {
                            if let Some(gap) = write_coverage_gap(x, c) {
                                let decides = match which {
                                    "visible_when" if x.clear_when_hidden => "`clear_when_hidden`",
                                    "visible_when" => "`required`",
                                    "readonly_when" => "`readonly_when`",
                                    _ => "`required_when`",
                                };
                                return fail(format!(
                                    "everyone who can write `{controller}` must be able to read `{name}` ({decides} \
                                     decides from both; {gap}); give `{controller}` write roles covered by `{name}`'s \
                                     read roles, widen `{name}`'s read roles, or make `{controller}` read-only"
                                ));
                            }
                        }
                    }
                }
            }
            // A field left out while hidden: the database must allow it.
            if x.visible_when.is_some() && !x.nullable && x.default.is_none() && x.server.is_none() {
                return fail(
                    "the database requires it (a non-`Option` column), so it can't be left out while hidden; make it \
                 `Option<..>` or give it a `default`"
                        .to_owned(),
                );
            }
            // Nothing to clear that the server fills in.
            if x.clear_when_hidden && (x.default.is_some() || x.server.is_some()) {
                return fail(
                "`clear_when_hidden` would clear a value the server fills in; drop the default or server value, or \
                 `clear_when_hidden`"
                    .to_owned(),
            );
            }
            let required = (x.required && x.visible_when.is_some()) || x.required_when.is_some();
            if (x.clear_when_hidden || required) && (x.read_only || x.hide_on_update) {
                let what = if x.clear_when_hidden {
                    "`clear_when_hidden`"
                } else if x.required_when.is_some() {
                    "`required_when`"
                } else {
                    "`required(true)`"
                };
                return fail(format!(
                    "{what} on a field the edit form never shows (`read_only` or `hide_on_update`); drop one of them"
                ));
            }
            Ok(())
        };
        if let Err(problem) = one() {
            problems.push((Some(x.name.clone()), problem));
        }
    }
    // A conditional field needs an atomic store, whatever the fields' own problems: the store is
    // another cause.
    if let Some((name, first)) = conditional
        && res.atomic_store().is_none()
    {
        problems.push((
            Some(name.clone()),
            format!(
                "field `{name}`: a conditional field needs an atomic store, and `{}`'s isn't one (a custom store \
             without `AtomicStore`, or a `ModelStore` on a named connection); drop `{first}` or use the \
             default connection",
                res.slug()
            ),
        ));
    }
    problems
}

/// Whether a requiring condition (`which` on `x`) needs full read coverage of its controllers:
/// when a new record's static values already meet it, or when it reads the tenant column.
///
/// On create, a field that is required while nobody sent it is a `422` naming it, so a creator who
/// can't read it could never fix the error. The baseline is the row a create starts from: every
/// field at its static default, else empty (a missing key and `null` read the same). A clause that
/// holds there, or can't be decided there, triggers. The tenant column isn't in the baseline (the
/// server stamps it before the conditions run), so a clause reading it triggers too. (Today the
/// tenant column carries a server value, which `check_clause` already refuses as a controller;
/// this keeps the rule sound should that ever change.)
fn forced<'a>(
    res: &'a dyn crate::resource::ErasedResource,
    x: &FieldDef,
    which: &str,
    when: &FilterExpr,
) -> Option<Forced<'a>> {
    let requires = match which {
        "visible_when" => x.required,
        "required_when" => true,
        _ => false,
    };
    if !requires {
        return None;
    }
    let baseline: Map<String, Value> = res
        .fields()
        .iter()
        .map(|field| (field.name.clone(), field.default.clone().unwrap_or(Value::Null)))
        .collect();
    let field = |name: &str| res.field(name);
    // `required_when` is checked on its own clause alone, not joined with the field's
    // `visible_when`: those controllers get no reverse check, so a creator who may write one could
    // show the field while the baseline already meets `required_when`.
    let baseline_rule = crate::security::relative::resolve(
        res,
        when.clone(),
        crate::security::relative::boot_day(),
        &jiff::tz::TimeZone::UTC,
    );
    if (when.has_relative()
        && compared(when)
            .iter()
            .any(|name| field(name).is_some_and(|c| date_kind(&c.kind)) && !is_empty(baseline.get(*name))))
        || !matches!(holds(&baseline_rule, &field, &baseline), Ok(false))
    {
        return Some(Forced::Baseline);
    }
    let declared = res.declared_tenancy();
    let tenant = declared.column()?;
    controllers(when)
        .contains(&tenant)
        .then(|| res.field(tenant).map(|c| Forced::Tenant(c.name.as_str())))
        .flatten()
}

/// What a condition decides, for boot errors.
fn decides(which: &str) -> &'static str {
    match which {
        "visible_when" => "whether it is used",
        "readonly_when" => "whether it is read-only",
        _ => "whether it is required",
    }
}

/// The checks of one clause (`which`: `visible_when`, `readonly_when` or `required_when`): its
/// operators, controllers and literals.
fn check_clause(
    res: &dyn crate::resource::ErasedResource,
    x: &FieldDef,
    which: &str,
    expr: &FilterExpr,
) -> Result<(), String> {
    let name = &x.name;
    let fail = |message: String| Err(format!("field `{name}`: {message}"));
    let controller = |col: &str| -> Result<&FieldDef, String> {
        if col == name {
            return Err(format!(
                "field `{name}`: its condition reads `{name}` itself; a condition reads other fields"
            ));
        }
        let c = res
            .field(col)
            .ok_or_else(|| format!("field `{name}`: `{which}` reads `{col}`, which isn't a field of this resource"))?;
        let refused = if c.is_write_only() || c.kind == FieldType::Password {
            Some("write-only")
        } else if c.redact_in_audit {
            Some("`redact()`")
        } else if c.is_relation_derived() || matches!(c.kind, FieldType::Many(_)) {
            Some("relation-derived")
        } else if c.computed {
            Some("computed")
        } else if col == res.id_field() {
            Some("the key")
        } else if c.kind.is_json() {
            Some("JSON")
        } else if matches!(col, "created_at" | "updated_at" | "deleted_at")
            || res.store().soft_delete_column() == Some(col)
        {
            Some("an automatic timestamp")
        } else if c.server.is_some() {
            Some("filled in by the server")
        } else {
            None
        };
        match refused {
            Some(why) => Err(format!(
                "field `{name}`: `{col}` can't decide {}: it is {why}; read a stored column the actor \
                 writes, or {VALIDATE_HINT}",
                decides(which)
            )),
            None => Ok(c),
        }
    };
    let comparable = |c: &FieldDef, op: &str| -> Result<(), String> {
        match (&c.kind, c.int_range) {
            (FieldType::Bool | FieldType::Enum(_), _) if op != "is_in" || matches!(c.kind, FieldType::Enum(_)) => {
                Ok(())
            }
            (kind, _) if date_kind(kind) && op != "is_in" => Ok(()),
            (FieldType::Integer, None) => Err(format!(
                "field `{name}`: `{}` is an integer with no trusted range (a custom `FieldDef` or a `JsonSchema` \
                 type), so `{op}` can't compare it; use an `i32` column or an enum",
                c.name
            )),
            (FieldType::Integer, Some((min, max))) if min < i64::from(i32::MIN) || max > i64::from(u32::MAX) => {
                Err(format!(
                    "field `{name}`: `{}` is a wide integer, so `{op}` can't compare it; use an `i32` column or an enum",
                    c.name
                ))
            }
            (FieldType::Integer, Some(_)) => Ok(()),
            _ => Err(format!(
                "field `{name}`: `{op}` compares bools, enums and narrow integers, and `{}` is none; use \
                 `is_null()` / `is_not_null()`, or {VALIDATE_HINT}",
                c.name
            )),
        }
    };
    let value = |c: &FieldDef, val: &FilterValue| -> Result<(), String> {
        if matches!(val, FilterValue::Null) {
            return Err(format!(
                "field `{name}`: a condition never compares with `null`; use `field(..).is_null()`"
            ));
        }
        if let FilterValue::Relative(day) = val {
            if date_kind(&c.kind)
                && (-730..=731).contains(&day.offset_days())
                && (matches!(expr, FilterExpr::Lt { .. } | FilterExpr::Gte { .. })
                    || matches!(expr, FilterExpr::Eq { .. }) && c.kind == FieldType::Date && day.offset_days() == 0)
            {
                return Ok(());
            }
            return Err(format!(
                "field `{name}`: invalid relative date comparison on `{}`",
                c.name
            ));
        }
        if literal(c, val).is_none() {
            return Err(format!(
                "field `{name}`: {} isn't a value of `{}`",
                literal_json(val),
                c.name
            ));
        }
        Ok(())
    };
    match expr {
        FilterExpr::Eq { col, val } | FilterExpr::Ne { col, val } => {
            let op = if matches!(expr, FilterExpr::Eq { .. }) {
                "eq"
            } else {
                "ne"
            };
            let c = controller(col)?;
            comparable(c, op)?;
            value(c, val)
        }
        FilterExpr::In { col, vals } => {
            let c = controller(col)?;
            comparable(c, "is_in")?;
            if vals.is_empty() {
                return fail("an empty `is_in` never holds; list at least one value".to_owned());
            }
            vals.iter().try_for_each(|val| value(c, val))
        }
        FilterExpr::IsNull { col, .. } => controller(col).map(|_| ()),
        FilterExpr::And(items) | FilterExpr::Or(items) => {
            if items.is_empty() {
                return fail("a condition has an empty group; drop it".to_owned());
            }
            items.iter().try_for_each(|item| check_clause(res, x, which, item))
        }
        FilterExpr::Gt { col, val }
        | FilterExpr::Gte { col, val }
        | FilterExpr::Lt { col, val }
        | FilterExpr::Lte { col, val } => {
            let c = controller(col)?;
            if date_kind(&c.kind) {
                value(c, val)
            } else {
                fail(format!("conditions don't order values; {VALIDATE_HINT}"))
            }
        }
        FilterExpr::Contains { .. } => fail(format!("conditions don't match text; {VALIDATE_HINT}")),
        FilterExpr::Sql(_) | FilterExpr::Related { .. } => fail(format!(
            "a condition reads this record's columns, never SQL or relations; {VALIDATE_HINT}"
        )),
        FilterExpr::Columns { .. } => fail(format!(
            "conditions compare a field with a value, not with another field; {VALIDATE_HINT}"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::OptionLabel;
    use serde_json::json;

    fn defs() -> Vec<FieldDef> {
        let mut status =
            FieldDef::new("status", FieldType::Enum(vec!["pending".into(), "refunded".into()])).label("Status");
        status.option_labels = vec![OptionLabel {
            value: "refunded".into(),
            label: Some("Refunded".into()),
            description: None,
        }];
        let mut count = FieldDef::new("count", FieldType::Integer).label("Count");
        count.int_range = Some((0, i64::from(u32::MAX)));
        vec![
            FieldDef::new("gift", FieldType::Bool).label("Gift"),
            status,
            count,
            FieldDef::new("note", FieldType::String).label("Note"),
        ]
    }

    fn expr(value: Value) -> FilterExpr {
        serde_json::from_value(value).expect("expr")
    }

    #[test]
    fn relative_prose_uses_days_for_both_labels_and_column_names() {
        let placed = FieldDef::new("placed", FieldType::Timestamp).label("Placed at");
        let field = |_: &str| Some(&placed);
        let day = |offset| FilterValue::Relative(crate::RelativeDate::days_ahead(offset));
        let before = |offset| FilterExpr::Lt {
            col: "placed".into(),
            val: day(offset),
        };
        let since = |offset| FilterExpr::Gte {
            col: "placed".into(),
            val: day(offset),
        };
        for (expr, words) in [
            (before(1), "is on or before today"),
            (since(1), "is after today"),
            (before(0), "is before today"),
            (since(0), "is on or after today"),
            (FilterExpr::And(vec![since(0), before(1)]), "is today"),
            (before(2), "is before 2 days after today"),
            (since(2), "is on or after 2 days after today"),
            (
                FilterExpr::Gte {
                    col: "placed".into(),
                    val: FilterValue::Relative(crate::RelativeDate::days_ago(1)),
                },
                "is on or after 1 day before today",
            ),
        ] {
            assert_eq!(describe(&expr, &field), format!("Placed at {words}"));
            assert_eq!(plain(&expr), format!("placed {words}"));
        }
    }

    #[test]
    fn describe_every_operator() {
        let defs = defs();
        let field = |name: &str| defs.iter().find(|def| def.name == name);
        let cases = [
            (json!({"op": "eq", "col": "gift", "val": true}), "Gift is Yes"),
            (json!({"op": "ne", "col": "gift", "val": false}), "Gift isn't No"),
            (
                json!({"op": "eq", "col": "status", "val": "refunded"}),
                "Status is Refunded",
            ),
            (
                json!({"op": "in", "col": "status", "vals": ["pending", "refunded"]}),
                "Status is one of: pending, Refunded",
            ),
            (json!({"op": "eq", "col": "count", "val": 3}), "Count is 3"),
            (json!({"op": "is_null", "col": "note", "is_null": false}), "Note is set"),
            (
                json!({"op": "is_null", "col": "note", "is_null": true}),
                "Note is empty",
            ),
            (
                json!({"op": "and", "items": [
                    {"op": "eq", "col": "gift", "val": true},
                    {"op": "or", "items": [
                        {"op": "eq", "col": "count", "val": 1},
                        {"op": "is_null", "col": "note", "is_null": false}
                    ]}
                ]}),
                "Gift is Yes and (Count is 1 or Note is set)",
            ),
            (
                json!({"op": "or", "items": [
                    {"op": "eq", "col": "gift", "val": true},
                    {"op": "eq", "col": "status", "val": "pending"}
                ]}),
                "Gift is Yes or Status is pending",
            ),
        ];
        for (clause, text) in cases {
            assert_eq!(describe(&expr(clause), &field), text);
        }
        let mut x = FieldDef::new("message", FieldType::String);
        x.visible_when = Some(expr(json!({"op": "eq", "col": "gift", "val": true})));
        x.clear_when_hidden = true;
        x.required = true;
        assert_eq!(
            sentence(&x, &field).as_deref(),
            Some("Only used when Gift is Yes. Cleared when it stops being used. Required then.")
        );
    }

    // `inspect`'s hint for `ne`, left out when the clause already admits the empty value.
    #[test]
    fn ne_hints_only_when_empty_is_left_out() {
        let ne = json!({"op": "ne", "col": "status", "val": "pending"});
        assert_eq!(
            ne_hint(&expr(ne.clone())).as_deref(),
            Some(
                "(`status != pending` is false while `status` is empty; add `| field(status).is_null()` to include it)"
            )
        );
        let ported = json!({"op": "or", "items": [ne, {"op": "is_null", "col": "status", "is_null": true}]});
        assert_eq!(ne_hint(&expr(ported)), None);
        assert_eq!(ne_hint(&expr(json!({"op": "eq", "col": "gift", "val": true}))), None);
    }

    #[test]
    fn decode_keeps_to_the_domain() {
        let defs = defs();
        let count = &defs[2];
        assert_eq!(
            decode(count, Some(&json!(4_294_967_295_u64))),
            Ok(Operand::Int(4_294_967_295))
        );
        assert_eq!(decode(count, Some(&json!(4_294_967_296_u64))), Err(Invalid));
        assert_eq!(decode(count, Some(&json!(-1))), Err(Invalid));
        assert_eq!(decode(count, Some(&json!(1.0))), Err(Invalid));
        assert_eq!(decode(count, Some(&json!(""))), Ok(Operand::Empty));
        assert_eq!(decode(&defs[0], Some(&json!("true"))), Err(Invalid));
        assert_eq!(decode(&defs[1], Some(&json!("Refunded"))), Err(Invalid));
        assert_eq!(decode(&defs[3], Some(&json!("x"))), Ok(Operand::Set));
        let mut untrusted = count.clone();
        untrusted.int_range = None;
        assert_eq!(decode(&untrusted, Some(&json!(1))), Err(Invalid));
    }
}
