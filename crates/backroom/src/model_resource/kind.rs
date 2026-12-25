//! `AdminType`: how a Rust type shows up as a field.

use serde_json::Value;

use crate::fields::shape::{Constraints, Shape};
use crate::schema::FieldType;

/// One value of an enum kind, with its label (`#[schemars(title)]`) and description (the
/// variant's doc comment).
pub type EnumOption = crate::schema::OptionLabel;

/// How a field's type is shown and written.
#[derive(Clone, Debug, PartialEq)]
pub enum AdminKind {
    /// Short text (or long text, by column name).
    String,
    /// A signed integer, with the Rust type's signed range when `kinds!` knows the type (`u64` is
    /// clamped to `i64::MAX`). `None` when the kind came from a `JsonSchema` type's `"integer"`
    /// (a newtype, a foreign integer): its range isn't trusted.
    Integer {
        /// `(min, max)`, both inclusive.
        range: Option<(i64, i64)>,
    },
    /// A floating-point number.
    Float,
    /// A boolean.
    Bool,
    /// An instant.
    Timestamp,
    /// A calendar date.
    Date,
    /// A UUID.
    Uuid,
    /// Any JSON value, with why the shape profile refused the type when it was asked.
    Json {
        /// Why the type isn't one of the five shapes (paths start with `$`, the column's value).
        reason: Option<String>,
    },
    /// One of a fixed set of strings, with their labels and descriptions.
    Enum(Vec<EnumOption>),
    /// A decimal number, as a string on the wire.
    Decimal,
    /// A wall-clock time.
    Time,
    /// A date and wall-clock time with no zone.
    DateTime,
    /// Never shown or written.
    Excluded,
    // The five shapes, each with its constraint tree.
    /// A list of unique strings or integers.
    Tags(Constraints),
    /// A list of unique values of a string enum (labels as for `Enum`).
    MultiSelect(Constraints),
    /// A map of text keys to text, numbers or booleans.
    KeyValue(Constraints),
    /// An object with declared properties.
    Struct(Constraints),
    /// A list of objects with declared properties.
    Repeater(Constraints),
}

impl AdminKind {
    /// The field type, or `None` for excluded kinds.
    pub fn field_type(&self) -> Option<FieldType> {
        Some(match self {
            Self::String => FieldType::String,
            Self::Decimal => FieldType::Decimal,
            Self::Time => FieldType::Time,
            Self::DateTime => FieldType::DateTime,
            Self::Integer { .. } => FieldType::Integer,
            Self::Float => FieldType::Float,
            Self::Bool => FieldType::Bool,
            Self::Timestamp => FieldType::Timestamp,
            Self::Date => FieldType::Date,
            Self::Uuid => FieldType::Uuid,
            Self::Json { .. } => FieldType::RawJson,
            Self::Enum(options) => FieldType::Enum(options.iter().map(|option| option.value.clone()).collect()),
            Self::Excluded => return None,
            Self::Tags(shape) => FieldType::Tags(Box::new(shape.clone())),
            Self::MultiSelect(shape) => FieldType::MultiSelect(Box::new(shape.clone())),
            Self::KeyValue(shape) => FieldType::KeyValue(Box::new(shape.clone())),
            Self::Struct(shape) => FieldType::Struct(Box::new(shape.clone())),
            Self::Repeater(shape) => FieldType::Repeater(Box::new(shape.clone())),
        })
    }

    /// The kind of a column's value classified by the shape profile: one of the five
    /// shapes, or raw JSON with the reason.
    pub fn classify(root: &Value) -> Self {
        match crate::fields::shape::classify(root) {
            Ok(shape) => match shape.shape() {
                Some(Shape::Tags) => Self::Tags(shape),
                Some(Shape::MultiSelect) => Self::MultiSelect(shape),
                Some(Shape::KeyValue) => Self::KeyValue(shape),
                Some(Shape::Struct) => Self::Struct(shape),
                Some(Shape::Repeater) => Self::Repeater(shape),
                None => Self::Json { reason: None },
            },
            Err(reason) => Self::Json { reason: Some(reason) },
        }
    }

    /// The kind of a direct JSON column (`Vec<T: JsonElement>`, a `#[derive(db::Json)]` type):
    /// [`from_schema`](Self::from_schema)'s enum and scalar branches, else
    /// [`classify`](Self::classify).
    pub fn from_json_column(root: &Value) -> Self {
        match Self::from_schema(root) {
            Self::Json { .. } => Self::classify(root),
            kind => kind,
        }
    }

    /// The kind a `schemars` schema describes: a set of string constants is an enum (documented
    /// variants and serde renames included); other shapes map by their JSON type.
    pub fn from_schema(root: &Value) -> Self {
        let empty = serde_json::Map::new();
        let defs = root.get("$defs").and_then(Value::as_object).unwrap_or(&empty);
        let schema = match root.get("$ref").and_then(Value::as_str) {
            Some(reference) => reference
                .rsplit('/')
                .next()
                .and_then(|name| defs.get(name))
                .unwrap_or(root),
            None => root,
        };
        let plain = |values: &[Value]| -> Option<Vec<EnumOption>> {
            values
                .iter()
                .map(|value| {
                    value.as_str().map(|value| EnumOption {
                        value: value.to_owned(),
                        ..EnumOption::default()
                    })
                })
                .collect()
        };
        if let Some(options) = schema
            .get("enum")
            .and_then(Value::as_array)
            .and_then(|values| plain(values))
        {
            return Self::Enum(options);
        }
        if let Some(value) = schema.get("const").and_then(Value::as_str) {
            let text = |key: &str| schema.get(key).and_then(Value::as_str).map(str::to_owned);
            return Self::Enum(vec![EnumOption {
                value: value.to_owned(),
                label: text("title"),
                description: text("description"),
            }]);
        }
        for (key, titled) in [("oneOf", true), ("anyOf", false)] {
            if let Some(options) = schema
                .get(key)
                .and_then(Value::as_array)
                .and_then(|variants| crate::schema::profile::string_options(variants, titled))
            {
                return Self::Enum(options);
            }
        }
        match schema.get("type").and_then(Value::as_str) {
            Some("string") => Self::String,
            // No trusted range (V7): only `kinds!` knows a Rust type's range.
            Some("integer") => Self::Integer { range: None },
            Some("number") => Self::Float,
            Some("boolean") => Self::Bool,
            _ => Self::Json { reason: None },
        }
    }
}

