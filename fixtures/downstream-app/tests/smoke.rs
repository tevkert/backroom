//! The fixture app boots and serves each public surface it uses, on SQLite with the `sync` queue.

mod support;

use laravel::testing::prelude::*;
use serde_json::{Value, json};

use support::{API, Body, Client, Part};

#[laravel::test]
async fn the_app_boots_and_serves_its_surfaces() {
    let base = support::scratch_dir("smoke");
    let url = format!("sqlite://{}?mode=rwc", base.join("smoke.sqlite").display());
    let app = support::app_on(&url, &base).create();
    app.command("migrate").await.assert_successful();
    support::people(&app).await;
    let tokens = support::tokens(&app).await;
    let mut client = Client::new(&app, &tokens, None);

    let schema = client
        .http("GET", &format!("{API}/schema"), "admin", &[], Body::None, &[])
        .await;
    assert_eq!(schema.status, 200, "{}", schema.text);

    // A model resource: create, read, update with the version read.
    let created = client
        .http(
            "POST",
            &format!("{API}/resources/shipments"),
            "admin",
            &[],
            Body::Json(json!({ "reference": "SMOKE-1", "status": "pending" })),
            &[("id:s", "/data/id")],
        )
        .await;
    assert_eq!(created.status, 201, "{}", created.text);
    let read = client
        .http(
            "GET",
            &format!("{API}/resources/shipments/records/{{id:s}}"),
            "admin",
            &[],
            Body::None,
            &[("version:s", "/version")],
        )
        .await;
    assert_eq!(read.status, 200, "{}", read.text);
    let updated = client
        .http(
            "PATCH",
            &format!("{API}/resources/shipments/records/{{id:s}}"),
            "admin",
            &[("If-Match", "{version:s}")],
            Body::Json(json!({ "status": "delivered" })),
            &[],
        )
        .await;
    assert_eq!(updated.status, 200, "{}", updated.text);

    // A direct action that returns a file.
    let exported = client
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
    let url = exported
        .at("/download/url")
        .unwrap_or_else(|| panic!("a download link: {}", exported.text));
    let file = app.get(url).token(&tokens["admin"]).await;
    assert_eq!(file.status(), 200);
    assert_eq!(file.text(), "reference,status\nSMOKE-1,delivered\n");

    // A queued action, run at once by the `sync` queue.
    let queued = client
        .http(
            "POST",
            &format!("{API}/resources/shipments/actions/rebuild_routes"),
            "admin",
            &[],
            Body::Json(json!({ "target_ids": ["{id:s}"] })),
            &[("run:r", "/run_id")],
        )
        .await;
    assert_eq!(queued.status, 202, "{}", queued.text);
    let run = client
        .http("GET", &format!("{API}/runs/{{run:r}}"), "admin", &[], Body::None, &[])
        .await;
    assert_eq!(run.json["data"]["status"], "succeeded", "{}", run.text);

    // The app's own store.
    let note = client
        .http(
            "POST",
            &format!("{API}/resources/notes"),
            "admin",
            &[],
            Body::Json(json!({ "body": "Call ahead." })),
            &[],
        )
        .await;
    assert_eq!(note.status, 201, "{}", note.text);
    let notes = client
        .http("GET", &format!("{API}/resources/notes"), "admin", &[], Body::None, &[])
        .await;
    assert_eq!(notes.json["data"].as_array().map(Vec::len), Some(1), "{}", notes.text);

    // An upload into a file field.
    let upload = client
        .http(
            "POST",
            &format!("{API}/uploads"),
            "admin",
            &[],
            Body::Multipart(vec![
                Part::text("resource", "shipments"),
                Part::text("field", "label"),
                Part::file("file", "label.txt", "text/plain", b"LABEL SMOKE-1\n"),
            ]),
            &[("upload:l", "/upload")],
        )
        .await;
    assert_eq!(upload.status, 201, "{}", upload.text);

    // The page with its widget, and the settings section.
    let schema = schema.json;
    let pages = pages(&schema);
    assert!(pages.iter().any(|page| page == "dispatch"), "{pages:?}");
    let items = app
        .get(format!("{API}/pages/dispatch/items"))
        .token(&tokens["admin"])
        .await;
    assert_eq!(items.status(), 200, "{}", items.text());
    let (page, section) =
        settings_section(&schema).unwrap_or_else(|| panic!("a settings section: {}", schema["pages"]));
    let settings = app
        .get(format!("{API}/pages/{page}/sections/{section}"))
        .token(&tokens["admin"])
        .await;
    assert_eq!(settings.status(), 200, "{}", settings.text());
    assert_eq!(settings.json()["data"]["greeting"], "Hello", "{}", settings.text());
}

