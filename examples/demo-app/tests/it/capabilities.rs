//! The moderator agent's capabilities survive the move from a hand-written `Resource` to a
//! resource file, except for the differences listed in `allowed_differences`.

use backroom::inspect::{inspect, parse_actor};
use laravel::testing::prelude::*;
use serde_json::Value;

const SNAPSHOT: &str = "tests/snapshots/moderator_articles.json";

/// Removes what the port intentionally changes: the `maxLength` that `rules![max_length(200)]`
/// publishes on `title` and `slug`, and the inferred filters and sorts on `published_at` and
/// `author_id`. Typed `filters` replace `articles_list`'s free-form `filter` (checked in
/// [`typed_filters`]), and `author_id` is a relation once users have a resource. Later come the
/// optional `expected_version` on `articles_update` and the (empty) `related` lists, then the
/// metrics and the admin-only `import_feed` action.
/// The record lifecycle's additions, checked, then removed.
fn m13_additions(mut report: Value) -> Value {
    // Built-in operations (the moderator gets no trash), declared hooks, soft deletes,
    // duplicate, server values, and the stamped `last_edited_by` field.
    assert_eq!(report["operations"]["restore"], "deny");
    assert_eq!(report["operations"]["force_delete"], "deny");
    assert_eq!(report["hooks"], serde_json::json!(["after_update"]));
    assert_eq!(report["soft_deletes"], Value::Null);
    for key in ["hooks", "soft_deletes", "duplicate"] {
        report.as_object_mut().expect("report").remove(key);
    }
    for action in report["actions"].as_array_mut().expect("actions") {
        action.as_object_mut().expect("action").remove("builtin");
    }
    for field in report["fields"].as_array_mut().expect("fields") {
        field.as_object_mut().expect("field").remove("server_value");
    }
    report
}

/// The dry run's addition, checked, then removed: every action tool takes an optional `dry_run`.
fn m15_additions(mut report: Value) -> Value {
    for tool in report["tools"].as_array_mut().into_iter().flatten() {
        let name = tool["name"].as_str().unwrap_or_default().to_owned();
        if !name.starts_with("articles_action_") {
            continue;
        }
        let properties = tool
            .get_mut("input_schema")
            .and_then(|schema| schema.get_mut("properties"))
            .and_then(Value::as_object_mut)
            .expect("properties");
        let dry_run = properties.remove("dry_run").expect("every action tool takes dry_run");
        assert_eq!(dry_run["type"], "boolean", "{name}: {dry_run}");
    }
    report
}

fn allowed_differences(report: Value) -> Value {
    m10_and_before(m12_additions(m13_additions(m15_additions(m16_additions(report)))))
}

