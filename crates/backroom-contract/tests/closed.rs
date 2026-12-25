//! Shapes the kernel always writes the same way are closed: each accepts what the server sends and
//! refuses a wrong key, a missing key or a value outside its set.

use backroom_contract::bundle;
use serde_json::{Value, json};

/// Whether `value` matches the schema at `pointer` (a `$def`, or a place inside one).
fn accepts(pointer: &str, value: &Value) -> bool {
    let mut schema = bundle();
    let map = schema.as_object_mut().expect("the bundle is an object");
    map.remove("x-routes");
    map.remove("x-errors");
    map.insert("$ref".to_owned(), Value::from(format!("#{pointer}")));
    let validator = jsonschema::draft202012::new(&schema).expect("the bundle compiles");
    validator.is_valid(value)
}

fn check(pointer: &str, good: &[Value], bad: &[Value]) {
    for value in good {
        assert!(accepts(pointer, value), "{pointer} refuses {value}");
    }
    for value in bad {
        assert!(!accepts(pointer, value), "{pointer} accepts {value}");
    }
}

#[test]
fn a_relation_affordance_is_closed() {
    let rule = json!({ "by": ["admin"], "ttl_seconds": 3600 });
    check(
        "/$defs/RelationAffordance",
        &[
            json!({ "can_edit": false, "can_attach": true, "can_detach": true, "approval": null }),
            json!({ "can_edit": true, "can_attach": true, "can_detach": true, "approval": rule,
                    "selected": [1, "b"], "selected_truncated": false }),
        ],
        &[
            json!({ "can_edit": false, "can_attach": true, "approval": null }),
            json!({ "can_edit": false, "can_attach": true, "can_detach": true, "approval": null, "extra": 1 }),
            json!({ "can_edit": false, "can_attach": true, "can_detach": true,
                    "approval": { "by": [], "ttl_seconds": 1, "for": "detach" } }),
            json!({ "can_edit": true, "can_attach": true, "can_detach": true, "approval": null, "selected": [true] }),
        ],
    );
}

#[test]
fn a_view_as_panel_is_closed() {
    check(
        "/$defs/ViewAsPanel",
        &[json!({ "panel": "ops", "name": "Ops", "url": "/ops", "minutes": 30 })],
        &[
            json!({ "panel": "ops", "name": "Ops", "url": "/ops", "minutes": "30" }),
            json!({ "panel": "ops", "name": "Ops", "url": "/ops" }),
            json!({ "panel": "ops", "name": "Ops", "url": "/ops", "minutes": 30, "ttl": 1 }),
        ],
    );
}

#[test]
fn a_resource_dry_runs_changes_are_a_field_or_a_relation() {
    check(
        "/$defs/ResourceDryChange",
        &[
            json!({ "field": "title", "after": "New" }),
            json!({ "field": "title", "before": "Old", "after": "New" }),
            json!({ "field": "tags", "add": [1, "b"], "remove": null }),
            json!({ "field": "tags", "add": [1.5], "remove": [-2] }),
        ],
        &[
            json!({ "field": "title" }),
            json!({ "field": "title", "after": "New", "add": [1] }),
            json!({ "field": "tags", "add": [1] }),
            json!({ "field": "tags", "add": [{ "id": 1 }], "remove": [] }),
        ],
    );
}

#[test]
fn a_target_query_is_closed() {
    check(
        "/$defs/TargetQuery",
        &[
            json!({}),
            json!({ "q": "lamp", "filters": { "status": { "eq": "draft" } }, "view": "recent", "inputs": { "near": "x" } }),
        ],
        &[
            json!({ "q": null }),
            json!({ "query": "lamp" }),
            json!({ "filters": [] }),
        ],
    );
}

#[test]
fn an_approvals_reason_key_is_a_message() {
    check(
        "/$defs/ApprovalView/properties/decision_reason_i18n",
        &[json!(null), json!({ "key": "refusal.generic", "params": {} })],
        &[json!("refusal.generic"), json!({ "key": "refusal.generic" })],
    );
}

