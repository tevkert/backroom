//! Headless panels: an owner's confirmation needs their verified browser session, which a panel
//! without a web path can't give. Requests that need one are refused before anything is reserved,
//! and the refusal is explained beforehand (tool descriptions, `inspect --explain`, minting).

use crate::common;
use crate::m49_fixtures::{self as f, MAIN_API, OPS_API, OPS_MCP};

use backroom::Minted;
use backroom::prelude::*;
use common::User;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const UNAVAILABLE: &str = "refusal.confirmation_unavailable";
const SENTENCE: &str = "this needs your owner's confirmation, which this panel can't take";

fn key_of(response: &TestResponse) -> String {
    response.json()["error"]["key"].as_str().unwrap_or_default().to_owned()
}

/// Asserts `response` is the confirmation refusal.
#[track_caller]
fn assert_unavailable(response: &TestResponse) {
    assert_eq!(response.status(), 403, "{}", response.text());
    assert_eq!(key_of(response), UNAVAILABLE, "{}", response.text());
}

/// Person P, an admin both panels' resolvers know.
async fn person(app: &Application) -> User {
    let owner = common::user(app, "p@example.com", "admin").await;
    common::ensure_token_user(app, &format!("user:{}", owner.id), ActorKind::Human, &["admin"]).await;
    owner
}

/// Person P and an agent token acting for them on `panel` in `mode`.
async fn owner_and_agent(app: &Application, panel: &'static str, mode: AccessMode) -> (User, Minted) {
    let owner = person(app).await;
    let minted = f::delegated(app, panel, owner.id, "helper", mode).await;
    (owner, minted)
}

/// What a refused request must not have left behind.
#[derive(Debug, PartialEq, Eq)]
struct Reserved {
    approvals: i64,
    runs: i64,
    keys: i64,
    ready_uploads: i64,
}

async fn reserved(app: &Application) -> Reserved {
    Reserved {
        approvals: f::rows(app, "backroom_approvals").await,
        runs: f::rows(app, "backroom_runs").await,
        keys: f::rows(app, "backroom_action_keys").await,
        ready_uploads: common::count(app, "SELECT COUNT(*) FROM backroom_uploads WHERE status = 'ready'").await,
    }
}

async fn denied_audits(app: &Application, action: &str) -> i64 {
    common::count_sql(
        app,
        format!("SELECT COUNT(*) FROM backroom_audit_logs WHERE outcome = 'denied' AND action_name = '{action}'"),
    )
    .await
}

/// Uploads a CSV for `parcels`' `intake` as `raw`; the upload's token.
async fn csv_upload(app: &Application, raw: &str) -> String {
    let (content_type, body) = crate::m49_fixtures::upload_form("parcels", "@intake.file", "a.csv", b"a,b\n");
    let response = app
        .post(format!("{OPS_API}/uploads"))
        .token(raw)
        .header("content-type", content_type)
        .body(body)
        .await;
    assert_eq!(response.status(), 201, "{}", response.text());
    response.json()["upload"].as_str().expect("an upload").to_owned()
}

