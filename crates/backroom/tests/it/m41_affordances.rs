//! The row affordances end to end: typed refusals (`can_run`, `can_run_if`, localized), an
//! `async fn access`, the row buttons and action flags in the manifest, one-click runs, the
//! list's in-place edits (one-column `PATCH` with `If-Match`) and colors.

use crate::common;

use std::sync::atomic::{AtomicUsize, Ordering};

use backroom::prelude::*;
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema, laravel::Enum)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    Low,
    Normal,
    High,
    Urgent,
}

#[model(table = "m41_tasks")]
#[derive(Admin)]
pub struct Item {
    pub id: i64,
    pub title: String,
    pub status: String,
    pub secret: Option<String>,
    pub featured: bool,
    pub priority: Priority,
    pub color: Option<String>,
    pub deleted_at: Option<Timestamp>,
}

fn not_draft(_: &AdminContext, row: &Row) -> Option<String> {
    (row.get("status") == Some(&json!("draft"))).then(|| "A draft can't be archived.".to_owned())
}

fn not_done(_: &AdminContext, row: &Row) -> Option<Refusal> {
    (row.get("status") == Some(&json!("done"))).then(|| Refusal::new("It's done already."))
}

fn is_draft(_: &AdminContext, row: &Row) -> bool {
    row.get("status") == Some(&json!("draft"))
}

static PUBLISHED: AtomicUsize = AtomicUsize::new(0);

/// One click: a draft goes live.
#[backroom::action(mutating, roles("admin", "member"), instant, can_run_if(is_draft, Item::status))]
async fn publish(items: Targets<Item>) -> backroom::Result<ActionResponse> {
    PUBLISHED.fetch_add(1, Ordering::SeqCst);
    for id in items.keys() {
        laravel::db::table("m41_tasks")
            .filter(laravel::db::col("id").eq(id))
            .update(laravel::db::Values::new().set("status", "started"))
            .await?;
    }
    Ok(ActionResponse::message("Published."))
}

#[backroom::action(mutating, roles("admin", "member"), can_run(not_draft, Item::status))]
async fn archive(_items: Targets<Item>) -> backroom::Result<Value> {
    Ok(Value::Null)
}

#[backroom::action(
    mutating,
    roles("admin", "member"),
    sheet,
    hide_when_refused,
    can_run(not_done, Item::status)
)]
async fn reopen(_item: One<Item>) -> backroom::Result<Value> {
    Ok(Value::Null)
}

/// Only admins.
#[backroom::action(mutating, roles("admin"), icon = "trash")]
async fn purge_notes(_items: Targets<Item>) -> backroom::Result<Value> {
    Ok(Value::Null)
}

fn site(_: &AdminContext, item: Picked<'_, Item>) -> Option<Link> {
    Some(Link::external(format!(
        "https://example.com/{}",
        item.get(Item::title)?
    )))
}

#[backroom::resource]
impl ModelResource for Item {
    fn fields(f: &mut Fields<Self>) {
        f.field(Item::id);
        f.field(Item::title);
        f.field(Item::status);
        f.field(Item::secret).read_roles(["admin"]);
        f.field(Item::featured).show_on_index().editable_on_index();
        f.field(Item::priority)
            .show_on_index()
            .editable_on_index()
            .write_roles(["admin"]);
        f.field(Item::color).color();
    }

    fn options(o: &mut Options<Self>) {
        o.title(Item::title);
        o.link("Site", site, (Item::title,));
        o.link("Docs", site, (Item::secret,));
        o.row_buttons((["purge_notes", "publish"], "docs")).with_icons();
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["member", "bot"], Ops::READ | Ops::ACTIONS | Ops::WRITE)
            .allow(["reader"], Ops::READ | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![publish, archive, reopen, purge_notes]
    }

    /// A `narrow` reader lists drafts only and may never delete.
    async fn access(ctx: &AdminContext, op: Op, decided: Access) -> Result<Access, BackroomError> {
        if !ctx.actor.has_role("narrow") {
            return Ok(decided);
        }
        Ok(match op {
            Op::List | Op::Get => Access::Scope(backroom::security::FilterExpr::eq("status", "draft")),
            Op::Delete => Access::Deny,
            _ => decided,
        })
    }

