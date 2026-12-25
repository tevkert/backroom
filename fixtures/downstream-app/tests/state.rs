//! The upgrade test (`scripts/upgrade-test`): `generate` builds state with the baseline release,
//! `upgrade` opens it with the candidate and checks what becomes of each item, and `replay` plays
//! the baseline's recorded requests against the candidate (`scripts/compat`).
//!
//! Each test is `#[ignore]`d and reads its places from the environment:
//! - `UPGRADE_STATE`: the state directory (`items.json`, the files as generated in `files/`, the
//!   app's base path `app/`, the recorded requests in `requests/`);
//! - `UPGRADE_DATABASE_URL`: the database (`generate` wipes it);
//! - `UPGRADE_SHA`: the release that generated it (`generate` only);
//! - `UPGRADE_CORRUPT_ONE=1`: `upgrade` nulls one recorded contract after the restore, to show
//!   that the restore check fails.

mod support;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use backroom::runs::RunJob;
use fixture::gates;
use laravel::Application;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use support::{API, Body, Client, Part};

/// The shipments the generator makes, `S-1` to `S-8`.
const SHIPMENTS: usize = 8;

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is set by scripts/upgrade-test"))
}

fn state_dir() -> PathBuf {
    PathBuf::from(env("UPGRADE_STATE"))
}

fn copy_dir(from: &Path, to: &Path) {
    let Ok(entries) = std::fs::read_dir(from) else { return };
    std::fs::create_dir_all(to).expect("a directory to copy into");
    for entry in entries {
        let entry = entry.expect("an entry");
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).expect("a copied file");
        }
    }
}

async fn has_contract_column(app: &Application) -> bool {
    app.scope(async || {
        laravel::db::default_connection()?
            .schema()
            .has_column("backroom_runs", "contract_json")
            .await
    })
    .await
    .expect("the schema")
}

/// Whether `table`'s row `id` holds a contract (always `false` without the column).
async fn row_has_contract(app: &Application, table: &str, id: &str, column: bool) -> bool {
    if !column {
        return false;
    }
    let (table, id) = (table.to_owned(), id.to_owned());
    app.scope(async move || {
        let row: Option<(Option<String>,)> = laravel::db::table(table.as_str())
            .select([laravel::db::col("contract_json")])
            .filter(laravel::db::col("id").eq(id))
            .first()
            .await?;
        Ok::<_, laravel::Error>(matches!(row, Some((Some(_),))))
    })
    .await
    .expect("a contract read")
}

fn int(row: &laravel::db::Row, column: &str) -> i64 {
    row.try_get::<i64>(column)
        .or_else(|_| row.try_get::<i32>(column).map(i64::from))
        .unwrap_or_else(|error| panic!("{column}: {error}"))
}

/// Every fixture table's rows, for the global comparison.
async fn snapshot(app: &Application) -> Value {
    app.scope(async || {
        let db = laravel::db::default_connection()?;
        let mut shipments = Vec::new();
        for row in db
            .query("select id, reference, status, deliveries, route_version, recalculations, label, deleted_at from shipments order by reference")
            .select()
            .await?
        {
            shipments.push(json!({
                "reference": row.try_get::<String>("reference")?,
                "status": row.try_get::<String>("status")?,
                "deliveries": int(&row, "deliveries"),
                "route_version": int(&row, "route_version"),
                "recalculations": int(&row, "recalculations"),
                "label": row.try_get::<Option<String>>("label")?.is_some(),
                "trashed": row.try_get::<Option<Timestamp>>("deleted_at")?.is_some(),
            }));
        }
        let mut links = Vec::new();
        for row in db
            .query("select s.reference, t.name from shipment_tag st join shipments s on s.id = st.shipment_id join tags t on t.id = st.tag_id order by s.reference, t.name")
            .select()
            .await?
        {
            links.push(json!([row.try_get::<String>("reference")?, row.try_get::<String>("name")?]));
        }
        let mut notes = Vec::new();
        for row in db.query("select id, body from notes order by id").select().await? {
            notes.push(json!([row.try_get::<String>("id")?, row.try_get::<String>("body")?]));
        }
        Ok::<_, laravel::Error>(json!({ "shipments": shipments, "shipment_tag": links, "notes": notes }))
    })
    .await
    .expect("a snapshot")
}

fn shipment<'a>(snapshot: &'a Value, reference: &str) -> Option<&'a Value> {
    snapshot["shipments"]
        .as_array()?
        .iter()
        .find(|row| row["reference"] == reference)
}

/// A CSV of shipments `prefix-1` to `prefix-n`.
fn csv(prefix: &str, n: usize) -> Vec<u8> {
    let mut text = String::from("reference,status\n");
    for i in 1..=n {
        text.push_str(&format!("{prefix}-{i:02},pending\n"));
    }
    text.into_bytes()
}

/// Uploads `bytes` for an import check, checks it, delivers the check; returns the check's run id.
async fn checked(c: &mut Client<'_>, name: &str, bytes: &[u8]) -> String {
    let upload = c
        .http(
            "POST",
            &format!("{API}/uploads"),
            "admin",
            &[],
            Body::Multipart(vec![
                Part::text("resource", "shipments"),
                Part::text("field", "@import_check.file"),
                Part::file("file", name, "text/csv", bytes),
            ]),
            &[(&format!("upload:{name}"), "/upload")],
        )
        .await;
    assert_eq!(upload.status, 201, "{}", upload.text);
    let check = c
        .http(
            "POST",
            &format!("{API}/resources/shipments/actions/@import_check"),
            "admin",
            &[],
            Body::Json(json!({ "input": { "file": { "upload": format!("{{upload:{name}}}") }, "mode": "create" } })),
            &[(&format!("run:check:{name}"), "/run_id")],
        )
        .await;
    assert_eq!(check.status, 202, "{}", check.text);
    c.deliver(&format!("run:check:{name}")).await;
    let id = c.captured(&format!("run:check:{name}")).expect("a check").to_owned();
    let run = c
        .http("GET", &format!("{API}/runs/{id}"), "admin", &[], Body::None, &[])
        .await;
    assert_eq!(run.json["data"]["status"], "succeeded", "{}", run.text);
    id
}

