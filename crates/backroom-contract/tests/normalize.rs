//! The normalizer's passes, on fixture types shaped like the contract's hard cases: a tagged union
//! of structs, a flattened externally tagged enum, bare uses of a struct that a tagged union
//! extends, a recursive tree and an open map.

#![allow(dead_code)]

use std::collections::BTreeMap;

use backroom_contract::normalize;
use schemars::JsonSchema;
use schemars::generate::SchemaSettings;
use serde_json::{Value, json};

/// A struct that a tagged union extends with its tag.
#[derive(JsonSchema)]
struct Card {
    value: u32,
    #[serde(skip_serializing_if = "backroom_contract::omitted")]
    label: String,
}

#[derive(JsonSchema)]
struct Note {
    text: String,
}

/// An internally tagged union of structs.
#[derive(JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Shape {
    Card(Card),
    Note(Note),
}

/// Bare uses of `Card`.
#[derive(JsonSchema)]
struct Stat {
    card: Card,
    spare: Option<Card>,
}

#[derive(JsonSchema)]
struct Problem {
    code: String,
}

/// An externally tagged enum, flattened into `Item`.
#[derive(JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Outcome {
    Data(Shape),
    Error(Problem),
}

#[derive(JsonSchema)]
struct Node {
    label: String,
    children: Vec<Node>,
}

#[derive(JsonSchema)]
struct Item {
    id: String,
    #[serde(flatten)]
    outcome: Outcome,
    tree: Node,
    /// Open on purpose.
    extra: BTreeMap<String, Value>,
    /// A `$ref` with only an annotation beside it.
    stat: Stat,
}

#[derive(JsonSchema)]
struct Root {
    item: Item,
    shape: Shape,
}

fn fixture() -> (Value, std::collections::BTreeSet<String>) {
    let mut generator = SchemaSettings::draft2020_12().for_serialize().into_generator();
    let _ = generator.subschema_for::<Root>();
    let mut bundle = json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$ref": "#/$defs/Root",
        "$defs": Value::Object(generator.take_definitions(true)),
    });
    let extended = normalize::normalize(&mut bundle);
    (bundle, extended)
}

fn validator(bundle: &Value) -> jsonschema::Validator {
    jsonschema::draft202012::options()
        .should_validate_formats(true)
        .build(bundle)
        .expect("the bundle compiles")
}

fn good() -> Value {
    json!({
        "item": {
            "id": "a",
            "data": { "kind": "card", "value": 3 },
            "tree": { "label": "a", "children": [{ "label": "b", "children": [] }] },
            "extra": { "anything": [1, { "x": null }] },
            "stat": { "card": { "value": 1, "label": "one" }, "spare": null },
        },
        "shape": { "kind": "note", "text": "hi" },
    })
}

fn with(pointer: &str, key: &str, value: Value) -> Value {
    let mut changed = good();
    changed.pointer_mut(pointer).expect("pointer")[key] = value;
    changed
}