    async fn before_save(_ctx: &AdminContext, save: &mut Save<'_, Self>) -> backroom::Result<()> {
        if save.changed(Item::featured) {
            save.set(Item::status, "touched");
        }
        Ok(())
    }

    async fn validate(_ctx: &AdminContext, write: &Write<'_, Self>) -> backroom::Result<()> {
        if write.get(Item::title).as_deref() == Some("frozen") && write.get(Item::featured) == Some(true) {
            return Err(Invalid::field(Item::featured, "A frozen item can't be featured.").into());
        }
        Ok(())
    }
}

const RU: &str = r#"{ "backroom.refusal.unavailable": "Это действие недоступно для этой записи." }"#;

fn russian(panel: BackroomPanel) -> BackroomPanel {
    panel.language("ru").translations(common::lang(&[("ru.json", RU)]))
}

fn app() -> Application {
    common::configure_with(russian(common::panel().discover(module_path!()))).create()
}

const API: &str = "/api/admin/v2";

async fn seed(app: &Application) -> Vec<String> {
    app.scope(async || {
        let rows = [
            ("Draft", "draft"),
            ("Started", "started"),
            ("Done", "done"),
            ("frozen", "draft"),
        ]
        .into_iter()
        .map(|(title, status)| {
            laravel::db::Values::new()
                .set("title", title)
                .set("status", status)
                .set("featured", false)
                .set("priority", "normal")
        })
        .collect();
        common::insert_rows("m41_tasks", rows).await
    })
    .await
    .expect("seeded");
    app.scope(async || laravel::db::table("m41_tasks").order_by("id").pluck::<i64>("id").await)
        .await
        .expect("ids")
        .into_iter()
        .map(|id| id.to_string())
        .collect()
}

async fn run(app: &Application, token: &str, action: &str, body: Value) -> laravel::testing::TestResponse {
    app.post(format!("{API}/resources/items/actions/{action}"))
        .token(token)
        .json(body)
        .await
}

// --- refusals ----------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn every_kind_of_check_refuses_alike_everywhere(app: Application) {
    let ids = seed(&app).await;
    let member = common::token(&app, "user:61", ActorKind::Human, &["member"]).await;
    let (draft, started, done) = (&ids[0], &ids[1], &ids[2]);
    let record = |id: &str| {
        let id = id.to_owned();
        let app = &app;
        let member = member.clone();
        async move {
            app.get(format!("{API}/resources/items/records/{id}"))
                .token(&member)
                .await
                .json()["actions"]
                .clone()
        }
    };
    // `Option<String>`, `Option<Refusal>` and a predicate, each with its reason on the record page.
    assert_eq!(record(draft).await["archive"], "A draft can't be archived.");
    assert_eq!(record(done).await["reopen"], "It's done already.");
    assert_eq!(
        record(started).await["publish"],
        "This action isn't available for this record."
    );
    assert_eq!(record(draft).await["publish"], Value::Null);
    // The same reasons refuse a run and a dry run.
    for (action, id, reason) in [
        ("archive", draft, "A draft can't be archived."),
        ("publish", started, "This action isn't available for this record."),
    ] {
        for dry_run in [false, true] {
            let refused = run(&app, &member, action, json!({ "target_ids": [id], "dry_run": dry_run })).await;
            assert!(
                refused.text().contains(reason),
                "{action} dry_run={dry_run}: {}",
                refused.text()
            );
        }
    }
}

fn russian_app() -> Application {
    common::configure_with(russian(common::panel().discover(module_path!())).default_locale("ru")).create()
}

const SESSION: &str = "/admin/api/v2";

/// A signed-in person's session: its login cookies and current identity.
struct Session {
    login: laravel::testing::TestResponse,
    identity: String,
}

impl Session {
    async fn sign_in(app: &Application, email: &str, role: &str) -> Self {
        let user = common::user(app, email, role).await;
        let login = app.post(format!("/test-login/{}", user.id)).await;
        login.assert_ok();
        let schema = app.get(format!("{SESSION}/schema")).with_cookies_from(&login).await;
        let identity = schema.json()["identity"].as_str().expect("identity").to_owned();
        Self { login, identity }
    }

    async fn get(&self, app: &Application, path: &str) -> Value {
        let response = app.get(format!("{SESSION}{path}")).with_cookies_from(&self.login).await;
        response.assert_ok();
        response.json()
    }