fn pages(schema: &Value) -> Vec<String> {
    schema["pages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|page| page["id"].as_str().map(str::to_owned))
        .collect()
}

fn settings_section(schema: &Value) -> Option<(String, String)> {
    for page in schema["pages"].as_array()? {
        if let Some(section) = page["sections"].as_array().and_then(|sections| sections.first()) {
            return Some((page["id"].as_str()?.to_owned(), section["section"].as_str()?.to_owned()));
        }
    }
    None
}

/// A replayed request counts as working only when it still succeeds: a route that went away, or an
/// MCP call refused before it reached the server, is a break, never "now succeeds". An unchanged
/// recording replays clean, a notification's empty `202` included.
#[laravel::test]
async fn a_replay_against_a_missing_route_breaks() {
    let base = support::scratch_dir("replay-missing");
    let url = format!("sqlite://{}?mode=rwc", base.join("replay.sqlite").display());
    let app = support::app_on(&url, &base).create();
    app.command("migrate").await.assert_successful();
    support::people(&app).await;
    let mut tokens = support::tokens(&app).await;
    let mut client = Client::new(&app, &tokens, None);
    let schema = client
        .http("GET", &format!("{API}/schema"), "admin", &[], Body::None, &[])
        .await;
    assert_eq!(schema.status, 200, "{}", schema.text);
    let listed = client
        .mcp(
            "agent",
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }),
            &[],
        )
        .await;
    assert!(listed["result"].is_object(), "{listed}");
    let notified = client
        .mcp(
            "agent",
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
            &[],
        )
        .await;
    let accepted = notified["http_status"].as_u64().unwrap_or(0);
    assert!(
        (200..300).contains(&accepted) && notified.get("result").is_none(),
        "{notified}"
    );
    let recorded = client.events().to_vec();

    // As recorded, all three still work.
    tokens.insert("ghost".to_owned(), "not-a-token".to_owned());
    let (lines, breaks) = Client::new(&app, &tokens, None).replay(&recorded, &base).await;
    assert_eq!(breaks, 0, "{lines:?}");
    // A recording without facts says it compares requests alone, before its events.
    assert_eq!(lines[0], "info   recorded without facts: request compatibility only");
    assert!(lines[1..].iter().all(|line| line.starts_with("ok")), "{lines:?}");

    let mut gone = recorded.clone();
    gone[0]["path"] = json!(format!("{API}/schema-gone"));
    gone[1]["path"] = json!("/api/admin/mcp-gone");
    gone[2]["path"] = json!("/api/admin/mcp-gone");
    let mut refused = recorded[1].clone();
    refused["token"] = json!("ghost");
    gone.push(refused);
    let (lines, breaks) = Client::new(&app, &tokens, None).replay(&gone, &base).await;
    assert_eq!(breaks, 4, "{lines:?}");
    for (line, status) in lines[1..].iter().zip(["404", "HTTP 404", "HTTP 404", "HTTP 401"]) {
        assert!(line.starts_with("BREAK") && line.contains(status), "{line}");
    }
}

