//! The shape profile and the one constraint model.
//!
//! [`classify`] reads a `schemars` root schema and accepts exactly the five shapes (tags,
//! multi-select, key-value, struct, repeater), or says why the column stays raw JSON.
//! [`Constraints`] is the normalized, executable form of a shape: [`check`] validates a value
//! against it with structured paths, and [`publish`] generates the JSON Schema from it, so what
//! is published is always enforced (`json_schema_for` never copies `schemars` output).
//!
//! Integers never pass through `f64`: an integer leaf takes only whole-number tokens, compared
//! with its bounds as `i128`. Numbers (floats) compare as `f64`, as JSON Schema validators do.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::PathSegment;
use crate::i18n::{Text, msg};
use crate::schema::OptionLabel;
use crate::schema::profile;

/// Tags hold at most this many items unless the resource file says otherwise.
pub const TAGS_MAX: u32 = 100;
/// Repeaters hold at most this many items unless the resource file says otherwise.
pub const REPEATER_MAX: u32 = 50;
/// Key-value fields hold at most this many entries unless the resource file says otherwise.
pub const ENTRIES_MAX: u32 = 50;
/// The largest `max_items` a resource file may configure.
pub const ITEMS_LIMIT: u32 = 500;
/// The largest `max_entries` a resource file may configure.
pub const ENTRIES_LIMIT: u32 = 200;
/// A tag (and a nested list's text item) is at most this many characters.
const TAG_LENGTH: u32 = 255;
/// A key-value key is at most this many characters.
const KEY_LENGTH: usize = 255;
/// The largest integer every JSON client holds exactly (2^53 − 1).
const SAFE: i128 = (1 << 53) - 1;
/// The most problems one field reports.
const MAX_PROBLEMS: usize = 100;

/// Schema keywords the shape profile understands. Anything else refuses the shape instead of
/// being published unenforced.
pub const KNOWN: &[&str] = &[
    "$schema",
    "$defs",
    "$ref",
    "type",
    "title",
    "description",
    "default",
    "examples",
    "deprecated",
    "format",
    "minimum",
    "maximum",
    "exclusiveMinimum",
    "exclusiveMaximum",
    "minLength",
    "maxLength",
    "minItems",
    "maxItems",
    "uniqueItems",
    "items",
    "properties",
    "required",
    "additionalProperties",
    "minProperties",
    "maxProperties",
    "enum",
    "const",
    "oneOf",
    "anyOf",
    "x-admin",
];

/// String formats a leaf may carry (each is checked).
const FORMATS: &[&str] = &["date", "date-time", "time"];

/// Which of the five shapes a column is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Shape {
    /// A list of unique strings or integers.
    Tags,
    /// A list of unique values of a string enum.
    MultiSelect,
    /// A map of text keys to strings, numbers or booleans.
    KeyValue,
    /// An object with declared properties.
    Struct,
    /// A list of objects with declared properties.
    Repeater,
}

impl Shape {
    /// The `x-admin.kind` name.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Tags => "tags",
            Self::MultiSelect => "multi_select",
            Self::KeyValue => "key_value",
            Self::Struct => "struct",
            Self::Repeater => "repeater",
        }
    }
}

/// One node of a shape: its type and every rule on it. Validation ([`check`]) and publication
/// ([`publish`]) both walk it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Constraints {
    /// Accepts `null`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub nullable: bool,
    /// The `schemars` title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The `schemars` description (the doc comment).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The `schemars` default (presentation: a new item's starting value).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    /// The type and its rules.
    #[serde(flatten)]
    pub node: Node,
}

/// A node's type and rules.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Node {
    /// Text.
    String {
        /// At least this many characters.
        #[serde(default)]
        min_length: u32,
        /// At most this many characters.
        #[serde(default)]
        max_length: Option<u32>,
        /// `date`, `date-time` or `time`.
        #[serde(default)]
        format: Option<String>,
        /// The input kind: `text` (long text), `code` or `markdown`.
        #[serde(default)]
        input: Option<String>,
    },
    /// One of a fixed set of strings (exact, case-sensitive serde values).
    Enum {
        /// The values, with their labels and descriptions.
        options: Vec<OptionLabel>,
    },
    /// A whole number within `min..=max` (both within ±2^53).
    Integer {
        /// The smallest value.
        min: i64,
        /// The largest value.
        max: i64,
    },
    /// A number, compared as `f64`.
    Number {
        /// Inclusive minimum.
        #[serde(default)]
        minimum: Option<f64>,
        /// Inclusive maximum.
        #[serde(default)]
        maximum: Option<f64>,
        /// Exclusive minimum.
        #[serde(default)]
        exclusive_minimum: Option<f64>,
        /// Exclusive maximum.
        #[serde(default)]
        exclusive_maximum: Option<f64>,
    },
    /// `true` or `false`.
    Boolean,
    /// A list.
    Array {
        /// Each item's node.
        items: Box<Constraints>,
        /// At least this many items.
        #[serde(default)]
        min_items: u32,
        /// At most this many items.
        #[serde(default)]
        max_items: Option<u32>,
        /// No two items are equal.
        #[serde(default)]
        unique: bool,
        /// The `schemars` bounds, before caps ([`finish`] recomputes from them).
        #[serde(skip)]
        declared: Bounds,
    },
    /// An object with exactly these properties (`additionalProperties: false`).
    Object {
        /// The properties, in declaration order.
        properties: Vec<Property>,
    },
    /// An object of text keys (1–255 characters, no surrounding whitespace) to values.
    Map {
        /// Each value's node.
        values: Box<Constraints>,
        /// At least this many entries.
        #[serde(default)]
        min_entries: u32,
        /// At most this many entries.
        #[serde(default)]
        max_entries: Option<u32>,
        /// The `schemars` bounds, before caps.
        #[serde(skip)]
        declared: Bounds,
    },
}

