//! `classify` per shape and per refusal, `check` per constraint, exact integer and
//! float bounds, whole-number tokens only (fixtures written as wire tokens), the caps'
//! intersection, the map key rules, and publication ⊆ enforcement.

use std::collections::{BTreeMap, HashMap};

use schemars::JsonSchema;
use serde_json::{Value, json};

use super::*;
use crate::schema::profile::raw_schema;

#[derive(JsonSchema)]
#[serde(rename_all = "snake_case")]
#[allow(dead_code)]
enum Channel {
    #[schemars(title = "Web shop")]
    Web,
    Marketplace,
    Wholesale,
}

#[derive(JsonSchema)]
#[serde(rename_all = "snake_case")]
#[allow(dead_code)]
enum Color {
    Red,
    Blue,
}

#[derive(JsonSchema)]
#[allow(dead_code)]
struct Variant {
    /// The variant's stock-keeping unit.
    #[schemars(length(min = 1, max = 64))]
    sku: String,
    color: Color,
    price_cents: Option<u32>,
    #[serde(default)]
    in_stock: bool,
}

#[derive(JsonSchema)]
#[allow(dead_code)]
struct Seo {
    #[schemars(length(max = 70))]
    title: Option<String>,
    description: Option<crate::action::LongText>,
    #[serde(default)]
    keywords: Vec<String>,
    #[serde(default)]
    channels: Vec<Channel>,
    #[serde(default)]
    noindex: bool,
}

#[derive(JsonSchema)]
#[serde(untagged)]
#[allow(dead_code)]
enum Untagged {
    Text(String),
    Number(i32),
}

#[derive(JsonSchema)]
#[allow(dead_code)]
struct Nested {
    inner: Seo,
}

#[derive(JsonSchema)]
#[allow(dead_code)]
struct Patterned {
    #[schemars(regex(pattern = r"^[a-z]+$"))]
    code: String,
}

#[derive(JsonSchema)]
#[allow(dead_code)]
struct Unbounded {
    count: i64,
}

#[derive(JsonSchema)]
#[allow(dead_code)]
struct Ranged {
    #[schemars(range(min = -5, max = 9_007_199_254_740_991_i64))]
    count: i64,
    #[schemars(range(min = 0.5, max = 2.5))]
    ratio: f64,
}

#[derive(JsonSchema)]
#[allow(dead_code)]
struct Point {
    id: i32,
    x: f64,
}

#[derive(JsonSchema)]
#[allow(dead_code)]
struct Tree {
    children: Vec<Tree>,
}

#[derive(JsonSchema)]
#[schemars(extend("x-unknown" = true))]
#[allow(dead_code)]
struct Extended {
    name: String,
}

fn shape_of<T: JsonSchema + ?Sized>() -> Result<Constraints, String> {
    classify(&raw_schema::<T>())
}

fn finished<T: JsonSchema + ?Sized>(caps: &Caps) -> Constraints {
    let mut shape = shape_of::<T>().expect("a shape");
    finish(&mut shape, caps).expect("caps fit");
    shape
}

/// Parses wire text, so a token reaches serde as sent (`1.0` stays a float).
fn wire(text: &str) -> Value {
    serde_json::from_str(text).expect("wire JSON")
}

fn messages(shape: &Constraints, value: &Value) -> Vec<(Value, String)> {
    check(shape, value)
        .into_iter()
        .map(|(path, message)| (serde_json::to_value(path).unwrap(), message.into()))
        .collect()
}

