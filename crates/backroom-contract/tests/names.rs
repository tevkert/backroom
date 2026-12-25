//! The bundle's names hold together: every name the route table uses is a `$def`, and every `$def`
//! is reachable from the table (or is a value no route answers by itself: the bootstrap, and the
//! import runs' results, which a run's open `result.data` holds and tests check by name).

use std::collections::BTreeSet;

use backroom_contract::{Expect, Mount, Routes, bundle};
use serde_json::Value;

const NOT_A_REPLY: &[&str] = &[
    // One event of the assistant's stream.
    "AssistantEvent",
    "Bootstrap",
    "ExplainReport",
    "ImportReport",
    "ImportSummary",
    "SurfacesReport",
];

fn names_in(value: &Value, into: &mut BTreeSet<String>) {
    match value {
        Value::String(name) if name != "*" && name != backroom_contract::UNCHECKED => {
            into.insert(name.clone());
        }
        Value::Array(names) => names.iter().for_each(|name| names_in(name, into)),
        _ => {}
    }
}

fn refs_in(value: &Value, into: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            if let Some(name) = map
                .get("$ref")
                .and_then(Value::as_str)
                .and_then(|r| r.strip_prefix("#/$defs/"))
            {
                into.push(name.to_owned());
            }
            map.values().for_each(|value| refs_in(value, into));
        }
        Value::Array(items) => items.iter().for_each(|item| refs_in(item, into)),
        _ => {}
    }
}

#[test]
fn every_name_exists_and_every_def_is_reached() {
    let bundle = bundle();
    let defs = bundle["$defs"].as_object().expect("$defs");
    let mut named = BTreeSet::new();
    for route in bundle["x-routes"].as_array().expect("x-routes") {
        for key in ["replies", "session"] {
            for value in route[key].as_object().into_iter().flat_map(|map| map.values()) {
                names_in(value, &mut named);
            }
        }
    }
    for value in bundle["x-errors"].as_object().expect("x-errors").values() {
        names_in(value, &mut named);
    }
    let missing: Vec<&String> = named.iter().filter(|name| !defs.contains_key(*name)).collect();
    assert!(missing.is_empty(), "x-routes names $defs that don't exist: {missing:?}");

    let mut reached: BTreeSet<String> = named.clone();
    let mut queue: Vec<String> = named
        .into_iter()
        .chain(NOT_A_REPLY.iter().map(|name| (*name).to_owned()))
        .collect();
    while let Some(name) = queue.pop() {
        let mut found = Vec::new();
        if let Some(def) = defs.get(&name) {
            refs_in(def, &mut found);
        }
        for next in found {
            if reached.insert(next.clone()) {
                queue.push(next);
            }
        }
    }
    let unreached: Vec<&String> = defs
        .keys()
        .filter(|name| !reached.contains(*name) && !NOT_A_REPLY.contains(&name.as_str()))
        .collect();
    assert!(unreached.is_empty(), "$defs no route reaches: {unreached:?}");
}

#[test]
fn every_entry_is_parsed_and_resolves_its_errors() {
    let bundle = bundle();
    let routes = Routes::from_bundle(&bundle).expect("the table parses");
    assert_eq!(
        routes.entries().len(),
        bundle["x-routes"].as_array().map_or(0, Vec::len)
    );
    let mut seen = BTreeSet::new();
    for entry in routes.entries() {
        assert!(seen.insert(entry.label()), "{} is listed twice", entry.label());
        for mount in [Mount::Session, Mount::Bearer] {
            if !entry.mount.allows(mount) {
                continue;
            }
            let conflict = routes.expect(entry, 409, mount).expect("a reply value");
            match (mount, conflict) {
                (Mount::Session, Some(Expect::Defs(names))) => assert!(
                    names
                        .iter()
                        .any(|name| name == backroom_contract::routes::IDENTITY_CHANGED),
                    "{}: the session's 409 doesn't allow identity_changed",
                    entry.label()
                ),
                (Mount::Bearer, Some(Expect::Defs(names))) => assert!(
                    !names
                        .iter()
                        .any(|name| name == backroom_contract::routes::IDENTITY_CHANGED),
                    "{}: identity_changed on the bearer mount",
                    entry.label()
                ),
                (_, other) => panic!("{} answers 409 with {other:?}", entry.label()),
            }
            assert!(routes.expect(entry, 500, mount).expect("a reply value").is_some());
            assert!(routes.expect(entry, 403, mount).expect("a reply value").is_some());
        }
    }
}