/// A count range as `schemars` declared it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Bounds {
    /// The declared minimum (0 when none).
    pub min: u32,
    /// The declared maximum.
    pub max: Option<u32>,
}

/// A property of an object node.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Property {
    /// The key.
    pub name: String,
    /// Present and not `null`.
    #[serde(default)]
    pub required: bool,
    /// The value's node.
    pub schema: Constraints,
}

#[allow(clippy::trivially_copy_pass_by_ref)]
const fn is_false(value: &bool) -> bool {
    !*value
}

impl Constraints {
    fn of(node: Node) -> Self {
        Self {
            nullable: false,
            title: None,
            description: None,
            default: None,
            node,
        }
    }

    /// Which shape this root node is, if any.
    pub fn shape(&self) -> Option<Shape> {
        Some(match &self.node {
            Node::Array { items, .. } => match items.node {
                Node::Object { .. } => Shape::Repeater,
                Node::Enum { .. } => Shape::MultiSelect,
                Node::String { .. } | Node::Integer { .. } => Shape::Tags,
                _ => return None,
            },
            Node::Map { .. } => Shape::KeyValue,
            Node::Object { .. } => Shape::Struct,
            _ => return None,
        })
    }

    /// The options of a multi-select root (or of an enum node).
    pub fn options(&self) -> &[OptionLabel] {
        match &self.node {
            Node::Enum { options } => options,
            Node::Array { items, .. } => items.options(),
            _ => &[],
        }
    }
}

// --- classification -------------------------------------------------------------------------------

/// Where a node sits, which decides what it may be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    /// The column's value: a list, a map or a struct.
    Root,
    /// A repeater's item: an object.
    Row,
    /// A struct's or an item's property: a leaf, or a list of strings, integers or enum values.
    Prop,
    /// A list's item or a map's value: a scalar leaf.
    Leaf,
}

/// The shape of a `schemars` root schema (its `$defs` beside it), or why it stays raw JSON. The
/// reason's paths start with `$`, the column's value; [`reason_for`] names the field instead.
///
/// # Errors
///
/// Returns why the schema is outside the shape profile.
pub fn classify(root: &Value) -> Result<Constraints, String> {
    let empty = Map::new();
    let defs = root.get("$defs").and_then(Value::as_object).unwrap_or(&empty);
    let mut constraints = Classifier { defs }.node(root, "$", Place::Root)?;
    // The root's title is the type's name (`Array_of_string`); the field's label replaces it.
    constraints.title = None;
    if constraints.shape().is_none() {
        return Err("`$` isn't a list, a map or a struct".to_owned());
    }
    Ok(constraints)
}

/// A classifier reason with `$` replaced by the field's name.
pub fn reason_for(field: &str, reason: &str) -> String {
    reason.replace("`$", &format!("`{field}"))
}

struct Classifier<'a> {
    defs: &'a Map<String, Value>,
}

