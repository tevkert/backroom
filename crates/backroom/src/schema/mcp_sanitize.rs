//! Prepares a schema for an MCP `Tool.input_schema`: (1) inlines `$defs` / `$ref` (depth-guarded),
//! (2) normalizes `Option<T>` / `Option<Enum>` to `type: [T, "null"]` (appending `null` to
//! `enum`), and (3) recursively strips `x-admin*` hints and `$schema`.

use serde_json::{Map, Value};

use super::profile::{
    ProfileError, has_annotations, is_null_schema, make_nullable, resolve, string_options, titled_one_of,
};

const MAX_DEPTH: usize = 32;

/// An MCP-safe copy of `schema`, as the JSON object MCP tools carry.
///
/// # Errors
///
/// Fails on unknown or recursive `$ref`s and on a root that isn't an object.
pub fn sanitize_for_mcp(schema: &Value) -> Result<Map<String, Value>, ProfileError> {
    let empty = Map::new();
    let defs = schema.get("$defs").and_then(Value::as_object).unwrap_or(&empty);
    match sanitize(schema, defs, 0)? {
        Value::Object(object) => Ok(object),
        _ => Err(ProfileError {
            path: String::new(),
            message: "MCP input schemas must be objects".into(),
        }),
    }
}

fn sanitize(value: &Value, defs: &Map<String, Value>, depth: usize) -> Result<Value, ProfileError> {
    if depth > MAX_DEPTH {
        return Err(ProfileError {
            path: String::new(),
            message: "schema nesting is too deep (recursive `$ref`?)".into(),
        });
    }
    match value {
        Value::Array(items) => items
            .iter()
            .map(|item| sanitize(item, defs, depth + 1))
            .collect::<Result<Vec<_>, _>>()
            .map(Value::Array),
        Value::Object(object) if object.get("$ref").is_some_and(Value::is_string) => {
            sanitize(&resolve(value, defs, "", 0)?, defs, depth + 1)
        }
        Value::Object(object) => {
            let mut out = Map::new();
            for (key, value) in object {
                if key.starts_with("x-admin") || key == "$schema" || key == "$defs" {
                    continue;
                }
                out.insert(key.clone(), sanitize(value, defs, depth + 1)?);
            }
            Ok(collapse_optional(fold_string_union(out)))
        }
        leaf => Ok(leaf.clone()),
    }
}

fn union_key(object: &Map<String, Value>) -> Option<&'static str> {
    ["anyOf", "oneOf"].into_iter().find(|key| object.contains_key(*key))
}

/// `oneOf` of string `const`s / `enum`s (documented unit enums) → `type: string` + `enum`, keeping
/// a titled `oneOf` (labels and descriptions) beside it. An `enum` that already has its `oneOf`
/// (the effective titled enum of a field) stays as it is.
fn fold_string_union(mut object: Map<String, Value>) -> Map<String, Value> {
    let Some(key) = union_key(&object) else {
        return object;
    };
    if object.contains_key("enum") {
        return object;
    }
    let Some(options) = object
        .get(key)
        .and_then(Value::as_array)
        .and_then(|variants| string_options(variants, key == "oneOf"))
    else {
        return object;
    };
    let values: Vec<Value> = options
        .iter()
        .map(|option| Value::String(option.value.clone()))
        .collect();
    object.remove(key);
    object.insert("type".into(), "string".into());
    if has_annotations(&options) {
        object.insert("oneOf".into(), titled_one_of(&values, &options));
    }
    object.insert("enum".into(), Value::Array(values));
    object
}

