//! The client script against this release: every request's declared outcome and every fact must
//! hold. Each tamper makes the client see what a wrong server would answer, and the facts must
//! catch exactly that.

mod support;

use std::collections::BTreeMap;
use std::path::PathBuf;

use laravel::Application;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use support::tamper::Tamper;
use support::{API, Body, Client};

/// A fresh app on its own database, with the script's people, tokens and a faked queue (held by
/// the guard), and its scratch directory.
async fn fresh(
    name: &str,
) -> (
    PathBuf,
    Application,
    BTreeMap<String, String>,
    laravel::queue::QueueFake,
) {
    let base = support::scratch_dir(name);
    let url = format!("sqlite://{}?mode=rwc", base.join("db.sqlite").display());
    let app = support::app_on(&url, &base.join("app")).create();
    app.command("migrate").await.assert_successful();
    app.travel_to(support::t0());
    let queue = app.scope(async || laravel::queue::fake()).await;
    support::people(&app).await;
    let tokens = support::tokens(&app).await;
    (base, app, tokens, queue)
}

/// The client script recorded on a fresh app: its events, with the uploaded files in `files/`
/// under the returned directory.
async fn recorded(name: &str) -> (Vec<Value>, PathBuf) {
    let (base, app, tokens, queue) = fresh(name).await;
    let files = base.join("files");
    let mut c = Client::new(&app, &tokens, Some(files.clone())).script();
    support::script::requests(&mut c).await;
    drop(queue);
    assert!(c.failures().is_empty(), "{:?}", c.failures());
    (c.events().to_vec(), files)
}

/// `events` replayed on a fresh app, with `tamper` if any.
async fn replayed(
    name: &str,
    events: &[Value],
    files: &std::path::Path,
    tamper: Option<Tamper>,
) -> (Vec<String>, usize) {
    let (base, app, tokens, queue) = fresh(name).await;
    let mut c = Client::new(&app, &tokens, None);
    if let Some(tamper) = tamper {
        c = c.tamper(tamper);
    }
    let replay = c.replay(events, files).await;
    drop(queue);
    let _ = std::fs::remove_dir_all(&base);
    replay
}

/// A recording as releases before facts made it: no labels, no facts, outcomes as observed.
fn without_facts(events: &[Value]) -> Vec<Value> {
    events
        .iter()
        .map(|event| {
            let mut event = event.clone();
            if let Some(map) = event.as_object_mut() {
                map.remove("label");
                map.remove("facts");
            }
            if let Some(expect) = event.get_mut("expect").and_then(Value::as_object_mut) {
                expect.remove("declared");
            }
            event
        })
        .collect()
}

/// Runs the client script on a fresh database, with `tamper` if any; returns what failed and the
/// last label the script reached.
async fn run(name: &str, tamper: Option<Tamper>) -> (Vec<String>, Option<String>) {
    let (base, app, tokens, queue) = fresh(name).await;
    let mut c = Client::new(&app, &tokens, None).script();
    if let Some(tamper) = tamper {
        c = c.tamper(tamper);
    }
    support::script::requests(&mut c).await;
    drop(queue);
    let failures = c.failures().to_vec();
    let last = c.last_label().map(str::to_owned);
    let _ = std::fs::remove_dir_all(&base);
    (failures, last)
}

