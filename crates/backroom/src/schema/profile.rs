//! The Admin Schema Profile: the constrained JSON Schema (Draft 2020-12) subset every surface
//! can render and validate.
//!
//! `schemars` describes an action's `Input`; [`input_schema`] inlines its `$defs`, normalizes
//! `Option<T>` to `type: [T, "null"]` (appending `null` to `enum`), and rejects shapes outside
//! the profile (untagged unions, `allOf`, recursion, `patternProperties`, nested objects,
//! unannotated JSON) with the failing field path. [`validate`] checks incoming JSON against the
//! canonical schema before typed deserialization.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use schemars::generate::SchemaSettings;
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value, json};

use crate::context::BackroomError;

/// The JSON Schema dialect of every canonical schema.
pub const DRAFT_2020_12: &str = "https://json-schema.org/draft/2020-12/schema";

const MAX_REF_DEPTH: usize = 16;

/// A schema outside the Admin Schema Profile, with the field path that caused it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ProfileError {
    /// Dotted field path (empty for the root).
    pub path: String,
    /// What is unsupported.
    pub message: String,
}

impl fmt::Display for ProfileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.path.is_empty() {
            f.write_str(&self.message)
        } else {
            write!(f, "field `{}`: {}", self.path, self.message)
        }
    }
}

fn unsupported(path: &str, message: impl Into<String>) -> ProfileError {
    ProfileError {
        path: path.to_owned(),
        message: message.into(),
    }
}

/// The canonical profile schema of `T`.
///
/// # Errors
///
/// Returns the first field whose shape is outside the profile.
pub fn input_schema<T: JsonSchema>() -> Result<Value, ProfileError> {
    let mut settings = SchemaSettings::draft2020_12();
    // Titles mark untagged-enum branches, which the profile must tell apart from `Option<T>`.
    settings.untagged_enum_variant_titles = true;
    let root = settings.into_generator().into_root_schema_for::<T>().to_value();
    normalize_root(&root)
}

// The raw root schema of a column type, with the settings action inputs use.
/// `T`'s raw `schemars` root schema (Draft 2020-12, untagged-enum variants titled), before any
/// normalization: what inference reads and the shape profile classifies.
pub fn raw_schema<T: JsonSchema + ?Sized>() -> Value {
    let mut settings = SchemaSettings::draft2020_12();
    settings.untagged_enum_variant_titles = true;
    settings.into_generator().into_root_schema_for::<T>().to_value()
}

/// Normalizes a raw `schemars` root schema into the profile.
///
/// # Errors
///
/// Returns the first field whose shape is outside the profile.
pub fn normalize_root(root: &Value) -> Result<Value, ProfileError> {
    let empty = Map::new();
    let defs = root.get("$defs").and_then(Value::as_object).unwrap_or(&empty);
    let root = resolve(root, defs, "", 0)?;
    let object = root
        .as_object()
        .ok_or_else(|| unsupported("", "the input must be a struct"))?;
    if object.get("type").and_then(Value::as_str) != Some("object") || is_raw_json(object) {
        return Err(unsupported("", "the input must be a struct (a JSON object)"));
    }
    reject_keywords(object, "")?;
    if object.contains_key("anyOf") || object.contains_key("oneOf") {
        return Err(unsupported(
            "",
            "flattened enums (`anyOf`/`oneOf` on the input) are not supported",
        ));
    }
    if object
        .get("additionalProperties")
        .is_some_and(|extra| extra != &Value::Bool(false))
    {
        return Err(unsupported("", "maps and open objects are not supported as the input"));
    }
    let mut properties = Map::new();
    if let Some(raw) = object.get("properties") {
        let raw = raw.as_object().ok_or_else(|| unsupported("", "invalid `properties`"))?;
        for (name, schema) in raw {
            properties.insert(name.clone(), normalize_field(schema, defs, name, 0)?);
        }
    }
    let required: Vec<Value> = object
        .get("required")
        .and_then(Value::as_array)
        .map(|names| names.iter().filter(|name| name.is_string()).cloned().collect())
        .unwrap_or_default();
    let mut canonical = Map::new();
    canonical.insert("$schema".into(), DRAFT_2020_12.into());
    for key in ["title", "description"] {
        if let Some(value) = object.get(key) {
            canonical.insert(key.into(), value.clone());
        }
    }
    canonical.insert("type".into(), "object".into());
    canonical.insert("properties".into(), Value::Object(properties));
    canonical.insert("required".into(), Value::Array(required));
    canonical.insert("additionalProperties".into(), false.into());
    Ok(Value::Object(canonical))
}