    fn send(&self, request: laravel::testing::TestRequest) -> laravel::testing::TestRequest {
        request
            .with_cookies_from(&self.login)
            .header("sec-fetch-site", "same-origin")
            .header("x-backroom-identity", &self.identity)
    }
}

/// Keyed refusals and rule messages are written in the reader's language; an app's own plain
/// reason arrives as written. (A bearer token reads English.)
#[laravel::test(app = russian_app)]
async fn keyed_refusals_arrive_in_the_readers_language(app: Application) {
    let ids = seed(&app).await;
    let session = Session::sign_in(&app, "mia-41@example.com", "member").await;
    let started = &ids[1];
    let translated = "Это действие недоступно для этой записи.";
    let record = session.get(&app, &format!("/resources/items/records/{started}")).await;
    assert_eq!(record["actions"]["publish"], translated, "{record}");
    let draft = session.get(&app, &format!("/resources/items/records/{}", ids[0])).await;
    assert_eq!(draft["actions"]["archive"], "A draft can't be archived.");
    let listed = session.get(&app, "/resources/items?with=row_actions").await;
    assert_eq!(listed["row_actions"][started]["publish"], translated, "{listed}");
    let refused = session
        .send(app.post(format!("{SESSION}/resources/items/actions/publish")))
        .json(json!({ "target_ids": [started] }))
        .await;
    refused.assert_status(403);
    assert!(refused.text().contains(translated), "{}", refused.text());
    let color = session
        .send(app.patch(format!("{SESSION}/resources/items/records/{}", ids[0])))
        .json(json!({ "color": "red" }))
        .await;
    color.assert_status(422);
    // A field's message travels with its key, which the panel translates.
    assert_eq!(
        color.json()["error"]["field_keys"]["color"][0]["key"],
        "rule.color",
        "{}",
        color.text()
    );
    // A bearer token reads the kernel's English.
    let member = common::token(&app, "user:62", ActorKind::Human, &["member"]).await;
    let english = app
        .get(format!("{API}/resources/items/records/{started}"))
        .token(&member)
        .await
        .json();
    assert_eq!(
        english["actions"]["publish"],
        "This action isn't available for this record."
    );
}