/// A recording with facts replays them: an event whose reply still holds them is `ok`; one whose
/// facts fail is one break, naming each failed fact, however many there are; a fact the lint now
/// refuses isn't checked and says so; and the replay checks a declared refusal's status, not its
/// code alone.
#[laravel::test]
async fn a_replay_checks_recorded_facts() {
    let base = support::scratch_dir("replay-facts");
    let url = format!("sqlite://{}?mode=rwc", base.join("replay.sqlite").display());
    let app = support::app_on(&url, &base).create();
    app.command("migrate").await.assert_successful();
    support::people(&app).await;
    let tokens = support::tokens(&app).await;
    let mut client = Client::new(&app, &tokens, None).script();
    client
        .http(
            "POST",
            &format!("{API}/resources/tags"),
            "admin",
            &[],
            Body::Json(json!({ "name": "fragile" })),
            &[("tag", "/data/id")],
        )
        .label("tags.create")
        .status(201)
        .facts([json!({ "at": "/data/name", "is": "fragile" })])
        .await;
    client
        .http("GET", &format!("{API}/resources/tags"), "agent", &[], Body::None, &[])
        .label("tags.agent")
        .status(200)
        .facts([
            json!({ "at": "/data", "has": ["{tag}"], "by": "id" }),
            json!({ "at": "/data", "has": ["fragile"], "by": "name" }),
        ])
        .await;
    client
        .http(
            "GET",
            &format!("{API}/resources/tags/records/999999"),
            "agent",
            &[],
            Body::None,
            &[],
        )
        .label("tags.missing")
        .status(404)
        .code("not_found")
        .await;
    assert!(client.failures().is_empty(), "{:?}", client.failures());
    let recorded = client.events().to_vec();
    assert!(
        recorded.iter().all(|event| event["expect"]["declared"] == true),
        "{recorded:?}"
    );

    let (lines, breaks) = Client::new(&app, &tokens, None).replay(&recorded, &base).await;
    assert_eq!(breaks, 0, "{lines:?}");
    assert_eq!(
        lines,
        [
            "ok     #0 tags.create",
            "ok     #1 tags.agent",
            "ok     #2 tags.missing"
        ]
    );

    // Two facts that no longer hold: one break, naming both.
    let mut wrong = recorded.clone();
    wrong[1]["facts"] = json!([
        { "at": "/data", "len": 7 },
        { "at": "/data", "lacks": ["{tag}"], "by": "id" },
    ]);
    // A fact a stricter lint refuses: noted, not checked.
    wrong[0]["facts"] = json!([{ "at": "/data/created_at", "is": "2030-01-01" }]);
    // A declared 404 now answered by another status with the same code.
    wrong[2]["expect"]["status"] = json!(410);
    let (lines, breaks) = Client::new(&app, &tokens, None).replay(&wrong, &base).await;
    assert_eq!(breaks, 2, "{lines:?}");
    assert!(
        lines[0].starts_with("info   #0 tags.create: fact /data/created_at is 2030-01-01 not checked: 2 opaque"),
        "{lines:?}"
    );
    assert_eq!(lines[1], "ok     #0 tags.create");
    assert!(
        lines[2].starts_with("BREAK  #1 tags.agent: 2 facts failed: /data len 7: found 3 items; /data lacks"),
        "{lines:?}"
    );
    assert!(
        lines[3].starts_with("BREAK  #2 tags.missing: declared 410 not_found, now 404 not_found"),
        "{lines:?}"
    );
}

