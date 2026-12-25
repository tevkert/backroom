//! CSV cell typing: strict, with no locale. A cell either is the field's value in the form
//! export writes, or the row is refused with `invalid`; nothing is guessed.

use serde_json::Value;

use crate::schema::{FieldDef, FieldType};

/// Types one CSV cell (its formula guard already removed) for `field`. `Err` is a typing error,
/// which the file alone decides.
pub(crate) fn type_cell(field: &FieldDef, cell: String) -> Result<Value, ()> {
    if cell.is_empty() {
        return Ok(match field.kind {
            FieldType::String | FieldType::Text | FieldType::Password if !field.nullable => Value::String(cell),
            _ => Value::Null,
        });
    }
    match &field.kind {
        FieldType::String | FieldType::Text | FieldType::Password | FieldType::Enum(_) => Ok(Value::String(cell)),
        FieldType::Integer => integer(&cell).map(Value::from).ok_or(()),
        FieldType::Decimal => decimal(&cell).then_some(Value::String(cell)).ok_or(()),
        FieldType::Float => cell
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite() && !cell.starts_with('+') && plain_number(&cell))
            .and_then(serde_json::Number::from_f64)
            .map(Value::Number)
            .ok_or(()),
        FieldType::Bool => match cell.as_str() {
            "true" => Ok(Value::Bool(true)),
            "false" => Ok(Value::Bool(false)),
            _ => Err(()),
        },
        FieldType::Date => (date(&cell) && cell.parse::<jiff::civil::Date>().is_ok())
            .then_some(Value::String(cell))
            .ok_or(()),
        FieldType::Timestamp => cell
            .parse::<jiff::Timestamp>()
            .is_ok()
            .then_some(Value::String(cell))
            .ok_or(()),
        FieldType::DateTime => crate::schema::is_civil_datetime(&cell)
            .then_some(Value::String(cell))
            .ok_or(()),
        FieldType::Time => crate::schema::is_civil_time(&cell)
            .then_some(Value::String(cell))
            .ok_or(()),
        FieldType::Uuid => cell
            .parse::<uuid::Uuid>()
            .is_ok()
            .then_some(Value::String(cell))
            .ok_or(()),
        // A key is typed as the key: digits are an integer key, anything else a text key.
        FieldType::Relation(_) => Ok(integer(&cell).map_or(Value::String(cell), Value::from)),
        // JSON, shapes, many fields and files never reach a CSV row: the header refuses them.
        _ => Err(()),
    }
}

/// `^-?[0-9]+$` within `i64`.
fn integer(text: &str) -> Option<i64> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// `^-?[0-9]+(\.[0-9]+)?$`.
fn decimal(text: &str) -> bool {
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, "0"));
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    digits(whole) && digits(fraction)
}

/// A float in plain notation or with an exponent, never `inf`, `NaN` or a locale's separators.
fn plain_number(text: &str) -> bool {
    text.bytes()
        .all(|byte| byte.is_ascii_digit() || matches!(byte, b'-' | b'.' | b'e' | b'E' | b'+'))
}

/// `YYYY-MM-DD`.
fn date(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(at, byte)| at == 4 || at == 7 || byte.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::schema::RelationDef;

    fn field(kind: FieldType, nullable: bool) -> FieldDef {
        let mut field = FieldDef::new("f", kind);
        field.nullable = nullable;
        field
    }

    fn typed(kind: FieldType, cell: &str) -> Result<Value, ()> {
        type_cell(&field(kind, true), cell.to_owned())
    }

    #[test]
    fn typing_table() {
        let ok: Vec<(FieldType, &str, Value)> = vec![
            (FieldType::String, "a b", json!("a b")),
            (FieldType::Text, "=x", json!("=x")),
            (FieldType::Integer, "-12", json!(-12)),
            (FieldType::Integer, "9223372036854775807", json!(i64::MAX)),
            (FieldType::Decimal, "12.50", json!("12.50")),
            (FieldType::Decimal, "-3", json!("-3")),
            (FieldType::Float, "1.5", json!(1.5)),
            (FieldType::Float, "-2e3", json!(-2000.0)),
            (FieldType::Bool, "true", json!(true)),
            (FieldType::Bool, "false", json!(false)),
            (FieldType::Enum(vec!["paid".into()]), "paid", json!("paid")),
            (FieldType::Date, "2026-03-12", json!("2026-03-12")),
            (
                FieldType::Timestamp,
                "2026-03-12T10:00:00+02:00",
                json!("2026-03-12T10:00:00+02:00"),
            ),
            (
                FieldType::Timestamp,
                "2026-03-12T10:00:00Z",
                json!("2026-03-12T10:00:00Z"),
            ),
            (FieldType::DateTime, "2026-03-12T10:00:00", json!("2026-03-12T10:00:00")),
            (FieldType::Time, "10:30", json!("10:30")),
            (
                FieldType::Uuid,
                "67e55044-10b1-426f-9247-bb680e5fe0c8",
                json!("67e55044-10b1-426f-9247-bb680e5fe0c8"),
            ),
            (
                FieldType::Relation(RelationDef::new("products", "name")),
                "42",
                json!(42),
            ),
            (
                FieldType::Relation(RelationDef::new("products", "name")),
                "sku-1",
                json!("sku-1"),
            ),
        ];
        for (kind, cell, value) in ok {
            assert_eq!(typed(kind.clone(), cell), Ok(value), "{kind:?} {cell:?}");
        }
        let refused: Vec<(FieldType, &str)> = vec![
            (FieldType::Integer, "1.0"),
            (FieldType::Integer, "+1"),
            (FieldType::Integer, "1 000"),
            (FieldType::Integer, "9223372036854775808"),
            (FieldType::Decimal, "1.234,56"),
            (FieldType::Decimal, "1,5"),
            (FieldType::Decimal, ".5"),
            (FieldType::Decimal, "5."),
            (FieldType::Float, "inf"),
            (FieldType::Float, "NaN"),
            (FieldType::Float, "1,5"),
            (FieldType::Bool, "1"),
            (FieldType::Bool, "TRUE"),
            (FieldType::Bool, "yes"),
            (FieldType::Date, "12/03/2026"),
            (FieldType::Date, "2026-3-12"),
            (FieldType::Date, "2026-02-30"),
            (FieldType::Timestamp, "2026-03-12 10:00"),
            (FieldType::Timestamp, "12/03/2026 10:00"),
            (FieldType::DateTime, "12/03/2026 10:00"),
            (FieldType::Uuid, "not-a-uuid"),
            (FieldType::RawJson, "{}"),
        ];
        for (kind, cell) in refused {
            assert_eq!(typed(kind.clone(), cell), Err(()), "{kind:?} {cell:?}");
        }
    }

    #[test]
    fn empty_cells() {
        assert_eq!(
            type_cell(&field(FieldType::String, true), String::new()),
            Ok(Value::Null)
        );
        assert_eq!(
            type_cell(&field(FieldType::String, false), String::new()),
            Ok(json!(""))
        );
        for kind in [
            FieldType::Integer,
            FieldType::Decimal,
            FieldType::Bool,
            FieldType::Date,
            FieldType::Timestamp,
        ] {
            assert_eq!(
                type_cell(&field(kind.clone(), false), String::new()),
                Ok(Value::Null),
                "{kind:?}"
            );
        }
    }
}