/// Delivers run `id` in a task of its own until `gate` parks it, then aborts the task and waits
/// until it reports cancellation (dropping the handle would leave it and its heartbeat running).
async fn interrupted(app: &Application, id: &str, gate: &'static gates::Gate) {
    let id = id.to_owned();
    let handle = app
        .scope(async move || laravel::task::spawn(async move { backroom::runs::execute(&id).await }))
        .await;
    tokio::time::timeout(Duration::from_secs(30), gate.reached())
        .await
        .expect("the body reached its gate");
    handle.abort();
    let ended = handle.await;
    assert!(
        ended.as_ref().is_err_and(|error| error.is_cancelled()),
        "the interrupted task reports cancellation: {ended:?}"
    );
}

/// The run row of `id`.
async fn run(app: &Application, id: &str) -> backroom::runs::Run {
    let key = id.to_owned();
    app.scope(async move || backroom::runs::find(&key).await)
        .await
        .expect("a run read")
        .unwrap_or_else(|| panic!("run {id}"))
}

async fn approval(app: &Application, id: &str) -> backroom::Approval {
    let key = id.to_owned();
    app.scope(async move || backroom::approvals::find(&key).await)
        .await
        .expect("an approval read")
        .unwrap_or_else(|| panic!("approval {id}"))
}