impl Classifier<'_> {
    fn resolve(&self, schema: &Value, path: &str) -> Result<Value, String> {
        profile::resolve(schema, self.defs, path, 0).map_err(|error| match error.message.as_str() {
            message if message.starts_with("recursive") || message.contains("`$ref` `#`") => {
                format!("`{path}` is recursive")
            }
            message => format!("`{path}`: {message}"),
        })
    }

    #[allow(clippy::too_many_lines)]
    fn node(&self, raw: &Value, path: &str, place: Place) -> Result<Constraints, String> {
        let schema = self.resolve(raw, path)?;
        let Some(object) = schema.as_object() else {
            return Err(format!("`{path}` is any JSON value"));
        };
        if object.contains_key("pattern") {
            return Err(format!("`{path}` has a regex `pattern`"));
        }
        for keyword in ["patternProperties", "propertyNames"] {
            if object.contains_key(keyword) {
                return Err(format!("`{path}` is a map with `{keyword}`"));
            }
        }
        if let Some(keyword) = object.keys().find(|key| !KNOWN.contains(&key.as_str())) {
            return Err(format!(
                "`{path}` uses `{keyword}`, which the shape profile doesn't know"
            ));
        }
        let annotate = |mut constraints: Constraints| {
            let text = |key: &str| object.get(key).and_then(Value::as_str).map(str::to_owned);
            constraints.title = text("title").or(constraints.title);
            constraints.description = text("description").or(constraints.description);
            if let Some(default) = object.get("default") {
                constraints.default = Some(default.clone());
            }
            constraints
        };

        // Unions: a string enum (plain or titled), or `Option<T>` of a named type.
        if let Some(variants) = object
            .get("anyOf")
            .or_else(|| object.get("oneOf"))
            .and_then(Value::as_array)
        {
            let resolved = variants
                .iter()
                .map(|variant| self.resolve(variant, path))
                .collect::<Result<Vec<_>, _>>()?;
            if let Some(options) = profile::string_options(&resolved, object.contains_key("oneOf")) {
                return self.leaf_ok(annotate(Constraints::of(Node::Enum { options })), path, place);
            }
            if let Some(inner) = profile::optional_branch(variants) {
                let mut inner = self.node(inner, path, place)?;
                inner.nullable = true;
                return self.nullable_ok(annotate(inner), path, place);
            }
            return Err(format!("`{path}` is an untagged union"));
        }

        let (kind, nullable) = match object.get("type") {
            Some(Value::String(kind)) => (kind.as_str(), false),
            Some(Value::Array(kinds)) => {
                let kinds: Vec<&str> = kinds.iter().filter_map(Value::as_str).collect();
                match kinds.as_slice() {
                    [kind, "null"] | ["null", kind] => (*kind, true),
                    [kind] => (*kind, false),
                    _ => return Err(format!("`{path}` has more than one type")),
                }
            }
            None if object.contains_key("enum") || object.get("const").is_some_and(Value::is_string) => {
                let nullable = object
                    .get("enum")
                    .and_then(Value::as_array)
                    .is_some_and(|values| values.contains(&Value::Null));
                ("string", nullable)
            }
            _ => return Err(format!("`{path}` has no type")),
        };
        if object.contains_key("x-admin") && kind != "string" {
            return Err(format!("`{path}` has an `x-admin` hint the shape profile doesn't know"));
        }

        let node = match kind {
            "string" => {
                let values: Option<Vec<Value>> = object
                    .get("enum")
                    .and_then(Value::as_array)
                    .map(|values| values.iter().filter(|value| !value.is_null()).cloned().collect())
                    .or_else(|| object.get("const").map(|constant| vec![constant.clone()]));
                if let Some(values) = values {
                    let options = values
                        .iter()
                        .map(|value| {
                            value.as_str().map(|value| OptionLabel {
                                value: value.to_owned(),
                                ..OptionLabel::default()
                            })
                        })
                        .collect::<Option<Vec<_>>>()
                        .filter(|options| !options.is_empty())
                        .ok_or_else(|| format!("`{path}` is an enum of values that aren't strings"))?;
                    Node::Enum { options }
                } else {
                    let format = object.get("format").and_then(Value::as_str);
                    if let Some(format) = format
                        && !FORMATS.contains(&format)
                    {
                        return Err(format!(
                            "`{path}` has the string format `{format}`, which the shape profile doesn't check"
                        ));
                    }
                    let input = match object.get("x-admin") {
                        None => None,
                        Some(admin) => {
                            let input = admin
                                .as_object()
                                .filter(|admin| admin.len() == 1)
                                .and_then(|admin| admin.get("kind"))
                                .and_then(Value::as_str)
                                .filter(|input| matches!(*input, "text" | "code" | "markdown"));
                            Some(input.ok_or_else(|| {
                                format!("`{path}` has an `x-admin` hint the shape profile doesn't know")
                            })?)
                        }
                    };
                    Node::String {
                        min_length: count_token(object, "minLength", path)?.unwrap_or(0),
                        max_length: count_token(object, "maxLength", path)?,
                        format: format.map(str::to_owned),
                        input: input.map(str::to_owned),
                    }
                }
            }
            "integer" => integer_node(object, path)?,
            "number" => {
                let bound = |key: &str| -> Result<Option<f64>, String> {
                    match object.get(key) {
                        None => Ok(None),
                        Some(value) => value
                            .as_f64()
                            .map(Some)
                            .ok_or_else(|| format!("`{path}` has a `{key}` that isn't a number")),
                    }
                };
                Node::Number {
                    minimum: bound("minimum")?,
                    maximum: bound("maximum")?,
                    exclusive_minimum: bound("exclusiveMinimum")?,
                    exclusive_maximum: bound("exclusiveMaximum")?,
                }
            }
            "boolean" => Node::Boolean,
            "array" => self.array_node(object, path, place)?,
            "object" => self.object_node(object, path, place)?,
            other => return Err(format!("`{path}` is a `{other}`")),
        };
        let mut constraints = annotate(Constraints::of(node));
        constraints.nullable = nullable;
        let constraints = self.nullable_ok(constraints, path, place)?;
        if matches!(
            constraints.node,
            Node::String { .. } | Node::Enum { .. } | Node::Integer { .. } | Node::Number { .. } | Node::Boolean
        ) {
            return self.leaf_ok(constraints, path, place);
        }
        Ok(constraints)
    }

    /// A scalar leaf is fine anywhere but the root and a repeater's item.
    #[allow(clippy::unused_self)]
    fn leaf_ok(&self, constraints: Constraints, path: &str, place: Place) -> Result<Constraints, String> {
        match place {
            Place::Root => Err(format!("`{path}` isn't a list, a map or a struct")),
            Place::Row => Err(format!(
                "`{path}` is a list of single values that aren't text or integers"
            )),
            Place::Prop | Place::Leaf => Ok(constraints),
        }
    }

    /// Only properties may be `null`.
    #[allow(clippy::unused_self)]
    fn nullable_ok(&self, constraints: Constraints, path: &str, place: Place) -> Result<Constraints, String> {
        if constraints.nullable && place != Place::Prop {
            return Err(match place {
                Place::Root => format!("`{path}` may be `null` inside the column; use `Option<..>` around the column"),
                _ => format!("`{path}` may be `null`, which lists and maps don't hold"),
            });
        }
        Ok(constraints)
    }

    fn array_node(&self, object: &Map<String, Value>, path: &str, place: Place) -> Result<Node, String> {
        if !matches!(place, Place::Root | Place::Prop) {
            return Err(format!("`{path}` is a list inside a list or a map"));
        }
        let items = object
            .get("items")
            .ok_or_else(|| format!("`{path}` is a list with no item type"))?;
        let resolved = self.resolve(items, &format!("{path}[]"))?;
        let object_items = resolved.get("type").and_then(Value::as_str) == Some("object");
        let item_place = if object_items && place == Place::Root {
            Place::Row
        } else {
            Place::Leaf
        };
        let mut item = self.node(items, &format!("{path}[]"), item_place)?;
        let declared = Bounds {
            min: count_token(object, "minItems", path)?.unwrap_or(0),
            max: count_token(object, "maxItems", path)?,
        };
        let unique = match &mut item.node {
            Node::Object { .. } => object.get("uniqueItems") == Some(&Value::Bool(true)),
            Node::Enum { .. } => true,
            Node::String {
                min_length, max_length, ..
            } => {
                *min_length = (*min_length).max(1);
                *max_length = Some(max_length.map_or(TAG_LENGTH, |max| max.min(TAG_LENGTH)));
                true
            }
            Node::Integer { .. } => true,
            _ => {
                return Err(format!(
                    "`{path}` is a list of something other than text, integers, enum values or objects"
                ));
            }
        };
        // A nested list (a property's) gets the tags cap here; the column's caps come from
        // `finish`.
        let max_items = if place == Place::Prop {
            Some(declared.max.map_or(TAGS_MAX, |max| max.min(TAGS_MAX)))
        } else {
            declared.max
        };
        if place == Place::Prop && declared.min > max_items.unwrap_or(u32::MAX) {
            return Err(format!("`{path}` has `minItems` over its cap of {TAGS_MAX}"));
        }
        Ok(Node::Array {
            items: Box::new(item),
            min_items: declared.min,
            max_items,
            unique,
            declared,
        })
    }

    fn object_node(&self, object: &Map<String, Value>, path: &str, place: Place) -> Result<Node, String> {
        let extra = object.get("additionalProperties");
        if let Some(properties) = object.get("properties").and_then(Value::as_object) {
            if !matches!(place, Place::Root | Place::Row) {
                return Err(format!("`{path}` is an object inside an object"));
            }
            if extra.is_some_and(|extra| extra != &Value::Bool(false)) {
                return Err(format!("`{path}` takes properties beyond its declared ones"));
            }
            let required: Vec<&str> = object
                .get("required")
                .and_then(Value::as_array)
                .map(|names| names.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            let properties = properties
                .iter()
                .map(|(name, schema)| {
                    Ok(Property {
                        name: name.clone(),
                        required: required.contains(&name.as_str()),
                        schema: self.node(schema, &format!("{path}.{name}"), Place::Prop)?,
                    })
                })
                .collect::<Result<Vec<_>, String>>()?;
            return Ok(Node::Object { properties });
        }
        let Some(values) = extra.filter(|extra| extra.is_object()) else {
            return Err(format!("`{path}` is an object with no declared properties"));
        };
        if place != Place::Root {
            return Err(format!("`{path}` is a map inside a list or an object"));
        }
        let values = self.node(values, &format!("{path}[key]"), Place::Leaf)?;
        // Boolean values too (a feature-flag map).
        if !matches!(
            values.node,
            Node::String { .. } | Node::Integer { .. } | Node::Number { .. } | Node::Boolean
        ) {
            return Err(format!(
                "`{path}` is a map whose values aren't text, numbers or booleans"
            ));
        }
        let declared = Bounds {
            min: count_token(object, "minProperties", path)?.unwrap_or(0),
            max: count_token(object, "maxProperties", path)?,
        };
        Ok(Node::Map {
            values: Box::new(values),
            min_entries: declared.min,
            max_entries: declared.max,
            declared,
        })
    }
}

