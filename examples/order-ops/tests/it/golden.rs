//! The showcase's goldens: one masking function for the writer and the comparer alike, so a
//! golden holds no id, time, version or file key a database or a clock chose, and stays a reply
//! the wire contract accepts and the extensions can render. Goldens are written on SQLite only
//! (`UPDATE_GOLDEN=1`) and compared, masked, on every database.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::{Map, Value};

/// Every masked time.
pub const TIME: &str = "2026-12-01T00:00:00Z";

/// What masking has renumbered so far: ids per id space, versions and file versions in order.
#[derive(Default)]
struct Masks {
    ids: BTreeMap<String, BTreeMap<String, u64>>,
    versions: u64,
    files: u64,
}

impl Masks {
    /// The masked id of `id` in `space`: 1, 2, … in order of first appearance.
    fn id(&mut self, space: &str, id: &Value) -> Value {
        let key = match id {
            Value::String(text) => text.clone(),
            Value::Number(number) => number.to_string(),
            _ => return id.clone(),
        };
        let ids = self.ids.entry(space.to_owned()).or_default();
        let next = ids.len() as u64 + 1;
        Value::from(*ids.entry(key).or_insert(next))
    }
}

/// Whether `text` is an RFC 3339 time (a date alone stays: dates are the seed's constants).
fn is_time(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() >= 20
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[10] == b'T'
        && bytes[13] == b':'
        && bytes[..4].iter().all(u8::is_ascii_digit)
}

/// Whether `value` is a file value (`{ name, type, size, version, … }`).
fn is_file(value: &Map<String, Value>) -> bool {
    value.contains_key("name") && value.contains_key("type") && value.contains_key("version")
}

/// The rows of `value`'s `data`: each row of a list, or the one record.
fn rows(value: &mut Value) -> Vec<&mut Map<String, Value>> {
    // `get_mut`, not `value["data"]`: indexing an object mutably adds the key when it's missing.
    match value.get_mut("data") {
        Some(Value::Array(rows)) => rows.iter_mut().filter_map(Value::as_object_mut).collect(),
        Some(Value::Object(row)) if row.contains_key("id") => vec![row],
        _ => Vec::new(),
    }
}

/// Renumbers the ids of `rows` in space `own`, and every `*_id` reference in its own space
/// (`order_id` in `orders`, `product_id` in `products`).
fn mask_rows(masks: &mut Masks, own: &str, rows: Vec<&mut Map<String, Value>>) {
    for row in rows {
        let keys: Vec<String> = row.keys().cloned().collect();
        for key in keys {
            let space = if key == "id" {
                own.to_owned()
            } else if let Some(stem) = key.strip_suffix("_id") {
                format!("{stem}s")
            } else {
                continue;
            };
            let masked = masks.id(&space, &row[&key]);
            row.insert(key, masked);
        }
    }
}

/// Renumbers the keys of `labels` (`{ field: { id: label } }`) as their fields' references.
fn mask_labels(masks: &mut Masks, labels: &mut Value) {
    let Some(fields) = labels.as_object_mut() else { return };
    for (field, by_id) in fields.iter_mut() {
        let Some(stem) = field.strip_suffix("_id") else {
            continue;
        };
        let Some(entries) = by_id.as_object() else { continue };
        let space = format!("{stem}s");
        let mut masked = Map::new();
        for (id, label) in entries {
            let key = masks.id(&space, &Value::String(id.clone()));
            masked.insert(key.to_string(), label.clone());
        }
        *by_id = Value::Object(masked);
    }
}

/// Masks times, versions and file values everywhere in `value`.
fn mask_values(masks: &mut Masks, field: Option<&str>, value: &mut Value) {
    match value {
        Value::String(text) if is_time(text) => *text = TIME.to_owned(),
        Value::Array(items) => items.iter_mut().for_each(|item| mask_values(masks, field, item)),
        Value::Object(map) if is_file(map) => {
            masks.files += 1;
            map.insert("version".to_owned(), Value::from(format!("f{}", masks.files)));
            if let Some(url) = map.get_mut("url") {
                *url = Value::from(format!("/files/{}", field.unwrap_or("file")));
            }
            if let Some(key) = map.get_mut("key") {
                *key = Value::from(format!("backroom/{}", field.unwrap_or("file")));
            }
        }
        Value::Object(map) => {
            for (key, item) in map.iter_mut() {
                if key == "version" && item.is_string() {
                    masks.versions += 1;
                    *item = Value::from(format!("v{}", masks.versions));
                } else {
                    mask_values(masks, Some(key), item);
                }
            }
        }
        _ => {}
    }
}