#[test]
fn a_valid_instance_passes() {
    let (bundle, _) = fixture();
    let validator = validator(&bundle);
    let errors: Vec<String> = validator.iter_errors(&good()).map(|error| error.to_string()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    assert!(validator.is_valid(&with("/item/stat", "spare", json!({ "value": 2 }))));
}

#[test]
fn every_object_rejects_unknown_keys() {
    let (bundle, _) = fixture();
    let validator = validator(&bundle);
    for (case, instance) in [
        ("top level", with("", "nope", json!(1))),
        ("a struct with a flattened enum", with("/item", "nope", json!(1))),
        (
            "both branches of the flattened enum",
            with("/item", "error", json!({ "code": "x" })),
        ),
        ("a tagged variant", with("/item/data", "nope", json!(1))),
        ("another variant's key", with("/shape", "value", json!(1))),
        (
            "a bare use of an extended struct",
            with("/item/stat/card", "nope", json!(1)),
        ),
        (
            "an optional bare use",
            with("/item/stat", "spare", json!({ "value": 2, "nope": 1 })),
        ),
        ("a recursive child", with("/item/tree/children/0", "nope", json!(1))),
    ] {
        assert!(!validator.is_valid(&instance), "{case}: an unknown key passed");
    }
}

#[test]
fn an_open_map_stays_open() {
    let (bundle, _) = fixture();
    assert_eq!(
        bundle["$defs"]["Item"]["properties"]["extra"]["additionalProperties"],
        json!(true)
    );
    assert!(validator(&bundle).is_valid(&with("/item/extra", "more", json!({ "deep": [1] }))));
}

#[test]
fn a_tagged_variant_keeps_its_tag_beside_its_ref() {
    let (bundle, extended) = fixture();
    let variants = bundle["$defs"]["Shape"]["oneOf"].as_array().expect("oneOf");
    let card = variants
        .iter()
        .find(|variant| variant["properties"]["kind"]["const"] == "card")
        .expect("the card variant");
    assert_eq!(
        card["allOf"],
        json!([{ "$ref": "#/$defs/Card" }]),
        "pass 1 moves the $ref into allOf"
    );
    assert!(card.get("$ref").is_none());
    assert_eq!(
        card["unevaluatedProperties"],
        json!(false),
        "the extending site is closed"
    );
    assert!(extended.contains("Card"));
    assert!(
        bundle["$defs"]["Card"].get("unevaluatedProperties").is_none(),
        "an extended $def's own root stays open"
    );
    assert_eq!(
        bundle["$defs"]["Stat"]["properties"]["card"],
        json!({ "type": "object", "allOf": [{ "$ref": "#/$defs/Card" }], "unevaluatedProperties": false }),
        "a bare use of an extended $def is closed where it is used"
    );
}

/// The object keywords, which a strict validator (the SPA's Ajv) takes only on a schema that says
/// it is an object.
const OBJECT_KEYWORDS: &[&str] = &[
    "properties",
    "required",
    "additionalProperties",
    "unevaluatedProperties",
    "dependentRequired",
];

/// Every schema in `node` that uses an object keyword without saying `type: object`, by pointer.
fn untyped_objects(node: &Value, at: &str, found: &mut Vec<String>) {
    match node {
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                untyped_objects(item, &format!("{at}/{index}"), found);
            }
        }
        Value::Object(map) => {
            let typed = match map.get("type") {
                Some(Value::String(kind)) => kind == "object",
                Some(Value::Array(kinds)) => kinds.iter().any(|kind| kind == "object"),
                _ => false,
            };
            if !typed && OBJECT_KEYWORDS.iter().any(|keyword| map.contains_key(*keyword)) {
                found.push(at.to_owned());
            }
            for (key, value) in map {
                // `properties` and `$defs` hold schemas by name; `const` and friends hold values.
                if ["const", "enum", "default", "examples"].contains(&key.as_str()) {
                    continue;
                }
                if key == "properties" || key == "$defs" || key == "dependentRequired" {
                    for (name, child) in value.as_object().into_iter().flatten() {
                        if key != "dependentRequired" {
                            untyped_objects(child, &format!("{at}/{key}/{name}"), found);
                        }
                    }
                } else {
                    untyped_objects(value, &format!("{at}/{key}"), found);
                }
            }
        }
        _ => {}
    }
}

#[test]
fn every_schema_with_object_keywords_says_it_is_an_object() {
    let (fixture, _) = fixture();
    let real = backroom_contract::bundle();
    for (name, bundle) in [("fixture", fixture), ("bundle", real)] {
        let mut found = Vec::new();
        untyped_objects(&bundle["$defs"], "#/$defs", &mut found);
        assert!(
            found.is_empty(),
            "{name}: object keywords without `type: object` at {found:#?}"
        );
    }
}

/// A `$ref` with a `required` sibling (pinning one branch of a flattened enum).
#[derive(JsonSchema)]
struct Pinned {
    #[schemars(extend("required" = ["value"]))]
    card: Card,
}