/// A count keyword (`minLength`, `maxItems`, ..) as a `u32`.
fn count_token(object: &Map<String, Value>, key: &str, path: &str) -> Result<Option<u32>, String> {
    match object.get(key) {
        None => Ok(None),
        Some(value) => value
            .as_u64()
            .and_then(|count| u32::try_from(count).ok())
            .map(Some)
            .ok_or_else(|| format!("`{path}` has a `{key}` that isn't a whole number")),
    }
}

/// An integer leaf: the format's range intersected with the declared bounds, which must be
/// whole-number tokens and must keep every value within ±2^53.
fn integer_node(object: &Map<String, Value>, path: &str) -> Result<Node, String> {
    let token = |key: &str| -> Result<Option<i128>, String> {
        match object.get(key) {
            None => Ok(None),
            Some(value) => value
                .as_i64()
                .map(i128::from)
                .or_else(|| value.as_u64().map(i128::from))
                .map(Some)
                .ok_or_else(|| format!("`{path}` is an integer with a `{key}` that isn't a whole number")),
        }
    };
    let (format_min, format_max): (Option<i128>, Option<i128>) = match object.get("format").and_then(Value::as_str) {
        Some("int8") => (Some(i128::from(i8::MIN)), Some(i128::from(i8::MAX))),
        Some("int16") => (Some(i128::from(i16::MIN)), Some(i128::from(i16::MAX))),
        Some("int32") => (Some(i128::from(i32::MIN)), Some(i128::from(i32::MAX))),
        Some("uint8") => (Some(0), Some(i128::from(u8::MAX))),
        Some("uint16") => (Some(0), Some(i128::from(u16::MAX))),
        Some("uint32") => (Some(0), Some(i128::from(u32::MAX))),
        Some("int64" | "uint64" | "int" | "uint" | "int128" | "uint128") | None => (None, None),
        Some(other) => return Err(format!("`{path}` has the integer format `{other}`")),
    };
    let lows = [
        format_min,
        token("minimum")?,
        token("exclusiveMinimum")?.map(|min| min + 1),
    ];
    let highs = [
        format_max,
        token("maximum")?,
        token("exclusiveMaximum")?.map(|max| max - 1),
    ];
    let min = lows.into_iter().flatten().max();
    let max = highs.into_iter().flatten().min();
    let (Some(min), Some(max)) = (min, max) else {
        return Err(format!(
            "`{path}` is an integer that can go past ±2^53; use `i32` or bound it with `#[schemars(range(..))]`"
        ));
    };
    if min < -SAFE || max > SAFE {
        return Err(format!(
            "`{path}` is an integer that can go past ±2^53; use `i32` or bound it with `#[schemars(range(..))]`"
        ));
    }
    if min > max {
        return Err(format!("`{path}` is an integer whose range is empty"));
    }
    let (Ok(min), Ok(max)) = (i64::try_from(min), i64::try_from(max)) else {
        return Err(format!("`{path}` is an integer that can go past ±2^53"));
    };
    Ok(Node::Integer { min, max })
}