/// Every place the bundle leaves open, by JSON pointer: an object that takes any key, a `$def`
/// that others extend (each use closes it), and a value of any JSON type. The build notes explain
/// each one, so a new one must be added here and there.
const OPEN: &[&str] = &[
    // Objects that take any key.
    "/$defs/ActionEntry/properties/input_schema",
    // An action prefill's values follow that action's own input schema, sent in `/schema`.
    "/$defs/ActionPrefill/properties/data",
    "/$defs/AdminHints/properties/create_schema",
    "/$defs/AdminHints/properties/update_schema",
    "/$defs/DiffPreview/properties/targets/items",
    "/$defs/Draft/properties/data",
    "/$defs/Draft/properties/labels/additionalProperties",
    "/$defs/ErrorBody/properties/params",
    "/$defs/ErrorDetail/properties/params",
    "/$defs/FieldSchema",
    "/$defs/IdentityChangedDetail/properties/params",
    // An inline field's rows are child records projected for the viewer, like a record's `data`,
    // and their labels are keyed by field like a record's.
    "/$defs/InlineRows/properties/labels/additionalProperties",
    "/$defs/InlineRows/properties/rows/items",
    "/$defs/ListReply/properties/data/items",
    "/$defs/ListReply/properties/labels/additionalProperties",
    "/$defs/MessageRef/properties/params",
    "/$defs/NamedFilter/properties/input_schema",
    "/$defs/OAuthBadRequestDetail/properties/params",
    "/$defs/PathProblem/properties/params",
    "/$defs/PivotColumn/properties/schema",
    "/$defs/RecordReply/properties/data",
    "/$defs/RecordReply/properties/labels/additionalProperties",
    "/$defs/RecordSection/properties/update_schema",
    // A dry run's relation titles are keyed by field and key like a record's labels; an inline
    // change's are the child's.
    "/$defs/ResourceDryRun/properties/labels/additionalProperties",
    "/$defs/ResourceInlineChange/properties/labels/additionalProperties",
    "/$defs/RelatedPage/properties/data/items",
    "/$defs/RelatedPage/properties/labels/additionalProperties",
    "/$defs/RelatedPage/properties/pivot/additionalProperties",
    "/$defs/SectionReply/properties/data",
    "/$defs/SectionReply/properties/labels/additionalProperties",
    "/$defs/SectionWritten/properties/data",
    "/$defs/SectionWritten/properties/labels/additionalProperties",
    "/$defs/TargetQuery/properties/filters",
    "/$defs/TargetQuery/properties/inputs",
    "/$defs/WrittenRecord/properties/data",
    "/$defs/WrittenRecord/properties/labels/additionalProperties",
    // Extended `$def`s, closed where they are used.
    "/$defs/ChartData",
    "/$defs/ItemResult",
    "/$defs/KeyValueData",
    "/$defs/ProgressCard",
    "/$defs/StatsData",
    "/$defs/TableData",
    "/$defs/ValueCard",
    // Values of any JSON type.
    // A column value, whose type is the field's own schema.
    "/$defs/TransitionEdge/properties/from/items",
    "/$defs/TransitionEdge/properties/to",
    "/$defs/ApprovalView/properties/input",
    "/$defs/ApprovalView/properties/result",
    "/$defs/AuditLog/properties/after",
    "/$defs/AuditLog/properties/before",
    "/$defs/CellKind/oneOf/4/properties/tones/items/prefixItems/0",
    "/$defs/Display/oneOf/3/properties/tones/items/prefixItems/0",
    "/$defs/Completed/properties/result",
    "/$defs/DiffPreview/properties/input",
    "/$defs/Draft/properties/title",
    "/$defs/FieldChange/properties/after",
    "/$defs/FieldChange/properties/before",
    // An import sample's values are the field's own, of its type.
    "/$defs/ImportFieldChange/properties/after",
    "/$defs/ImportFieldChange/properties/before",
    "/$defs/KeyValueEntry/properties/value",
    "/$defs/ListReply/properties/trashed/items",
    "/$defs/Offered/properties/value",
    "/$defs/PlannedKey/properties/id",
    "/$defs/PlannedKey/properties/title",
    "/$defs/PreviewChange/properties/id",
    "/$defs/PreviewFieldChange/properties/after",
    "/$defs/PreviewFieldChange/properties/before",
    "/$defs/RelatedPage/properties/trashed/items",
    "/$defs/RelationPreviewKey/properties/id",
    "/$defs/RelationPreviewKey/properties/title",
    "/$defs/RelationOption/properties/label",
    "/$defs/RelationOption/properties/value",
    "/$defs/ResourceFieldChange/properties/after",
    "/$defs/ResourceFieldChange/properties/before",
    "/$defs/RunError/properties/params",
    "/$defs/RunView/properties/result",
    "/$defs/SearchHit/properties/id",
    "/$defs/SearchHit/properties/subtitle",
    "/$defs/SearchHit/properties/title",
    "/$defs/TableData/properties/rows/items/items",
    "/$defs/TableData/properties/totals/items",
];