#[laravel::test]
async fn the_client_script_holds_its_facts() {
    let (failures, last) = run("semantics", None).await;
    assert!(
        failures.is_empty(),
        "{} failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
    assert_eq!(last.as_deref(), Some("notes.mcp.get"));
}

/// What `tamper` made fail, as `label: fact` without what was found, and whether the script ran
/// to its end.
async fn tampered(name: &str, tamper: Tamper) -> Vec<String> {
    let (failures, last) = run(name, Some(tamper)).await;
    assert_eq!(
        last.as_deref(),
        Some("notes.mcp.get"),
        "the script stopped early: {failures:?}"
    );
    failures
        .iter()
        .map(|failure| failure.split(": found ").next().unwrap_or(failure).to_owned())
        .collect()
}

#[laravel::test]
async fn tamper_wrong_row() {
    assert_eq!(
        tampered("wrong-row", Tamper::WrongRow).await,
        ["parcels.pending: /data ids [{p1}]"]
    );
}

#[laravel::test]
async fn tamper_ignored_filter() {
    assert_eq!(
        tampered("ignored-filter", Tamper::IgnoredFilter).await,
        ["parcels.pending: /data ids [{p1}]"]
    );
}

#[laravel::test]
async fn tamper_changed_outcome() {
    assert_eq!(
        tampered("changed-outcome", Tamper::ChangedOutcome).await,
        [
            "manifest.export: /status is completed",
            "manifest.export: /run_id absent"
        ]
    );
}

#[laravel::test]
async fn tamper_missing_tool() {
    assert_eq!(
        tampered("missing-tool", Tamper::MissingTool).await,
        [
            "mcp.tools: /result/tools has [parcels_list, parcels_get, shipments_list, shipments_get, \
          shipments_action_export_manifest, notes_get] by name"
        ]
    );
}

#[laravel::test]
async fn tamper_duplicate_effect() {
    assert_eq!(
        tampered("duplicate-effect", Tamper::DuplicateEffect).await,
        [
            "routes.retry: /run_id is {run:keyed}",
            "routes.keyed.read: /data/route_version is 1"
        ]
    );
}

#[laravel::test]
async fn tamper_wrong_status() {
    assert_eq!(
        tampered("wrong-status", Tamper::WrongStatus).await,
        ["parcels.filter.hidden: status: declared 403 forbidden, found 400 forbidden"]
    );
}

/// A replay that compares status and code alone, so the wrong row passes it; the facts don't.
#[laravel::test]
async fn a_wrong_row_passes_a_replay_without_facts_and_breaks_one_with_them() {
    let (events, files) = recorded("wrong-row-recording").await;
    let n = events
        .iter()
        .position(|event| event["label"] == "parcels.pending")
        .expect("parcels.pending");

    let (lines, _) = replayed("wrong-row-old", &without_facts(&events), &files, Some(Tamper::WrongRow)).await;
    assert!(
        lines.contains(&format!(
            "ok     #{n} GET {API}/resources/parcels?filter[status]=pending"
        )),
        "{lines:#?}"
    );

    let (lines, breaks) = replayed("wrong-row-facts", &events, &files, Some(Tamper::WrongRow)).await;
    assert_eq!(breaks, 1, "{lines:#?}");
    let line = format!("BREAK  #{n} parcels.pending: 1 fact failed: /data ids [{{p1}}]: found [");
    assert!(lines.iter().any(|l| l.starts_with(&line)), "{lines:#?}");
}

/// A recording made before facts replays clean against this release, and says it compared
/// requests alone; the same recording with its facts replays clean too.
#[laravel::test]
async fn an_old_recording_replays_as_request_compatibility() {
    let (events, files) = recorded("old-recording").await;
    let (lines, breaks) = replayed("old-replay", &without_facts(&events), &files, None).await;
    assert_eq!(breaks, 0, "{lines:#?}");
    assert_eq!(lines[0], "info   recorded without facts: request compatibility only");
    assert!(lines[1..].iter().all(|line| line.starts_with("ok")), "{lines:#?}");

    let (lines, breaks) = replayed("facts-replay", &events, &files, None).await;
    assert_eq!(breaks, 0, "{lines:#?}");
    assert!(lines.iter().all(|line| line.starts_with("ok")), "{lines:#?}");
}

/// Every scripted event states its outcome, and the recording keeps it as declared.
#[laravel::test]
async fn every_event_declares_its_status() {
    let (events, _) = recorded("declared").await;
    let requests: Vec<&Value> = events.iter().filter(|event| event["kind"] != "deliver").collect();
    assert!(requests.len() > 50, "{}", requests.len());
    for event in &requests {
        assert_eq!(event["expect"]["declared"], true, "{event}");
        assert!(event["label"].is_string(), "{event}");
    }
    let labels: std::collections::BTreeSet<&str> =
        requests.iter().filter_map(|event| event["label"].as_str()).collect();
    assert_eq!(labels.len(), requests.len(), "labels are unique");
}

/// The script's builder refuses a request without a declared outcome: the recorder never takes
/// one from the reply.
#[laravel::test]
#[should_panic(expected = "declares its status")]
async fn a_scripted_request_without_a_status_is_refused() {
    let (_base, app, tokens, _queue) = fresh("undeclared").await;
    let mut c = Client::new(&app, &tokens, None).script();
    c.http("GET", &format!("{API}/schema"), "agent", &[], Body::None, &[])
        .label("schema")
        .await;
}

#[test]
fn the_lint_refuses_snapshots() {
    let refused = [
        (
            json!({ "at": "/data/created_at", "is": "2030-01-15T09:00:00Z" }),
            "2 opaque",
        ),
        (json!({ "at": "/data", "is": { "id": 1 } }), "1 snapshot"),
        (
            json!({ "at": "/data/note", "is": "0190b1a0-0000-7000-8000-000000000000" }),
            "3 generated",
        ),
        (json!({ "at": "/data/token", "is": "brs_abcdefghij" }), "3 generated"),
        (json!({ "at": "/data", "ordered_ids": ["{a}", "{b}"] }), "4 order"),
        (json!({ "at": "/error/message", "is": "{message}" }), "6 prose"),
        (json!({ "at": "/error/fields/name/0", "contains": "required" }), "shape"),
        (json!({ "at": "/error/fields/name/0", "is": "Required." }), "6 prose"),
        (
            json!({ "at": "/result/structuredContent/error/fields/filter/0", "is": "Unknown argument." }),
            "6 prose",
        ),
        (json!({ "at": "/data/id", "is": 1 }), "5 identity"),
        (json!({ "at": "/data", "ids": [1] }), "5 identity"),
        (
            json!({ "at": "/data", "count": { "where": { "record_id": "7" }, "is": 1 } }),
            "5 identity",
        ),
        (json!({ "at": "/data", "has": [{ "id": 1 }] }), "7 operand"),
        (
            json!({ "at": "/data", "count": { "where": { "tags": [1] }, "is": 1 } }),
            "7 operand",
        ),
        (json!({ "header": "etag", "is": "\"abc\"" }), "2 opaque"),
    ];
    for (fact, rule) in refused {
        match support::facts::lint(&fact, "/resources/parcels") {
            Err(why) => assert!(why.starts_with(rule), "{fact}: {why}"),
            Ok(()) => panic!("{fact} should be refused ({rule})"),
        }
    }
    let accepted = [
        json!({ "header": "etag", "present": true }),
        json!({ "header": "ETag", "is": "\"{v1}\"" }),
        json!({ "at": "/data/id", "is": "{note}" }),
        json!({ "at": "/error/current_version", "is": "{v2}" }),
        json!({ "at": "/error/message", "type": "string" }),
        json!({ "at": "/data/barcode", "is": 9_007_199_254_740_993_i64 }),
        json!({ "at": "/data", "has": ["fragile"], "by": "name" }),
        json!({ "at": "/data", "count": { "where": { "reference": "M-01" }, "is": 1 } }),
    ];
    for fact in accepted {
        assert_eq!(support::facts::lint(&fact, "/resources/parcels"), Ok(()), "{fact}");
    }
    assert_eq!(
        support::facts::lint(
            &json!({ "at": "/data", "ordered_ids": ["{a}"] }),
            "/resources/parcels?sort=-id"
        ),
        Ok(())
    );
}

/// The export: the client script as a portable scenario, and the agent's manifest and tool list as
/// worked examples, each sanitized so that two runs write the same bytes.
async fn export(name: &str) -> BTreeMap<&'static str, String> {
    let (base, app, tokens, queue) = fresh(name).await;
    let mut c = Client::new(&app, &tokens, None).script();
    support::script::requests(&mut c).await;
    assert!(c.failures().is_empty(), "{:?}", c.failures());
    let events: Vec<Value> = c.events().iter().map(portable).collect();
    let schema = c
        .http("GET", &format!("{API}/schema"), "agent", &[], Body::None, &[])
        .label("export.schema")
        .status(200)
        .await;
    let tools = c
        .mcp(
            "agent",
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }),
            &[],
        )
        .label("export.tools")
        .ok()
        .await;
    drop(queue);
    let scenario = json!({
        "format": 1,
        "about": "The downstream fixture app's client script: each request as a template, the outcome it must have, the facts its reply must hold, and the host steps between them.",
        "actors": {
            "admin": { "kind": "human", "user": 1, "roles": ["admin"] },
            "approver": { "kind": "human", "user": 3, "roles": ["admin"] },
            "agent": { "kind": "agent", "name": "dispatcher", "roles": ["ops"] },
            "delegate": { "kind": "delegated", "for": 2, "roles": ["ops"], "mode": "standard" },
        },
        "people": [
            { "id": 1, "role": "admin" },
            { "id": 2, "role": "ops" },
            { "id": 3, "role": "admin" },
        ],
        "bases": { "api": "{api}", "mcp": "{mcp}" },
        "host": {
            "deliver": "run the queued run captured under this name; a run that already ended is left alone",
            "travel": "move the panel's clock",
        },
        "events": events,
        "files": c.uploads(),
    });
    let mut schema = schema.json;
    if let Some(map) = schema.as_object_mut() {
        // They are `routes.json` and `conventions.json` in the protocol directory.
        map.remove("endpoints");
        map.remove("conventions");
    }
    let _ = std::fs::remove_dir_all(&base);
    BTreeMap::from([
        ("scenario.json", pretty(&scenario)),
        ("schema.agent.json", pretty(&sanitized(&schema))),
        ("tools.agent.json", pretty(&sanitized(&tools["result"]))),
    ])
}