// --- caps ------------------------------------------------------------------------------------------

/// The caps a resource file configures on a shaped column.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Caps {
    /// `.min_items(n)`.
    pub min_items: Option<u32>,
    /// `.max_items(n)`.
    pub max_items: Option<u32>,
    /// `.min_entries(n)`.
    pub min_entries: Option<u32>,
    /// `.max_entries(n)`.
    pub max_entries: Option<u32>,
}

impl Caps {
    /// Whether any cap is set.
    pub const fn any(&self) -> bool {
        self.min_items.is_some() || self.max_items.is_some() || self.min_entries.is_some() || self.max_entries.is_some()
    }

    /// The first configured method's name, for messages.
    pub const fn first_method(&self) -> &'static str {
        if self.min_items.is_some() {
            "min_items"
        } else if self.max_items.is_some() {
            "max_items"
        } else if self.min_entries.is_some() {
            "min_entries"
        } else {
            "max_entries"
        }
    }
}

/// Applies the defaults and `caps` to a column's root node, intersected with its `schemars`
/// bounds: the smaller maximum and the larger minimum win. Idempotent.
///
/// # Errors
///
/// A cap out of range, a minimum over its maximum, or a cap that empties the declared range.
pub fn finish(constraints: &mut Constraints, caps: &Caps) -> Result<(), String> {
    let Some(shape) = constraints.shape() else {
        return Err("only shaped columns take caps".to_owned());
    };
    let options = u32::try_from(constraints.options().len()).unwrap_or(u32::MAX);
    match &mut constraints.node {
        Node::Array {
            min_items,
            max_items,
            declared,
            ..
        } => {
            if caps.min_entries.is_some() || caps.max_entries.is_some() {
                return Err(
                    "`min_entries` / `max_entries` go on key-value fields; use `min_items` / `max_items`".to_owned(),
                );
            }
            let default = match shape {
                Shape::Tags => TAGS_MAX,
                Shape::Repeater => REPEATER_MAX,
                _ => options,
            };
            if let Some(max) = caps.max_items {
                if shape == Shape::MultiSelect {
                    if max == 0 || max > options {
                        return Err(format!(
                            "`max_items({max})` must be 1 to {options}, the number of its options"
                        ));
                    }
                } else if !(1..=ITEMS_LIMIT).contains(&max) {
                    return Err(format!("`max_items({max})` must be 1 to {ITEMS_LIMIT}"));
                }
            }
            if let (Some(min), Some(max)) = (caps.min_items, caps.max_items)
                && min > max
            {
                return Err(format!("`min_items({min})` is over `max_items({max})`"));
            }
            let mut max = caps.max_items.unwrap_or(default);
            if shape == Shape::MultiSelect {
                max = max.min(options);
            }
            if let Some(declared) = declared.max {
                max = max.min(declared);
            }
            let min = declared.min.max(caps.min_items.unwrap_or(0));
            if min > max {
                return Err(format!(
                    "its item range is empty: at least {min} but at most {max} (the type's `#[schemars(length(..))]` and the caps together)"
                ));
            }
            *min_items = min;
            *max_items = Some(max);
        }
        Node::Map {
            min_entries,
            max_entries,
            declared,
            ..
        } => {
            if caps.min_items.is_some() || caps.max_items.is_some() {
                return Err("`min_items` / `max_items` go on lists; use `min_entries` / `max_entries`".to_owned());
            }
            if let Some(max) = caps.max_entries
                && !(1..=ENTRIES_LIMIT).contains(&max)
            {
                return Err(format!("`max_entries({max})` must be 1 to {ENTRIES_LIMIT}"));
            }
            if let (Some(min), Some(max)) = (caps.min_entries, caps.max_entries)
                && min > max
            {
                return Err(format!("`min_entries({min})` is over `max_entries({max})`"));
            }
            let mut max = caps.max_entries.unwrap_or(ENTRIES_MAX);
            if let Some(declared) = declared.max {
                max = max.min(declared);
            }
            let min = declared.min.max(caps.min_entries.unwrap_or(0));
            if min > max {
                return Err(format!(
                    "its entry range is empty: at least {min} but at most {max} (the type's bounds and the caps together)"
                ));
            }
            *min_entries = min;
            *max_entries = Some(max);
        }
        _ if caps.any() => return Err(format!("`{}` doesn't go on a struct", caps.first_method())),
        _ => {}
    }
    Ok(())
}

