//! Evaluating a row tone's clause on a page's rows, in memory, with the meaning SQL gives it: a
//! tone marks exactly the rows the view with the same clause lists.

use std::cmp::Ordering;

use serde_json::Value;

use crate::resource::ErasedResource;
use crate::schema::FieldType;
use crate::security::{ColumnOp, FilterExpr, FilterValue};

/// A value decoded as its column's kind, so two values compare as the database compares them.
#[derive(Debug, PartialEq)]
enum Typed {
    Number(laravel::numeric::Decimal),
    Bool(bool),
    Text(String),
    Date(jiff::civil::Date),
    DateTime(jiff::civil::DateTime),
    Time(jiff::civil::Time),
    Instant(jiff::Timestamp),
}

impl Typed {
    fn compare(&self, other: &Self) -> Option<Ordering> {
        match (self, other) {
            (Self::Number(a), Self::Number(b)) => Some(a.cmp(b)),
            (Self::Bool(a), Self::Bool(b)) => Some(a.cmp(b)),
            (Self::Text(a), Self::Text(b)) => Some(a.cmp(b)),
            (Self::Date(a), Self::Date(b)) => Some(a.cmp(b)),
            (Self::DateTime(a), Self::DateTime(b)) => Some(a.cmp(b)),
            (Self::Time(a), Self::Time(b)) => Some(a.cmp(b)),
            (Self::Instant(a), Self::Instant(b)) => Some(a.cmp(b)),
            _ => None,
        }
    }
}

/// How the page's database compares string keys: MySQL's default collation ignores case.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Collation {
    /// PostgreSQL and SQLite: exact.
    Exact,
    /// MySQL: case-insensitive.
    Folded,
}

impl Collation {
    /// The collation of `res`'s connection.
    pub(crate) fn of(res: &dyn ErasedResource) -> Self {
        let Some(connection) = res.store().db_connection() else {
            return Self::Exact;
        };
        let handle = match connection {
            Some(name) => laravel::db::connection(name),
            None => laravel::db::default_connection(),
        };
        match handle.map(|handle| handle.driver()) {
            Ok(laravel::db::Driver::MySql | laravel::db::Driver::MariaDb) => Self::Folded,
            _ => Self::Exact,
        }
    }
}

/// `value` (a row's JSON, or a clause operand as JSON) decoded as `kind`; `None` for null or a
/// value the kind doesn't hold.
fn typed(kind: &FieldType, value: &Value, collation: Collation) -> Option<Typed> {
    let text = || match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    };
    match kind {
        FieldType::Integer | FieldType::Float | FieldType::Decimal => text()?.parse().ok().map(Typed::Number),
        FieldType::Bool => match value {
            Value::Bool(flag) => Some(Typed::Bool(*flag)),
            Value::Number(number) => number.as_i64().map(|n| Typed::Bool(n != 0)),
            Value::String(text) => match text.as_str() {
                "true" | "1" => Some(Typed::Bool(true)),
                "false" | "0" => Some(Typed::Bool(false)),
                _ => None,
            },
            _ => None,
        },
        FieldType::Date => text()?.get(..10)?.parse().ok().map(Typed::Date),
        FieldType::DateTime => text()?.parse().ok().map(Typed::DateTime),
        FieldType::Time => text()?.parse().ok().map(Typed::Time),
        FieldType::Timestamp => text()?.parse().ok().map(Typed::Instant),
        // Keys and UUIDs: integers as numbers, text as the database compares it.
        FieldType::Relation(_) | FieldType::Uuid => match value {
            Value::Number(number) => number.to_string().parse().ok().map(Typed::Number),
            Value::String(text) => match text.parse::<i64>() {
                Ok(int) if int.to_string() == *text => Some(Typed::Number(int.into())),
                _ if collation == Collation::Folded || matches!(kind, FieldType::Uuid) => {
                    Some(Typed::Text(text.to_lowercase()))
                }
                _ => Some(Typed::Text(text.clone())),
            },
            _ => None,
        },
        FieldType::Enum(_) => text().map(Typed::Text),
        _ => None,
    }
}

fn operand(value: &FilterValue) -> Value {
    match value {
        FilterValue::Null => Value::Null,
        FilterValue::Bool(flag) => Value::Bool(*flag),
        FilterValue::Int(int) => Value::from(*int),
        FilterValue::Float(float) => Value::from(*float),
        FilterValue::Str(text) => Value::String(text.clone()),
        FilterValue::Uuid(uuid) => Value::String(uuid.to_string()),
        // Resolved before evaluation; an unresolved one matches nothing.
        FilterValue::Relative(_) => Value::Null,
    }
}