#[test]
fn small_sets_are_enums() {
    check(
        "/$defs/ViewEntry/properties/badge",
        &[json!(null), json!("info")],
        &[json!("loud")],
    );
    check(
        "/$defs/GovernanceTile",
        &[json!("waiting"), json!("active_tokens")],
        &[json!("tokens")],
    );
    check(
        "/$defs/ApprovalReceiptStatus",
        &[json!("pending_approval"), json!("executed")],
        &[json!("pending"), json!("queued")],
    );
    check(
        "/$defs/RunReceiptStatus",
        &[json!("queued"), json!("succeeded")],
        &[json!("running"), json!("pending_approval")],
    );
}

#[test]
fn a_layout_panel_is_closed() {
    let panel = |extra: Value| {
        let mut panel = json!({ "name": "Pricing", "tab": "catalog", "columns": 2, "aside": false,
                                "collapsed": false, "description": null });
        if let (Some(panel), Value::Object(extra)) = (panel.as_object_mut(), extra) {
            panel.extend(extra);
        }
        panel
    };
    let place = json!({ "key": "row-1", "stack": 0, "weight": 3 });
    check(
        "/$defs/FormPanel",
        &[
            panel(json!({})),
            panel(json!({ "name": "restock", "group": true })),
            panel(json!({ "row": place })),
            panel(json!({ "name": "restock", "group": true, "row": { "key": "prices", "stack": 2, "weight": 1 } })),
        ],
        &[
            panel(json!({ "group": false })),
            panel(json!({ "row": null })),
            panel(json!({ "row": { "key": "row-1", "stack": 3, "weight": 1 } })),
            panel(json!({ "row": { "key": "row-1", "stack": 0, "weight": 0 } })),
            panel(json!({ "row": { "key": "row-1", "stack": 0, "weight": 4 } })),
            panel(json!({ "row": { "key": "row-1", "stack": 0 } })),
            panel(json!({ "row": { "key": "row-1", "stack": 0, "weight": 1, "extra": 1 } })),
            panel(json!({ "extra": 1 })),
        ],
    );
}

#[test]
fn a_screens_descriptor_is_closed() {
    check(
        "/$defs/ResourceScreens",
        &[
            json!({}),
            json!({
                "index": { "tag": "ext-board", "label": "Board", "fields": ["title"] },
                "detail": { "tag": "ext-review" },
                "create": { "tag": "ext-compose", "fields": ["title"] },
                "edit": { "tag": "ext-compose", "label": "Compose", "fields": ["title", "status"] },
            }),
        ],
        &[
            json!({ "list": { "tag": "ext-board", "fields": [] } }),
            json!({ "index": { "tag": "ext-board" } }),
            json!({ "index": { "tag": "ext-board", "fields": [], "optional": [] } }),
            json!({ "index": null }),
            json!({ "detail": { "tag": "ext-review", "fields": [] } }),
            json!({ "detail": { "tag": "ext-review", "label": null } }),
            json!({ "create": { "tag": "ext-compose" } }),
            json!({ "edit": { "fields": ["title"] } }),
        ],
    );
}