// --- validation ------------------------------------------------------------------------------------

/// Every problem with `value` against `constraints`, each at its path (empty: the value itself).
/// Counts and uniqueness are taken on the value as sent, never after deduplication.
pub fn check(constraints: &Constraints, value: &Value) -> Vec<(Vec<PathSegment>, Text)> {
    let mut problems = Vec::new();
    walk(constraints, value, &mut Vec::new(), &mut problems);
    problems.truncate(MAX_PROBLEMS);
    problems
}

/// Whether `values` (items of `item`) holds two equal items, in linear work: one set probe per
/// item, stopping at the first duplicate (the check runs under the row lock, so a
/// list far over its cap costs one pass, and the uniqueness message is the same whichever duplicate
/// comes first).
fn has_duplicate(item: &Node, values: &[Value]) -> bool {
    let mut seen = std::collections::HashSet::with_capacity(values.len());
    values.iter().any(|value| {
        unique_work(1);
        let mut key = String::new();
        canonical(Some(item), value, &mut key);
        !seen.insert(key)
    })
}

/// An exact, unambiguous key for `value` read as `node` (`None` past the shape): equal keys exactly
/// when the leaves are equal. A float leaf (`Node::Number`) is keyed on its `f64` bits with `-0.0`
/// as `0.0`, so `2`, `2.0` and `2.00` are one value; every other number exactly, by its token's
/// integer or float value; object keys in sorted order, whatever order they were sent in.
fn canonical(node: Option<&Node>, value: &Value, out: &mut String) {
    use std::fmt::Write as _;
    match value {
        Value::Null => out.push('n'),
        Value::Bool(flag) => out.push(if *flag { 't' } else { 'f' }),
        Value::Number(number) => {
            let float = number.as_f64().unwrap_or_default();
            if matches!(node, Some(Node::Number { .. })) || number.is_f64() {
                // Adding `0.0` turns `-0.0` into `0.0`; JSON has no NaN.
                let _ = write!(out, "d{:016x}", (float + 0.0).to_bits());
            } else if let Some(unsigned) = number.as_u64() {
                let _ = write!(out, "u{unsigned}");
            } else {
                let _ = write!(out, "i{}", number.as_i64().unwrap_or_default());
            }
        }
        Value::String(text) => {
            out.push('s');
            out.push_str(&Value::String(text.clone()).to_string());
        }
        Value::Array(items) => {
            let item = match node {
                Some(Node::Array { items, .. }) => Some(&items.node),
                _ => None,
            };
            out.push('[');
            for value in items {
                canonical(item, value, out);
                out.push(',');
            }
            out.push(']');
        }
        Value::Object(map) => {
            let mut entries: Vec<_> = map.iter().collect();
            entries.sort_unstable_by(|left, right| left.0.cmp(right.0));
            out.push('{');
            for (name, value) in entries {
                let child = match node {
                    Some(Node::Object { properties }) => properties
                        .iter()
                        .find(|property| &property.name == name)
                        .map(|property| &property.schema.node),
                    Some(Node::Map { values, .. }) => Some(&values.node),
                    _ => None,
                };
                out.push_str(&Value::String(name.clone()).to_string());
                out.push(':');
                canonical(child, value, out);
                out.push(',');
            }
            out.push('}');
        }
    }
}

// The uniqueness check's work (set probes), for the unit test that bounds it.
#[cfg(test)]
thread_local! {
    static UNIQUE_WORK: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}
#[cfg(test)]
fn unique_work(steps: u64) {
    UNIQUE_WORK.with(|work| work.set(work.get() + steps));
}
#[cfg(not(test))]
fn unique_work(_: u64) {}

/// "1 item" / "3 items", for the English descriptions agents read (not keyed).
fn plural(count: u64, one: &str, many: &str) -> String {
    if count == 1 {
        format!("{count} {one}")
    } else {
        format!("{count} {many}")
    }
}