fn status<T: serde::Serialize>(status: &T) -> String {
    serde_json::to_value(status)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn run_error(run: &backroom::runs::Run) -> Option<String> {
    let error: Value = serde_json::from_str(run.error_json.as_deref()?).ok()?;
    error["code"].as_str().map(str::to_owned)
}

#[laravel::test]
#[ignore = "run by scripts/upgrade-test"]
async fn generate() {
    let state = state_dir();
    let base = state.join("app");
    let _ = std::fs::remove_dir_all(&base);
    let app = support::app_on(&env("UPGRADE_DATABASE_URL"), &base).create();
    app.command("migrate:fresh").await.assert_successful();
    app.travel_to(support::t0());
    let queue = app.scope(async || laravel::queue::fake()).await;
    let stores_contract = has_contract_column(&app).await;
    let people = support::people(&app).await;
    let tokens = support::tokens(&app).await;
    let mut c = Client::new(&app, &tokens, None);

    // The rows every item works on.
    let carrier = c
        .http(
            "POST",
            &format!("{API}/resources/carriers"),
            "admin",
            &[],
            Body::Json(json!({ "name": "Fast" })),
            &[],
        )
        .await;
    assert_eq!(carrier.status, 201, "{}", carrier.text);
    for name in ["fragile", "urgent"] {
        let tag = c
            .http(
                "POST",
                &format!("{API}/resources/tags"),
                "admin",
                &[],
                Body::Json(json!({ "name": name })),
                &[(&format!("tag:{name}"), "/data/id")],
            )
            .await;
        assert_eq!(tag.status, 201, "{}", tag.text);
    }
    let mut ids = BTreeMap::new();
    for n in 1..=SHIPMENTS {
        let reference = format!("S-{n}");
        let made = c
            .http(
                "POST",
                &format!("{API}/resources/shipments"),
                "admin",
                &[],
                Body::Json(json!({ "reference": reference, "status": "pending" })),
                &[(&format!("id:{reference}"), "/data/id")],
            )
            .await;
        assert_eq!(made.status, 201, "{}", made.text);
        ids.insert(
            reference.clone(),
            c.captured(&format!("id:{reference}")).expect("an id").to_owned(),
        );
    }
    let id = |reference: &str| ids[reference].clone();
    let note = c
        .http(
            "POST",
            &format!("{API}/resources/notes"),
            "admin",
            &[],
            Body::Json(json!({ "body": "Dock 4 only." })),
            &[],
        )
        .await;
    assert_eq!(note.status, 201, "{}", note.text);

    let mut items = Vec::new();
    let mut item = |name: &str, kind: &str, ids: Value, note: &str| {
        items.push(json!({ "item": name, "kind": kind, "ids": ids, "note": note }));
    };

    // Four pending approvals: an action, a queued action, a relation change and a permanent delete.
    let direct = c
        .http(
            "POST",
            &format!("{API}/resources/shipments/actions/mark_delivered"),
            "agent",
            &[],
            Body::Json(json!({ "target_ids": [id("S-1")] })),
            &[],
        )
        .await;
    assert_eq!(direct.status, 202, "{}", direct.text);
    item(
        "approval.direct",
        "approval",
        json!({ "approval": direct.at("/approval_id"), "shipment": "S-1" }),
        "mark_delivered, pending",
    );
    let queued = c
        .http(
            "POST",
            &format!("{API}/resources/shipments/actions/recalculate"),
            "delegate",
            &[],
            Body::Json(json!({ "target_ids": [id("S-2")] })),
            &[],
        )
        .await;
    assert_eq!(queued.status, 202, "{}", queued.text);
    assert_eq!(queued.json["status"], "pending_approval", "{}", queued.text);
    item(
        "approval.queued",
        "approval",
        json!({ "approval": queued.at("/approval_id"), "shipment": "S-2" }),
        "recalculate (queued), waiting for its owner",
    );
    let relation = c
        .http(
            "POST",
            &format!("{API}/resources/shipments/actions/@attach.tags"),
            "agent",
            &[],
            Body::Json(json!({ "target_ids": [id("S-3")], "input": { "ids": [c.captured("tag:fragile")] } })),
            &[],
        )
        .await;
    assert_eq!(relation.status, 202, "{}", relation.text);
    item(
        "approval.relation",
        "approval",
        json!({ "approval": relation.at("/approval_id"), "shipment": "S-3" }),
        "@attach.tags, pending",
    );
    let trashed = c
        .http(
            "DELETE",
            &format!("{API}/resources/shipments/records/{}", id("S-4")),
            "admin",
            &[],
            Body::None,
            &[],
        )
        .await;
    assert_eq!(trashed.status, 204, "{}", trashed.text);
    let delete = c
        .http(
            "POST",
            &format!("{API}/resources/shipments/actions/@force_delete"),
            "delegate",
            &[],
            Body::Json(json!({ "target_ids": [id("S-4")] })),
            &[],
        )
        .await;
    assert_eq!(delete.status, 202, "{}", delete.text);
    assert_eq!(delete.json["confirm_by"], "user:2", "{}", delete.text);
    item(
        "approval.delete",
        "approval",
        json!({ "approval": delete.at("/approval_id"), "shipment": "S-4" }),
        "@force_delete, waiting for its owner",
    );

    // A queued run nobody delivered.
    let waiting_run = c
        .http(
            "POST",
            &format!("{API}/resources/shipments/actions/recalculate"),
            "admin",
            &[],
            Body::Json(json!({ "target_ids": [id("S-5")] })),
            &[],
        )
        .await;
    assert_eq!(waiting_run.status, 202, "{}", waiting_run.text);
    assert_eq!(waiting_run.json["status"], "queued", "{}", waiting_run.text);
    item(
        "run.queued",
        "run",
        json!({ "run": waiting_run.at("/run_id"), "shipment": "S-5" }),
        "recalculate, queued",
    );

    // An artifact, a token, an uploaded file.
    let exported = c
        .http(
            "POST",
            &format!("{API}/resources/shipments/actions/export_manifest"),
            "admin",
            &[],
            Body::Json(json!({})),
            &[],
        )
        .await;
    assert_eq!(exported.status, 200, "{}", exported.text);
    let url = exported.at("/download/url").expect("a download link");
    let bytes = app.get(&url).token(&tokens["admin"]).await.text();
    item(
        "artifact",
        "artifact",
        json!({ "url": url, "bytes": bytes }),
        "export_manifest's file",
    );
    let personal = app
        .post("/admin/api/v2/tokens")
        .acting_as(&people.ops)
        .json(json!({ "name": "ops-bot", "access_mode": "standard", "roles": ["ops"], "idempotency_key": "fixture-personal-token" }))
        .await;
    assert_eq!(personal.status(), 201, "{}", personal.text());
    let secret = personal.json()["reveal"]["value"]
        .as_str()
        .unwrap_or_else(|| panic!("a secret: {}", personal.text()))
        .to_owned();
    item("token", "token", json!({ "secret": secret }), "a personal token");
    let label = b"LABEL S-6\n";
    let upload = c
        .http(
            "POST",
            &format!("{API}/uploads"),
            "admin",
            &[],
            Body::Multipart(vec![
                Part::text("resource", "shipments"),
                Part::text("field", "label"),
                Part::file("file", "label.txt", "text/plain", label),
            ]),
            &[("upload:label", "/upload")],
        )
        .await;
    assert_eq!(upload.status, 201, "{}", upload.text);
    let labelled = c
        .http(
            "PATCH",
            &format!("{API}/resources/shipments/records/{}", id("S-6")),
            "admin",
            &[],
            Body::Json(json!({ "label": { "upload": "{upload:label}" } })),
            &[],
        )
        .await;
    assert_eq!(labelled.status, 200, "{}", labelled.text);
    item(
        "upload",
        "upload",
        json!({ "shipment": id("S-6"), "bytes": String::from_utf8_lossy(label) }),
        "S-6's label",
    );

    // The approval notices the four requests wrote, as the admin sees them.
    let notices = c
        .http("GET", &format!("{API}/notifications"), "admin", &[], Body::None, &[])
        .await;
    assert_eq!(notices.status, 200, "{}", notices.text);
    let notice_ids: Vec<Value> = notices.json["data"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|notice| notice["id"].clone())
        .collect();
    assert!(!notice_ids.is_empty(), "approval notices: {}", notices.text);
    item(
        "notification",
        "notification",
        json!({ "ids": notice_ids }),
        "approval requested notices",
    );

    // Two import checks: one left waiting for its commit, one committed and interrupted.
    let waiting = checked(&mut c, "waiting.csv", &csv("J", 2)).await;
    item(
        "import.waiting",
        "run",
        json!({ "check": waiting }),
        "a succeeded check awaiting its commit",
    );
    let partial_check = checked(&mut c, "partial.csv", &csv("I", 12)).await;
    let commit = c
        .http(
            "POST",
            &format!("{API}/resources/shipments/actions/@import"),
            "admin",
            &[],
            Body::Json(json!({ "input": { "check": partial_check } })),
            &[],
        )
        .await;
    assert_eq!(commit.status, 202, "{}", commit.text);
    let partial = commit.at("/run_id").expect("a commit run");
    gates::IMPORT.arm_after(10);
    interrupted(&app, &partial, &gates::IMPORT).await;
    item(
        "import.partial",
        "run",
        json!({ "run": partial, "check": partial_check }),
        "running, first chunk committed",
    );

    // A queued run interrupted after its first chunk.
    let rebuild = c
        .http(
            "POST",
            &format!("{API}/resources/shipments/actions/rebuild_routes"),
            "admin",
            &[],
            // Every shipment no pending request names: S-6 to S-8.
            Body::Json(json!({ "target_query": { "filters": { "reference": { "in": ["S-6", "S-7", "S-8"] } } } })),
            &[],
        )
        .await;
    assert_eq!(rebuild.status, 202, "{}", rebuild.text);
    let rebuilt = rebuild.at("/run_id").expect("a run");
    gates::ROUTES.arm();
    interrupted(&app, &rebuilt, &gates::ROUTES).await;
    item(
        "run.interrupted",
        "run",
        json!({ "run": rebuilt }),
        "running, first chunk committed",
    );

    // The interrupted runs' heartbeats stopped: with the clock moved on, a live one would write
    // the new time within one beat.
    app.travel_to(
        support::t0()
            .checked_add(laravel::time::SignedDuration::from_secs(5))
            .expect("a time"),
    );
    tokio::time::sleep(Duration::from_secs(6)).await;
    for id in [&partial, &rebuilt] {
        let row = run(&app, id).await;
        assert_eq!(status(&row.status), "running", "run {id}");
        assert_eq!(row.heartbeat_at, Some(support::t0()), "run {id}'s heartbeat stopped");
    }
    app.travel_to(support::t0());
    drop(queue);

    // Which rows hold a contract, as this release stored them.
    for entry in &mut items {
        let (table, key) = match entry["kind"].as_str() {
            Some("approval") => ("backroom_approvals", "/ids/approval"),
            Some("run") => (
                "backroom_runs",
                if entry["ids"]["run"].is_null() {
                    "/ids/check"
                } else {
                    "/ids/run"
                },
            ),
            _ => {
                entry["has_contract"] = json!(false);
                continue;
            }
        };
        let id = entry
            .pointer(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        entry["has_contract"] = json!(row_has_contract(&app, table, &id, stores_contract).await);
    }
    let snapshot = snapshot(&app).await;
    let recorded = json!({
        "producer": { "sha": std::env::var("UPGRADE_SHA").unwrap_or_default(), "stores_contract": stores_contract },
        "items": items,
        "snapshot": snapshot,
    });
    std::fs::write(
        state.join("items.json"),
        serde_json::to_string_pretty(&recorded).expect("JSON"),
    )
    .expect("items.json written");
    // The files as generated: `upgrade` restores them to the same disk root, as a deploy keeps it.
    let _ = std::fs::remove_dir_all(state.join("files"));
    copy_dir(&base.join("storage"), &state.join("files"));

    close(&app).await;
    record_requests(&state).await;
}

/// Closes `app`'s connections, so SQLite writes its log back into the database file.
async fn close(app: &Application) {
    app.scope(async || {
        laravel::db::default_connection()?.close().await;
        Ok::<_, laravel::Error>(())
    })
    .await
    .expect("closed");
}

/// The baseline client's requests, on a database of their own (`requests/`), for `replay`.
async fn record_requests(state: &Path) {
    let dir = state.join("requests");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("the recording's directory");
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    let app = support::app_on(&url, &dir.join("app")).create();
    app.command("migrate:fresh").await.assert_successful();
    app.travel_to(support::t0());
    let queue = app.scope(async || laravel::queue::fake()).await;
    support::people(&app).await;
    let tokens = support::tokens(&app).await;
    let mut c = Client::new(&app, &tokens, Some(dir.join("files"))).script();
    support::script::requests(&mut c).await;
    drop(queue);
    assert!(
        c.failures().is_empty(),
        "the client script's own outcomes and facts must hold where it is recorded:\n{}",
        c.failures().join("\n")
    );
    std::fs::write(
        dir.join("events.json"),
        serde_json::to_string_pretty(c.events()).expect("JSON"),
    )
    .expect("events.json written");
    close(&app).await;
}

#[laravel::test]
#[ignore = "run by scripts/compat"]
async fn replay() {
    let state = state_dir();
    let dir = state.join("requests");
    let events: Vec<Value> =
        serde_json::from_str(&std::fs::read_to_string(dir.join("events.json")).expect("events.json"))
            .expect("a recording");
    let work = support::scratch_dir("replay");
    let url = format!("sqlite://{}?mode=rwc", work.join("db.sqlite").display());
    let app = support::app_on(&url, &work.join("app")).create();
    app.command("migrate").await.assert_successful();
    app.travel_to(support::t0());
    let queue = app.scope(async || laravel::queue::fake()).await;
    support::people(&app).await;
    let tokens = support::tokens(&app).await;
    let mut c = Client::new(&app, &tokens, None);
    let (lines, breaks) = c.replay(&events, &dir.join("files")).await;
    drop(queue);
    let report = lines.join("\n");
    std::fs::write(state.join("replay.txt"), format!("{report}\n")).expect("the replay report");
    println!("{report}");
    assert_eq!(breaks, 0, "{breaks} recorded requests broke:\n{report}");
}

/// Which expectations apply: chosen from what the producer and the candidate store, never from a
/// restored row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Case {
    /// Both or neither store contracts.
    Normal,
    /// The producer predates contracts; the candidate stores them.
    PreContract,
}

impl Case {
    fn name(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::PreContract => "pre-contract",
        }
    }
}