/// Follows `$ref`s into `$defs`, keeping sibling annotations such as `description`.
pub(crate) fn resolve(
    schema: &Value,
    defs: &Map<String, Value>,
    path: &str,
    depth: usize,
) -> Result<Value, ProfileError> {
    let Some(reference) = schema.get("$ref").and_then(Value::as_str) else {
        return Ok(schema.clone());
    };
    if depth >= MAX_REF_DEPTH {
        return Err(unsupported(path, "recursive `$ref`s are not supported"));
    }
    let name = reference
        .strip_prefix("#/$defs/")
        .ok_or_else(|| unsupported(path, format!("unsupported `$ref` `{reference}`")))?;
    let target = defs
        .get(name)
        .ok_or_else(|| unsupported(path, format!("unknown `$ref` `{reference}`")))?;
    let mut resolved = resolve(target, defs, path, depth + 1)?;
    if let (Some(resolved), Some(siblings)) = (resolved.as_object_mut(), schema.as_object()) {
        for (key, value) in siblings {
            if key != "$ref" {
                resolved.insert(key.clone(), value.clone());
            }
        }
    }
    Ok(resolved)
}

fn reject_keywords(object: &Map<String, Value>, path: &str) -> Result<(), ProfileError> {
    for keyword in [
        "allOf",
        "not",
        "if",
        "then",
        "else",
        "patternProperties",
        "dependentSchemas",
        "propertyNames",
        "prefixItems",
        "unevaluatedProperties",
    ] {
        if object.contains_key(keyword) {
            return Err(unsupported(path, format!("`{keyword}` is not supported")));
        }
    }
    Ok(())
}

/// Annotations and constraints kept on a normalized field; [`validate`] enforces every
/// constraint listed here.
const KEPT: &[&str] = &[
    "title",
    "description",
    "default",
    "examples",
    "deprecated",
    "minimum",
    "maximum",
    "exclusiveMinimum",
    "exclusiveMaximum",
    "minLength",
    "maxLength",
    "minItems",
    "maxItems",
];

/// String formats [`validate`] enforces.
const FORMATS: &[&str] = &["date-time", "date", "time"];