#[test]
fn discriminator_inventory() {
    fn inventory(node: &Value, path: &str) {
        match node {
            Value::Object(map) => {
                for (key, value) in map {
                    if matches!(key.as_str(), "enum" | "const") {
                        println!("{path}/{key} {value}");
                    }
                    if matches!(key.as_str(), "anyOf" | "oneOf") {
                        println!("{path}/{key} {} alternatives", value.as_array().unwrap().len());
                    }
                    inventory(value, &format!("{path}/{key}"));
                }
            }
            Value::Array(values) => {
                for (i, value) in values.iter().enumerate() {
                    inventory(value, &format!("{path}/{i}"));
                }
            }
            _ => {}
        }
    }
    let schema = bundle();
    let defs = &schema["$defs"];
    inventory(defs, "#/$defs");
    for (name, tag, expected) in [
        ("Condition", "op", "eq ne in gt gte lt lte contains is_null and or"),
        ("AdminRule", "rule", "unique unique_within url pattern"),
        ("BoardItem", "kind", "governance widget metric"),
        ("PageSection", "kind", "board actions record"),
        (
            "FieldKind",
            "",
            "string text integer float bool enum timestamp date uuid decimal time date_time password raw_json relation many tags multi_select key_value struct repeater file inline_related",
        ),
        ("RelatedKind", "", "has_many latest morph many through"),
        ("RelationKind", "", "belongs_to many"),
        (
            "ServerValue",
            "",
            "default_with slug_from set_on_create set_on_save default_actor_key stamp_actor_on_create stamp_actor_on_save",
        ),
        ("AggregateOp", "", "count sum"),
        ("ManyMode", "", "field tab"),
        (
            "FilterOperator",
            "",
            "eq ne gt gte lt lte in contains null has has_none within",
        ),
        ("OptionPurpose", "", "display create set attach"),
        ("GovernanceTile", "", "waiting agent_actions refused active_tokens"),
        ("BoardFilterKind", "", "dates select"),
        ("TotalsMode", "", "exact up_to off"),
        ("ActionPlacement", "", "bulk row detail index"),
        ("ActionTarget", "", "records single standalone"),
        ("ActorKind", "", "human agent service"),
        ("AccessMode", "", "read_only standard full"),
        ("Surface", "", "web api mcp cli system app"),
        ("Paging", "", "cursor"),
        (
            "ApprovalStatus",
            "",
            "pending executing executed approved rejected expired stale failed withdrawn",
        ),
        (
            "ApprovalReceiptStatus",
            "",
            "pending_approval executing executed approved rejected expired stale failed withdrawn",
        ),
        ("AuditOutcome", "", "ok denied error pending_approval expired queued"),
        ("RunReceiptStatus", "", "queued succeeded failed cancelled denied stale"),
        (
            "RunStatus",
            "",
            "queued running succeeded failed cancelled denied stale",
        ),
        ("WholeRow", "", "full"),
    ] {
        let def = &defs[name];
        let choices = def["oneOf"]
            .as_array()
            .or_else(|| def["anyOf"].as_array())
            .unwrap_or_else(|| panic!("{name}"));
        let mut actual: Vec<_> = choices
            .iter()
            .map(|arm| {
                let arm = arm["$ref"]
                    .as_str()
                    .map_or(arm, |r| schema.pointer(r.strip_prefix('#').unwrap()).unwrap());
                let code = if tag.is_empty() { arm } else { &arm["properties"][tag] };
                code["const"].as_str().unwrap_or_else(|| panic!("{name}: {code}"))
            })
            .collect();
        let mut expected = expected.split_whitespace().collect::<Vec<_>>();
        actual.sort_unstable();
        expected.sort_unstable();
        assert_eq!(actual, expected, "{name}");
    }
    let choices = defs["Span"]["anyOf"].as_array().unwrap();
    assert_eq!(choices.len(), 2);
    assert_eq!(choices[0]["type"], "integer");
    assert_eq!(choices[0]["minimum"], 0);
    assert_eq!(choices[0]["maximum"], 255);
    assert_eq!(choices[1]["$ref"], "#/$defs/WholeRow");
}

#[test]
fn optional_hints_are_omitted_and_field_keywords_remain_open() {
    check("/$defs/AdminHints/properties/sortable", &[json!(true)], &[json!(null)]);
    let schema = bundle();
    let field = &schema["$defs"]["FieldSchema"];
    assert_eq!(field["required"], json!(["title", "x-admin"]));
    assert_ne!(field["additionalProperties"], false);
    assert_ne!(field["unevaluatedProperties"], false);
}