/// `anyOf: [X, {type: null}]` → `X` with `type: [T, "null"]` (and `null` appended to `enum`).
/// The union is kept as-is unless `X` has a single `type` that can absorb the `null`.
fn collapse_optional(mut object: Map<String, Value>) -> Value {
    let Some(key) = union_key(&object) else {
        return Value::Object(object);
    };
    let Some(Value::Array(variants)) = object.get(key) else {
        return Value::Object(object);
    };
    let (nulls, others): (Vec<&Value>, Vec<&Value>) = variants.iter().partition(|variant| is_null_schema(variant));
    let ([_], [Value::Object(inner)]) = (nulls.as_slice(), others.as_slice()) else {
        return Value::Object(object);
    };
    if !inner.get("type").is_some_and(Value::is_string) {
        return Value::Object(object);
    }
    let Value::Object(mut merged) = make_nullable(Value::Object(inner.clone())) else {
        return Value::Object(object);
    };
    object.remove(key);
    for (key, value) in object {
        merged.entry(key).or_insert(value);
    }
    Value::Object(merged)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn inlines_refs_normalizes_optional_enums_and_strips_hints() {
        let raw = json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "type": "object",
            "properties": {
                "mode": { "anyOf": [{ "$ref": "#/$defs/Mode" }, { "type": "null" }], "description": "How" },
                "meta": { "type": "object", "x-admin": { "raw_json": true } },
                "ids": { "type": "array", "items": { "$ref": "#/$defs/Mode" } }
            },
            "x-admin-order": ["mode"],
            "$defs": { "Mode": { "type": "string", "enum": ["fast", "slow"] } }
        });
        let clean = Value::Object(sanitize_for_mcp(&raw).unwrap());
        assert_eq!(
            clean,
            json!({
                "type": "object",
                "properties": {
                    "mode": { "type": ["string", "null"], "enum": ["fast", "slow", null], "description": "How" },
                    "meta": { "type": "object" },
                    "ids": { "type": "array", "items": { "type": "string", "enum": ["fast", "slow"] } }
                }
            })
        );
    }

    #[test]
    fn documented_optional_enums_stay_nullable() {
        let raw = json!({
            "type": "object",
            "properties": { "mode": { "anyOf": [{ "$ref": "#/$defs/Mode" }, { "type": "null" }] } },
            "$defs": { "Mode": { "oneOf": [
                { "type": "string", "enum": ["slow"] },
                { "type": "string", "const": "fast", "description": "Quickly." }
            ] } }
        });
        let clean = sanitize_for_mcp(&raw).unwrap();
        let mode = &clean["properties"]["mode"];
        assert_eq!(mode["type"], json!(["string", "null"]), "{mode}");
        assert_eq!(mode["enum"], json!(["slow", "fast", null]));
    }

    #[test]
    fn edge_shapes_survive_sanitizing() {
        let single = json!({
            "type": "object",
            "properties": { "only": { "anyOf": [{ "$ref": "#/$defs/Only" }, { "type": "null" }] } },
            "$defs": { "Only": { "type": "string", "const": "only" } }
        });
        let clean = sanitize_for_mcp(&single).unwrap();
        assert_eq!(clean["properties"]["only"]["enum"], json!(["only", null]));
        assert!(clean["properties"]["only"].get("const").is_none());

        let literal = json!({ "type": "object", "properties": { "$ref": { "type": "string" } } });
        assert_eq!(
            sanitize_for_mcp(&literal).unwrap()["properties"]["$ref"]["type"],
            "string"
        );

        let overlapping = json!({ "oneOf": [{ "enum": ["fast", "slow"] }, { "const": "fast" }] });
        let clean = sanitize_for_mcp(&json!({ "type": "object", "properties": { "speed": overlapping } })).unwrap();
        assert!(clean["properties"]["speed"].get("oneOf").is_some(), "{clean:?}");
    }

    #[test]
    fn recursive_refs_are_rejected() {
        let raw = json!({
            "type": "object",
            "properties": { "node": { "$ref": "#/$defs/Node" } },
            "$defs": { "Node": { "type": "object", "properties": { "next": { "$ref": "#/$defs/Node" } } } }
        });
        assert!(sanitize_for_mcp(&raw).is_err());
    }
}