/// Keywords that describe a value without constraining it.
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

/// A schema that accepts any JSON value.
fn accepts_anything(schema: &Value) -> bool {
    match schema {
        Value::Bool(true) => true,
        Value::Object(map) => map.keys().all(|key| ANNOTATIONS.contains(&key.as_str())),
        _ => false,
    }
}

fn open_in(value: &Value, pointer: &str, into: &mut BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            if map.get("additionalProperties") == Some(&Value::Bool(true)) {
                into.insert(pointer.to_owned());
            }
            for (key, child) in map {
                let at = format!("{pointer}/{key}");
                match key.as_str() {
                    "properties" | "patternProperties" => {
                        for (name, property) in child.as_object().into_iter().flatten() {
                            if accepts_anything(property) {
                                into.insert(format!("{at}/{name}"));
                            }
                        }
                    }
                    // `additionalProperties: true` is an object that takes any key, listed above.
                    "items" if accepts_anything(child) => {
                        into.insert(at.clone());
                    }
                    // A tuple's members, and a union's or an intersection's.
                    "prefixItems" | "anyOf" | "oneOf" | "allOf" => {
                        for (index, member) in child.as_array().into_iter().flatten().enumerate() {
                            if accepts_anything(member) {
                                into.insert(format!("{at}/{index}"));
                            }
                        }
                    }
                    "additionalProperties" if child.is_object() && accepts_anything(child) => {
                        into.insert(at.clone());
                    }
                    _ => {}
                }
                open_in(child, &at, into);
            }
        }
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                open_in(item, &format!("{pointer}/{index}"), into);
            }
        }
        _ => {}
    }
}

#[test]
fn the_open_places_are_the_listed_ones() {
    let bundle = bundle();
    let defs = bundle["$defs"].as_object().expect("$defs");
    let mut open = BTreeSet::new();
    for (name, def) in defs {
        let pointer = format!("/$defs/{name}");
        let closed = ["unevaluatedProperties", "additionalProperties"]
            .iter()
            .any(|key| def.get(*key) == Some(&Value::Bool(false)));
        if def.get("properties").is_some() && !closed {
            open.insert(pointer.clone());
        }
        open_in(def, &pointer, &mut open);
    }
    println!("{} open places:", open.len());
    for pointer in &open {
        println!("  {pointer}");
    }
    let listed: BTreeSet<String> = OPEN.iter().map(|pointer| (*pointer).to_owned()).collect();
    let unlisted: Vec<&String> = open.difference(&listed).collect();
    let gone: Vec<&String> = listed.difference(&open).collect();
    assert!(
        unlisted.is_empty() && gone.is_empty(),
        "open but not listed: {unlisted:?}; listed but closed: {gone:?}"
    );
}