/// The failures of one item, printed with its name.
struct Report {
    case: Case,
    lines: Vec<String>,
    failed: usize,
}

impl Report {
    fn item(&mut self, name: &str, problems: Vec<String>) {
        if problems.is_empty() {
            self.lines.push(format!("PASS {name} ({})", self.case.name()));
        } else {
            self.failed += 1;
            self.lines
                .push(format!("FAIL {name} ({}): {}", self.case.name(), problems.join("; ")));
        }
    }
}

/// Collects `what` as a problem unless `ok`.
macro_rules! check {
    ($problems:ident, $ok:expr, $($what:tt)+) => {
        if !$ok {
            $problems.push(format!($($what)+));
        }
    };
}

fn item<'a>(items: &'a [Value], name: &str) -> &'a Value {
    items
        .iter()
        .find(|item| item["item"] == name)
        .unwrap_or_else(|| panic!("items.json has no {name}"))
}

fn ids_of(item: &Value, key: &str) -> String {
    item["ids"][key].as_str().unwrap_or_default().to_owned()
}

/// The ids of the pushed runs, in order.
fn pushed(queue: &laravel::queue::QueueFake) -> Vec<String> {
    queue
        .pushed::<RunJob>()
        .iter()
        .map(|pushed| pushed.job().run_id.clone())
        .collect()
}