/// How a Rust type shows up as a field. Built in for the column types laravel supports; derive
/// `schemars::JsonSchema` on an enum instead of implementing this.
#[diagnostic::on_unimplemented(
    message = "backroom can't show `{Self}` yet",
    note = "derive `schemars::JsonSchema` on it if it's an enum, or implement `backroom::AdminType`"
)]
pub trait AdminType {
    /// The field kind.
    fn admin_kind() -> AdminKind;
}

macro_rules! kinds {
    ($($kind:expr => $($ty:ty),*;)*) => { $($(
        impl AdminType for $ty {
            fn admin_kind() -> AdminKind {
                $kind
            }
        }
    )*)* };
}

/// Integers carry their Rust type's signed range, clamped to `i64` (`u64::MAX` becomes
/// `i64::MAX`).
macro_rules! integers {
    ($($ty:ty),*) => { $(
        impl AdminType for $ty {
            fn admin_kind() -> AdminKind {
                let min = i64::try_from(<$ty>::MIN).unwrap_or(i64::MIN);
                let max = i64::try_from(<$ty>::MAX).unwrap_or(i64::MAX);
                AdminKind::Integer { range: Some((min, max)) }
            }
        }
    )* };
}

integers!(i8, i16, i32, i64, u8, u16, u32, u64);

kinds! {
    AdminKind::String => String;
    AdminKind::Float => f32, f64;
    AdminKind::Bool => bool;
    AdminKind::Timestamp => laravel::time::Timestamp;
    AdminKind::Date => laravel::time::civil::Date;
    AdminKind::Uuid => uuid::Uuid;
    // `Map<String, Value>` is laravel's `__Json` and `JsonSchema`, so it would otherwise
    // reach the direct-JSON-column level; it is raw JSON, like `Value`.
    AdminKind::Json { reason: None } => serde_json::Value, serde_json::Map<String, Value>;
    AdminKind::Decimal => laravel::numeric::Decimal;
    AdminKind::Time => laravel::time::civil::Time;
    AdminKind::DateTime => laravel::time::civil::DateTime;
    AdminKind::Excluded => laravel::hash::PasswordHash, laravel::auth::RememberToken, Vec<u8>, laravel::db::Vector;
}

/// `Json<T>` without `JsonSchema` (the shape probe takes `Json<T: JsonSchema>` first): raw JSON.
impl<T> AdminType for laravel::db::Json<T> {
    fn admin_kind() -> AdminKind {
        AdminKind::Json { reason: None }
    }
}

impl<T> AdminType for laravel::crypt::Encrypted<T> {
    fn admin_kind() -> AdminKind {
        AdminKind::Excluded
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn options(values: &[&str]) -> Vec<EnumOption> {
        values
            .iter()
            .map(|value| EnumOption {
                value: (*value).to_owned(),
                ..EnumOption::default()
            })
            .collect()
    }

    #[test]
    fn titled_variants_are_enums_with_labels() {
        let titled = json!({ "oneOf": [
            { "type": "string", "const": "draft", "title": "Draft" },
            { "type": "string", "const": "in_review", "title": "Awaiting review", "description": "Waiting for an editor." }
        ] });
        let AdminKind::Enum(found) = AdminKind::from_schema(&titled) else {
            panic!("titled variants are an enum");
        };
        assert_eq!(found[1].label.as_deref(), Some("Awaiting review"));
        assert_eq!(found[1].description.as_deref(), Some("Waiting for an editor."));
        let untagged = json!({ "anyOf": [
            { "type": "string", "const": "a", "title": "A" },
            { "type": "string", "const": "b", "title": "B" }
        ] });
        assert_eq!(AdminKind::from_schema(&untagged), AdminKind::Json { reason: None });
    }

    #[test]
    fn schema_kinds() {
        assert_eq!(
            AdminKind::from_schema(&json!({ "type": "string", "enum": ["draft", "published"] })),
            AdminKind::Enum(options(&["draft", "published"]))
        );
        let documented = json!({ "oneOf": [
            { "type": "string", "enum": ["draft"] },
            { "type": "string", "const": "published", "description": "Publicly visible." }
        ] });
        let AdminKind::Enum(found) = AdminKind::from_schema(&documented) else {
            panic!("an enum");
        };
        assert_eq!(found[1].value, "published");
        assert_eq!(found[1].description.as_deref(), Some("Publicly visible."));
        assert_eq!(
            AdminKind::from_schema(&json!({ "type": "object" })),
            AdminKind::Json { reason: None }
        );
        assert_eq!(
            AdminKind::from_schema(&json!({ "type": "string", "const": "only" })),
            AdminKind::Enum(options(&["only"]))
        );
        assert_eq!(
            AdminKind::from_schema(&json!({ "type": "integer" })),
            AdminKind::Integer { range: None }
        );
    }
}