fn normalize_field(schema: &Value, defs: &Map<String, Value>, path: &str, depth: usize) -> Result<Value, ProfileError> {
    let schema = resolve(schema, defs, path, depth)?;
    let object = match &schema {
        Value::Bool(_) => {
            return Err(unsupported(
                path,
                "unannotated JSON values are not supported; use `backroom::RawJson`",
            ));
        }
        Value::Object(object) => object,
        _ => return Err(unsupported(path, "invalid schema")),
    };
    // An upload input (`backroom::Upload`), kept as marked for `erase` to replace with
    // its wire schema.
    if is_raw_json(object) || is_upload(object) {
        return Ok(schema.clone());
    }
    reject_keywords(object, path)?;
    if object.contains_key("pattern") {
        return Err(unsupported(path, "regex `pattern` constraints are not supported"));
    }

    if let Some(raw_variants) = object
        .get("anyOf")
        .or_else(|| object.get("oneOf"))
        .and_then(Value::as_array)
    {
        let variants = raw_variants
            .iter()
            .map(|variant| resolve(variant, defs, path, depth + 1))
            .collect::<Result<Vec<_>, _>>()?;
        let titled = object.contains_key("oneOf");
        if let Some(options) = string_options(&variants, titled) {
            let values: Vec<Value> = options
                .iter()
                .map(|option| Value::String(option.value.clone()))
                .collect();
            let mut folded = json!({ "type": "string", "enum": values });
            if has_annotations(&options) {
                folded["oneOf"] = titled_one_of(&values, &options);
            }
            return Ok(with_annotations(object, folded));
        }
        if let Some(inner) = optional_branch(raw_variants) {
            let inner = normalize_field(inner, defs, path, depth + 1)?;
            return Ok(with_annotations(object, make_nullable(inner)));
        }
        return Err(unsupported(path, "untagged unions (`anyOf`/`oneOf`) are not supported"));
    }

    let (kind, nullable) = match object.get("type") {
        Some(Value::String(kind)) => (kind.as_str(), false),
        Some(Value::Array(kinds)) => {
            let kinds: Vec<&str> = kinds.iter().filter_map(Value::as_str).collect();
            match kinds.as_slice() {
                [kind, "null"] | ["null", kind] => (*kind, true),
                [kind] => (*kind, false),
                _ => return Err(unsupported(path, "multi-type fields are not supported")),
            }
        }
        _ if object.contains_key("enum") || object.get("const").is_some_and(Value::is_string) => ("string", false),
        _ => return Err(unsupported(path, "fields need a type")),
    };

    let mut normalized = Map::new();
    normalized.insert("type".into(), kind.into());
    match kind {
        "string" | "integer" | "number" | "boolean" => {
            if kind == "string"
                && let Some(format) = object.get("format").and_then(Value::as_str)
            {
                if !FORMATS.contains(&format) {
                    return Err(unsupported(path, format!("string format `{format}` is not supported")));
                }
                normalized.insert("format".into(), format.into());
            }
            if let Some(constant) = object.get("const").filter(|_| !object.contains_key("enum")) {
                if kind != "string" || !constant.is_string() {
                    return Err(unsupported(path, "only string constants are supported"));
                }
                normalized.insert("enum".into(), json!([constant]));
            }
            if let Some(values) = object.get("enum") {
                let values: Vec<Value> = values
                    .as_array()
                    .map(|values| values.iter().filter(|value| !value.is_null()).cloned().collect())
                    .unwrap_or_default();
                if kind != "string" || values.is_empty() || !values.iter().all(Value::is_string) {
                    return Err(unsupported(path, "only string enums are supported"));
                }
                normalized.insert("enum".into(), Value::Array(values));
            }
        }
        "array" => {
            let items = object
                .get("items")
                .ok_or_else(|| unsupported(path, "arrays need an item type"))?;
            let items = normalize_field(items, defs, &format!("{path}[]"), depth + 1)?;
            let item_kind = items.get("type").and_then(Value::as_str);
            let uploads = item_kind == Some("object") && items.as_object().is_some_and(is_upload);
            if !uploads && !matches!(item_kind, Some("string" | "integer" | "number" | "boolean")) {
                return Err(unsupported(
                    path,
                    "only arrays of non-null scalars or string enums are supported",
                ));
            }
            normalized.insert("items".into(), items);
        }
        "object" => {
            return Err(unsupported(
                path,
                "nested objects are not supported; flatten them or use `backroom::RawJson`",
            ));
        }
        other => return Err(unsupported(path, format!("type `{other}` is not supported"))),
    }
    for key in KEPT {
        if let Some(value) = object.get(*key) {
            normalized.insert((*key).into(), value.clone());
        }
    }
    // `x-admin` hints the profile keeps (MCP strips them): `LongText` and `Code` inputs keep their
    // input kind for the SPA, and computed option inputs `options: "computed"`.
    let admin = object.get("x-admin");
    let mut hints = Map::new();
    if kind == "string"
        && let Some(input) = admin
            .and_then(|admin| admin.get("kind"))
            .and_then(Value::as_str)
            .filter(|input| matches!(*input, "text" | "code" | "markdown"))
    {
        hints.insert("kind".into(), input.into());
    }
    if matches!(kind, "string" | "array") && admin.and_then(|admin| admin.get("options")) == Some(&json!("computed")) {
        hints.insert("options".into(), "computed".into());
    }
    // A `backroom::Markdown` input says so in its description, which MCP keeps.
    if hints.get("kind") == Some(&json!("markdown")) {
        let description = match normalized.get("description").and_then(Value::as_str) {
            Some(text) if !text.is_empty() => format!("{} Markdown.", text.trim_end()),
            _ => "Markdown.".to_owned(),
        };
        normalized.insert("description".into(), description.into());
    }
    if !hints.is_empty() {
        normalized.insert("x-admin".into(), Value::Object(hints));
    }
    let normalized = Value::Object(normalized);
    Ok(if nullable {
        make_nullable(normalized)
    } else {
        normalized
    })
}