/// A fresh candidate process must be able to inspect the producer's tables before
/// the migration runner touches them. Compare privately, without printing stored values.
type Rows = std::collections::BTreeMap<String, Vec<Vec<Option<String>>>>;

async fn database_snapshot(app: &Application) -> Rows {
    app.scope(async || {
        let db = laravel::db::default_connection()?;
        let mysql = matches!(db.driver(), laravel::db::Driver::MySql | laravel::db::Driver::MariaDb);
        let quote = if mysql { '`' } else { '"' };
        let ty = if mysql { "CHAR" } else { "TEXT" };
        let name = |ident: &str| {
            assert!(ident.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'));
            format!("{quote}{ident}{quote}")
        };
        let mut tables = Rows::new();
        for table in db.schema().tables().await? {
            let columns = db.schema().columns(&table.name).await?;
            let projection = columns
                .iter()
                .map(|column| format!("CAST({} AS {ty})", name(&column.name)))
                .collect::<Vec<_>>()
                .join(",");
            let query = format!("SELECT {projection} FROM {}", name(&table.name));
            let mut rows = Vec::new();
            for row in db.query(laravel::db::AssertSqlSafe(query)).select().await? {
                rows.push(
                    (0..row.len())
                        .map(|i| row.try_get::<Option<String>>(i))
                        .collect::<laravel::Result<Vec<_>>>()?,
                );
            }
            rows.sort();
            tables.insert(table.name, rows);
        }
        Ok::<_, laravel::Error>(tables)
    })
    .await
    .expect("snapshot every stored row")
}

fn file_snapshot(root: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    let mut files = std::collections::BTreeMap::new();
    for entry in std::fs::read_dir(root).expect("restored storage") {
        let path = entry.expect("stored entry").path();
        if path.is_dir() {
            files.extend(file_snapshot(&path));
        } else {
            files.insert(path.clone(), std::fs::read(path).expect("stored file"));
        }
    }
    files
}

async fn preflight_before_migrate(app: &Application, storage: &Path, queue: &laravel::queue::QueueFake) {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    };
    let db = database_snapshot(app).await;
    let files = file_snapshot(storage);
    let jobs = pushed(queue);
    let active = Arc::new(AtomicBool::new(true));
    let writes = Arc::new(AtomicBool::new(false));
    let reads = Arc::new(AtomicUsize::new(0));
    let observing = Arc::clone(&active);
    let modified = Arc::clone(&writes);
    let counted = Arc::clone(&reads);
    app.scope(async move || {
        laravel::db::listen(move |info| {
            if !observing.load(Ordering::SeqCst) {
                return;
            }
            match info
                .sql
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .to_ascii_uppercase()
                .as_str()
            {
                "INSERT" | "UPDATE" | "DELETE" | "REPLACE" | "CREATE" | "ALTER" | "DROP" | "TRUNCATE" | "MERGE" => {
                    modified.store(true, Ordering::SeqCst)
                }
                "SELECT" => {
                    counted.fetch_add(1, Ordering::SeqCst);
                }
                _ => {}
            }
        });
    })
    .await;
    let preflight = app.command("backroom:preflight --json").await;
    active.store(false, Ordering::SeqCst);
    preflight.assert_successful();
    let report: Value = serde_json::from_str(preflight.output()).expect("one preflight object");
    assert_eq!(report["scope"], "declarations_limits_and_grants");
    assert_eq!(report["unreadable"], 0);
    if db.contains_key("backroom_runs") && has_contract_column(app).await {
        assert_eq!(report["migration_required"], json!([]));
        for (kind, expected) in [("approval", 4), ("queued", 1), ("running", 2), ("import_check", 1)] {
            let count: u64 = report["groups"]
                .as_array()
                .expect("groups")
                .iter()
                .filter(|g| g["kind"] == kind)
                .map(|g| g["count"].as_u64().unwrap())
                .sum();
            assert_eq!(count, expected, "{kind}");
        }
    }
    assert!(reads.load(Ordering::SeqCst) > 0, "the listener observed preflight");
    assert!(!writes.load(Ordering::SeqCst), "preflight attempted a change");
    assert!(db == database_snapshot(app).await, "stored rows changed");
    assert!(files == file_snapshot(storage), "managed files changed");
    assert!(jobs == pushed(queue), "queued jobs changed");
    app.command("migrate").await.assert_successful();
}