/// A declared answer is what a client relies on, so the replay holds a declared event to it
/// exactly: a declared refusal that now succeeds, a declared MCP tool error that now succeeds, and
/// a declared `202` now answered `200` each break. A recording without declarations only knows what
/// one release answered: there the first two are a loosening (`info`) and the third is the same.
#[laravel::test]
async fn a_replay_holds_a_declared_answer_exactly() {
    let base = support::scratch_dir("replay-declared");
    let url = format!("sqlite://{}?mode=rwc", base.join("replay.sqlite").display());
    let app = support::app_on(&url, &base).create();
    app.command("migrate").await.assert_successful();
    support::people(&app).await;
    let tokens = support::tokens(&app).await;
    let mut client = Client::new(&app, &tokens, None).script();
    for label in ["tags.refused", "tags.accepted"] {
        client
            .http("GET", &format!("{API}/resources/tags"), "agent", &[], Body::None, &[])
            .label(label)
            .status(200)
            .await;
    }
    client
        .mcp(
            "agent",
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "tags_list", "arguments": {} } }),
            &[],
        )
        .label("tags.mcp")
        .ok()
        .await;
    assert!(client.failures().is_empty(), "{:?}", client.failures());
    // What the script would have declared had the server answered otherwise when it was recorded.
    let mut declared = client.events().to_vec();
    declared[0]["expect"] = json!({ "status": 403, "code": "forbidden", "declared": true });
    declared[1]["expect"] = json!({ "status": 202, "code": null, "declared": true });
    declared[2]["expect"] = json!({ "status": 200, "error": null, "is_error": true, "code": "forbidden", "declared": true });
    let (lines, breaks) = Client::new(&app, &tokens, None).replay(&declared, &base).await;
    assert_eq!(breaks, 3, "{lines:?}");
    // (No event carries facts, so the replay says so first.)
    assert_eq!(lines[0], "info   recorded without facts: request compatibility only");
    assert!(lines[1].starts_with("BREAK  #0 tags.refused: declared 403 forbidden, now 200 "), "{lines:?}");
    assert!(lines[2].starts_with("BREAK  #1 tags.accepted: declared 202 , now 200 "), "{lines:?}");
    assert!(lines[3].starts_with("BREAK  #2 tags.mcp: declared {"), "{lines:?}");

    // The same answers in a recording without declarations (and without facts).
    let mut old = declared.clone();
    for event in &mut old {
        event["expect"].as_object_mut().expect("expect").remove("declared");
    }
    let (lines, breaks) = Client::new(&app, &tokens, None).replay(&old, &base).await;
    assert_eq!(breaks, 0, "{lines:?}");
    assert_eq!(lines[0], "info   recorded without facts: request compatibility only");
    assert!(lines[1].starts_with("info   #0 tags.refused: was 403 forbidden, now 200"), "{lines:?}");
    assert_eq!(lines[2], "ok     #1 tags.accepted");
    assert!(lines[3].starts_with("info   #2 tags.mcp: was "), "{lines:?}");
}

/// The replay's MCP verdicts on replies no route of this app sends: a call succeeds only on a 2xx
/// with a `result`, a notification on any 2xx.
#[test]
fn mcp_replay_classifies_by_status_and_result() {
    let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} });
    let notification = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    let reply = |status: u16, body: Value| {
        let mut json = body;
        json["http_status"] = json!(status);
        json
    };
    let succeeds = |request: &Value, json: &Value| {
        support::mcp_succeeded(request, &support::mcp_outcome(json), Some(&json["result"]))
    };
    let result = json!({ "result": { "tools": [] } });
    assert!(succeeds(&call, &reply(200, result.clone())));
    assert!(
        !succeeds(&call, &reply(500, result.clone())),
        "a 500 that carries a result"
    );
    assert!(!succeeds(&call, &reply(200, json!({}))), "a 2xx without a result");
    assert!(!succeeds(&call, &reply(200, json!({ "error": { "code": -32601 } }))));
    assert!(!succeeds(&call, &reply(200, json!({ "result": { "isError": true } }))));
    assert!(succeeds(&notification, &reply(202, json!({}))));
    assert!(!succeeds(&notification, &reply(404, json!({}))));
    assert!(!succeeds(&notification, &reply(500, json!({}))));

    // A recorded success that now answers 500 with a result is a break.
    let was = support::mcp_outcome(&reply(200, result.clone()));
    assert!(matches!(
        support::compare_mcp(&call, &was, &reply(500, result.clone())),
        support::Verdict::Break(_)
    ));
    // A recorded notification replayed unchanged is the same.
    let was = support::mcp_outcome(&reply(202, json!({})));
    assert!(matches!(
        support::compare_mcp(&notification, &was, &reply(202, json!({}))),
        support::Verdict::Same
    ));
}