/// The relations' additions, checked, then removed: the moderator reads the tags (a many field it
/// may read and write), filters by them (`has` / `has_none`) and by the `featured_tag` toggle, and
/// gets the options and related-page tools for them. It writes them as a delta on `articles_update`
/// (`{ add, remove }`), and through the `@attach.tags` / `@detach.tags` built-ins and their
/// `articles_attach` / `articles_detach` tools, none of which waits for an approval (the pivot holds
/// no data). It reads the "see also" links (read-only for everyone). The author's email (admins only)
/// stays absent, and so does the "Untagged" view (people only).
fn m16_additions(mut report: Value) -> Value {
    let relations = report
        .as_object_mut()
        .expect("report")
        .remove("relations")
        .expect("the report lists relations");
    let verdicts: Vec<(&str, bool)> = relations
        .as_array()
        .expect("relations")
        .iter()
        .map(|relation| {
            (
                relation["field"].as_str().unwrap_or_default(),
                relation["available"] == true,
            )
        })
        .collect();
    assert_eq!(
        verdicts,
        [("author_email", false), ("tags", true), ("related_articles", true)],
        "{relations}"
    );
    // The eligibility gate per operation: the moderator updates articles but never creates them.
    let tags = relations
        .as_array()
        .expect("relations")
        .iter()
        .find(|relation| relation["field"] == "tags")
        .expect("the tags line");
    assert_eq!(tags["mode"], "field", "{tags}");
    assert_eq!(
        tags["writes"],
        serde_json::json!({ "create": false, "set": true, "attach": true }),
        "{tags}"
    );
    assert_eq!(tags["approval"], Value::Null, "{tags}");
    let fields = report["fields"].as_array_mut().expect("fields");
    let tags = fields
        .iter()
        .position(|field| field["name"] == "tags")
        .expect("the tags field");
    assert_eq!(fields[tags]["kind"], "many");
    assert_eq!(
        (&fields[tags]["write_on_create"], &fields[tags]["write_on_update"]),
        (&Value::Bool(false), &Value::Bool(true)),
        "a many field's write flags are the eligibility gate's: the moderator updates articles (the delta) but never creates them"
    );
    fields.remove(tags);
    let actions = report["actions"].as_array_mut().expect("actions");
    for name in ["@attach.tags", "@detach.tags"] {
        let index = actions
            .iter()
            .position(|action| action["name"] == name)
            .unwrap_or_else(|| panic!("the relation built-in {name} is listed"));
        let action = actions.remove(index);
        assert_eq!(action["available"], true, "{action}");
        assert_eq!(action["side_effect"], "mutating", "{action}");
        assert_eq!(action["approval"], Value::Null, "{action}");
        assert_eq!(
            action["input_schema"]["required"],
            serde_json::json!(["ids"]),
            "{action}"
        );
    }
    let tools = report["tools"].as_array_mut().expect("tools");
    for tool in ["articles_attach", "articles_detach"] {
        let index = tools
            .iter()
            .position(|candidate| candidate["name"] == tool)
            .unwrap_or_else(|| panic!("the tool {tool} is listed"));
        let schema = &tools[index]["input_schema"];
        assert_eq!(
            schema["properties"]["relation"]["enum"],
            serde_json::json!(["tags"]),
            "{tool}"
        );
        assert_eq!(
            schema["required"],
            serde_json::json!(["id", "relation", "ids"]),
            "{tool}"
        );
        assert_eq!(schema["properties"]["dry_run"]["type"], "boolean", "{tool}");
        tools.remove(index);
    }
    for tool in tools.iter_mut() {
        if tool["name"] != "articles_update" {
            continue;
        }
        let properties = tool["input_schema"]["properties"].as_object_mut().expect("properties");
        let delta = properties.remove("tags").expect("the tags delta is in the update tool");
        assert_eq!(delta["type"], "object", "{delta}");
        let operations: Vec<&String> = delta["properties"].as_object().expect("add / remove").keys().collect();
        assert_eq!(operations, ["add", "remove"], "{delta}");
        assert_eq!(delta["additionalProperties"], false, "{delta}");
    }
    for (tool, key) in [("articles_options", "field"), ("articles_related", "relation")] {
        let index = tools
            .iter()
            .position(|candidate| candidate["name"] == tool)
            .unwrap_or_else(|| panic!("the tool {tool} is listed"));
        assert_eq!(
            tools[index]["input_schema"]["properties"][key]["enum"],
            serde_json::json!(["tags", "related_articles"]),
            "{tool}"
        );
        tools.remove(index);
    }
    for tool in tools.iter_mut() {
        if tool["name"] != "articles_list" {
            continue;
        }
        let properties = &mut tool["input_schema"]["properties"];
        assert_eq!(properties["view"]["enum"], serde_json::json!(["in_review"]));
        let filters = properties["filters"]["properties"].as_object_mut().expect("filters");
        let tags = filters.remove("tags").expect("the tags filter");
        let operators: Vec<&String> = tags["properties"].as_object().expect("operators").keys().collect();
        assert_eq!(operators, ["has", "has_none"]);
        let toggle = filters.remove("featured_tag").expect("the featured_tag toggle");
        assert_eq!(toggle["const"], true);
    }
    report
}