#[test]
fn the_five_shapes_classify() {
    assert_eq!(shape_of::<Vec<String>>().unwrap().shape(), Some(Shape::Tags));
    assert_eq!(shape_of::<Vec<i32>>().unwrap().shape(), Some(Shape::Tags));
    let multi = shape_of::<Vec<Channel>>().unwrap();
    assert_eq!(multi.shape(), Some(Shape::MultiSelect));
    // `schemars` lists the untitled variants first.
    assert_eq!(
        multi
            .options()
            .iter()
            .map(|option| option.value.as_str())
            .collect::<Vec<_>>(),
        ["marketplace", "wholesale", "web"]
    );
    assert_eq!(multi.options()[2].label.as_deref(), Some("Web shop"));
    assert_eq!(
        shape_of::<BTreeMap<String, String>>().unwrap().shape(),
        Some(Shape::KeyValue)
    );
    assert_eq!(
        shape_of::<HashMap<String, i32>>().unwrap().shape(),
        Some(Shape::KeyValue)
    );
    assert_eq!(
        shape_of::<HashMap<String, f64>>().unwrap().shape(),
        Some(Shape::KeyValue)
    );
    assert_eq!(shape_of::<Seo>().unwrap().shape(), Some(Shape::Struct));
    assert_eq!(shape_of::<Vec<Variant>>().unwrap().shape(), Some(Shape::Repeater));

    let Node::Object { properties } = shape_of::<Seo>().unwrap().node else {
        panic!("a struct");
    };
    let names: Vec<&str> = properties.iter().map(|property| property.name.as_str()).collect();
    assert_eq!(names, ["title", "description", "keywords", "channels", "noindex"]);
    let description = &properties[1].schema;
    assert!(description.nullable);
    assert!(matches!(&description.node, Node::String { input: Some(input), .. } if input == "text"));
    // A nested tags leaf gets the tags rules.
    assert!(matches!(
        &properties[2].schema.node,
        Node::Array {
            max_items: Some(100),
            unique: true,
            ..
        }
    ));
}

#[test]
fn shapes_outside_the_profile_stay_raw_json_with_a_reason() {
    let reason = |result: Result<Constraints, String>| result.expect_err("raw JSON");
    assert!(reason(shape_of::<bool>()).contains("isn't a list, a map or a struct"));
    assert!(reason(shape_of::<Color>()).contains("isn't a list, a map or a struct"));
    assert!(reason(shape_of::<Untagged>()).contains("untagged union"));
    assert!(reason(shape_of::<Vec<Untagged>>()).contains("`$[]` is an untagged union"));
    assert!(reason(shape_of::<Nested>()).contains("`$.inner` is an object inside an object"));
    assert!(reason(shape_of::<Patterned>()).contains("`$.code` has a regex `pattern`"));
    assert!(reason(shape_of::<Extended>()).contains("`x-unknown`"));
    assert!(reason(shape_of::<Unbounded>()).contains("`$.count` is an integer that can go past ±2^53"));
    assert!(reason(shape_of::<Vec<u64>>()).contains("±2^53"));
    assert!(reason(shape_of::<HashMap<String, i64>>()).contains("`$[key]` is an integer that can go past ±2^53"));
    assert!(reason(shape_of::<Tree>()).contains("`$.children[]` is recursive"));
    assert!(reason(shape_of::<Vec<Vec<String>>>()).contains("list inside a list"));
    assert!(reason(shape_of::<HashMap<String, Seo>>()).contains("`$[key]`"));
    assert!(reason(shape_of::<Vec<bool>>()).contains("list of something other than"));
    assert!(reason(shape_of::<Option<Vec<String>>>()).contains("may be `null` inside the column"));
    assert_eq!(
        reason_for("variants", "`$[].meta` is an untagged union"),
        "`variants[].meta` is an untagged union"
    );
}

#[test]
fn integer_leaves_take_their_type_s_range() {
    let Node::Object { properties } = shape_of::<Variant>().unwrap().node else {
        panic!("an object");
    };
    assert!(matches!(
        properties[2].schema.node,
        Node::Integer {
            min: 0,
            max: 4_294_967_295
        }
    ));
    let Node::Object { properties } = shape_of::<Ranged>().unwrap().node else {
        panic!("an object");
    };
    assert!(matches!(
        properties[0].schema.node,
        Node::Integer {
            min: -5,
            max: 9_007_199_254_740_991
        }
    ));
}

