//! The import guard: an update row whose every imported cell equals the stored value writes
//! nothing. The check's dry run and the commit pass the same guard, so they count the same rows
//! unchanged.
//!
//! Anything that isn't provably equal writes: a false "changed" costs one write, a false
//! "unchanged" would drop an edit. A row counts as unchanged only when the actor may read every
//! field it writes, so the count never tells whether a hidden value matched.

use serde_json::Value;

use crate::resource::{ErasedResource, Row};
use crate::schema::{FieldDef, FieldType};
use crate::security::can_read_field;
use crate::security::enforce::{Guard, Unchanged, Verdict};

/// The guard for one update row: `Skip(Unchanged)` when every key of `row` equals `before`'s.
/// `blanks`: a text's `""` and `null` are one value (a CSV cell can't tell them apart; a JSONL
/// value can).
pub(crate) fn guard<'g>(
    res: &'g dyn ErasedResource,
    row: &'g Row,
    blanks: bool,
    inherited: &'g Row,
) -> Box<Guard<'g, Unchanged>> {
    Box::new(move |ctx, before| {
        if inherited
            .iter()
            .any(|(name, v)| before.and_then(|b| b.get(name)) != Some(v))
        {
            return Box::pin(async { Err(crate::context::BackroomError::RecordChanged) });
        }
        let verdict = match before.and_then(Value::as_object) {
            Some(before) if matches(res, &ctx.actor, before, row, blanks) => {
                #[cfg(feature = "testing")]
                crate::testing::import_skip();
                Verdict::Skip(Unchanged)
            }
            _ => Verdict::Proceed,
        };
        Box::pin(async move { Ok(verdict) })
    })
}

/// The check's guard for an update row of a record earlier rows of the same file write: it
/// compares with `before`, the record as those writes leave it, not with the stored row the
/// check's dry runs never changed.
pub(crate) fn guard_against<'g>(
    res: &'g dyn ErasedResource,
    row: &'g Row,
    blanks: bool,
    before: &'g Row,
) -> Box<Guard<'g, Unchanged>> {
    Box::new(move |ctx, _| {
        let verdict = if matches(res, &ctx.actor, before, row, blanks) {
            Verdict::Skip(Unchanged)
        } else {
            Verdict::Proceed
        };
        Box::pin(async move { Ok(verdict) })
    })
}

/// Whether every key of `row` provably equals `before`'s, for `actor`.
pub(crate) fn matches(
    res: &dyn ErasedResource,
    actor: &crate::Actor,
    before: &serde_json::Map<String, Value>,
    row: &Row,
    blanks: bool,
) -> bool {
    row.iter()
        .all(|(name, value)| equal(res, actor, before, name, value, blanks))
}

/// Whether the imported `value` of `name` provably equals the stored one, for this actor.
fn equal(
    res: &dyn ErasedResource,
    actor: &crate::Actor,
    before: &serde_json::Map<String, Value>,
    name: &str,
    value: &Value,
    blanks: bool,
) -> bool {
    let Some(field) = res.field(name) else {
        return false;
    };
    // The oracle rule: a write-only, unreadable or audit-redacted field always counts as changed.
    if !can_read_field(actor, field) || field.redact_in_audit {
        return false;
    }
    before
        .get(name)
        .is_some_and(|stored| same(field, stored, value, blanks))
}

/// The two values of `field` are one after the kernel's coercion for its type: decimals by value,
/// timestamps as instants, booleans in any driver's form, and with `blanks` a text field's `""`
/// as its `null`.
pub(crate) fn same(field: &FieldDef, stored: &Value, value: &Value, blanks: bool) -> bool {
    if stored == value {
        return true;
    }
    match &field.kind {
        FieldType::String | FieldType::Text | FieldType::Enum(_) => blanks && blank(stored) && blank(value),
        FieldType::Decimal => both(stored, value, crate::schema::canonical::canonical_decimal),
        FieldType::Integer | FieldType::Float => match (stored, value) {
            (Value::Number(_), Value::Number(_)) => crate::provider::same_value(stored, value),
            _ => false,
        },
        FieldType::Bool => flag(stored).is_some() && flag(stored) == flag(value),
        FieldType::Timestamp => both(stored, value, |text| text.parse::<jiff::Timestamp>().ok()),
        FieldType::DateTime => both(stored, value, |text| {
            civil(text).and_then(|text| text.parse::<jiff::civil::DateTime>().ok())
        }),
        FieldType::Date => both(stored, value, |text| text.parse::<jiff::civil::Date>().ok()),
        FieldType::Time => both(stored, value, |text| text.parse::<jiff::civil::Time>().ok()),
        FieldType::Uuid => both(stored, value, |text| text.parse::<uuid::Uuid>().ok()),
        // A key stored as a number and imported as its digits (or the other way round).
        FieldType::Relation(_) => key(stored).is_some() && key(stored) == key(value),
        _ => false,
    }
}