/// The list additions the moderator can use, checked, then removed: the list settings in `inspect`;
/// `articles_list`'s `sort` enum, `q` description, `count`, `fields`, the `in_review` view, and the
/// `unassigned` toggle; `articles_get`'s `fields`; titled `oneOf`s on enums; and the search set
/// (the key and an exact slug join the title).
fn m12_additions(mut report: Value) -> Value {
    let lists = report
        .as_object_mut()
        .expect("report")
        .remove("lists")
        .expect("the report has list settings");
    assert_eq!(lists["totals"], serde_json::json!({ "mode": "up_to", "cap": 100_000 }));
    assert_eq!(lists["export_limit"], 10_000, "the moderator's exports are bounded");
    for tool in report["tools"].as_array_mut().into_iter().flatten() {
        let name = tool["name"].as_str().unwrap_or_default().to_owned();
        let Some(properties) = tool
            .get_mut("input_schema")
            .and_then(|schema| schema.get_mut("properties"))
            .and_then(Value::as_object_mut)
        else {
            continue;
        };
        if name == "articles_list" {
            let sort = properties.remove("sort").expect("sort");
            assert!(
                sort["enum"]
                    .as_array()
                    .expect("sort enum")
                    .contains(&serde_json::json!("-id")),
                "{sort}"
            );
            let q = properties.remove("q").expect("q");
            assert_eq!(q["description"], "Searches id (exact), title (contains), slug (exact).");
            properties.insert(
                "sort".into(),
                serde_json::json!({ "type": "string", "description": "A sortable field, or `-field` for descending." }),
            );
            properties.insert(
                "q".into(),
                serde_json::json!({ "type": "string", "description": "Free-text search over searchable fields." }),
            );
            assert!(properties.remove("count").is_some() && properties.remove("fields").is_some());
            let view = properties.remove("view").expect("view");
            assert_eq!(view["enum"], serde_json::json!(["in_review"]));
            let filters = properties
                .get_mut("filters")
                .and_then(|filters| filters.get_mut("properties"))
                .and_then(Value::as_object_mut)
                .expect("filters");
            let toggle = filters.remove("unassigned").expect("the unassigned toggle");
            assert_eq!(toggle["const"], true);
        }
        if name == "articles_get" {
            assert!(properties.remove("fields").is_some(), "articles_get takes fields");
        }
    }
    strip_one_of(&mut report);
    for field in report["fields"].as_array_mut().into_iter().flatten() {
        if matches!(field["name"].as_str(), Some("id" | "slug")) {
            assert_eq!(field["searchable"], true, "search covers the key and the slug");
            field["searchable"] = false.into();
        }
    }
    report
}

/// Removes every titled `oneOf` beside an `enum` (enum labels).
fn strip_one_of(value: &mut Value) {
    match value {
        Value::Object(object) => {
            if object.contains_key("enum") {
                object.remove("oneOf");
            }
            object.values_mut().for_each(strip_one_of);
        }
        Value::Array(items) => items.iter_mut().for_each(strip_one_of),
        _ => {}
    }
}