#[laravel::test(app = app)]
async fn an_async_access_hook_narrows_and_refuses(app: Application) {
    let ids = seed(&app).await;
    let narrow = common::token(&app, "user:63", ActorKind::Human, &["member", "narrow"]).await;
    let listed = app.get(format!("{API}/resources/items")).token(&narrow).await.json();
    let statuses: Vec<&str> = listed["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["status"].as_str().unwrap())
        .collect();
    assert_eq!(statuses, ["draft", "draft"], "{listed}");
    app.delete(format!("{API}/resources/items/records/{}", ids[0]))
        .token(&narrow)
        .await
        .assert_status(403);
    let schema = app.get(format!("{API}/schema")).token(&narrow).await.json();
    let items = schema["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|res| res["slug"] == "items")
        .unwrap()
        .clone();
    assert_eq!(items["scope_dynamic"], true, "the hook is seen: {items}");
}

// --- manifest ----------------------------------------------------------------------------------

fn items_schema(schema: &Value) -> Value {
    schema["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|res| res["slug"] == "items")
        .unwrap()
        .clone()
}

#[laravel::test(app = app)]
async fn the_manifest_keeps_each_viewers_row_buttons_in_order(app: Application) {
    let admin = common::token(&app, "user:64", ActorKind::Human, &["admin"]).await;
    let member = common::token(&app, "user:65", ActorKind::Human, &["member"]).await;
    let reader = common::token(&app, "user:66", ActorKind::Human, &["reader"]).await;
    let of = |raw: String| {
        let app = &app;
        async move { items_schema(&app.get(format!("{API}/schema")).token(&raw).await.json())["row_buttons"].clone() }
    };
    // One place offers `purge_notes`, or `publish` on a row that refuses it.
    assert_eq!(of(admin).await, json!([["purge_notes", "publish"], ["docs"]]));
    // No `purge_notes` (its roles), so its place keeps only `publish`; no `docs` (it reads
    // `secret`, which members can't read), so its place is left out.
    assert_eq!(of(member).await, json!([["publish"]]));
    // `publish` isn't in a reader's roles: nothing.
    assert_eq!(of(reader).await, json!([]));
}

#[laravel::test(app = app)]
async fn the_manifest_and_inspect_carry_the_action_flags(app: Application) {
    let admin = common::token(&app, "user:67", ActorKind::Human, &["admin"]).await;
    let schema = items_schema(&app.get(format!("{API}/schema")).token(&admin).await.json());
    let action = |name: &str| {
        schema["actions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["name"] == name)
            .unwrap()
            .clone()
    };
    assert_eq!(action("publish")["instant"], true);
    assert_eq!(action("publish")["sheet"], false);
    assert_eq!(action("reopen")["sheet"], true);
    assert_eq!(action("reopen")["hide_when_refused"], true);
    assert_eq!(action("archive")["instant"], false);
    assert_eq!(action("purge_notes")["icon"], "trash");
    assert_eq!(action("publish")["icon"], Value::Null);
    assert_eq!(schema["row_button_look"], "icon_and_text");
    let report = app
        .scope(async || {
            let rt = backroom::panel().await?;
            backroom::inspect::inspect(&rt, "items", Actor::human("user:67").roles(["admin"])).await
        })
        .await
        .expect("inspected");
    let inspected = |name: &str| {
        report["actions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["name"] == name)
            .unwrap()
            .clone()
    };
    assert_eq!(inspected("publish")["instant"], true);
    assert_eq!(inspected("reopen")["sheet"], true);
    assert_eq!(inspected("reopen")["hide_when_refused"], true);
    assert_eq!(
        report["lists"]["row_buttons"],
        json!([["purge_notes", "publish"], ["docs"]])
    );
    assert_eq!(report["lists"]["row_button_look"], "icon_and_text");
    assert_eq!(inspected("purge_notes")["icon"], "trash");
}

// --- instant runs ------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_replayed_click_runs_once(app: Application) {
    let ids = seed(&app).await;
    let member = common::token(&app, "user:68", ActorKind::Human, &["member"]).await;
    let before = PUBLISHED.load(Ordering::SeqCst);
    let body = json!({ "target_ids": [ids[0]], "input": {}, "idempotency_key": "click-41-a" });
    run(&app, &member, "publish", body.clone()).await.assert_ok();
    // The same click again (a network retry) is answered from the ledger, not run.
    let again = run(&app, &member, "publish", body).await;
    again.assert_status(409);
    assert_eq!(again.json()["error"]["code"], "already_ran");
    assert_eq!(PUBLISHED.load(Ordering::SeqCst) - before, 1, "one run for two posts");
}

#[laravel::test(app = app)]
async fn a_stale_version_refuses_the_click(app: Application) {
    let ids = seed(&app).await;
    let member = common::token(&app, "user:69", ActorKind::Human, &["member"]).await;
    let stale = run(
        &app,
        &member,
        "publish",
        json!({
            "target_ids": [ids[0]],
            "input": {},
            "idempotency_key": "click-41-b",
            "expected_versions": { ids[0].clone(): "not-the-version" },
        }),
    )
    .await;
    stale.assert_status(409);
    assert_eq!(stale.json()["error"]["code"], "stale_context");
}

// --- in-place edits ----------------------------------------------------------------------------

fn admin_hints(schema: &Value, name: &str) -> Value {
    schema["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|field| field["x-admin"]["name"] == name)
        .map(|field| field["x-admin"].clone())
        .unwrap_or_default()
}

#[laravel::test(app = app)]
async fn the_manifest_marks_fields_editable_in_the_list(app: Application) {
    let admin = common::token(&app, "user:70", ActorKind::Human, &["admin"]).await;
    let member = common::token(&app, "user:71", ActorKind::Human, &["member"]).await;
    let schema = |raw: String| {
        let app = &app;
        async move { items_schema(&app.get(format!("{API}/schema")).token(&raw).await.json()) }
    };
    let as_admin = schema(admin).await;
    let as_member = schema(member).await;
    assert_eq!(
        admin_hints(&as_admin, "featured")["editable_on_index"],
        true,
        "{as_admin}"
    );
    assert_eq!(admin_hints(&as_admin, "priority")["writable_on_update"], true);
    // A member may not write `priority`: the flag stays, the write flag says no.
    assert_eq!(admin_hints(&as_member, "priority")["editable_on_index"], true);
    assert_eq!(admin_hints(&as_member, "priority")["writable_on_update"], false);
    assert!(admin_hints(&as_admin, "title").get("editable_on_index").is_none());
}

async fn version_of(app: &Application, token: &str, id: &str) -> String {
    app.get(format!("{API}/resources/items/records/{id}"))
        .token(token)
        .await
        .json()["version"]
        .as_str()
        .expect("a version")
        .to_owned()
}

async fn patch(app: &Application, token: &str, id: &str, version: &str, body: Value) -> laravel::testing::TestResponse {
    app.patch(format!("{API}/resources/items/records/{id}"))
        .token(token)
        .header("if-match", format!("\"{version}\""))
        .json(body)
        .await
}

#[laravel::test(app = app)]
async fn a_one_column_patch_runs_the_whole_update(app: Application) {
    let ids = seed(&app).await;
    let member = common::token(&app, "user:72", ActorKind::Human, &["member"]).await;
    let version = version_of(&app, &member, &ids[0]).await;
    let written = patch(&app, &member, &ids[0], &version, json!({ "featured": true })).await;
    written.assert_ok();
    let body = written.json();
    // `before_save` ran (it stamps the status), and the reply carries the new version.
    assert_eq!(body["data"]["featured"], true, "{body}");
    assert_eq!(body["data"]["status"], "touched", "{body}");
    let new_version = body["version"].as_str().expect("a version");
    assert_ne!(new_version, version);
    // The old version is stale now.
    patch(&app, &member, &ids[0], &version, json!({ "featured": false }))
        .await
        .assert_status(409);
    // `validate` ran: a frozen item can't be featured.
    let frozen = &ids[3];
    let version = version_of(&app, &member, frozen).await;
    let refused = patch(&app, &member, frozen, &version, json!({ "featured": true })).await;
    refused.assert_status(422);
    assert!(
        refused.text().contains("A frozen item can't be featured."),
        "{}",
        refused.text()
    );
    // The audit row of the write.
    let id = ids[0].clone();
    let audited = app
        .scope(async move || {
            laravel::db::table("backroom_audit_logs")
                .filter(laravel::db::col("resource_slug").eq("items"))
                .filter(laravel::db::col("record_id").eq(id))
                .count()
                .await
        })
        .await
        .expect("counted");
    assert!(audited >= 1);
    // Without `write_roles`, the enum is refused.
    let version = version_of(&app, &member, &ids[1]).await;
    patch(&app, &member, &ids[1], &version, json!({ "priority": "high" }))
        .await
        .assert_status(403);
}

// --- colors ------------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_color_is_a_six_digit_hex_on_every_surface(app: Application) {
    let ids = seed(&app).await;
    let member = common::token(&app, "user:73", ActorKind::Human, &["member"]).await;
    let bot = common::token(&app, "agent:74", ActorKind::Agent, &["bot"]).await;
    for bad in ["red", "#fff", "#12345g", ""] {
        let refused = app
            .patch(format!("{API}/resources/items/records/{}", ids[0]))
            .token(&member)
            .json(json!({ "color": bad }))
            .await;
        refused.assert_status(422);
        assert_eq!(
            refused.json()["error"]["fields"]["color"],
            json!(["Must be a color like #1a2b3c."]),
            "{bad}: {}",
            refused.text()
        );
        let mcp = common::mcp_call(
            &app,
            &bot,
            "items_update",
            json!({ "id": ids[0].clone(), "color": bad }),
        )
        .await;
        assert!(
            mcp.to_string().contains("Must be a color like #1a2b3c."),
            "{bad}: {mcp}"
        );
    }
    let stored = app
        .patch(format!("{API}/resources/items/records/{}", ids[0]))
        .token(&member)
        .json(json!({ "color": "#1A2b3C" }))
        .await;
    stored.assert_ok();
    assert_eq!(stored.json()["data"]["color"], "#1A2b3C", "stored as sent");
    let schema = items_schema(&app.get(format!("{API}/schema")).token(&member).await.json());
    let color = schema["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|field| field["x-admin"]["name"] == "color")
        .unwrap();
    assert_eq!(color["pattern"], "^#[0-9a-fA-F]{6}$", "{color}");
    assert_eq!(color["x-admin"]["display"], json!({ "type": "color" }), "{color}");
}
