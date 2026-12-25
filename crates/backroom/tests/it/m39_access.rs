//! Who may import, and through what: agents, impersonation, the upload targets, and
//! the file's limits.

use backroom::import::ImportModes;
use backroom::prelude::*;
use backroom::{ActionRequest, BackroomResult, Minted};
use laravel::model::model;
use laravel::testing::prelude::*;
use serde_json::json;

use crate::common;
use crate::m39_fixtures::{self, admin, checked, checked_on, commit_on, fake_local, id, post_upload, upload};

/// The orders, open to agents for up to two rows.
#[model(table = "m39_orders")]
#[derive(Admin)]
pub struct AgentOrder {
    pub id: i64,
    pub number: String,
    pub status: String,
    pub quantity: i64,
    pub region: String,
}

#[backroom::resource]
impl ModelResource for AgentOrder {
    fn options(o: &mut Options<Self>) {
        o.slug("agent_orders");
        o.import(|i| {
            i.modes(ImportModes::CREATE | ImportModes::UPSERT)
                .match_on(AgentOrder::number)
                .roles(["admin"])
                .max_rows(4)
                .agents_max_rows(2);
        });
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(AgentOrder::number).filterable(true).rules(rules![unique]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

fn app() -> Application {
    common::configure_with(m39_fixtures::panel().discover(module_path!())).create()
}

const SLUG: &str = "agent_orders";

async fn mint(app: &Application, token: Token) -> BackroomResult<Minted> {
    app.scope(async move || backroom::panel().await?.mint(token).await)
        .await
}

const TWO: &[u8] = b"number,status,quantity,region\nA-1,open,1,n\nA-2,open,1,n\n";

#[laravel::test(app = app)]
async fn a_standard_agent_commits_what_it_checked(app: Application) {
    let _disk = fake_local(&app).await;
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let careful = mint(
        &app,
        Token::delegated(ada.id, "careful")
            .roles(["admin"])
            .mode(AccessMode::Standard),
    )
    .await
    .expect("minted");
    let careful = careful.secret.expose().to_owned();
    let check = checked_on(&app, &careful, SLUG, "orders.csv", TWO, json!({ "mode": "create" })).await;
    assert_eq!(check["status"], "succeeded", "{check}");
    assert_eq!(check["result"]["data"]["refused"], json!(null), "{check}");
    let tools = common::mcp_tools(&app, &careful).await;
    let names: Vec<&str> = tools.iter().filter_map(|tool| tool["name"].as_str()).collect();
    for tool in ["agent_orders_import", "agent_orders_import_check"] {
        assert!(names.contains(&tool), "{tool}: {names:?}");
    }
    let committed = commit_on(&app, &careful, SLUG, id(&check)).await;
    assert_eq!(committed["result"]["data"]["created"], 2, "{committed}");
}

#[laravel::test(app = app)]
async fn an_agent_file_has_its_own_row_cap(app: Application) {
    let _disk = fake_local(&app).await;
    let bot = mint(&app, common::admin_agent("bot").await).await.expect("minted");
    let bot = bot.secret.expose().to_owned();
    let three = b"number,status,quantity,region\nA-1,open,1,n\nA-2,open,1,n\nA-3,open,1,n\n";
    let check = checked_on(&app, &bot, SLUG, "orders.csv", three, json!({ "mode": "create" })).await;
    assert_eq!(check["status"], "failed", "{check}");
    assert_eq!(check["error"]["code"], "validation_failed", "{check}");
    // A person's file may hold up to `max_rows` (4), and not one more.
    let admin = admin(&app).await;
    let check = checked_on(&app, &admin, SLUG, "orders.csv", three, json!({ "mode": "create" })).await;
    assert_eq!(check["status"], "succeeded", "{check}");
    let five = b"number,status,quantity,region\nA-1,o,1,n\nA-2,o,1,n\nA-3,o,1,n\nA-4,o,1,n\nA-5,o,1,n\n";
    let skips = backroom::testing::import_skips();
    let check = checked_on(&app, &admin, SLUG, "orders.csv", five, json!({ "mode": "upsert" })).await;
    assert_eq!(check["status"], "failed", "{check}");
    assert_eq!(check["result"], json!(null), "refused before any row: {check}");
    assert_eq!(backroom::testing::import_skips(), skips);
}

#[laravel::test(app = app)]
async fn a_long_jsonl_line_and_a_json_column_in_csv_are_refused(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    let _caps = backroom::testing::lower_import_caps(backroom::testing::ImportCaps::new().record(64));
    let long = format!(
        "{{\"number\":\"L-1\",\"status\":\"open\",\"quantity\":1,\"region\":\"n\"}}\n{{\"number\":\"L-2\",\"status\":\"{}\",\"quantity\":1,\"region\":\"n\"}}\n",
        "x".repeat(80)
    );
    let check = checked(
        &app,
        &admin,
        "orders.jsonl",
        long.as_bytes(),
        json!({ "mode": "create" }),
    )
    .await;
    let report = &check["result"]["data"];
    assert_eq!(report["sample_errors"][0]["code"], "too_long", "{report}");
    assert_eq!(report["would_create"], 1, "{report}");
    drop(_caps);
    // `meta` takes JSON, which a CSV cell can't carry.
    let json_column = b"number,status,quantity,region,meta\nM-1,open,1,n,{}\n";
    let check = checked(&app, &admin, "orders.csv", json_column, json!({ "mode": "create" })).await;
    assert_eq!(check["status"], "failed", "{check}");
    assert_eq!(check["error"]["code"], "validation_failed", "{check}");
}

#[laravel::test(app = app)]
async fn uploads_go_only_to_the_checks_file(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    let ok = post_upload(&app, &admin, "orders", "@import_check.file", "orders.csv", TWO).await;
    assert_eq!(ok.status(), 201, "{}", ok.json());
    for field in ["@@import_check.file", "@import.file", "@import_check.other"] {
        let refused = post_upload(&app, &admin, "orders", field, "orders.csv", TWO).await;
        assert!(refused.status().is_client_error(), "{field}: {}", refused.json());
    }
}

#[laravel::test(app = app)]
async fn an_impersonator_neither_checks_nor_commits(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    let check_run = checked(&app, &admin, "orders.csv", TWO, json!({ "mode": "create" })).await;
    let token = upload(&app, &admin, "orders.csv", TWO).await;
    let check_id = id(&check_run).to_owned();
    let outcomes = app
        .scope(async move || {
            let rt = backroom::panel().await?;
            let actor = Actor::human("user:1").roles(["admin"]);
            let ctx = backroom::testing::impersonated(
                rt.context(actor, Surface::Api, "m39-impersonation"),
                Actor::human("user:root").roles(["admin"]),
            );
            let checked = backroom::approvals::run_action(
                &rt,
                &ctx,
                "orders",
                "@import_check",
                ActionRequest::standalone().input(json!({ "mode": "create", "file": { "upload": token } })),
            )
            .await;
            let committed = backroom::approvals::run_action(
                &rt,
                &ctx,
                "orders",
                "@import",
                ActionRequest::standalone().input(json!({ "check": check_id })),
            )
            .await;
            Ok::<_, BackroomError>((checked.err(), committed.err()))
        })
        .await
        .expect("ran");
    for refused in [outcomes.0, outcomes.1] {
        let refused = refused.expect("refused");
        assert!(
            matches!(&refused, BackroomError::Forbidden(text) if text.key_json()["key"] == "impersonation.not_allowed"),
            "{refused:?}"
        );
    }
}

fn names(tools: &[serde_json::Value]) -> Vec<&str> {
    tools.iter().filter_map(|tool| tool["name"].as_str()).collect()
}

#[laravel::test(app = app)]
async fn an_agent_imports_through_two_tools(app: Application) {
    use base64::Engine as _;
    let _disk = fake_local(&app).await;
    let bot = mint(&app, common::admin_agent("bot").await).await.expect("minted");
    let bot = bot.secret.expose().to_owned();
    let tools = common::mcp_tools(&app, &bot).await;
    let listed = names(&tools);
    // A resource that keeps its import to people lists no tools for it: the bot sees `orders`, but
    // not its import.
    assert!(listed.contains(&"orders_list"), "{listed:?}");
    assert!(listed.contains(&"agent_orders_import_check"), "{listed:?}");
    assert!(listed.contains(&"agent_orders_import"), "{listed:?}");
    assert!(!listed.contains(&"orders_import_check"), "{listed:?}");
    assert!(!listed.contains(&"orders_import"), "{listed:?}");
    assert!(
        !listed
            .iter()
            .any(|name| name.contains("action_@") || name.contains("action_import")),
        "{listed:?}"
    );
    let described = |name: &str| {
        tools.iter().find(|tool| tool["name"] == name).expect("listed")["description"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };
    let check_text = described("agent_orders_import_check");
    for phrase in ["Two steps", "At most 4 rows (2 for agents)", "match rows on `number`"] {
        assert!(check_text.contains(phrase), "{phrase}: {check_text}");
    }
    let commit_text = described("agent_orders_import");
    for phrase in ["check's run id", "may wait for approval", "Commit only what"] {
        assert!(commit_text.contains(phrase), "{phrase}: {commit_text}");
    }

    let receipt = common::mcp_call(
        &app,
        &bot,
        "uploads_create",
        json!({
            "resource": SLUG,
            "field": "@import_check.file",
            "file": { "name": "orders.csv", "mimeType": "text/csv", "data": base64::engine::general_purpose::STANDARD.encode(TWO) }
        }),
    )
    .await;
    let upload = receipt["upload"].as_str().expect("an upload token").to_owned();
    let receipt = common::mcp_call(
        &app,
        &bot,
        "agent_orders_import_check",
        json!({ "input": { "file": { "upload": upload }, "mode": "create" } }),
    )
    .await;
    let check = receipt["run_id"].as_str().expect("a run").to_owned();
    let run = mcp_text(&app, &bot, "runs_get", json!({ "id": check })).await;
    assert_eq!(run.0["data"]["result"]["data"]["would_create"], 2, "{}", run.0);
    assert!(run.1.contains("2 to create"), "{}", run.1);
    assert!(run.1.contains(&format!("`check: \"{check}\"`")), "{}", run.1);

    let receipt = common::mcp_call(
        &app,
        &bot,
        "agent_orders_import",
        json!({ "input": { "check": check } }),
    )
    .await;
    let commit = receipt["run_id"].as_str().expect("a run").to_owned();
    let run = mcp_text(&app, &bot, "runs_get", json!({ "id": commit })).await;
    assert_eq!(run.0["data"]["status"], "succeeded", "{}", run.0);
    assert_eq!(run.0["data"]["result"]["data"]["created"], 2, "{}", run.0);
    assert!(run.1.contains("2 created"), "{}", run.1);
}

/// A tool's structured result and its text.
async fn mcp_text(
    app: &Application,
    raw: &str,
    name: &str,
    arguments: serde_json::Value,
) -> (serde_json::Value, String) {
    let response = app
        .post("/api/admin/mcp")
        .token(raw)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": arguments } }))
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    let result = response.json()["result"].clone();
    let text = result["content"][0]["text"].as_str().unwrap_or_default().to_owned();
    (result["structuredContent"].clone(), text)
}