/// A declared MCP success holds a reply only when it is one, as an undeclared replay does: a call's
/// `200` without a `result`, or with a JSON-RPC `error` that has no code, is no success. The script
/// checks this when it records, and the replay of a factless recording when it replays.
#[test]
fn a_declared_mcp_success_needs_a_result() {
    let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "tags_list" } });
    let notification = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    let declared = json!({ "status": 200, "error": null, "is_error": false, "code": null, "declared": true });
    let reply = |body: Value| {
        let mut json = body;
        json["http_status"] = json!(200);
        json
    };
    let ok = reply(json!({ "result": { "content": [] } }));
    let empty = reply(json!({}));
    let codeless = reply(json!({ "result": { "content": [] }, "error": { "message": "nope" } }));
    assert!(support::declared_mcp_holds(&call, &declared, &ok));
    assert!(!support::declared_mcp_holds(&call, &declared, &empty), "a 200 without a result");
    assert!(!support::declared_mcp_holds(&call, &declared, &codeless), "an error without a code");
    assert!(matches!(
        support::compare_declared_mcp(&call, &declared, &ok),
        support::Verdict::Same
    ));
    assert!(matches!(
        support::compare_declared_mcp(&call, &declared, &empty),
        support::Verdict::Break(_)
    ));
    // A notification gets no reply body, declared or not.
    let accepted = json!({ "status": 202, "error": null, "is_error": false, "code": null, "declared": true });
    let mut nothing = json!({});
    nothing["http_status"] = json!(202);
    assert!(support::declared_mcp_holds(&notification, &accepted, &nothing));
    // A declared tool error is compared as it was.
    let refused = json!({ "status": 200, "error": null, "is_error": true, "code": "forbidden", "declared": true });
    let tool_error = reply(json!({ "result": { "isError": true, "structuredContent": { "error": { "code": "forbidden" } } } }));
    assert!(support::declared_mcp_holds(&call, &refused, &tool_error));
}

/// Paths into backroom that aren't its public API: hidden modules, and the workspace's own test
/// helpers. The scan skips this constant's lines, so its own data never matches.
const PROHIBITED: &[&str] = &[
    "backroom::__private",
    "backroom::__wire",
    "backroom::relations",
    "backroom::testing::explain",
    "backroom::testing::step_after_each_today",
    "backroom::testing::leave_relative_days_unresolved",
    "backroom::testing::count_checks",
    "backroom::testing::explain_probe",
    "backroom_test_support",
];

/// The app and its tests use only backroom's public API.
#[test]
fn public_only() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut found = Vec::new();
    for dir in ["src", "tests"] {
        scan(&root.join(dir), &mut found);
    }
    assert!(
        found.is_empty(),
        "the fixture app reaches past the public API:\n{}",
        found.join("\n")
    );
}

fn scan(dir: &std::path::Path, found: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).expect("a readable directory") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            scan(&path, found);
            continue;
        }
        if path.extension().and_then(|ext| ext.to_str()) != Some("rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("a readable file");
        for used in grouped_paths(&text) {
            if let Some(path_text) = PROHIBITED.iter().find(|prohibited| used.starts_with(**prohibited)) {
                found.push(format!("{}: {used} (in a use group): {path_text}", path.display()));
            }
        }
        let mut in_list = false;
        for (n, line) in text.lines().enumerate() {
            if line.starts_with("const PROHIBITED") {
                in_list = true;
            }
            if in_list {
                if line.starts_with("];") {
                    in_list = false;
                }
                continue;
            }
            for path_text in PROHIBITED {
                if line.contains(path_text) {
                    found.push(format!("{}:{}: {path_text}", path.display(), n + 1));
                }
            }
        }
    }
}