#[allow(clippy::too_many_lines)]
fn walk(
    constraints: &Constraints,
    value: &Value,
    path: &mut Vec<PathSegment>,
    problems: &mut Vec<(Vec<PathSegment>, Text)>,
) {
    if problems.len() >= MAX_PROBLEMS {
        return;
    }
    let mut report = |path: &[PathSegment], message: Text| problems.push((path.to_vec(), message));
    if value.is_null() {
        if !constraints.nullable {
            report(path, msg!("rule.shape.null"));
        }
        return;
    }
    match &constraints.node {
        Node::String {
            min_length,
            max_length,
            format,
            ..
        } => {
            let Some(text) = value.as_str() else {
                return report(path, msg!("rule.shape.text"));
            };
            let length = text.chars().count() as u64;
            if length < u64::from(*min_length) {
                report(
                    path,
                    if *min_length == 1 {
                        msg!("rule.shape.empty")
                    } else {
                        msg!("rule.shape.too_short", count = min_length)
                    },
                );
            }
            if let Some(max) = max_length
                && length > u64::from(*max)
            {
                report(path, msg!("rule.shape.too_long", count = max));
            }
            let bad_format = match format.as_deref() {
                Some("date-time") => text
                    .parse::<jiff::Timestamp>()
                    .is_err()
                    .then(|| msg!("rule.shape.date_time")),
                Some("date") => text
                    .parse::<jiff::civil::Date>()
                    .is_err()
                    .then(|| msg!("rule.shape.date")),
                Some("time") => text
                    .parse::<jiff::civil::Time>()
                    .is_err()
                    .then(|| msg!("rule.shape.time")),
                _ => None,
            };
            if let Some(message) = bad_format {
                report(path, message);
            }
        }
        Node::Enum { options } => {
            if !value
                .as_str()
                .is_some_and(|text| options.iter().any(|option| option.value == text))
            {
                let choices: Vec<String> = options
                    .iter()
                    .map(|option| match &option.label {
                        Some(label) => format!("{} ({label})", option.value),
                        None => option.value.clone(),
                    })
                    .collect();
                report(path, msg!("rule.shape.one_of", choices = choices.join(", ")));
            }
        }
        Node::Integer { min, max } => {
            let whole = value
                .as_i64()
                .map(i128::from)
                .or_else(|| value.as_u64().map(i128::from));
            match whole {
                None if value.is_number() => report(path, msg!("rule.shape.whole_number_written")),
                None => report(path, msg!("rule.shape.whole_number")),
                Some(number) if number < i128::from(*min) => report(path, msg!("rule.shape.too_small", min = min)),
                Some(number) if number > i128::from(*max) => report(path, msg!("rule.shape.too_large", max = max)),
                Some(_) => {}
            }
        }
        Node::Number {
            minimum,
            maximum,
            exclusive_minimum,
            exclusive_maximum,
        } => {
            let Some(number) = value.as_f64().filter(|_| value.is_number()) else {
                return report(path, msg!("rule.shape.number"));
            };
            if let Some(min) = minimum
                && number < *min
            {
                report(path, msg!("rule.shape.too_small", min = min));
            } else if let Some(min) = exclusive_minimum
                && number <= *min
            {
                report(path, msg!("rule.shape.too_small_exclusive", min = min));
            }
            if let Some(max) = maximum
                && number > *max
            {
                report(path, msg!("rule.shape.too_large", max = max));
            } else if let Some(max) = exclusive_maximum
                && number >= *max
            {
                report(path, msg!("rule.shape.too_large_exclusive", max = max));
            }
        }
        Node::Boolean => {
            if !value.is_boolean() {
                report(path, msg!("rule.shape.boolean"));
            }
        }
        Node::Array {
            items,
            min_items,
            max_items,
            unique,
            ..
        } => {
            let Some(values) = value.as_array() else {
                return report(path, msg!("rule.shape.list"));
            };
            let count = values.len() as u64;
            if count < u64::from(*min_items) {
                report(path, msg!("rule.shape.too_few_items", count = min_items));
            }
            if let Some(max) = max_items
                && count > u64::from(*max)
            {
                report(path, msg!("rule.shape.too_many_items", count = max));
            }
            if *unique && has_duplicate(&items.node, values) {
                report(path, msg!("rule.shape.unique_items"));
            }
            for (index, item) in values.iter().enumerate() {
                path.push(PathSegment::Index(u32::try_from(index).unwrap_or(u32::MAX)));
                walk(items, item, path, problems);
                path.pop();
                if problems.len() >= MAX_PROBLEMS {
                    return;
                }
            }
        }
        Node::Object { properties } => {
            let Some(object) = value.as_object() else {
                return report(path, msg!("rule.shape.object"));
            };
            for key in object.keys() {
                if !properties.iter().any(|property| property.name == *key) {
                    report(path, msg!("rule.shape.unknown_field", key = key));
                }
            }
            for property in properties {
                path.push(PathSegment::Key(property.name.clone()));
                match object.get(&property.name) {
                    None | Some(Value::Null) if property.required => {
                        problems.push((path.clone(), msg!("rule.shape.required")));
                    }
                    None => {}
                    Some(inner) => walk(&property.schema, inner, path, problems),
                }
                path.pop();
                if problems.len() >= MAX_PROBLEMS {
                    return;
                }
            }
        }
        Node::Map {
            values,
            min_entries,
            max_entries,
            ..
        } => {
            let Some(object) = value.as_object() else {
                return report(path, msg!("rule.shape.object"));
            };
            let count = object.len() as u64;
            if count < u64::from(*min_entries) {
                report(path, msg!("rule.shape.too_few_entries", count = min_entries));
            }
            if let Some(max) = max_entries
                && count > u64::from(*max)
            {
                report(path, msg!("rule.shape.too_many_entries", count = max));
            }
            for (key, inner) in object {
                path.push(PathSegment::Key(key.clone()));
                if let Some(message) = key_problem(key) {
                    problems.push((path.clone(), message));
                }
                walk(values, inner, path, problems);
                path.pop();
                if problems.len() >= MAX_PROBLEMS {
                    return;
                }
            }
        }
    }
}