/// `backroom::Upload`'s marker (`x-admin.upload`).
fn is_upload(object: &Map<String, Value>) -> bool {
    object
        .get("x-admin")
        .and_then(|admin| admin.get("upload"))
        .and_then(Value::as_bool)
        == Some(true)
}

fn is_raw_json(object: &Map<String, Value>) -> bool {
    object
        .get("x-admin")
        .and_then(|admin| admin.get("raw_json"))
        .and_then(Value::as_bool)
        == Some(true)
}

pub(super) fn is_null_schema(schema: &Value) -> bool {
    schema.get("type").and_then(Value::as_str) == Some("null") || schema.get("const") == Some(&Value::Null)
}

/// The non-null branch of `anyOf: [{$ref}, {type: null}]`, the shape `schemars` gives
/// `Option<T>` for a named `T` (inline types use `type: [T, "null"]`). Untagged-enum branches
/// carry `title`s and inline schemas, so they never match.
pub(crate) fn optional_branch(raw_variants: &[Value]) -> Option<&Value> {
    let [first, second] = raw_variants else {
        return None;
    };
    let (null, inner) = if is_null_schema(first) {
        (first, second)
    } else {
        (second, first)
    };
    let titled = |variant: &Value| variant.get("title").is_some();
    (is_null_schema(null) && inner.get("$ref").is_some() && !titled(null) && !titled(inner)).then_some(inner)
}

/// `oneOf` / `anyOf` of string `const`s or string `enum`s (unit enums with doc comments), with each
/// value's `title` (its label) and `description`. Overlapping branches never fold. Titled branches
/// fold only under `oneOf` (externally tagged unit variants with `#[schemars(title)]`); under
/// `anyOf` they are untagged-enum variants.
pub(crate) fn string_options(variants: &[Value], titled: bool) -> Option<Vec<crate::schema::OptionLabel>> {
    let mut options: Vec<crate::schema::OptionLabel> = Vec::new();
    for variant in variants {
        if variant.get("title").is_some() && !titled {
            return None;
        }
        let text = |key: &str| variant.get(key).and_then(Value::as_str).map(str::to_owned);
        if let Some(constant) = variant.get("const") {
            options.push(crate::schema::OptionLabel {
                value: constant.as_str()?.to_owned(),
                label: text("title"),
                description: text("description"),
            });
            continue;
        }
        for member in variant.get("enum").and_then(Value::as_array)? {
            options.push(crate::schema::OptionLabel {
                value: member.as_str()?.to_owned(),
                label: None,
                description: None,
            });
        }
    }
    let mut unique: Vec<&str> = options.iter().map(|option| option.value.as_str()).collect();
    unique.sort_unstable();
    unique.dedup();
    (!options.is_empty() && unique.len() == options.len()).then_some(options)
}

/// The titled `oneOf` of an enum schema: one `{"const", "title"?, "description"?}` per value of
/// `values` (and `{"type": "null"}` for `null`), so `enum` and `oneOf` accept the same set.
pub(crate) fn titled_one_of(values: &[Value], options: &[crate::schema::OptionLabel]) -> Value {
    Value::Array(
        values
            .iter()
            .map(|value| match value {
                Value::Null => json!({ "type": "null" }),
                value => {
                    let mut branch = Map::new();
                    branch.insert("const".into(), value.clone());
                    // A string value is its own key; an integer (`.choices`) its digits.
                    let key = value.as_str().map_or_else(|| value.to_string(), str::to_owned);
                    if let Some(option) = options.iter().find(|option| option.value == key) {
                        if let Some(label) = &option.label {
                            branch.insert("title".into(), label.clone().into());
                        }
                        if let Some(description) = &option.description {
                            branch.insert("description".into(), description.clone().into());
                        }
                    }
                    Value::Object(branch)
                }
            })
            .collect(),
    )
}

/// Whether any option has a label or a description (only then is a `oneOf` worth publishing).
pub(crate) fn has_annotations(options: &[crate::schema::OptionLabel]) -> bool {
    options
        .iter()
        .any(|option| option.label.is_some() || option.description.is_some())
}