fn pretty(value: &Value) -> String {
    let mut text = serde_json::to_string_pretty(value).expect("JSON");
    text.push('\n');
    text
}

/// A recorded event as another host plays it: paths under `{api}`, an uploaded file by the label
/// of the event that sent it.
fn portable(event: &Value) -> Value {
    let mut event = event.clone();
    if let Some(path) = event["path"].as_str() {
        let path = path
            .strip_prefix(API)
            .map_or_else(|| path.to_owned(), |rest| format!("{{api}}{rest}"));
        event["path"] = json!(path);
    }
    let label = event["label"].clone();
    if let Some(parts) = event.pointer_mut("/body/multipart").and_then(Value::as_array_mut) {
        for part in parts {
            if part.get("file").is_some() {
                part["file"] = label.clone();
            }
        }
    }
    event
}

/// A reply with what differs between runs replaced: times by `<time>`, versions, ETags, the
/// identity and every generated id by `<opaque>`.
fn sanitized(value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, item)| {
                    let opaque = ["etag", "version", "identity"].contains(&key.as_str()) && !item.is_null();
                    (key.clone(), if opaque { json!("<opaque>") } else { sanitized(item) })
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(sanitized).collect()),
        Value::String(text) if support::facts::looks_generated(text) => {
            let time = text.as_bytes().get(10) == Some(&b'T');
            json!(if time { "<time>" } else { "<opaque>" })
        }
        other => other.clone(),
    }
}

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