#[laravel::test]
#[ignore = "run by scripts/upgrade-test"]
async fn upgrade() {
    let state = state_dir();
    let recorded: Value = serde_json::from_str(&std::fs::read_to_string(state.join("items.json")).expect("items.json"))
        .expect("a recording");
    let items = recorded["items"].as_array().cloned().unwrap_or_default();
    // The same disk root as the generator's: a deploy keeps its storage where it was.
    let base = state.join("app");
    let _ = std::fs::remove_dir_all(base.join("storage"));
    copy_dir(&state.join("files"), &base.join("storage"));
    let app = support::app_on(&env("UPGRADE_DATABASE_URL"), &base).create();
    app.travel_to(support::t0());
    let queue = app.scope(async || laravel::queue::fake()).await;
    preflight_before_migrate(&app, &base.join("storage"), &queue).await;

    let producer = recorded["producer"]["stores_contract"].as_bool().unwrap_or(false);
    let candidate = has_contract_column(&app).await;
    let case = match (producer, candidate) {
        (false, true) => Case::PreContract,
        (true, false) => panic!("UNSUPPORTED: the state stores contracts and this release doesn't (a downgrade)"),
        _ => Case::Normal,
    };
    let mut report = Report {
        case,
        lines: vec!["PASS preflight before migrate".to_owned()],
        failed: 0,
    };

    // The restore kept the producer's facts.
    if std::env::var("UPGRADE_CORRUPT_ONE").is_ok_and(|on| on == "1") {
        corrupt_one(&app, &items).await;
    }
    for entry in &items {
        if entry["has_contract"] != true {
            continue;
        }
        let (table, id) = match entry["kind"].as_str() {
            Some("approval") => ("backroom_approvals", ids_of(entry, "approval")),
            _ => (
                "backroom_runs",
                entry["ids"]["run"]
                    .as_str()
                    .or(entry["ids"]["check"].as_str())
                    .unwrap_or_default()
                    .to_owned(),
            ),
        };
        if !row_has_contract(&app, table, &id, candidate).await {
            report
                .lines
                .push(format!("RESTORE {}: its contract was lost", entry["item"]));
            report.failed += 1;
        }
    }
    if report.failed > 0 {
        panic!("the restore lost recorded state:\n{}", report.lines.join("\n"));
    }

    let tokens = support::tokens(&app).await;
    let admin = tokens["admin"].clone();
    let ops = app
        .scope(async || fixture::models::User::find_or_fail(2).await)
        .await
        .expect("the ops person");
    let before = recorded["snapshot"].clone();

    // Reconcile past the lost-worker limit: the interrupted runs end.
    let lost_at = support::t0()
        .checked_add(laravel::time::SignedDuration::from_secs(61))
        .expect("a time");
    app.travel_to(lost_at);
    app.scope(async || backroom::runs::reconcile().await)
        .await
        .expect("reconcile");

    for name in ["run.interrupted", "import.partial"] {
        let entry = item(&items, name);
        let row = run(&app, &ids_of(entry, "run")).await;
        let mut problems = Vec::new();
        check!(
            problems,
            status(&row.status) == "failed",
            "status {}",
            status(&row.status)
        );
        check!(
            problems,
            run_error(&row).as_deref() == Some("worker_lost"),
            "error {:?}",
            run_error(&row)
        );
        report.item(name, problems);
    }
    {
        let now = snapshot(&app).await;
        let mut problems = Vec::new();
        let bumped: Vec<&Value> = now["shipments"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|row| row["route_version"] != 0)
            .collect();
        check!(
            problems,
            bumped.len() == 2,
            "{} shipments rebuilt, the first chunk is 2",
            bumped.len()
        );
        check!(
            problems,
            bumped.iter().all(|row| row["route_version"] == 1),
            "a rebuilt shipment was rebuilt again"
        );
        report.item("run.interrupted: committed chunk kept once", problems);
        let mut problems = Vec::new();
        for n in 1..=12 {
            let reference = format!("I-{n:02}");
            let present = shipment(&now, &reference).is_some();
            check!(problems, present == (n <= 10), "{reference} present: {present}");
        }
        report.item("import.partial: chunk 1 kept, chunk 2 rolled back", problems);
    }

    // The import slot is free again: a fresh file checks and commits.
    let mut c = Client::new(&app, &tokens, None);
    {
        let mut problems = Vec::new();
        let check = checked(&mut c, "fresh.csv", &csv("K", 2)).await;
        let commit = c
            .http(
                "POST",
                &format!("{API}/resources/shipments/actions/@import"),
                "admin",
                &[],
                Body::Json(json!({ "input": { "check": check } })),
                &[("run:fresh", "/run_id")],
            )
            .await;
        check!(
            problems,
            commit.status == 202,
            "commit {} {}",
            commit.status,
            commit.text
        );
        if commit.status == 202 {
            c.deliver("run:fresh").await;
            let row = run(&app, &c.captured("run:fresh").unwrap_or_default()).await;
            check!(
                problems,
                status(&row.status) == "succeeded",
                "status {} {:?}",
                status(&row.status),
                row.error_json
            );
        }
        report.item("import.fresh", problems);
    }
    {
        let entry = item(&items, "import.waiting");
        let mut problems = Vec::new();
        let commit = c
            .http(
                "POST",
                &format!("{API}/resources/shipments/actions/@import"),
                "admin",
                &[],
                Body::Json(json!({ "input": { "check": ids_of(entry, "check") } })),
                &[("run:waiting", "/run_id")],
            )
            .await;
        match case {
            Case::PreContract => {
                check!(
                    problems,
                    commit.status == 409,
                    "status {} {}",
                    commit.status,
                    commit.text
                );
                // The refusal is a conflict; its key says which.
                let key = commit.json.pointer("/error/key").and_then(Value::as_str);
                check!(problems, key == Some("refusal.contract_missing"), "key {key:?}");
            }
            Case::Normal => {
                check!(
                    problems,
                    commit.status == 202,
                    "status {} {}",
                    commit.status,
                    commit.text
                );
                if commit.status == 202 {
                    c.deliver("run:waiting").await;
                    let row = run(&app, &c.captured("run:waiting").unwrap_or_default()).await;
                    check!(
                        problems,
                        status(&row.status) == "succeeded",
                        "status {}",
                        status(&row.status)
                    );
                    let now = snapshot(&app).await;
                    check!(
                        problems,
                        shipment(&now, "J-01").is_some() && shipment(&now, "J-02").is_some(),
                        "the checked rows weren't written"
                    );
                }
            }
        }
        report.item("import.waiting", problems);
    }

    // The queued run nobody delivered: re-pushed after two minutes, then delivered.
    {
        let entry = item(&items, "run.queued");
        let id = ids_of(entry, "run");
        let mut problems = Vec::new();
        app.travel_to(
            support::t0()
                .checked_add(laravel::time::SignedDuration::from_secs(121))
                .expect("a time"),
        );
        app.scope(async || backroom::runs::reconcile().await)
            .await
            .expect("reconcile");
        check!(
            problems,
            pushed(&queue).contains(&id),
            "no re-push of {id}: {:?}",
            pushed(&queue)
        );
        let id_ = id.clone();
        app.scope(async move || backroom::runs::execute(&id_).await)
            .await
            .expect("a delivery");
        let row = run(&app, &id).await;
        let now = snapshot(&app).await;
        let recalculated = shipment(&now, "S-5").map(|row| row["recalculations"].clone());
        match case {
            Case::PreContract => {
                check!(
                    problems,
                    status(&row.status) == "stale",
                    "status {}",
                    status(&row.status)
                );
                check!(
                    problems,
                    run_error(&row).as_deref() == Some("contract_missing"),
                    "error {:?}",
                    run_error(&row)
                );
                check!(
                    problems,
                    recalculated == Some(json!(0)),
                    "S-5 recalculated {recalculated:?}"
                );
            }
            Case::Normal => {
                check!(
                    problems,
                    status(&row.status) == "succeeded",
                    "status {} {:?}",
                    status(&row.status),
                    row.error_json
                );
                check!(
                    problems,
                    recalculated == Some(json!(1)),
                    "S-5 recalculated {recalculated:?}"
                );
            }
        }
        report.item("run.queued", problems);
    }

    // The four pending approvals.
    let approve = async |id: &str, as_owner: bool| {
        let path = format!("/approvals/{id}/approve");
        if as_owner {
            app.post(format!("/admin/api/v2{path}"))
                .acting_as(&ops)
                .json(json!({}))
                .await
        } else {
            app.post(format!("{API}{path}")).token(&admin).json(json!({})).await
        }
    };
    for (name, reference, owner) in [
        ("approval.direct", "S-1", false),
        ("approval.queued", "S-2", true),
        ("approval.relation", "S-3", false),
        ("approval.delete", "S-4", true),
    ] {
        let entry = item(&items, name);
        let id = ids_of(entry, "approval");
        let mut problems = Vec::new();
        let pushes = pushed(&queue).len();
        let reply = approve(&id, owner).await;
        let decided = approval(&app, &id).await;
        let now = snapshot(&app).await;
        let row = shipment(&now, reference).cloned().unwrap_or(Value::Null);
        let was = shipment(&before, reference).cloned().unwrap_or(Value::Null);
        match case {
            Case::PreContract => {
                check!(
                    problems,
                    reply.status().as_u16() == 409,
                    "status {} {}",
                    reply.status(),
                    reply.text()
                );
                check!(
                    problems,
                    status(&decided.status) == "stale",
                    "approval {}",
                    status(&decided.status)
                );
                check!(
                    problems,
                    decided.decision_reason.as_deref() == Some("contract_missing"),
                    "reason {:?}",
                    decided.decision_reason
                );
                check!(problems, row == was, "{reference} changed: {row}");
                check!(problems, pushed(&queue).len() == pushes, "a run was queued");
            }
            Case::Normal => {
                check!(
                    problems,
                    reply.status().is_success(),
                    "status {} {}",
                    reply.status(),
                    reply.text()
                );
                match name {
                    "approval.direct" => {
                        check!(
                            problems,
                            status(&decided.status) == "executed",
                            "approval {}",
                            status(&decided.status)
                        );
                        check!(problems, row["deliveries"] == 1, "{reference}: {row}");
                    }
                    "approval.queued" => {
                        check!(
                            problems,
                            status(&decided.status) == "approved",
                            "approval {}",
                            status(&decided.status)
                        );
                        match decided.run_id.clone() {
                            Some(run_id) => {
                                let id_ = run_id.clone();
                                app.scope(async move || backroom::runs::execute(&id_).await)
                                    .await
                                    .expect("a delivery");
                                let ran = run(&app, &run_id).await;
                                check!(
                                    problems,
                                    status(&ran.status) == "succeeded",
                                    "run {}",
                                    status(&ran.status)
                                );
                                let now = snapshot(&app).await;
                                let after = shipment(&now, reference).cloned().unwrap_or(Value::Null);
                                check!(problems, after["recalculations"] == 1, "{reference}: {after}");
                            }
                            None => problems.push("no run".to_owned()),
                        }
                    }
                    "approval.relation" => {
                        check!(
                            problems,
                            status(&decided.status) == "executed",
                            "approval {}",
                            status(&decided.status)
                        );
                        let links = now["shipment_tag"]
                            .as_array()
                            .map(|links| links.iter().filter(|link| link[0] == reference).count());
                        check!(problems, links == Some(1), "{reference} links: {links:?}");
                    }
                    _ => {
                        check!(
                            problems,
                            status(&decided.status) == "executed",
                            "approval {}",
                            status(&decided.status)
                        );
                        check!(problems, row.is_null(), "{reference}: {row}");
                    }
                }
            }
        }
        report.item(name, problems);
    }

    // What the state holds besides runs and approvals.
    {
        let entry = item(&items, "artifact");
        let reply = app.get(ids_of(entry, "url")).token(&admin).await;
        let mut problems = Vec::new();
        check!(problems, reply.status().as_u16() == 200, "status {}", reply.status());
        check!(problems, reply.text() == ids_of(entry, "bytes"), "other bytes");
        report.item("artifact", problems);
    }
    {
        let entry = item(&items, "token");
        let reply = app.get(format!("{API}/schema")).token(ids_of(entry, "secret")).await;
        let mut problems = Vec::new();
        check!(problems, reply.status().as_u16() == 200, "status {}", reply.status());
        report.item("token", problems);
    }
    {
        let entry = item(&items, "notification");
        let reply = app.get(format!("{API}/notifications")).token(&admin).await;
        let listed = reply.json();
        let mut problems = Vec::new();
        check!(problems, reply.status().as_u16() == 200, "status {}", reply.status());
        for id in entry["ids"]["ids"].as_array().into_iter().flatten() {
            let notice = listed["data"]
                .as_array()
                .and_then(|data| data.iter().find(|notice| &notice["id"] == id));
            match notice {
                None => problems.push(format!("notice {id} is gone")),
                Some(notice) => {
                    let link = notice["link"]["href"].as_str().unwrap_or_default();
                    check!(
                        problems,
                        link.starts_with("/admin/"),
                        "notice {id} has no link: {notice}"
                    );
                }
            }
        }
        report.item("notification", problems);
    }
    {
        let entry = item(&items, "upload");
        let id = ids_of(entry, "shipment");
        let record = app
            .get(format!("{API}/resources/shipments/records/{id}"))
            .token(&admin)
            .await
            .json();
        let mut problems = Vec::new();
        check!(
            problems,
            record["data"]["label"]["name"] == "label.txt",
            "the label: {}",
            record["data"]["label"]
        );
        let file = app
            .get(format!("{API}/resources/shipments/records/{id}/files/label"))
            .token(&admin)
            .await;
        check!(problems, file.status().as_u16() == 200, "status {}", file.status());
        check!(problems, file.text() == ids_of(entry, "bytes"), "other bytes");
        report.item("upload", problems);
    }

    // Nothing else changed, and nothing is left half done.
    {
        let now = snapshot(&app).await;
        let touched: BTreeSet<&str> = ["S-1", "S-2", "S-3", "S-4", "S-5"].into();
        let mut problems = Vec::new();
        let keyed = |snapshot: &Value| -> BTreeMap<String, Value> {
            snapshot["shipments"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|row| (row["reference"].as_str().unwrap_or_default().to_owned(), row.clone()))
                .collect()
        };
        let (was, is) = (keyed(&before), keyed(&now));
        for (reference, row) in &was {
            if touched.contains(reference.as_str()) {
                continue;
            }
            check!(
                problems,
                is.get(reference) == Some(row),
                "{reference} changed: {:?}",
                is.get(reference)
            );
        }
        for reference in is.keys() {
            let new_by_a_step = ["J-", "K-"].iter().any(|prefix| reference.starts_with(prefix));
            check!(
                problems,
                was.contains_key(reference) || new_by_a_step,
                "{reference} appeared"
            );
        }
        let other_links = |snapshot: &Value| -> Vec<Value> {
            snapshot["shipment_tag"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|link| link[0] != "S-3")
                .cloned()
                .collect()
        };
        check!(
            problems,
            other_links(&before) == other_links(&now),
            "shipment_tag changed"
        );
        check!(problems, before["notes"] == now["notes"], "notes changed");
        let open = app
            .scope(async || {
                laravel::db::default_connection()?
                    .query("select count(*) from backroom_runs where status in ('queued', 'running')")
                    .scalar::<i64>()
                    .await
            })
            .await
            .expect("a count");
        check!(problems, open == Some(0), "{open:?} runs still queued or running");
        let pending = app
            .scope(async || {
                laravel::db::default_connection()?
                    .query("select count(*) from backroom_approvals where status in ('pending', 'executing')")
                    .scalar::<i64>()
                    .await
            })
            .await
            .expect("a count");
        check!(problems, pending == Some(0), "{pending:?} approvals still pending");
        report.item("global", problems);
    }

    let text = report.lines.join("\n");
    std::fs::write(state.join("upgrade.txt"), format!("{text}\n")).expect("the report");
    println!("{text}");
    assert_eq!(report.failed, 0, "{} upgrade items failed:\n{text}", report.failed);
}

/// Nulls the first recorded contract, as a restore that lost it would.
async fn corrupt_one(app: &Application, items: &[Value]) {
    let Some(entry) = items.iter().find(|entry| entry["has_contract"] == true) else {
        panic!("UPGRADE_CORRUPT_ONE: the state holds no contract to null");
    };
    let (table, id) = match entry["kind"].as_str() {
        Some("approval") => ("backroom_approvals", ids_of(entry, "approval")),
        _ => (
            "backroom_runs",
            entry["ids"]["run"]
                .as_str()
                .or(entry["ids"]["check"].as_str())
                .unwrap_or_default()
                .to_owned(),
        ),
    };
    app.scope(async move || {
        laravel::db::table(table)
            .filter(laravel::db::col("id").eq(id))
            .update(laravel::db::values! { contract_json: None::<String> })
            .await
    })
    .await
    .expect("a contract nulled");
}