fn with_annotations(source: &Map<String, Value>, mut target: Value) -> Value {
    if let Some(target) = target.as_object_mut() {
        for key in ["title", "description", "default", "deprecated"] {
            if let Some(value) = source.get(key) {
                target.entry(key).or_insert_with(|| value.clone());
            }
        }
    }
    target
}

/// `type: T` → `type: [T, "null"]`, appending `null` to `enum` (Draft 2020-12).
pub fn make_nullable(mut schema: Value) -> Value {
    if let Some(object) = schema.as_object_mut() {
        match object.get_mut("type") {
            Some(Value::String(kind)) => {
                let kind = kind.clone();
                object.insert("type".into(), json!([kind, "null"]));
            }
            Some(Value::Array(kinds)) if !kinds.contains(&json!("null")) => kinds.push(json!("null")),
            _ => {}
        }
        if let Some(constant) = object.remove("const") {
            object.insert("enum".into(), json!([constant]));
        }
        if let Some(Value::Array(values)) = object.get_mut("enum")
            && !values.contains(&Value::Null)
        {
            values.push(Value::Null);
        }
        if let Some(Value::Array(branches)) = object.get_mut("oneOf")
            && !branches.iter().any(is_null_schema)
        {
            branches.push(json!({ "type": "null" }));
        }
    }
    schema
}

