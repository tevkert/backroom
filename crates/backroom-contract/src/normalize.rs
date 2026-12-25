//! The passes that turn schemars' output into the checked-in bundle.
//!
//! 1. **`$ref` siblings.** `json-schema-to-typescript` ignores a `$ref`'s siblings, so a tagged
//!    variant (`{"$ref": "ValueCard", "properties": {"kind": ..}}`) would lose its tag. A `$ref`
//!    whose siblings are only annotations becomes a bare `$ref`; any other `$ref` with siblings
//!    becomes `{"allOf": [{"$ref": ..}], ..siblings}`, which validates the same.
//!
//! A schema these passes write with object keywords (`required`, `unevaluatedProperties`, ..) says
//! `"type": "object"`, which the SPA's strict Ajv wants on the same schema.
//! 2. **Close.** Every object schema rejects keys it doesn't name, at the outermost point of each
//!    composition, because `unevaluatedProperties` sees into `allOf` / `anyOf` / `oneOf` and
//!    `$ref`, but never out of them. See [`close`].
//! 3. **`tsType`.** `Num`'s `$def` names the client's parsed number type for the TypeScript
//!    generator. `Num`'s own `JsonSchema` impl stays as it is.

use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

/// Annotation keywords: a `$ref` next to only these needs no `allOf`.
const ANNOTATIONS: &[&str] = &[
    "description",
    "title",
    "default",
    "examples",
    "deprecated",
    "readOnly",
    "writeOnly",
    "$comment",
];

/// Keywords that apply only to objects.
const OBJECT_KEYWORDS: &[&str] = &[
    "properties",
    "required",
    "additionalProperties",
    "unevaluatedProperties",
    "dependentRequired",
];

/// The in-place applicators: `unevaluatedProperties` on a parent sees their members' keys.
const APPLICATORS: &[&str] = &["allOf", "anyOf", "oneOf"];

const DEFS_PREFIX: &str = "#/$defs/";

/// Runs every pass on a bundle, in order. Returns the extended `$def` names (see [`close`]).
pub fn normalize(bundle: &mut Value) -> BTreeSet<String> {
    if let Some(defs) = bundle.get_mut("$defs") {
        refs(defs);
    }
    let extended = close(bundle);
    if let Some(num) = bundle.pointer_mut("/$defs/Num").and_then(Value::as_object_mut) {
        num.insert("tsType".to_owned(), Value::from("ClientNum"));
    }
    extended
}

/// Pass 1: rewrites every `$ref` that has non-annotation siblings to an `allOf`, and drops
/// annotation-only siblings.
pub fn refs(node: &mut Value) {
    match node {
        Value::Array(items) => items.iter_mut().for_each(refs),
        Value::Object(map) => {
            map.values_mut().for_each(refs);
            let Some(reference) = map.get("$ref").cloned() else {
                return;
            };
            if map.len() == 1 {
                return;
            }
            if map
                .keys()
                .all(|key| key == "$ref" || ANNOTATIONS.contains(&key.as_str()))
            {
                *map = Map::from_iter([("$ref".to_owned(), reference)]);
                return;
            }
            let mut rewritten = Map::new();
            if !map.contains_key("type") && OBJECT_KEYWORDS.iter().any(|keyword| map.contains_key(*keyword)) {
                rewritten.insert("type".to_owned(), Value::from("object"));
            }
            rewritten.insert("allOf".to_owned(), json!([{ "$ref": reference }]));
            for (key, value) in std::mem::take(map) {
                if key != "$ref" {
                    rewritten.insert(key, value);
                }
            }
            *map = rewritten;
        }
        _ => {}
    }
}

