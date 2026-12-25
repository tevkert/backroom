//! Comparing two columns of a row ([`FilterExpr::Columns`]): which kinds compare, and how.

use crate::schema::{FieldDef, FieldType};
use crate::security::ColumnOp;

/// Whether `field` is a stored scalar of the row: not computed, relation-derived, a many field,
/// a file, inline child rows, JSON or write-only.
pub(crate) fn stored_scalar(field: &FieldDef) -> bool {
    !field.computed
        && !field.is_relation_derived()
        && !field.is_write_only()
        && !field.kind.is_json()
        && !matches!(
            field.kind,
            FieldType::Many(_) | FieldType::File(_) | FieldType::Password | FieldType::Inline(_)
        )
}

/// Whether `kind` is a number (`Integer`, `Float` or `Decimal`).
pub(crate) fn numeric(kind: &FieldType) -> bool {
    matches!(kind, FieldType::Integer | FieldType::Float | FieldType::Decimal)
}

/// Why `left <op> right` can't compare, or `None`: numbers with numbers, dates and times with the
/// same kind, and bools, enums with the same values, UUIDs and keys of the same target for
/// equality. Text never compares (MySQL's default collation ignores case, PostgreSQL's and
/// SQLite's don't), nor does a column with itself or anything that isn't a stored scalar.
pub(crate) fn incomparable(left: Option<&FieldDef>, op: ColumnOp, right: Option<&FieldDef>) -> Option<String> {
    let (Some(left), Some(right)) = (left, right) else {
        return Some("compares a column that isn't a field".to_owned());
    };
    if left.name == right.name {
        return Some(format!("compares `{}` with itself", left.name));
    }
    for field in [left, right] {
        if !stored_scalar(field) {
            return Some(format!("`{}` isn't a stored value of the row", field.name));
        }
        if matches!(field.kind, FieldType::String | FieldType::Text) {
            return Some(format!(
                "`{}` is text, and databases compare text differently",
                field.name
            ));
        }
    }
    let ordered_ok = match (&left.kind, &right.kind) {
        (a, b) if numeric(a) && numeric(b) => true,
        (FieldType::Date, FieldType::Date)
        | (FieldType::DateTime, FieldType::DateTime)
        | (FieldType::Timestamp, FieldType::Timestamp)
        | (FieldType::Time, FieldType::Time) => true,
        (FieldType::Bool, FieldType::Bool) | (FieldType::Uuid, FieldType::Uuid) => false,
        (FieldType::Enum(a), FieldType::Enum(b)) if a == b => false,
        (FieldType::Relation(a), FieldType::Relation(b)) if a.target_resource == b.target_resource => false,
        _ => {
            return Some(format!(
                "`{}` and `{}` hold different kinds of value",
                left.name, right.name
            ));
        }
    };
    (op.orders() && !ordered_ok).then(|| {
        format!(
            "`{}` and `{}` compare only for equality (`col_eq`, `col_ne`)",
            left.name, right.name
        )
    })
}

/// The first column comparison in `expr` (at any `and` / `or` depth) whose columns don't compare,
/// with `field` looking each column up.
pub(crate) fn comparison_problem<'f>(
    field: &dyn Fn(&str) -> Option<&'f FieldDef>,
    expr: &crate::security::FilterExpr,
) -> Option<String> {
    use crate::security::FilterExpr;
    match expr {
        FilterExpr::Columns { left, op, right } => incomparable(field(left), *op, field(right)),
        FilterExpr::And(items) | FilterExpr::Or(items) => items.iter().find_map(|item| comparison_problem(field, item)),
        _ => None,
    }
}

/// Why `expr` can't run on `res`'s rows, or `None`: each column comparison compares comparable
/// stored columns on a store that compiles it, and each day relative to today compares a date,
/// date-time or timestamp field. A relation predicate's inner clause is another resource's (and
/// refuses both when it is built).
pub(crate) fn clause_problem(
    res: &dyn crate::resource::ErasedResource,
    expr: &crate::security::FilterExpr,
) -> Option<String> {
    clause_problem_on(res, expr, true)
}

/// [`clause_problem`] for a clause the page evaluates in memory (a row tone): the store's support
/// for column comparisons doesn't matter there.
pub(crate) fn memory_clause_problem(
    res: &dyn crate::resource::ErasedResource,
    expr: &crate::security::FilterExpr,
) -> Option<String> {
    clause_problem_on(res, expr, false)
}

fn clause_problem_on(
    res: &dyn crate::resource::ErasedResource,
    expr: &crate::security::FilterExpr,
    on_store: bool,
) -> Option<String> {
    use crate::security::{FilterExpr, FilterValue};
    match expr {
        FilterExpr::Columns { left, op, right } => {
            if on_store && !res.store().supports_column_compare() {
                return Some("its store can't compare two columns".to_owned());
            }
            incomparable(res.field(left), *op, res.field(right))
        }
        FilterExpr::In { col, vals } if vals.iter().any(|val| matches!(val, FilterValue::Relative(_))) => {
            relative_problem(res, col)
        }
        FilterExpr::Lt { col, val }
        | FilterExpr::Gte { col, val }
        | FilterExpr::Gt { col, val }
        | FilterExpr::Lte { col, val }
        | FilterExpr::Eq { col, val }
        | FilterExpr::Ne { col, val }
            if matches!(val, FilterValue::Relative(_)) =>
        {
            relative_problem(res, col)
        }
        FilterExpr::And(items) | FilterExpr::Or(items) => {
            items.iter().find_map(|item| clause_problem_on(res, item, on_store))
        }
        _ => None,
    }
}

/// Why `col` can't compare with a day relative to today, or `None` for a date, date-time or
/// timestamp.
fn relative_problem(res: &dyn crate::resource::ErasedResource, col: &str) -> Option<String> {
    match res.field(col).map(|field| &field.kind) {
        Some(FieldType::Date | FieldType::DateTime | FieldType::Timestamp) => None,
        _ => Some(format!(
            "`{col}` isn't a date, date-time or timestamp, so it can't compare with a day relative to today"
        )),
    }
}