/// `null` or `""`.
fn blank(value: &Value) -> bool {
    value.is_null() || value.as_str() == Some("")
}

/// Both values are strings (or numbers, for a decimal stored as one) with the same parsed form.
fn both<T: PartialEq>(stored: &Value, value: &Value, parse: impl Fn(&str) -> Option<T>) -> bool {
    let text = |value: &Value| match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    };
    match (
        text(stored).as_deref().and_then(&parse),
        text(value).as_deref().and_then(&parse),
    ) {
        (Some(stored), Some(value)) => stored == value,
        _ => false,
    }
}

/// A boolean as `true`/`false`, `1`/`0` (SQLite and MySQL), or their text.
fn flag(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(flag) => Some(*flag),
        Value::Number(number) => match number.as_i64() {
            Some(1) => Some(true),
            Some(0) => Some(false),
            _ => None,
        },
        Value::String(text) => match text.as_str() {
            "true" | "1" => Some(true),
            "false" | "0" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

/// A key's text, from a number or a string.
fn key(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) if number.is_i64() || number.is_u64() => Some(number.to_string()),
        _ => None,
    }
}

/// A civil date-time in `T` form (a driver may print a space).
fn civil(text: &str) -> Option<String> {
    Some(text.replacen(' ', "T", 1))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn field(kind: FieldType, nullable: bool) -> FieldDef {
        let mut field = FieldDef::new("f", kind);
        field.nullable = nullable;
        field
    }

    #[test]
    fn normalization() {
        let decimal = field(FieldType::Decimal, false);
        assert!(same(&decimal, &json!("12.50"), &json!("12.5"), true));
        assert!(same(&decimal, &json!(12.5), &json!("12.50"), true));
        assert!(!same(&decimal, &json!("12.51"), &json!("12.5"), true));
        let stamp = field(FieldType::Timestamp, false);
        assert!(same(
            &stamp,
            &json!("2026-01-02T03:04:05Z"),
            &json!("2026-01-02T05:04:05+02:00"),
            true
        ));
        assert!(!same(
            &stamp,
            &json!("2026-01-02T03:04:05Z"),
            &json!("2026-01-02T03:04:06Z"),
            true
        ));
        let flag = field(FieldType::Bool, false);
        assert!(same(&flag, &json!(1), &json!(true), true));
        assert!(same(&flag, &json!(0), &json!(false), true));
        assert!(!same(&flag, &json!(0), &json!(true), true));
        assert!(!same(&flag, &json!(null), &json!(false), true));
        let text = field(FieldType::String, true);
        assert!(same(&text, &json!(""), &json!(null), true));
        assert!(!same(&text, &json!("a"), &json!(null), true));
        assert!(
            !same(&text, &json!(""), &json!(null), false),
            "a JSONL `null` isn't its `\"\"`"
        );
        assert!(!same(&text, &json!(null), &json!(""), false));
        let int = field(FieldType::Integer, false);
        assert!(same(&int, &json!(7), &json!(7.0), true));
        assert!(!same(&int, &json!("7"), &json!(7), true));
        let civil = field(FieldType::DateTime, false);
        assert!(same(
            &civil,
            &json!("2026-01-02 03:04:05"),
            &json!("2026-01-02T03:04:05"),
            true
        ));
        let time = field(FieldType::Time, false);
        assert!(same(&time, &json!("10:00:00"), &json!("10:00"), true));
        let json = field(FieldType::RawJson, true);
        assert!(same(&json, &json!({"a": 1}), &json!({"a": 1}), true));
        assert!(!same(&json, &json!({"a": 1}), &json!({"a": 1.5}), true));
    }
}