#[laravel::test(app = f::mixed)]
async fn a_write_that_needs_confirming_is_refused_before_anything_is_reserved(app: Application) {
    let _disk = app.scope(async || laravel::storage::fake("local")).await;
    let (owner, minted) = owner_and_agent(&app, "ops", AccessMode::Standard).await;
    let raw = minted.secret.expose().to_owned();
    let target = f::parcel(&app, "a", "ops", None).await;
    let upload = csv_upload(&app, &raw).await;
    let before = reserved(&app).await;
    assert_eq!(before.ready_uploads, 1);

    let body = json!({ "input": { "file": { "upload": upload } }, "idempotency_key": "intake-1" });
    let refused = app
        .post(format!("{OPS_API}/resources/parcels/actions/intake"))
        .token(&raw)
        .json(body.clone())
        .await;
    assert_unavailable(&refused);
    let message = refused.json()["error"]["message"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(
        message.contains(&format!("user:{}'s confirmation", owner.id)),
        "{message}"
    );
    assert!(message.contains("no browser sign-in"), "{message}");
    assert_eq!(reserved(&app).await, before, "nothing reserved, nothing consumed");
    assert_eq!(denied_audits(&app, "intake").await, 1);

    // The dry run answers the same.
    let dry = app
        .post(format!("{OPS_API}/resources/parcels/actions/intake/dry-run"))
        .token(&raw)
        .json(body)
        .await;
    assert_unavailable(&dry);
    let scrap = f::run(&app, OPS_API, &raw, "scrap", target).await;
    assert_unavailable(&scrap);
    assert_eq!(reserved(&app).await, before);

    // A read-only action needs nobody.
    let peek = f::run(&app, OPS_API, &raw, "peek", target).await;
    assert_eq!(peek.status(), 200, "{}", peek.text());
}

#[laravel::test(app = f::mixed)]
async fn standard_is_refused_only_what_it_would_have_confirmed(app: Application) {
    let (owner, minted) = owner_and_agent(&app, "ops", AccessMode::Standard).await;
    let raw = minted.secret.expose().to_owned();
    let target = f::parcel(&app, "a", "ops", None).await;

    let scrap = f::run(&app, OPS_API, &raw, "scrap", target).await;
    assert_unavailable(&scrap);
    let hard = app
        .delete(format!("{OPS_API}/resources/parcels/records/{target}"))
        .token(&raw)
        .await;
    assert_unavailable(&hard);
    let hard_dry = app
        .delete(format!("{OPS_API}/resources/parcels/records/{target}/dry-run"))
        .token(&raw)
        .await;
    assert_unavailable(&hard_dry);
    assert_eq!(f::rows(&app, "m15_tickets").await, 1, "not deleted");

    let ship = f::run(&app, OPS_API, &raw, "ship", target).await;
    assert_eq!(ship.status(), 200, "{}", ship.text());
    let admin = f::token_on(&app, "ops", &format!("user:{}", owner.id), &["admin"]).await;
    let created = app
        .post(format!("{OPS_API}/resources/bins"))
        .token(&admin)
        .json(json!({ "number": "b1", "status": "open" }))
        .await;
    assert_eq!(created.status(), 201, "{}", created.text());
    let bin = created.json()["data"]["id"].to_string();
    let soft = app
        .delete(format!("{OPS_API}/resources/bins/records/{bin}"))
        .token(&raw)
        .await;
    assert_eq!(soft.status(), 204, "{}", soft.text());
}

#[laravel::test(app = f::mixed)]
async fn an_organizational_approval_still_waits_for_its_approvers(app: Application) {
    let (_, minted) = owner_and_agent(&app, "ops", AccessMode::Standard).await;
    let raw = minted.secret.expose().to_owned();
    let target = f::parcel(&app, "a", "ops", None).await;
    let pending = f::run(&app, OPS_API, &raw, "review", target).await;
    assert_eq!(pending.status(), 202, "{}", pending.text());
    let id = pending.json()["approval_id"].as_str().expect("an approval").to_owned();

    let approver = f::token_on(&app, "ops", "user:900", &["admin"]).await;
    let decided = app
        .post(format!("{OPS_API}/approvals/{id}/approve"))
        .token(&approver)
        .json(json!({}))
        .await;
    assert_eq!(decided.status(), 200, "{}", decided.text());
    assert_eq!(decided.json()["data"]["status"], "executed", "{}", decided.text());
}

/// A signed-in browser on a panel whose session API is `api`.
struct Browser {
    login: TestResponse,
    identity: String,
    api: String,
}

impl Browser {
    async fn sign_in(app: &Application, user: &User, api: &str) -> Self {
        let login = app.post(format!("/test-login/{}", user.id)).await;
        login.assert_ok();
        let schema = app.get(format!("{api}/schema")).with_cookies_from(&login).await;
        assert_eq!(schema.status(), 200, "{}", schema.text());
        let identity = schema.json()["identity"].as_str().expect("an identity").to_owned();
        Self {
            login,
            identity,
            api: api.to_owned(),
        }
    }

    async fn approve(&self, app: &Application, id: &str) -> TestResponse {
        app.post(format!("{}/approvals/{id}/approve", self.api))
            .with_cookies_from(&self.login)
            .header("sec-fetch-site", "same-origin")
            .header("x-backroom-identity", &self.identity)
            .json(json!({}))
            .await
    }
}

/// `scrap` on `target` as `raw` with idempotency key `key`.
async fn scrap(app: &Application, raw: &str, target: i64, key: &str) -> TestResponse {
    app.post(format!("{OPS_API}/resources/parcels/actions/scrap"))
        .token(raw)
        .json(json!({ "target_ids": [target.to_string()], "idempotency_key": key }))
        .await
}

fn redeployed(url: &str, ops: BackroomPanel) -> Application {
    common::configure_panels_on(vec![f::main(), ops], url).create()
}

#[laravel::test]
async fn work_from_the_web_era_replays_and_waits_out_its_expiry() {
    let scratch = common::scratch();
    let url = scratch.url().to_owned();

    // App A: `ops` at `/ops`. One confirmation is given in the owner's session, one waits.
    let a = redeployed(&url, f::ops_at("/ops"));
    a.command("migrate").await.assert_successful();
    let (owner, minted) = owner_and_agent(&a, "ops", AccessMode::Standard).await;
    let raw = minted.secret.expose().to_owned();
    let target = f::parcel(&a, "a", "ops", None).await;
    let held = scrap(&a, &raw, target, "scrap-1").await;
    assert_eq!(held.status(), 202, "{}", held.text());
    let confirmed = held.json()["approval_id"].as_str().expect("a confirmation").to_owned();
    let browser = Browser::sign_in(&a, &owner, "/ops/api/v2").await;
    let decided = browser.approve(&a, &confirmed).await;
    assert_eq!(decided.status(), 200, "{}", decided.text());
    let waiting = scrap(&a, &raw, target, "scrap-2").await;
    assert_eq!(waiting.status(), 202, "{}", waiting.text());
    let waiting = waiting.json()["approval_id"]
        .as_str()
        .expect("a confirmation")
        .to_owned();
    drop(a);

    // App B: the same `ops`, headless. The confirmed key still replays; the token, minted
    // before, is refused new work that needs confirming.
    let b = redeployed(&url, f::ops());
    let replayed = scrap(&b, &raw, target, "scrap-1").await;
    assert_ne!(replayed.status(), 403, "{}", replayed.text());
    assert!(replayed.status().is_success(), "{}", replayed.text());
    assert_unavailable(&scrap(&b, &raw, target, "scrap-3").await);

    // The waiting one keeps its expiry, then ends `expired`; its requester still sees it.
    let status = |app: &Application, id: &str| {
        let request = app.get(format!("{OPS_API}/approvals/{id}")).token(&raw);
        async move {
            let response = request.await;
            assert_eq!(response.status(), 200, "{}", response.text());
            response.json()["data"]["status"].clone()
        }
    };
    assert_eq!(status(&b, &waiting).await, "pending");
    let id = waiting.clone();
    b.scope(async move || {
        let past: laravel::time::Timestamp = "2000-01-01T00:00:00Z".parse().expect("timestamp");
        laravel::db::table("backroom_approvals")
            .filter(laravel::db::col("id").eq(id))
            .update(laravel::db::Values::new().set("expires_at", past))
            .await
    })
    .await
    .expect("expiry moved");
    b.command("backroom:prune").await.assert_successful();
    assert_eq!(status(&b, &waiting).await, "expired");
    scratch.drop(b).await;
}

#[laravel::test(app = f::mixed)]
async fn acting_on_the_web_surface_is_no_session(app: Application) {
    let (owner, minted) = owner_and_agent(&app, "main", AccessMode::Standard).await;
    let raw = minted.secret.expose().to_owned();
    let target = f::parcel(&app, "a", "ops", None).await;
    let held = app
        .post(format!("{MAIN_API}/resources/parcels/actions/scrap"))
        .token(&raw)
        .json(json!({ "target_ids": [target.to_string()] }))
        .await;
    assert_eq!(held.status(), 202, "{}", held.text());
    let id = held.json()["approval_id"].as_str().expect("a confirmation").to_owned();
    let owner_id = owner.id;
    let refused = app
        .scope(async move || {
            let acting: backroom::Acting = backroom::panel_named("main").await?.user(owner_id).await?;
            acting.via(Surface::Web).approve(id.as_str(), None).await
        })
        .await
        .expect_err("no verified session");
    assert_eq!(refused.status().as_u16(), 404, "{refused:?}");
}

/// `ops` naming its people: every user is "Pat Owner".
fn named() -> Application {
    let ops = f::ops().actor_names(|ids: Vec<Value>| async move {
        Ok(ids
            .iter()
            .map(|id| {
                let raw = id
                    .as_i64()
                    .map_or_else(|| id.as_str().unwrap_or_default().to_owned(), |n| n.to_string());
                let key = if raw.starts_with("user:") {
                    raw
                } else {
                    format!("user:{raw}")
                };
                (key, "Pat Owner".to_owned())
            })
            .collect())
    });
    common::configure_panels(vec![f::main(), ops]).create()
}

/// The refusal names the owner as the panel names its people.
#[laravel::test(app = named)]
async fn the_refusal_names_the_owner(app: Application) {
    let (owner, minted) = owner_and_agent(&app, "ops", AccessMode::Standard).await;
    let raw = minted.secret.expose().to_owned();
    let target = f::parcel(&app, "a", "ops", None).await;
    let refused = f::run(&app, OPS_API, &raw, "scrap", target).await;
    assert_unavailable(&refused);
    let message = refused.json()["error"]["message"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(message.contains("Pat Owner's confirmation"), "{message}");
    assert!(!message.contains(&format!("user:{}", owner.id)), "{message}");
}

/// Asserts `refused` is the confirmation refusal, in process.
#[track_caller]
fn assert_unavailable_in_process(refused: &BackroomError) {
    assert!(
        matches!(refused, BackroomError::Forbidden(text) if text.key_json()["key"] == UNAVAILABLE),
        "{refused:?}"
    );
}

/// The kernel decides from the panel alone: a caller that claims the web surface in process
/// gets no browser session to confirm in, so the claim changes nothing.
#[laravel::test(app = f::mixed)]
async fn claiming_the_web_surface_in_process_takes_no_confirmation(app: Application) {
    let (_, agent) = owner_and_agent(&app, "ops", AccessMode::Standard).await;
    let target = f::parcel(&app, "a", "ops", None).await;
    let before = reserved(&app).await;

    let acting = agent.acting.clone().via(Surface::Web);
    let scrapped = app
        .scope(async move || {
            acting
                .resource("parcels")
                .run("scrap", backroom::ActionRequest::targets([target.to_string()]))
                .await
        })
        .await
        .expect_err("a destructive action needs a confirmation");
    assert_unavailable_in_process(&scrapped);
    assert_eq!(reserved(&app).await, before);

    let acting = agent.acting.clone().via(Surface::Web);
    let deleted = app
        .scope(async move || acting.resource("parcels").delete(&target.to_string()).await)
        .await
        .expect_err("a hard delete needs a confirmation");
    assert_unavailable_in_process(&deleted);
    assert_eq!(reserved(&app).await, before);

    let acting = agent.acting.clone().via(Surface::Web);
    let called = app
        .scope(async move || {
            let rt = backroom::panel_named("ops").await?;
            let ctx = acting.context().await?;
            let args = json!({ "id": target }).as_object().cloned().unwrap_or_default();
            backroom::tools::Toolset::new(&rt, &ctx)
                .call("parcels_delete", args)
                .await
        })
        .await
        .expect_err("the delete tool asks the same");
    assert_unavailable_in_process(&called);
    assert_eq!(reserved(&app).await, before);
    assert_eq!(f::rows(&app, "m15_tickets").await, 1, "not deleted");
}

/// The descriptions of `raw`'s tools on `ops`, by name.
async fn descriptions(app: &Application, raw: &str) -> Vec<(String, String)> {
    f::mcp_tools(app, OPS_MCP, raw)
        .await
        .into_iter()
        .map(|tool| {
            (
                tool["name"].as_str().unwrap_or_default().to_owned(),
                tool["description"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

fn description<'a>(tools: &'a [(String, String)], name: &str) -> &'a str {
    tools
        .iter()
        .find(|(tool, _)| tool == name)
        .map(|(_, description)| description.as_str())
        .unwrap_or_else(|| {
            panic!(
                "no tool {name} among {:?}",
                tools.iter().map(|(n, _)| n).collect::<Vec<_>>()
            )
        })
}

#[laravel::test(app = f::mixed)]
async fn tool_descriptions_say_beforehand_what_is_refused(app: Application) {
    let owner = person(&app).await;
    let token = |mode| f::delegated(&app, "ops", owner.id, "helper", mode);
    let standard = token(AccessMode::Standard).await.secret.expose().to_owned();
    let tools = descriptions(&app, &standard).await;
    for name in ["parcels_action_scrap", "parcels_delete", "page_desk_action_reset"] {
        let text = description(&tools, name);
        assert!(
            text.contains(&format!("Calls are refused: {SENTENCE}.")),
            "{name}: {text}"
        );
    }
    assert!(!description(&tools, "parcels_action_peek").contains(SENTENCE));
    let delete = f::tool(&f::mcp_tools(&app, OPS_MCP, &standard).await, "parcels_delete").clone();
    assert!(
        delete["inputSchema"]["properties"]["idempotency_key"].is_object(),
        "a retry key still replays: {delete}"
    );

    let detach = description(&tools, "racks_detach");
    assert!(
        detach.contains(&format!("Detaching `marks` is refused: {SENTENCE}.")),
        "{detach}"
    );
    assert!(!detach.contains("`tags`"), "{detach}");
    assert!(!description(&tools, "racks_attach").contains(SENTENCE));
    assert!(!description(&tools, "parcels_action_ship").contains(SENTENCE));
    assert!(!description(&tools, "bins_delete").contains(SENTENCE), "a soft delete");

    let full = token(AccessMode::Full).await.secret.expose().to_owned();
    assert!(
        descriptions(&app, &full)
            .await
            .iter()
            .all(|(_, text)| !text.contains(SENTENCE))
    );
}

/// The decision about `subject` in an `--explain --json` report.
fn decision<'a>(report: &'a Value, subject: &Value) -> &'a Value {
    report["decisions"]
        .as_array()
        .expect("decisions")
        .iter()
        .find(|decision| &decision["subject"] == subject)
        .unwrap_or_else(|| panic!("no decision about {subject} in {report}"))
}

#[laravel::test(app = f::mixed)]
async fn inspect_explains_the_refusal(app: Application) {
    let (_, minted) = owner_and_agent(&app, "ops", AccessMode::Standard).await;
    let id = minted.record.id.clone();
    let explained = app
        .command(&format!(
            "backroom:inspect parcels --panel ops --token {id} --explain --json"
        ))
        .await;
    explained.assert_successful();
    let report: Value = serde_json::from_str(explained.output()).expect("a report");
    for subject in [
        json!({ "kind": "action", "action": "scrap", "step": "run" }),
        json!({ "kind": "operation", "op": "delete" }),
    ] {
        let decided = decision(&report, &subject);
        assert_eq!(decided["verdict"], "denied", "{decided}");
        let reason = &decided["checks"][decided["reason"].as_u64().expect("a reason") as usize];
        let detail = reason["detail"].as_str().unwrap_or_default();
        assert!(
            detail.contains("to confirm (mode `Standard`), which this panel can't take"),
            "{detail}"
        );
    }
    let peek = decision(&report, &json!({ "kind": "action", "action": "peek", "step": "run" }));
    assert_ne!(peek["verdict"], "denied", "{peek}");

    // A person on a panel with no browser arrives over the API.
    let hypothetical = app
        .command("backroom:inspect parcels --panel ops --kind human --role admin --json")
        .await;
    hypothetical.assert_successful();
    let report: Value = serde_json::from_str(hypothetical.output()).expect("a report");
    assert_eq!(report["surface"], "api", "{report}");
    let web = app
        .command("backroom:inspect parcels --kind human --role admin --json")
        .await;
    let report: Value = serde_json::from_str(web.output()).expect("a report");
    assert_eq!(report["surface"], "web", "{report}");
}

#[laravel::test(app = f::mixed)]
async fn minting_a_token_that_would_be_refused_says_so(app: Application) {
    let owner = person(&app).await;
    let warning = "Panel `ops` has no web path: requests this token makes that need";
    let minted = app
        .command(&format!(
            "backroom:token --panel ops --role admin --mode standard --on-behalf-of user:{} --label careful",
            owner.id
        ))
        .await;
    minted.assert_successful();
    let said = format!("{}{}", minted.output(), minted.error_output());
    assert!(said.contains(warning), "{said}");
    let full = app
        .command(&format!(
            "backroom:token --panel ops --role admin --mode full --on-behalf-of user:{} --label trusted",
            owner.id
        ))
        .await;
    full.assert_successful();
    assert!(!format!("{}{}", full.output(), full.error_output()).contains(warning));

    let request = |label: &str, owner: &str| {
        json!({
            "name": label,
            "actor_kind": "agent",
            "roles": ["admin"],
            "access_mode": "standard",
            "on_behalf_of": owner,
            "label": label,
        })
    };
    // An admin delegating to their own agent.
    let admin = f::token_on(&app, "ops", "user:900", &["admin"]).await;
    let created = app
        .post(format!("{OPS_API}/tokens"))
        .token(&admin)
        .json(request("api", "user:900"))
        .await;
    assert_eq!(created.status(), 201, "{}", created.text());
    let note = created.json()["reveal"]["note"].as_str().unwrap_or_default().to_owned();
    assert!(note.starts_with(warning), "{}", created.text());

    let main_admin = f::token_on(&app, "main", "user:901", &["admin"]).await;
    let created = app
        .post(format!("{MAIN_API}/tokens"))
        .token(&main_admin)
        .json(request("web", "user:901"))
        .await;
    assert_eq!(created.status(), 201, "{}", created.text());
    assert!(created.json()["reveal"].get("note").is_none(), "{}", created.text());
}

#[laravel::test(app = f::mixed)]
async fn a_detach_that_needs_confirming_is_refused(app: Application) {
    f::seed_marks(&app).await;
    let (_, minted) = owner_and_agent(&app, "ops", AccessMode::Standard).await;
    let raw = minted.secret.expose().to_owned();
    let before = reserved(&app).await;
    let body = json!({ "target_ids": ["1"], "input": { "ids": ["1"] } });

    let refused = app
        .post(format!("{OPS_API}/resources/racks/actions/%40detach.marks"))
        .token(&raw)
        .json(body.clone())
        .await;
    assert_unavailable(&refused);
    let tool = f::mcp_call(
        &app,
        OPS_MCP,
        &raw,
        "racks_detach",
        json!({ "id": "1", "relation": "marks", "ids": ["2"] }),
    )
    .await;
    assert!(tool.to_string().contains("no browser sign-in"), "{tool}");
    assert_eq!(f::rows(&app, "mark_rack").await, 2, "membership unchanged");
    assert_eq!(reserved(&app).await, before);

    // A detach from the plain join table needs nobody.
    let plain = app
        .post(format!("{OPS_API}/resources/racks/actions/%40detach.tags"))
        .token(&raw)
        .json(json!({ "target_ids": ["1"], "input": { "ids": ["1"] } }))
        .await;
    assert_ne!(plain.status(), 403, "{}", plain.text());

    // An organizational approval waits for its approvers instead.
    let pending = app
        .post(format!("{OPS_API}/resources/hoppers/actions/%40detach.marks"))
        .token(&raw)
        .json(body)
        .await;
    assert_eq!(pending.status(), 202, "{}", pending.text());
    assert_eq!(f::rows(&app, "hopper_mark").await, 2);
}