/// Validates `input` against a canonical profile schema.
///
/// # Errors
///
/// Returns `422` with every offending field.
pub fn validate(schema: &Value, input: &Value) -> Result<(), BackroomError> {
    let Some(input) = input.as_object() else {
        return Err(BackroomError::invalid("The input must be a JSON object."));
    };
    let empty = Map::new();
    let properties = schema.get("properties").and_then(Value::as_object).unwrap_or(&empty);
    let mut errors: BTreeMap<String, Vec<crate::i18n::Text>> = BTreeMap::new();
    for (name, value) in input {
        match properties.get(name) {
            Some(field) => {
                if let Err(message) = check(field, value) {
                    errors.entry(name.clone()).or_default().push(message.into());
                }
            }
            None => errors.entry(name.clone()).or_default().push("Unknown field.".into()),
        }
    }
    for name in schema.get("required").and_then(Value::as_array).into_iter().flatten() {
        if let Some(name) = name.as_str()
            && !input.contains_key(name)
        {
            errors
                .entry(name.to_owned())
                .or_default()
                .push("This field is required.".into());
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(BackroomError::Validation {
            message: crate::i18n::msg!("error.validation_failed"),
            fields: errors,
        })
    }
}

fn check(schema: &Value, value: &Value) -> Result<(), String> {
    let (kind, nullable) = match schema.get("type") {
        Some(Value::String(kind)) => (kind.as_str(), false),
        Some(Value::Array(kinds)) => (
            kinds
                .iter()
                .filter_map(Value::as_str)
                .find(|kind| *kind != "null")
                .unwrap_or("null"),
            kinds.iter().any(|kind| kind == "null"),
        ),
        _ => return Err("This field has no type.".into()),
    };
    if value.is_null() {
        return if nullable {
            Ok(())
        } else {
            Err("This field can't be null.".into())
        };
    }
    if is_raw_json(schema.as_object().unwrap_or(&Map::new())) {
        return if value.is_object() {
            Ok(())
        } else {
            Err("Must be a JSON object.".into())
        };
    }
    // An upload slot takes exactly `{ "upload": "upl_…" }`.
    if kind == "object" && schema.pointer("/x-admin/kind") == Some(&json!("file")) {
        return crate::files::check_value(value).map_err(|message| message.to_string());
    }
    match kind {
        "string" => {
            let text = value.as_str().ok_or("Must be a string.")?;
            if let Some(values) = schema.get("enum").and_then(Value::as_array)
                && !values.contains(value)
            {
                return Err("The selected value is invalid.".into());
            }
            let length = text.chars().count() as u64;
            if schema
                .get("minLength")
                .and_then(Value::as_u64)
                .is_some_and(|min| length < min)
            {
                return Err("Too short.".into());
            }
            if schema
                .get("maxLength")
                .and_then(Value::as_u64)
                .is_some_and(|max| length > max)
            {
                return Err("Too long.".into());
            }
            match schema.get("format").and_then(Value::as_str) {
                Some("date-time") if text.parse::<jiff::Timestamp>().is_err() => {
                    Err("Must be an ISO-8601 date-time with an offset.".into())
                }
                Some("date") if text.parse::<jiff::civil::Date>().is_err() => Err("Must be an ISO-8601 date.".into()),
                Some("time") if text.parse::<jiff::civil::Time>().is_err() => Err("Must be an ISO-8601 time.".into()),
                _ => Ok(()),
            }
        }
        "integer" => {
            if !(value.is_i64() || value.is_u64()) {
                return Err("Must be an integer.".into());
            }
            check_bounds(schema, value)
        }
        "number" => {
            if !value.is_number() {
                return Err("Must be a number.".into());
            }
            check_bounds(schema, value)
        }
        "boolean" => value
            .as_bool()
            .map(|_| ())
            .ok_or_else(|| "Must be true or false.".into()),
        "array" => {
            let items = value.as_array().ok_or("Must be an array.")?;
            let count = items.len() as u64;
            if schema
                .get("minItems")
                .and_then(Value::as_u64)
                .is_some_and(|min| count < min)
            {
                return Err("Too few items.".into());
            }
            if schema
                .get("maxItems")
                .and_then(Value::as_u64)
                .is_some_and(|max| count > max)
            {
                return Err("Too many items.".into());
            }
            let item_schema = schema.get("items").ok_or("This field has no item type.")?;
            items.iter().try_for_each(|item| check(item_schema, item))
        }
        _ => Err("Unsupported field type.".into()),
    }
}

fn check_bounds(schema: &Value, value: &Value) -> Result<(), String> {
    let number = value.as_f64().ok_or("Must be a number.")?;
    let bound = |key: &str| schema.get(key).and_then(Value::as_f64);
    if bound("minimum").is_some_and(|min| number < min) || bound("exclusiveMinimum").is_some_and(|min| number <= min) {
        return Err("Too small.".into());
    }
    if bound("maximum").is_some_and(|max| number > max) || bound("exclusiveMaximum").is_some_and(|max| number >= max) {
        return Err("Too large.".into());
    }
    Ok(())
}

macro_rules! iso_type {
    ($(#[$doc:meta])* $name:ident, $inner:ty, $format:literal) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(pub $inner);

        impl $name {
            /// The `jiff` value.
            pub const fn get(self) -> $inner {
                self.0
            }
        }

        impl From<$name> for $inner {
            fn from(value: $name) -> Self {
                value.0
            }
        }

        impl From<$inner> for $name {
            fn from(value: $inner) -> Self {
                Self(value)
            }
        }

        impl FromStr for $name {
            type Err = jiff::Error;

            fn from_str(text: &str) -> Result<Self, Self::Err> {
                text.parse().map(Self)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.collect_str(&self.0)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let text = String::deserialize(deserializer)?;
                text.parse().map_err(serde::de::Error::custom)
            }
        }

        impl JsonSchema for $name {
            fn inline_schema() -> bool {
                true
            }

            fn schema_name() -> Cow<'static, str> {
                Cow::Borrowed(stringify!($name))
            }

            fn json_schema(_: &mut SchemaGenerator) -> Schema {
                json_schema!({ "type": "string", "format": $format })
            }
        }
    };
}

iso_type!(
    /// An instant written as an ISO-8601 date-time with an offset (`format: date-time`),
    /// converting to `jiff::Timestamp`.
    IsoTimestamp,
    jiff::Timestamp,
    "date-time"
);
iso_type!(
    /// A calendar date written as ISO-8601 (`format: date`), converting to `jiff::civil::Date`.
    IsoDate,
    jiff::civil::Date,
    "date"
);
iso_type!(
    /// A time of day written as ISO-8601 (`format: time`), converting to `jiff::civil::Time`.
    IsoTime,
    jiff::civil::Time,
    "time"
);

/// The profile's escape hatch for free-form JSON objects (`type: object` +
/// `x-admin: { raw_json: true }`).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(transparent)]
pub struct RawJson(pub Map<String, Value>);

impl<'de> Deserialize<'de> for RawJson {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Map::deserialize(deserializer).map(Self)
    }
}

impl JsonSchema for RawJson {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("RawJson")
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "object", "x-admin": { "raw_json": true } })
    }
}

/// What [`NoInput`]'s schema says of itself.
pub(crate) const NO_INPUT: &str = "The input of an action that takes no parameters.";