/// Pass 2: closes object schemas.
///
/// A schema with `properties` and neither `additionalProperties` nor `unevaluatedProperties` gets
/// `unevaluatedProperties: false`, except:
/// - a direct `allOf` / `anyOf` / `oneOf` member of a schema with `properties` (a flattened enum
///   or struct): its parent is closed and sees the member's keys;
/// - the root of an *extended* `$def`, one that some schema reaches through a `$ref` among the
///   direct applicator members of a schema with `properties` (a tagged variant, or a flattened
///   struct): the extending schema is closed instead, since closing the `$def` itself would
///   reject the keys the extending schema adds.
///
/// So that an extended `$def` is still closed where it is used on its own, a bare `$ref` to it
/// anywhere else becomes `{"type": "object", "allOf": [{"$ref": ..}], "unevaluatedProperties":
/// false}`.
///
/// A schema that already sets `additionalProperties` (an open map, or a shape left open on
/// purpose) is left alone.
///
/// Returns the extended `$def` names.
pub fn close(bundle: &mut Value) -> BTreeSet<String> {
    let mut extended = BTreeSet::new();
    if let Some(defs) = bundle.get("$defs") {
        scan(defs, &mut extended);
    }
    if let Some(Value::Object(defs)) = bundle.get_mut("$defs") {
        for (name, def) in defs.iter_mut() {
            visit(def, extended.contains(name), &extended);
        }
    }
    extended
}

fn def_name(reference: &Value) -> Option<&str> {
    reference.as_str()?.strip_prefix(DEFS_PREFIX)
}

/// Collects the `$def`s that a schema with `properties` extends: through a `$ref` next to
/// `properties` (before pass 1), or a `$ref` member of one of its applicators (after it).
fn scan(node: &Value, extended: &mut BTreeSet<String>) {
    match node {
        Value::Array(items) => items.iter().for_each(|item| scan(item, extended)),
        Value::Object(map) => {
            if map.contains_key("properties") {
                if let Some(name) = map.get("$ref").and_then(def_name) {
                    extended.insert(name.to_owned());
                }
                for applicator in APPLICATORS {
                    for member in map.get(*applicator).and_then(Value::as_array).into_iter().flatten() {
                        if let Some(name) = member.get("$ref").and_then(def_name) {
                            extended.insert(name.to_owned());
                        }
                    }
                }
            }
            map.values().for_each(|value| scan(value, extended));
        }
        _ => {}
    }
}

/// Closes `node` unless `open_root`, then walks its subschemas. `open_root` is set for a direct
/// applicator member of a schema with `properties`, and for an extended `$def`'s root.
fn visit(node: &mut Value, open_root: bool, extended: &BTreeSet<String>) {
    match node {
        Value::Array(items) => items.iter_mut().for_each(|item| visit(item, false, extended)),
        Value::Object(map) => {
            if !open_root && let Some(name) = map.get("$ref").and_then(def_name) {
                if extended.contains(name) && map.len() == 1 {
                    let reference = map.remove("$ref").expect("checked above");
                    map.insert("type".to_owned(), Value::from("object"));
                    map.insert("allOf".to_owned(), json!([{ "$ref": reference }]));
                    map.insert("unevaluatedProperties".to_owned(), Value::Bool(false));
                }
                return;
            }
            let has_properties = map.contains_key("properties");
            if has_properties
                && !open_root
                && !map.contains_key("additionalProperties")
                && !map.contains_key("unevaluatedProperties")
            {
                map.insert("unevaluatedProperties".to_owned(), Value::Bool(false));
            }
            for (key, value) in map.iter_mut() {
                if APPLICATORS.contains(&key.as_str()) {
                    for member in value.as_array_mut().into_iter().flatten() {
                        visit(member, has_properties, extended);
                    }
                } else if key == "properties" || key == "$defs" || key == "patternProperties" {
                    for child in value.as_object_mut().into_iter().flat_map(|map| map.values_mut()) {
                        visit(child, false, extended);
                    }
                } else if key == "const" || key == "enum" || key == "default" || key == "examples" {
                    // Values, not schemas.
                } else {
                    visit(value, false, extended);
                }
            }
        }
        _ => {}
    }
}