/// Whether `row` matches `expr` (already resolved), as SQL would answer: a comparison with a
/// null value is false (`<>` included), `= null` is "is null".
pub(crate) fn holds(res: &dyn ErasedResource, expr: &FilterExpr, row: &Value, collation: Collation) -> bool {
    let kind = |col: &str| res.field(col).map(|field| &field.kind);
    let cell = |col: &str| row.get(col).filter(|value| !value.is_null());
    let compare = |col: &str, val: &FilterValue| -> Option<Ordering> {
        let kind = kind(col)?;
        let left = typed(kind, cell(col)?, collation)?;
        let right = typed(kind, &operand(val), collation)?;
        left.compare(&right)
    };
    match expr {
        FilterExpr::Eq {
            col,
            val: FilterValue::Null,
        } => cell(col).is_none(),
        FilterExpr::Ne {
            col,
            val: FilterValue::Null,
        } => cell(col).is_some(),
        FilterExpr::Eq { col, val } => compare(col, val) == Some(Ordering::Equal),
        FilterExpr::Ne { col, val } => compare(col, val).is_some_and(|ordering| ordering != Ordering::Equal),
        FilterExpr::In { col, vals } => vals.iter().any(|val| compare(col, val) == Some(Ordering::Equal)),
        FilterExpr::Gt { col, val } => compare(col, val) == Some(Ordering::Greater),
        FilterExpr::Gte { col, val } => compare(col, val).is_some_and(|ordering| ordering != Ordering::Less),
        FilterExpr::Lt { col, val } => compare(col, val) == Some(Ordering::Less),
        FilterExpr::Lte { col, val } => compare(col, val).is_some_and(|ordering| ordering != Ordering::Greater),
        FilterExpr::IsNull { col, is_null } => cell(col).is_none() == *is_null,
        FilterExpr::Columns { left, op, right } => {
            let (Some(left_kind), Some(right_kind)) = (kind(left), kind(right)) else {
                return false;
            };
            let (Some(a), Some(b)) = (cell(left), cell(right)) else {
                return false;
            };
            let (Some(a), Some(b)) = (typed(left_kind, a, collation), typed(right_kind, b, collation)) else {
                return false;
            };
            a.compare(&b).is_some_and(|ordering| holds_op(*op, ordering))
        }
        FilterExpr::And(items) => !items.is_empty() && items.iter().all(|item| holds(res, item, row, collation)),
        FilterExpr::Or(items) => items.iter().any(|item| holds(res, item, row, collation)),
        // Refused at boot: never a tone.
        _ => false,
    }
}

fn holds_op(op: ColumnOp, ordering: Ordering) -> bool {
    op.holds(ordering)
}

/// The tones of a page's rows by key: for each row, the first of the actor's rules that holds.
/// The actor's rules are those whose every column it reads: which rules apply depends only on the
/// actor and the schema, never on a row, so a later rule matching says nothing about a hidden
/// column. Each clause resolves its relative days on `today`.
pub(crate) fn tones(
    res: &dyn ErasedResource,
    ctx: &crate::context::AdminContext,
    rows: &[Value],
    today: jiff::civil::Date,
) -> std::collections::BTreeMap<String, super::RowTone> {
    let mut tones = std::collections::BTreeMap::new();
    let rules = &res.list_shape().tones;
    let key_readable = res
        .field(res.id_field())
        .is_some_and(|field| crate::security::can_read_field(&ctx.actor, field));
    if rules.is_empty() || rows.is_empty() || !key_readable {
        return tones;
    }
    let readable = |expr: &FilterExpr| {
        expr.columns().iter().all(|column| {
            res.field(column)
                .is_some_and(|field| crate::security::can_read_field(&ctx.actor, field))
        })
    };
    let tz = ctx.timezone();
    let rules: Vec<(FilterExpr, &super::RowToneRule)> = rules
        .iter()
        .filter_map(|rule| {
            let clause = rule.clause()?;
            readable(clause).then(|| (crate::security::relative::resolve(res, clause.clone(), today, tz), rule))
        })
        .collect();
    if rules.is_empty() {
        return tones;
    }
    let collation = Collation::of(res);
    for row in rows {
        let Some(key) = row.get(res.id_field()).and_then(crate::security::enforce::key_text) else {
            continue;
        };
        if let Some((_, rule)) = rules.iter().find(|(clause, _)| holds(res, clause, row, collation)) {
            tones.insert(
                key,
                super::RowTone {
                    tone: rule.tone,
                    // Backroom's own keyed text from its catalog; an app's label from the panel's
                    // `app` entries, as the panel translates the app's other text.
                    label: if rule.label.key().is_some() {
                        ctx.localize(&rule.label)
                    } else {
                        ctx.t(rule.label.english()).into()
                    },
                },
            );
        }
    }
    tones
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimals_compare_by_value_and_dates_as_dates() {
        let a = typed(&FieldType::Decimal, &Value::from("1.50"), Collation::Exact).unwrap();
        let b = typed(&FieldType::Decimal, &Value::from("1.5"), Collation::Exact).unwrap();
        assert_eq!(a.compare(&b), Some(Ordering::Equal));
        let c = typed(&FieldType::Decimal, &Value::from("10.0"), Collation::Exact).unwrap();
        assert_eq!(b.compare(&c), Some(Ordering::Less), "as text, \"1.5\" > \"10.0\"");
        let t1 = typed(
            &FieldType::Timestamp,
            &Value::from("2026-12-10T10:59:00Z"),
            Collation::Exact,
        )
        .unwrap();
        let t2 = typed(
            &FieldType::Timestamp,
            &Value::from("2026-12-10T11:00:00Z"),
            Collation::Exact,
        )
        .unwrap();
        assert_eq!(t1.compare(&t2), Some(Ordering::Less));
    }

    #[test]
    fn string_keys_fold_only_where_the_database_does() {
        let kind = FieldType::Relation(crate::schema::RelationDef::new("tags", "name"));
        let a = typed(&kind, &Value::from("ab"), Collation::Exact).unwrap();
        let b = typed(&kind, &Value::from("AB"), Collation::Exact).unwrap();
        assert_ne!(a.compare(&b), Some(Ordering::Equal));
        let a = typed(&kind, &Value::from("ab"), Collation::Folded).unwrap();
        let b = typed(&kind, &Value::from("AB"), Collation::Folded).unwrap();
        assert_eq!(a.compare(&b), Some(Ordering::Equal));
    }
}