#[test]
fn integer_leaves_take_whole_number_tokens_only_and_compare_exactly() {
    let shape = finished::<Vec<Ranged>>(&Caps::default());
    let item = |text: &str| wire(&format!(r#"[{{"count": {text}, "ratio": 1.0}}]"#));
    for float in ["1.0", "3e0", "1.0000000000000001", "3.5"] {
        assert_eq!(
            messages(&shape, &item(float)),
            [(
                json!([0, "count"]),
                "Must be a whole number, written without a decimal point.".to_owned()
            )],
            "{float}"
        );
    }
    assert!(messages(&shape, &item("3")).is_empty());
    // 2^53 − 1 is the maximum; 2^53 and 2^53 + 1 are past it, compared without `f64`.
    assert!(messages(&shape, &item("9007199254740991")).is_empty());
    assert_eq!(
        messages(&shape, &item("9007199254740992")),
        [(json!([0, "count"]), "Too large: at most 9007199254740991.".to_owned())]
    );
    assert_eq!(
        messages(&shape, &item("9007199254740993")),
        [(json!([0, "count"]), "Too large: at most 9007199254740991.".to_owned())]
    );
    assert_eq!(
        messages(&shape, &item("-6")),
        [(json!([0, "count"]), "Too small: at least -5.".to_owned())]
    );
    assert!(messages(&shape, &item("-5")).is_empty());
    // A `u32` leaf at its 32-bit limits.
    let variants = finished::<Vec<Variant>>(&Caps::default());
    let priced = |price: &str| wire(&format!(r#"[{{"sku": "a", "color": "red", "price_cents": {price}}}]"#));
    assert!(messages(&variants, &priced("4294967295")).is_empty());
    assert!(messages(&variants, &priced("0")).is_empty());
    assert_eq!(
        messages(&variants, &priced("4294967296")),
        [(json!([0, "price_cents"]), "Too large: at most 4294967295.".to_owned())]
    );
    assert_eq!(
        messages(&variants, &priced("-1")),
        [(json!([0, "price_cents"]), "Too small: at least 0.".to_owned())]
    );
    assert!(messages(&variants, &priced("null")).is_empty());
}

#[test]
fn float_leaves_compare_as_f64() {
    let shape = finished::<Vec<Ranged>>(&Caps::default());
    let ratio = |text: &str| wire(&format!(r#"[{{"count": 1, "ratio": {text}}}]"#));
    assert!(messages(&shape, &ratio("0.5")).is_empty());
    assert!(messages(&shape, &ratio("2.5")).is_empty());
    assert!(messages(&shape, &ratio("2")).is_empty());
    assert_eq!(
        messages(&shape, &ratio("0.49")),
        [(json!([0, "ratio"]), "Too small: at least 0.5.".to_owned())]
    );
    assert_eq!(
        messages(&shape, &ratio("2.51")),
        [(json!([0, "ratio"]), "Too large: at most 2.5.".to_owned())]
    );
}

#[test]
fn repeater_problems_are_reported_by_path() {
    let shape = finished::<Vec<Variant>>(&Caps::default());
    let value = json!([
        { "sku": "a" },
        { "sku": "b", "color": "red", "extra": 1 },
        { "sku": "c", "color": "blue" },
        { "sku": "x".repeat(65), "color": "red" },
    ]);
    assert_eq!(
        messages(&shape, &value),
        [
            (json!([0, "color"]), "This field is required.".to_owned()),
            (json!([1]), "Unknown field: extra.".to_owned()),
            (json!([3, "sku"]), "Too long: at most 64 characters.".to_owned()),
        ]
    );
    assert_eq!(
        messages(&shape, &json!([{ "sku": "", "color": "green", "in_stock": "yes" }])),
        [
            (json!([0, "sku"]), "This field can't be empty.".to_owned()),
            (json!([0, "color"]), "Must be one of: red, blue.".to_owned()),
            (json!([0, "in_stock"]), "Must be true or false.".to_owned()),
        ]
    );
    assert_eq!(
        messages(&shape, &json!({})),
        [(json!([]), "Must be a list.".to_owned())]
    );
}

#[test]
fn tags_count_and_uniqueness_are_taken_as_sent() {
    let shape = finished::<Vec<String>>(&Caps::default());
    let copies = Value::Array(vec![json!("same"); 101]);
    assert_eq!(
        messages(&shape, &copies),
        [
            (json!([]), "Too many items: at most 100.".to_owned()),
            (json!([]), "Each item must be unique.".to_owned()),
        ]
    );
    assert_eq!(
        messages(&shape, &json!(["", "x".repeat(256)])),
        [
            (json!([0]), "This field can't be empty.".to_owned()),
            (json!([1]), "Too long: at most 255 characters.".to_owned()),
        ]
    );
    assert!(messages(&shape, &json!([])).is_empty());
}

/// Uniqueness is checked in linear work, under the row lock too. A list 100×
/// over its cap of distinct items gets the cap message only; one duplicate adds the uniqueness
/// message; and the work stays within one probe per item.
#[test]
fn uniqueness_is_checked_in_linear_work() {
    let shape = finished::<Vec<String>>(&Caps::default());
    let distinct: Vec<Value> = (0..10_000).map(|n| json!(format!("tag {n}"))).collect();
    UNIQUE_WORK.with(|work| work.set(0));
    assert_eq!(
        messages(&shape, &Value::Array(distinct.clone())),
        [(json!([]), "Too many items: at most 100.".to_owned())]
    );
    let work = UNIQUE_WORK.with(std::cell::Cell::get);
    assert!(work <= 10_000, "{work} probes for 10,000 items");
    let mut duplicated = distinct;
    duplicated.push(json!("tag 5000"));
    assert_eq!(
        messages(&shape, &Value::Array(duplicated)),
        [
            (json!([]), "Too many items: at most 100.".to_owned()),
            (json!([]), "Each item must be unique.".to_owned()),
        ]
    );
    // Leaves are keyed as the kernel compares them: a float leaf as `f64` (`2` is `2.0`, `-0.0` is
    // `0.0`), whatever the object's key order.
    let points = finished::<std::collections::BTreeSet<Point>>(&Caps::default());
    let unique = [(json!([]), "Each item must be unique.".to_owned())];
    assert_eq!(
        messages(&points, &wire(r#"[{"x": 2, "id": 1}, {"id": 1, "x": 2.0}]"#)),
        unique
    );
    assert_eq!(
        messages(&points, &wire(r#"[{"x": 0.0, "id": 1}, {"x": -0.0, "id": 1}]"#)),
        unique
    );
    assert!(messages(&points, &wire(r#"[{"x": 1.5, "id": 1}, {"x": 2.5, "id": 1}]"#)).is_empty());
    assert!(messages(&points, &wire(r#"[{"x": 1, "id": 1}, {"x": 1, "id": 2}]"#)).is_empty());
}

#[test]
fn caps_intersect_the_declared_bounds() {
    #[derive(JsonSchema)]
    #[allow(dead_code)]
    struct Limited(#[schemars(length(min = 2, max = 30))] Vec<String>);

    let shape = finished::<Limited>(&Caps::default());
    assert!(matches!(
        shape.node,
        Node::Array {
            min_items: 2,
            max_items: Some(30),
            ..
        }
    ));
    let capped = finished::<Limited>(&Caps {
        max_items: Some(10),
        min_items: Some(1),
        ..Caps::default()
    });
    assert!(matches!(
        capped.node,
        Node::Array {
            min_items: 2,
            max_items: Some(10),
            ..
        }
    ));
    let wide = finished::<Limited>(&Caps {
        max_items: Some(400),
        ..Caps::default()
    });
    assert!(matches!(
        wide.node,
        Node::Array {
            max_items: Some(30),
            ..
        }
    ));
    // Idempotent: a second `finish` recomputes from the declared bounds.
    let mut again = capped.clone();
    finish(&mut again, &Caps::default()).unwrap();
    assert!(matches!(
        again.node,
        Node::Array {
            min_items: 2,
            max_items: Some(30),
            ..
        }
    ));

    let mut empty = shape_of::<Limited>().unwrap();
    let error = finish(
        &mut empty,
        &Caps {
            max_items: Some(1),
            ..Caps::default()
        },
    )
    .unwrap_err();
    assert!(error.contains("range is empty"), "{error}");
    for (caps, expected) in [
        (
            Caps {
                max_items: Some(0),
                ..Caps::default()
            },
            "1 to 500",
        ),
        (
            Caps {
                max_items: Some(501),
                ..Caps::default()
            },
            "1 to 500",
        ),
        (
            Caps {
                min_items: Some(5),
                max_items: Some(4),
                ..Caps::default()
            },
            "is over",
        ),
        (
            Caps {
                max_entries: Some(5),
                ..Caps::default()
            },
            "key-value",
        ),
    ] {
        let mut tags = shape_of::<Vec<String>>().unwrap();
        let error = finish(&mut tags, &caps).unwrap_err();
        assert!(error.contains(expected), "{caps:?}: {error}");
    }
    let mut multi = shape_of::<Vec<Channel>>().unwrap();
    finish(&mut multi, &Caps::default()).unwrap();
    assert!(matches!(multi.node, Node::Array { max_items: Some(3), .. }));
    let error = finish(
        &mut multi,
        &Caps {
            max_items: Some(4),
            ..Caps::default()
        },
    )
    .unwrap_err();
    assert!(error.contains("1 to 3"), "{error}");
    let mut map = shape_of::<BTreeMap<String, String>>().unwrap();
    finish(&mut map, &Caps::default()).unwrap();
    assert!(matches!(
        map.node,
        Node::Map {
            max_entries: Some(50),
            ..
        }
    ));
    for max in [0, 201] {
        let error = finish(
            &mut map,
            &Caps {
                max_entries: Some(max),
                ..Caps::default()
            },
        )
        .unwrap_err();
        assert!(error.contains("1 to 200"), "{error}");
    }
    let mut seo = shape_of::<Seo>().unwrap();
    assert!(
        finish(
            &mut seo,
            &Caps {
                max_items: Some(3),
                ..Caps::default()
            }
        )
        .is_err()
    );
}

#[test]
fn map_keys_and_counts() {
    let shape = finished::<BTreeMap<String, String>>(&Caps {
        min_entries: Some(1),
        max_entries: Some(2),
        ..Caps::default()
    });
    assert_eq!(
        messages(&shape, &json!({})),
        [(json!([]), "Too few entries: at least 1 entry.".to_owned())]
    );
    assert_eq!(
        messages(&shape, &json!({ "a": "1", "b": "2", "c": "3" })),
        [(json!([]), "Too many entries: at most 2.".to_owned())]
    );
    assert_eq!(
        messages(&shape, &json!({ " a": "1", "a.b": 2 })),
        [
            (json!([" a"]), "Keys can't start or end with spaces.".to_owned()),
            (json!(["a.b"]), "Must be text.".to_owned()),
        ]
    );
    assert_eq!(
        messages(&shape, &json!({ "": "1" })),
        [(json!([""]), "Keys can't be empty.".to_owned())]
    );
    let long = "k".repeat(256);
    assert_eq!(
        messages(&shape, &json!({ long.clone(): "1" })),
        [(json!([long]), "Keys are at most 255 characters.".to_owned())]
    );
}

/// Publication ⊆ enforcement: each keyword published for these shapes has a value just past it
/// that `check` refuses, and the value at it passes.
#[test]
fn every_published_keyword_is_enforced() {
    let variants = finished::<Vec<Variant>>(&Caps {
        min_items: Some(1),
        max_items: Some(2),
        ..Caps::default()
    });
    let published = publish(&variants);
    assert_eq!(published["minItems"], 1);
    assert_eq!(published["maxItems"], 2);
    assert_eq!(published["items"]["additionalProperties"], false);
    assert_eq!(published["items"]["required"], json!(["sku", "color"]));
    assert_eq!(published["items"]["properties"]["sku"]["maxLength"], 64);
    assert_eq!(
        published["items"]["properties"]["price_cents"]["maximum"],
        4_294_967_295_u64
    );
    let good = json!({ "sku": "a", "color": "red" });
    assert!(check(&variants, &json!([good])).is_empty());
    assert!(!check(&variants, &json!([])).is_empty());
    assert!(!check(&variants, &json!([good, good, good])).is_empty());

    let tags = finished::<Vec<String>>(&Caps::default());
    let published = publish(&tags);
    assert_eq!(
        published,
        json!({
            "type": "array",
            "items": { "type": "string", "minLength": 1, "maxLength": 255 },
            "uniqueItems": true,
            "maxItems": 100,
        })
    );
    let multi = finished::<Vec<Channel>>(&Caps::default());
    let published = publish(&multi);
    assert_eq!(published["items"]["enum"], json!(["marketplace", "wholesale", "web"]));
    assert_eq!(
        published["items"]["oneOf"][2],
        json!({ "const": "web", "title": "Web shop" })
    );
    assert_eq!(published["maxItems"], 3);
    assert!(!check(&multi, &json!(["web", "web"])).is_empty());
    assert!(!check(&multi, &json!(["Web"])).is_empty());

    let map = finished::<HashMap<String, i32>>(&Caps::default());
    assert_eq!(
        publish(&map),
        json!({
            "type": "object",
            "additionalProperties": { "type": "integer", "minimum": -2_147_483_648_i64, "maximum": 2_147_483_647 },
            "maxProperties": 50,
        })
    );
    assert!(!check(&map, &json!({ "a": 2_147_483_648_i64 })).is_empty());
    assert!(check(&map, &json!({ "a": 2_147_483_647 })).is_empty());
    assert_eq!(
        sentences(&map),
        [
            "Up to 50 entries.",
            "Keys are 1–255 characters, with no spaces at either end."
        ]
    );
    assert_eq!(sentences(&tags), ["Up to 100 items.", "Each item is unique."]);
}