/// What is wrong with a key-value key: 1–255 characters, no leading or trailing whitespace.
pub fn key_problem(key: &str) -> Option<Text> {
    if key.is_empty() {
        Some(msg!("rule.shape.key_empty"))
    } else if key.chars().count() > KEY_LENGTH {
        Some(msg!("rule.shape.key_too_long"))
    } else if key.trim() != key {
        Some(msg!("rule.shape.key_spaces"))
    } else {
        None
    }
}

// --- publication -----------------------------------------------------------------------------------

/// The JSON Schema of `constraints`, generated from the model (never copied from `schemars`), so
/// every keyword published is enforced by [`check`].
pub fn publish(constraints: &Constraints) -> Value {
    let mut schema = match &constraints.node {
        Node::String {
            min_length,
            max_length,
            format,
            input,
        } => {
            let mut schema = json!({ "type": "string" });
            if *min_length > 0 {
                schema["minLength"] = (*min_length).into();
            }
            if let Some(max) = max_length {
                schema["maxLength"] = (*max).into();
            }
            if let Some(format) = format {
                schema["format"] = format.clone().into();
            }
            if let Some(input) = input {
                schema["x-admin"] = json!({ "kind": input });
            }
            schema
        }
        Node::Enum { options } => {
            let values: Vec<Value> = options.iter().map(|option| option.value.clone().into()).collect();
            json!({ "type": "string", "enum": values })
        }
        Node::Integer { min, max } => json!({ "type": "integer", "minimum": min, "maximum": max }),
        Node::Number {
            minimum,
            maximum,
            exclusive_minimum,
            exclusive_maximum,
        } => {
            let mut schema = json!({ "type": "number" });
            for (key, bound) in [
                ("minimum", minimum),
                ("maximum", maximum),
                ("exclusiveMinimum", exclusive_minimum),
                ("exclusiveMaximum", exclusive_maximum),
            ] {
                if let Some(bound) = bound {
                    schema[key] = (*bound).into();
                }
            }
            schema
        }
        Node::Boolean => json!({ "type": "boolean" }),
        Node::Array {
            items,
            min_items,
            max_items,
            unique,
            ..
        } => {
            let mut schema = json!({ "type": "array", "items": publish(items) });
            if *unique {
                schema["uniqueItems"] = true.into();
            }
            if *min_items > 0 {
                schema["minItems"] = (*min_items).into();
            }
            if let Some(max) = max_items {
                schema["maxItems"] = (*max).into();
            }
            schema
        }
        Node::Object { properties } => {
            let mut published = Map::new();
            let mut required = Vec::new();
            for property in properties {
                published.insert(property.name.clone(), publish(&property.schema));
                if property.required {
                    required.push(Value::String(property.name.clone()));
                }
            }
            json!({
                "type": "object",
                "properties": published,
                "required": required,
                "additionalProperties": false,
            })
        }
        Node::Map {
            values,
            min_entries,
            max_entries,
            ..
        } => {
            let mut schema = json!({ "type": "object", "additionalProperties": publish(values) });
            if *min_entries > 0 {
                schema["minProperties"] = (*min_entries).into();
            }
            if let Some(max) = max_entries {
                schema["maxProperties"] = (*max).into();
            }
            schema
        }
    };
    if constraints.nullable {
        schema = profile::make_nullable(schema);
    }
    // The titled `oneOf` comes last, from the effective (nullable) `enum`, so both accept the
    // same set.
    if let Node::Enum { options } = &constraints.node
        && profile::has_annotations(options)
        && let Some(Value::Array(values)) = schema.get("enum").cloned()
    {
        schema["oneOf"] = profile::titled_one_of(&values, options);
    }
    if let Some(title) = &constraints.title {
        schema["title"] = title.clone().into();
    }
    if let Some(description) = &constraints.description {
        schema["description"] = description.clone().into();
    }
    if let Some(default) = &constraints.default {
        schema["default"] = default.clone();
    }
    schema
}

/// The description sentences of a column's caps ("Up to 20 items.", "Each item is unique.", ..).
pub fn sentences(constraints: &Constraints) -> Vec<String> {
    let mut sentences = Vec::new();
    match &constraints.node {
        Node::Array {
            min_items,
            max_items,
            unique,
            ..
        } => {
            if *min_items > 0 {
                sentences.push(format!("At least {}.", plural((*min_items).into(), "item", "items")));
            }
            if let Some(max) = max_items {
                sentences.push(format!("Up to {}.", plural((*max).into(), "item", "items")));
            }
            if *unique {
                sentences.push("Each item is unique.".to_owned());
            }
        }
        Node::Map {
            min_entries,
            max_entries,
            ..
        } => {
            if *min_entries > 0 {
                sentences.push(format!(
                    "At least {}.",
                    plural((*min_entries).into(), "entry", "entries")
                ));
            }
            if let Some(max) = max_entries {
                sentences.push(format!("Up to {}.", plural((*max).into(), "entry", "entries")));
            }
            sentences.push("Keys are 1–255 characters, with no spaces at either end.".to_owned());
        }
        _ => {}
    }
    sentences
}

#[cfg(test)]
mod tests;