/// The export is committed (`tests/golden/`) and the protocol directory copies it;
/// `UPDATE_GOLDEN=1` (or `scripts/protocol`) writes it.
#[laravel::test]
async fn the_export_is_fresh() {
    let files = export("export").await;
    let dir = golden_dir();
    if updating(std::env::var("UPDATE_GOLDEN").ok().as_deref()) {
        std::fs::create_dir_all(&dir).expect("the golden directory");
        for (name, text) in &files {
            std::fs::write(dir.join(name), text).expect("a golden file");
        }
        return;
    }
    for (name, text) in &files {
        let stored = std::fs::read_to_string(dir.join(name)).unwrap_or_default();
        assert!(
            stored == *text,
            "tests/golden/{name} is stale: run scripts/protocol (or UPDATE_GOLDEN=1 cargo test --test semantics)"
        );
    }
}

/// Whether `UPDATE_GOLDEN` asks for a rewrite: only `1`, as the contract's goldens read it, so
/// `UPDATE_GOLDEN=0` checks.
fn updating(value: Option<&str>) -> bool {
    value == Some("1")
}

#[test]
fn only_update_golden_1_writes() {
    assert!(updating(Some("1")));
    for value in [None, Some("0"), Some(""), Some("true")] {
        assert!(!updating(value), "{value:?}");
    }
}

/// Two runs on two fresh databases export the same bytes: nothing per-run gets through.
#[laravel::test]
async fn the_export_is_reproducible() {
    let (first, second) = (export("export-a").await, export("export-b").await);
    for (name, text) in &first {
        assert!(second[name] == *text, "{name} differs between two runs");
    }
}

/// The shared fact cases (`crates/backroom-contract/facts.json`, the protocol's `vectors/facts.json`)
/// through this checker. Read when the test runs, so the app's standalone copy, which has no
/// backroom sources beside it, still builds; there it says it skipped.
#[test]
fn fact_cases() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../crates/backroom-contract/facts.json");
    let Ok(text) = std::fs::read_to_string(&path) else {
        eprintln!("fact_cases skipped: no {} beside this copy", path.display());
        return;
    };
    let cases: Value = serde_json::from_str(&text).expect("facts.json");
    assert!(cases["checks"].as_array().is_some_and(|checks| checks.len() > 30));
    let wrong = support::facts::run_cases(&cases);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