/// The paths a `backroom::{…}` group names (nested groups and line breaks included), which a line
/// never shows whole. Text only: a renamed import (`use backroom as b;`) or a macro that builds a
/// path isn't followed.
fn grouped_paths(text: &str) -> Vec<String> {
    let code: String = text
        .lines()
        .map(|line| line.split("//").next().unwrap_or(""))
        .flat_map(str::chars)
        .filter(|c| !c.is_whitespace())
        .collect();
    let mut paths = Vec::new();
    let mut rest = code.as_str();
    // Spelled apart, so this file's own code holds no group.
    let group = concat!("backroom", "::{");
    while let Some(start) = rest.find(group) {
        let open = start + group.len() - 1;
        let Some(close) = matching(&rest[open..]) else { break };
        expand("backroom::", &rest[open + 1..open + close], &mut paths);
        rest = &rest[open + close..];
    }
    paths
}

/// The offset of the brace that closes the one `text` starts with.
fn matching(text: &str) -> Option<usize> {
    let mut depth = 0;
    for (at, c) in text.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

/// Each path of the group body `group` under `prefix`.
fn expand(prefix: &str, group: &str, paths: &mut Vec<String>) {
    let (mut depth, mut from) = (0, 0);
    let mut items = Vec::new();
    for (at, c) in group.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            ',' if depth == 0 => {
                items.push(&group[from..at]);
                from = at + 1;
            }
            _ => {}
        }
    }
    items.push(&group[from..]);
    for item in items.into_iter().filter(|item| !item.is_empty()) {
        match item.find("::{") {
            Some(at) => {
                let inner = &item[at + 2..];
                let close = matching(inner).unwrap_or(inner.len());
                expand(&format!("{prefix}{}::", &item[..at]), &inner[1..close.max(1)], paths);
            }
            None => paths.push(format!("{prefix}{item}")),
        }
    }
}

#[test]
fn the_scan_reads_use_groups() {
    // `BR` stands for the crate, so the scan of this file doesn't find these lines.
    let text = "use BR::{prelude::*, relations::approval};\nuse BR::{\n    action::Action, // a comment, relations::x\n    testing::{self, explain_probe},\n};\n";
    let expected = [
        "prelude::*",
        "relations::approval",
        "action::Action",
        "testing::self",
        "testing::explain_probe",
    ];
    let expected: Vec<String> = expected.iter().map(|path| format!("{}::{path}", "backroom")).collect();
    assert_eq!(grouped_paths(&text.replace("BR", "backroom")), expected);
}


#[laravel::test]
async fn manifest_matrix() {
    use backroom::{AccessMode, Actor, Surface, testing::check_manifest};
    for panel in ["main", "operations"] {
        let base = support::scratch_dir("manifest");
        let url = format!("sqlite://{}?mode=rwc", base.join("matrix.sqlite").display());
        let build = if panel == "main" {
            support::app_on
        } else {
            support::headless_on
        };
        let app = build(&url, &base).create();
        app.command("migrate").await.assert_successful();
        support::people(&app).await;
        app.scope(async || {
            for (case, actor) in [
                ("admin", Actor::human("user:1").roles(["admin"])),
                ("ops", Actor::agent("agent:dispatcher").roles(["ops"])),
                (
                    "delegate",
                    Actor::agent("agent:helper")
                        .roles(["ops"])
                        .on_behalf_of("user:2")
                        .access_mode(AccessMode::Standard),
                ),
            ] {
                check_manifest("fixture", panel, case, actor, Surface::Api).await;
            }
        })
        .await;
        drop(app);
        std::fs::remove_dir_all(base).unwrap();
    }
}