fn m10_and_before(mut report: Value) -> Value {
    assert_eq!(
        report["related"],
        serde_json::json!([]),
        "the moderator sees no related lists"
    );
    report.as_object_mut().expect("report").remove("related");
    let metrics: Vec<&str> = report["metrics"]
        .as_array()
        .expect("metrics")
        .iter()
        .filter_map(|metric| metric["name"].as_str())
        .collect();
    assert_eq!(
        metrics,
        ["awaiting_review", "published"],
        "the moderator reads status and published_at"
    );
    report.as_object_mut().expect("report").remove("metrics");
    let actions = report["actions"].as_array_mut().expect("actions");
    let import = actions
        .iter()
        .position(|action| action["name"] == "import_feed")
        .expect("import_feed is listed");
    assert_eq!(actions[import]["available"], false, "import_feed is for admins");
    actions.remove(import);
    assert!(
        report["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .all(|tool| tool["name"] != "articles_action_import_feed")
    );
    for tool in report["tools"].as_array_mut().into_iter().flatten() {
        if tool["name"] == "articles_update"
            && let Some(properties) = tool
                .get_mut("input_schema")
                .and_then(|schema| schema.get_mut("properties"))
                .and_then(Value::as_object_mut)
        {
            assert!(
                properties.remove("expected_version").is_some(),
                "articles_update takes expected_version"
            );
        }
    }
    for tool in report["tools"].as_array_mut().into_iter().flatten() {
        if tool["name"] == "articles_list"
            && let Some(properties) = tool
                .get_mut("input_schema")
                .and_then(|schema| schema.get_mut("properties"))
                .and_then(Value::as_object_mut)
            && properties.remove("filters").is_some()
        {
            properties.insert(
                "filter".to_owned(),
                serde_json::json!({
                    "type": "object",
                    "description": "A filter expression, such as {\"op\":\"eq\",\"col\":\"status\",\"val\":\"draft\"}; `and`/`or` take `items`."
                }),
            );
        }
    }
    for tool in report["tools"].as_array_mut().into_iter().flatten() {
        for name in ["title", "slug"] {
            if let Some(schema) = tool
                .get_mut("input_schema")
                .and_then(|schema| schema.get_mut("properties"))
                .and_then(|properties| properties.get_mut(name))
                .and_then(Value::as_object_mut)
            {
                schema.remove("maxLength");
            }
        }
    }
    for field in report["fields"].as_array_mut().into_iter().flatten() {
        match field["name"].as_str() {
            Some("published_at") => field["filterable"] = false.into(),
            Some("author_id") => {
                field["filterable"] = false.into();
                field["sortable"] = false.into();
                if field["kind"] == "relation" {
                    field["kind"] = "integer".into();
                }
            }
            _ => {}
        }
    }
    report
}

#[laravel::test(app = crate::common::create)]
async fn the_moderator_agent_keeps_its_capabilities(app: Application) {
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let actor = parse_actor("agent:moderator").expect("actor");
    let report = inspect(&runtime, "articles", actor).await.expect("report");
    typed_filters(&report);
    let report = allowed_differences(report);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(SNAPSHOT);
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
        std::fs::write(&path, serde_json::to_string_pretty(&report).expect("json") + "\n").expect("write");
    }
    let snapshot: Value = serde_json::from_str(&std::fs::read_to_string(&path).expect("snapshot")).expect("json");
    assert_eq!(
        report,
        snapshot,
        "the moderator's capabilities changed:\n{}",
        serde_json::to_string_pretty(&report).expect("json")
    );
}

/// The moderator's `articles_list` takes typed filters on exactly the fields it may filter by.
fn typed_filters(report: &Value) {
    let list = report["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .find(|tool| tool["name"] == "articles_list")
        .expect("articles_list");
    let filters = &list["input_schema"]["properties"]["filters"];
    let fields: Vec<&str> = filters["properties"]
        .as_object()
        .expect("filter fields")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        fields,
        [
            "id",
            "slug",
            "status",
            "author_id",
            "published_at",
            "created_at",
            "updated_at",
            "featured_since",
            "tags",
            "related_articles",
            "unassigned",
            "featured_tag",
            // The agent's tag filter takes tag names.
            "tagged"
        ],
        "{filters}"
    );
    assert_eq!(
        filters["properties"]["tagged"]["items"]["type"], "string",
        "tag names, not keys"
    );
    assert_eq!(
        filters["properties"]["status"]["properties"]["in"]["items"]["enum"],
        serde_json::json!(["draft", "in_review", "published"])
    );
    assert!(
        filters["properties"]["published_at"]["properties"].get("eq").is_none(),
        "timestamps take ranges"
    );
}