/// The input of an action that takes no parameters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(description = NO_INPUT)]
#[serde(deny_unknown_fields)]
pub struct NoInput {}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Deserialize, JsonSchema)]
    #[serde(rename_all = "snake_case")]
    #[allow(dead_code)]
    enum Mode {
        /// Quickly.
        Fast,
        Slow,
    }

    #[derive(Deserialize, JsonSchema)]
    #[allow(dead_code)]
    struct Supported {
        /// A title.
        title: String,
        count: i64,
        ratio: f64,
        flag: bool,
        note: Option<String>,
        mode: Mode,
        maybe_mode: Option<Mode>,
        tags: Vec<String>,
        modes: Vec<Mode>,
        at: IsoTimestamp,
        on: Option<IsoDate>,
        meta: RawJson,
    }

    #[test]
    fn supported_shapes_normalize() {
        let schema = input_schema::<Supported>().expect("supported");
        assert_eq!(schema["$schema"], DRAFT_2020_12);
        assert_eq!(schema["additionalProperties"], false);
        let properties = &schema["properties"];
        assert_eq!(
            properties["title"],
            json!({ "type": "string", "description": "A title." })
        );
        assert_eq!(properties["note"]["type"], json!(["string", "null"]));
        let members = |schema: &Value| {
            let mut members: Vec<Value> = schema["enum"].as_array().unwrap().clone();
            members.sort_by_key(Value::to_string);
            members
        };
        assert_eq!(properties["mode"]["type"], "string");
        assert_eq!(members(&properties["mode"]), [json!("fast"), json!("slow")]);
        assert_eq!(properties["maybe_mode"]["type"], json!(["string", "null"]));
        assert_eq!(
            members(&properties["maybe_mode"]),
            [json!("fast"), json!("slow"), Value::Null]
        );
        assert_eq!(members(&properties["modes"]["items"]), [json!("fast"), json!("slow")]);
        assert_eq!(properties["at"], json!({ "type": "string", "format": "date-time" }));
        assert_eq!(properties["on"]["type"], json!(["string", "null"]));
        assert_eq!(properties["meta"]["x-admin"]["raw_json"], true);
        assert!(schema.get("$defs").is_none());
    }

    #[derive(Deserialize, JsonSchema)]
    #[serde(untagged)]
    #[allow(dead_code)]
    enum Either {
        Number(i64),
        Text(String),
    }

    #[derive(Deserialize, JsonSchema)]
    #[allow(dead_code)]
    struct WithUnion {
        ok: String,
        choice: Either,
    }

    #[derive(Deserialize, JsonSchema)]
    #[allow(dead_code)]
    struct Inner {
        x: i64,
    }

    #[derive(Deserialize, JsonSchema)]
    #[allow(dead_code)]
    struct WithNested {
        inner: Inner,
    }

    #[derive(Deserialize, JsonSchema)]
    #[allow(dead_code)]
    struct WithAny {
        anything: Value,
    }

    #[derive(Deserialize, JsonSchema)]
    #[allow(dead_code)]
    struct Node {
        children: Vec<Node>,
    }

    #[test]
    fn unsupported_shapes_are_rejected_with_their_path() {
        let error = input_schema::<WithUnion>().unwrap_err();
        assert_eq!(error.path, "choice");
        assert!(error.message.contains("untagged"), "{error}");
        assert_eq!(input_schema::<WithNested>().unwrap_err().path, "inner");
        assert_eq!(input_schema::<WithAny>().unwrap_err().path, "anything");
        assert!(input_schema::<Node>().is_err());
        assert!(input_schema::<i64>().is_err());
        assert!(input_schema::<NoInput>().is_ok());
    }

    #[derive(Deserialize, JsonSchema)]
    #[serde(untagged)]
    #[allow(dead_code)]
    enum TextOrNothing {
        Text(String),
        Nothing,
    }

    #[derive(Deserialize, JsonSchema)]
    #[allow(dead_code)]
    struct WithStringOrUnit {
        choice: TextOrNothing,
    }

    #[derive(Deserialize, JsonSchema)]
    #[allow(dead_code)]
    struct Flattened {
        title: String,
        #[serde(flatten)]
        choice: Either,
    }

    #[derive(Deserialize, JsonSchema)]
    #[allow(dead_code)]
    struct WithPattern {
        #[schemars(regex(pattern = r"^a"))]
        code: String,
    }

    #[derive(Deserialize, JsonSchema)]
    #[allow(dead_code)]
    struct WithEmail {
        #[schemars(email)]
        email: String,
    }

    #[derive(Deserialize, JsonSchema)]
    #[serde(rename_all = "snake_case")]
    #[allow(dead_code)]
    enum Only {
        /// The only one.
        Only,
    }

    #[derive(Deserialize, JsonSchema)]
    #[allow(dead_code)]
    struct Constrained {
        #[schemars(length(min = 1, max = 2))]
        labels: Vec<String>,
        only: Only,
        id: Option<i32>,
    }

    #[test]
    fn untagged_and_open_shapes_are_rejected() {
        assert_eq!(input_schema::<WithStringOrUnit>().unwrap_err().path, "choice");
        assert!(input_schema::<Flattened>().is_err());
        assert!(input_schema::<std::collections::HashMap<String, String>>().is_err());
        assert_eq!(input_schema::<WithPattern>().unwrap_err().path, "code");
        assert_eq!(input_schema::<WithEmail>().unwrap_err().path, "email");
    }

    #[test]
    fn titled_string_branches_are_untagged_unions() {
        let root = json!({
            "type": "object",
            "properties": { "speed": { "anyOf": [
                { "title": "Fast", "type": "string", "enum": ["fast"] },
                { "title": "Slow", "type": "string", "enum": ["slow"] }
            ] } }
        });
        assert_eq!(normalize_root(&root).unwrap_err().path, "speed");
    }

    #[test]
    fn nullable_constants_accept_null() {
        assert_eq!(
            make_nullable(json!({ "type": "string", "const": "only" })),
            json!({ "type": ["string", "null"], "enum": ["only", null] })
        );
    }

    #[test]
    fn every_advertised_constraint_is_enforced() {
        let schema = input_schema::<Constrained>().unwrap();
        assert_eq!(schema["properties"]["only"]["enum"], json!(["only"]));
        assert!(schema["properties"]["id"].get("format").is_none());
        validate(&schema, &json!({ "labels": ["a"], "only": "only", "id": null })).unwrap();
        for invalid in [
            json!({ "labels": [], "only": "only" }),
            json!({ "labels": ["a", "b", "c"], "only": "only" }),
            json!({ "labels": ["a"], "only": "other" }),
        ] {
            assert!(validate(&schema, &invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn inputs_are_validated_against_the_canonical_schema() {
        let schema = input_schema::<Supported>().unwrap();
        let valid = json!({
            "title": "Hi", "count": 3, "ratio": 0.5, "flag": true, "note": null, "mode": "fast",
            "maybe_mode": null, "tags": ["a"], "modes": ["slow"], "at": "2026-12-01T10:00:00Z",
            "on": "2026-12-01", "meta": { "any": [1, 2] }
        });
        validate(&schema, &valid).expect("valid");

        let mut invalid = valid.clone();
        invalid["mode"] = json!("medium");
        invalid["at"] = json!("yesterday");
        invalid["count"] = json!(1.5);
        invalid["title"] = Value::Null;
        invalid["extra"] = json!(1);
        invalid.as_object_mut().unwrap().remove("flag");
        let Err(BackroomError::Validation { fields, .. }) = validate(&schema, &invalid) else {
            panic!("expected a validation error");
        };
        let mut names: Vec<&str> = fields.keys().map(String::as_str).collect();
        names.sort_unstable();
        assert_eq!(names, ["at", "count", "extra", "flag", "mode", "title"]);
    }

    #[test]
    fn iso_types_round_trip_as_strings() {
        let at: IsoTimestamp = serde_json::from_value(json!("2026-12-01T10:00:00Z")).unwrap();
        assert_eq!(serde_json::to_value(at).unwrap(), json!("2026-12-01T10:00:00Z"));
        assert!(serde_json::from_value::<IsoDate>(json!("2026-13-01")).is_err());
        let time: IsoTime = serde_json::from_value(json!("09:30:00")).unwrap();
        assert_eq!(time.get(), jiff::civil::time(9, 30, 0, 0));
    }
}
