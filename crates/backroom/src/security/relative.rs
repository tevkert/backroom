//! Days relative to today in a clause: resolved on the panel's clock before a store sees them.

use jiff::civil::Date;
use jiff::tz::TimeZone;

use crate::context::BackroomError;
use crate::resource::ErasedResource;
use crate::schema::FieldType;
use crate::security::{FilterExpr, FilterValue};

/// `expr` with every relative day replaced by its column's bound for `today` on `tz`: the start
/// of that day as the column's type stores it (a date, a panel-local midnight, or the instant the
/// day starts), the same bound a `within` filter uses.
pub(crate) fn resolve(res: &dyn ErasedResource, expr: FilterExpr, today: Date, tz: &TimeZone) -> FilterExpr {
    resolve_with(&|name: &str| res.field(name).map(|field| &field.kind), expr, today, tz)
}

/// [`resolve`] with each column's kind from `kind_of` (boot, before the resource exists).
pub(crate) fn resolve_with<'f>(
    kind_of: &dyn Fn(&str) -> Option<&'f FieldType>,
    expr: FilterExpr,
    today: Date,
    tz: &TimeZone,
) -> FilterExpr {
    if !expr.has_relative() {
        return expr;
    }
    #[cfg(feature = "testing")]
    if crate::testing::relative_days_unresolved() {
        return expr;
    }
    resolve_in(kind_of, expr, today, tz)
}

/// [`resolve`] over an optional clause.
pub(crate) fn resolve_opt(
    res: &dyn ErasedResource,
    expr: Option<FilterExpr>,
    today: Date,
    tz: &TimeZone,
) -> Option<FilterExpr> {
    expr.map(|expr| resolve(res, expr, today, tz))
}

fn resolve_in<'f>(
    kind_of: &dyn Fn(&str) -> Option<&'f FieldType>,
    expr: FilterExpr,
    today: Date,
    tz: &TimeZone,
) -> FilterExpr {
    let value = |col: &str, val: FilterValue| match val {
        FilterValue::Relative(day) => FilterValue::Str(crate::metric::bound_for(kind_of(col), day.on(today), tz)),
        other => other,
    };
    match expr {
        FilterExpr::Eq { col, val } => FilterExpr::Eq {
            val: value(&col, val),
            col,
        },
        FilterExpr::Ne { col, val } => FilterExpr::Ne {
            val: value(&col, val),
            col,
        },
        FilterExpr::Gt { col, val } => FilterExpr::Gt {
            val: value(&col, val),
            col,
        },
        FilterExpr::Gte { col, val } => FilterExpr::Gte {
            val: value(&col, val),
            col,
        },
        FilterExpr::Lt { col, val } => FilterExpr::Lt {
            val: value(&col, val),
            col,
        },
        FilterExpr::Lte { col, val } => FilterExpr::Lte {
            val: value(&col, val),
            col,
        },
        FilterExpr::In { col, vals } => FilterExpr::In {
            vals: vals.into_iter().map(|val| value(&col, val)).collect(),
            col,
        },
        FilterExpr::And(items) => FilterExpr::And(
            items
                .into_iter()
                .map(|item| resolve_in(kind_of, item, today, tz))
                .collect(),
        ),
        FilterExpr::Or(items) => FilterExpr::Or(
            items
                .into_iter()
                .map(|item| resolve_in(kind_of, item, today, tz))
                .collect(),
        ),
        // A relation predicate's inner columns are another resource's; boot refuses a relative
        // day there, and the guards below catch one that slips through.
        other => other,
    }
}

/// `Internal` when `expr` still holds a relative day: every path that hands a clause to a store
/// resolves it first, so one here is a kernel bug, refused before it can reach the store.
pub(crate) fn refuse_unresolved(expr: Option<&FilterExpr>) -> Result<(), BackroomError> {
    if expr.is_some_and(FilterExpr::has_relative) {
        tracing::error!("backroom: an unresolved relative date reached the store");
        return Err(BackroomError::Internal(
            "an unresolved relative date reached the store".to_owned(),
        ));
    }
    Ok(())
}

/// A fixed day for boot checks: a relative day compiles as the literal it will become.
pub(crate) fn boot_day() -> Date {
    Date::constant(2000, 1, 1)
}

#[cfg(test)]
mod tests {
    use crate::policy::RelativeDate;

    #[test]
    fn a_relative_day_moves_from_today() {
        let today = jiff::civil::date(2026, 12, 10);
        assert_eq!(RelativeDate::today().on(today), today);
        assert_eq!(RelativeDate::days_ago(7).on(today), jiff::civil::date(2026, 12, 3));
        assert_eq!(RelativeDate::days_ahead(31).on(today), jiff::civil::date(2027, 1, 10));
    }

    #[test]
    fn a_midnight_lost_to_daylight_saving_starts_the_day_after_the_gap() {
        use crate::schema::FieldType;
        use crate::security::{FilterExpr, FilterValue};
        // Santiago skips from 00:00 to 01:00 on 6 September 2026, so the day starts at 01:00 -03.
        let tz = jiff::tz::TimeZone::get("America/Santiago").expect("zone");
        let kind = FieldType::Timestamp;
        let expr = FilterExpr::Gte {
            col: "placed_at".to_owned(),
            val: FilterValue::Relative(RelativeDate::today()),
        };
        let resolved = super::resolve_with(&|_| Some(&kind), expr, jiff::civil::date(2026, 9, 6), &tz);
        let FilterExpr::Gte {
            val: FilterValue::Str(bound),
            ..
        } = resolved
        else {
            panic!("{resolved:?}");
        };
        assert_eq!(bound, "2026-09-06T04:00:00Z");
    }

    #[test]
    fn it_serializes_for_inspect_and_never_deserializes() {
        let value = crate::security::FilterValue::Relative(RelativeDate::days_ago(7));
        assert_eq!(serde_json::to_string(&value).unwrap(), r#"{"today":-7}"#);
        assert!(serde_json::from_str::<crate::security::FilterValue>(r#"{"today":-7}"#).is_err());
    }
}