/// `value` masked: a reply of resource `slug` (its `data` a list or a record, with `labels` and
/// `inline` rows) or any other document.
pub fn mask(slug: &str, mut value: Value) -> Value {
    let mut masks = Masks::default();
    mask_rows(&mut masks, slug, rows(&mut value));
    if let Some(inline) = value.get_mut("inline").and_then(Value::as_object_mut) {
        for (name, part) in inline.iter_mut() {
            let space = format!("{slug}.{name}");
            if let Some(found) = part.get_mut("rows").and_then(Value::as_array_mut) {
                mask_rows(
                    &mut masks,
                    &space,
                    found.iter_mut().filter_map(Value::as_object_mut).collect(),
                );
            }
            if let Some(labels) = part.get_mut("labels") {
                mask_labels(&mut masks, labels);
            }
        }
    }
    if let Some(labels) = value.get_mut("labels") {
        mask_labels(&mut masks, labels);
    }
    // A list's maps by row key: the keys as the rows', and each version renumbered.
    for keyed in ["versions", "row_actions"] {
        let Some(entries) = value.get_mut(keyed).and_then(Value::as_object_mut) else {
            continue;
        };
        let mut masked = Map::new();
        for (id, entry) in std::mem::take(entries) {
            let key = masks.id(slug, &Value::String(id)).to_string();
            let entry = if keyed == "versions" && entry.is_string() {
                masks.versions += 1;
                Value::from(format!("v{}", masks.versions))
            } else {
                entry
            };
            masked.insert(key, entry);
        }
        *entries = masked;
    }
    mask_values(&mut masks, None, &mut value);
    value
}

/// A `/schema` reply masked: the session's identity and the actor's id are this sign-in's, the
/// rest is the panel's.
pub fn mask_schema(mut value: Value) -> Value {
    if value.get("identity").is_some_and(Value::is_string) {
        value["identity"] = Value::from("identity");
    }
    if let Some(actor) = value.get_mut("actor").and_then(Value::as_object_mut)
        && let Some(id) = actor.get("id").and_then(Value::as_str)
    {
        let kind = id.split_once(':').map_or("user", |(kind, _)| kind).to_owned();
        actor.insert("id".to_owned(), Value::from(format!("{kind}:1")));
    }
    mask("schema", value)
}

fn path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(name)
}

/// Compares `value` (already masked) with the golden `name`, or writes it with
/// `UPDATE_GOLDEN=1` on SQLite.
pub fn check(name: &str, value: &Value) {
    let text = format!("{}\n", serde_json::to_string_pretty(value).expect("JSON"));
    if std::env::var("UPDATE_GOLDEN").is_ok_and(|update| update == "1") {
        assert_eq!(
            crate::common::driver(),
            laravel::db::Driver::Sqlite,
            "goldens are written on SQLite only, so every database is compared with the same file"
        );
        std::fs::create_dir_all(path("").as_path()).expect("the golden directory");
        std::fs::write(path(name), text).expect("the golden is written");
        return;
    }
    let golden = std::fs::read_to_string(path(name))
        .unwrap_or_else(|error| panic!("tests/golden/{name}: {error}; write it with UPDATE_GOLDEN=1"));
    assert!(
        golden == text,
        "tests/golden/{name} differs (UPDATE_GOLDEN=1 rewrites it on SQLite):\n{text}"
    );
}

#[laravel::test(app = crate::common::create)]
async fn manifest_matrix(app: laravel::Application) {
    use backroom::{Actor, Surface, testing::check_manifest};
    app.scope(async || {
        for role in ["admin", "sales", "supervisor"] {
            check_manifest(
                "order-ops",
                "main",
                role,
                Actor::human("user:1").roles([role]),
                Surface::Web,
            )
            .await;
        }
        check_manifest(
            "order-ops",
            "main",
            "dispatcher",
            Actor::agent("agent:ops-assistant").roles(["dispatcher"]),
            Surface::Api,
        )
        .await;
    })
    .await;
}