#[test]
fn a_ref_with_object_siblings_says_it_is_an_object() {
    let mut generator = SchemaSettings::draft2020_12().for_serialize().into_generator();
    let _ = generator.subschema_for::<Pinned>();
    let mut bundle = json!({ "$defs": generator.take_definitions(true) });
    normalize::normalize(&mut bundle);
    let card = &bundle["$defs"]["Pinned"]["properties"]["card"];
    assert_eq!(card["type"], "object", "{card}");
    assert_eq!(card["allOf"], json!([{ "$ref": "#/$defs/Card" }]));
    assert_eq!(card["required"], json!(["value"]));
}

#[test]
fn a_flattened_enums_branches_stay_open_and_its_parent_closes() {
    let (bundle, _) = fixture();
    let item = &bundle["$defs"]["Item"];
    assert_eq!(item["unevaluatedProperties"], json!(false));
    for branch in item["oneOf"].as_array().expect("the flattened enum's oneOf") {
        assert!(branch.get("unevaluatedProperties").is_none(), "{branch}");
    }
}

#[test]
fn annotation_only_ref_siblings_are_dropped() {
    let mut node = json!({ "$ref": "#/$defs/Stat", "description": "d", "default": null });
    normalize::refs(&mut node);
    assert_eq!(node, json!({ "$ref": "#/$defs/Stat" }));
    let mut node = json!({ "$ref": "#/$defs/Stat", "description": "d", "required": ["a"] });
    normalize::refs(&mut node);
    assert_eq!(
        node,
        json!({ "type": "object", "allOf": [{ "$ref": "#/$defs/Stat" }], "description": "d", "required": ["a"] })
    );
}

#[test]
fn a_ref_among_an_applicators_members_beside_properties_is_extended() {
    let mut bundle = json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$ref": "#/$defs/Wide",
        "$defs": {
            "Base": { "type": "object", "properties": { "a": { "type": "integer" } }, "required": ["a"] },
            "Wide": {
                "type": "object",
                "properties": { "b": { "type": "integer" } },
                "allOf": [{ "$ref": "#/$defs/Base" }],
            },
            "Holder": { "type": "object", "properties": { "base": { "$ref": "#/$defs/Base" } } },
        },
    });
    let extended = normalize::close(&mut bundle);
    assert!(extended.contains("Base"));
    assert!(bundle["$defs"]["Base"].get("unevaluatedProperties").is_none());
    let validator = validator(&bundle);
    assert!(validator.is_valid(&json!({ "a": 1, "b": 2 })));
    assert!(!validator.is_valid(&json!({ "a": 1, "b": 2, "c": 3 })));
    assert_eq!(
        bundle["$defs"]["Holder"]["properties"]["base"]["unevaluatedProperties"],
        json!(false)
    );
}

#[test]
fn a_schema_that_sets_additional_properties_is_left_alone() {
    let mut bundle = json!({ "$defs": {
        "Closed": { "type": "object", "properties": { "a": {} }, "additionalProperties": false },
        "Open": { "type": "object", "properties": { "a": {} }, "additionalProperties": true },
    }});
    normalize::close(&mut bundle);
    assert!(bundle["$defs"]["Closed"].get("unevaluatedProperties").is_none());
    assert!(bundle["$defs"]["Open"].get("unevaluatedProperties").is_none());
}

#[test]
fn num_names_the_clients_number_type() {
    let mut bundle = json!({ "$defs": { "Num": { "anyOf": [{ "type": "number" }, { "type": "string" }] } } });
    normalize::normalize(&mut bundle);
    assert_eq!(bundle["$defs"]["Num"]["tsType"], json!("ClientNum"));
}

/// The validator the harnesses use checks timestamps, without jsonschema's default features.
#[test]
fn formats_are_checked() {
    let schema =
        json!({ "$schema": "https://json-schema.org/draft/2020-12/schema", "type": "string", "format": "date-time" });
    let validator = validator(&schema);
    assert!(validator.is_valid(&json!("2026-12-09T10:00:00Z")));
    assert!(!validator.is_valid(&json!("2026-12-09 10:00")));
}
