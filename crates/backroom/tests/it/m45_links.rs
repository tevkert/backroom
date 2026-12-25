//! Stored links open the page the panel builds now: a notification, a run result and an approval
//! that kept a record link from before records moved under `records/` (or from another mount)
//! project the current record path; list links, app paths and external URLs come back as stored.

use backroom::Notice;
use backroom::prelude::*;
use laravel::db::{col, values};
use laravel::model::model;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common;

const API: &str = "/api/admin/v2";
const SLUG: &str = "linknotes";

#[model(table = "m45_notes")]
#[derive(Admin)]
pub struct LinkNote {
    #[key]
    pub key: String,
    pub title: String,
    pub attachment: Option<String>,
}

#[backroom::resource]
impl ModelResource for LinkNote {
    fn options(o: &mut Options<Self>) {
        o.slug("linknotes");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(LinkNote::key);
        f.field(LinkNote::title).filterable(true);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk"], Ops::READ | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![reopen, reopen_later]
    }
}

/// Opens the note, in the background.
#[backroom::action(read_only, roles("admin", "clerk"), queued)]
async fn reopen(note: One<LinkNote>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Reopened.").open(Link::record::<LinkNote>(note.key())))
}

/// Opens the note, once an admin approves.
#[backroom::action(mutating, roles("admin", "clerk"), approval(by("admin")))]
async fn reopen_later(note: One<LinkNote>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Reopened.").open(Link::record::<LinkNote>(note.key())))
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

/// A panel whose web and API paths both have a `/resources/` segment of their own.
fn resources_mounts() -> Application {
    common::configure_with(
        common::panel()
            .web_path("/resources/ops")
            .api("/api/resources/v2")
            .discover(module_path!()),
    )
    .create()
}

async fn note(app: &Application, key: &str) {
    let key = key.to_owned();
    app.scope(async move || {
        laravel::db::table("m45_notes")
            .insert(values! { key: key.as_str(), title: format!("note {key}") })
            .await
    })
    .await
    .expect("note inserted");
}

/// A record link as a panel mounted at `/old` stored it before records had their own segment.
fn old_record(key: &str) -> Value {
    json!({
        "kind": "record",
        "resource": SLUG,
        "id": key,
        "filter": null,
        "href": format!("/old/resources/{SLUG}/{key}"),
        "spa": format!("/resources/{SLUG}/{key}"),
        "audience": "everyone",
    })
}

fn current_record(key: &str) -> Value {
    let spa = format!("/resources/{SLUG}/records/{key}");
    json!({ "href": format!("/admin{spa}"), "external": false, "spa": spa })
}

async fn store_notice_link(app: &Application, id: &str, link: Value) {
    let id = id.to_owned();
    app.scope(async move || {
        laravel::db::table("backroom_notifications")
            .filter(col("id").eq(id))
            .update(values! { link_json: link.to_string() })
            .await
    })
    .await
    .expect("link stored");
}

async fn notices(app: &Application, raw: &str) -> Value {
    let response = app.get(format!("{API}/notifications")).token(raw).await;
    response.assert_ok();
    response.json()
}

fn link_of<'a>(page: &'a Value, title: &str) -> &'a Value {
    &page["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|notice| notice["title"] == title)
        .unwrap_or_else(|| panic!("{title} in {page}"))["link"]
}

#[laravel::test(app = app)]
async fn a_stored_notice_link_opens_the_current_page(app: Application) {
    for key in ["7", "count"] {
        note(&app, key).await;
    }
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let send = |notice: Notice| {
        let app = &app;
        async move { app.scope(async move || notice.send().await).await.expect("notice sent") }
    };
    let record = send(
        Notice::new("Record")
            .link(Link::record::<LinkNote>("7"))
            .to_roles(["admin"]),
    )
    .await;
    let keyed = send(
        Notice::new("Keyed")
            .link(Link::record::<LinkNote>("count"))
            .to_roles(["admin"]),
    )
    .await;
    send(
        Notice::new("List")
            .link(Link::list::<LinkNote>(field(LinkNote::title).eq("note 7")))
            .to_roles(["admin"]),
    )
    .await;
    send(Notice::new("Path").link(Link::path("/elsewhere/7")).to_roles(["admin"])).await;
    send(
        Notice::new("External")
            .link(Link::external("https://status.example.com/resources/x/7"))
            .to_roles(["admin"]),
    )
    .await;
    let page = send(Notice::new("Page").to_roles(["admin"])).await;

    // As it is sent now: the record path has its own segment.
    let fresh = notices(&app, &admin).await;
    assert_eq!(link_of(&fresh, "Record"), &current_record("7"));
    assert_eq!(link_of(&fresh, "Keyed"), &current_record("count"));

    // As a row from before the move, or from a panel mounted elsewhere, holds it.
    store_notice_link(&app, &record, old_record("7")).await;
    store_notice_link(&app, &keyed, old_record("count")).await;
    store_notice_link(
        &app,
        &page,
        json!({ "kind": "path", "resource": null, "id": null, "filter": null, "href": "/old/approvals", "spa": "/approvals", "audience": "everyone" }),
    )
    .await;
    let stored = notices(&app, &admin).await;
    assert_eq!(link_of(&stored, "Record"), &current_record("7"), "{stored}");
    assert_eq!(link_of(&stored, "Keyed"), &current_record("count"), "{stored}");
    assert_eq!(
        link_of(&stored, "Page"),
        &json!({ "href": "/admin/approvals", "external": false, "spa": "/approvals" }),
        "a panel page opens under the panel's path now"
    );
    assert_eq!(
        link_of(&stored, "List"),
        &json!({ "href": format!("/admin/resources/{SLUG}?filter[title][eq]=note+7"), "external": false, "spa": format!("/resources/{SLUG}?filter[title][eq]=note+7") }),
    );
    assert_eq!(
        link_of(&stored, "Path"),
        &json!({ "href": "/elsewhere/7", "external": false, "spa": null }),
        "an app path is answered as stored"
    );
    assert_eq!(
        link_of(&stored, "External"),
        &json!({ "href": "https://status.example.com/resources/x/7", "external": true, "spa": null }),
        "an external URL is answered as stored"
    );
}

/// A queued action's `Location` names the run on the mount the request came in on, built from the
/// mount rather than read off the request's path.
#[laravel::test(app = resources_mounts)]
async fn a_queued_runs_location_is_on_its_requests_mount(app: Application) {
    note(&app, "records").await;
    let clerk = common::token(&app, "user:2", ActorKind::Human, &["clerk"]).await;
    let response = app
        .post(format!("/api/resources/v2/resources/{SLUG}/actions/reopen"))
        .token(&clerk)
        .json(json!({ "target_ids": ["records"], "input": {} }))
        .await;
    response.assert_status(202);
    let run_id = response.json()["run_id"].as_str().unwrap().to_owned();
    let location = format!("/api/resources/v2/runs/{run_id}");
    assert_eq!(response.header("location"), Some(location.as_str()));
    app.get(&location).token(&clerk).await.assert_ok();
}

#[laravel::test(app = app)]
async fn a_stored_run_result_opens_the_current_record_path(app: Application) {
    note(&app, "records").await;
    let clerk = common::token(&app, "user:2", ActorKind::Human, &["clerk"]).await;
    let response = app
        .post(format!("{API}/resources/{SLUG}/actions/reopen"))
        .token(&clerk)
        .json(json!({ "target_ids": ["records"], "input": {} }))
        .await;
    response.assert_status(202);
    let run_id = response.json()["run_id"].as_str().unwrap().to_owned();
    let open = async || {
        let run = app.get(format!("{API}/runs/{run_id}")).token(&clerk).await;
        run.assert_ok();
        run.json()["data"]["result"]["open"].clone()
    };
    assert_eq!(open().await, current_record("records"));

    let id = run_id.clone();
    app.scope(async move || {
        let stored = laravel::db::table("backroom_runs")
            .filter(col("id").eq(id.clone()))
            .pluck::<Option<String>>("result_json")
            .await?;
        let mut result: Value = serde_json::from_str(stored[0].as_deref().unwrap()).unwrap();
        result["open"] = old_record("records");
        laravel::db::table("backroom_runs")
            .filter(col("id").eq(id))
            .update(values! { result_json: result.to_string() })
            .await
    })
    .await
    .expect("result stored");
    assert_eq!(open().await, current_record("records"));
}

#[laravel::test(app = app)]
async fn a_stored_approval_result_opens_the_current_record_path(app: Application) {
    note(&app, "new").await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let clerk = common::token(&app, "user:2", ActorKind::Human, &["clerk"]).await;
    let receipt = app
        .post(format!("{API}/resources/{SLUG}/actions/reopen_later"))
        .token(&clerk)
        .json(json!({ "target_ids": ["new"] }))
        .await;
    receipt.assert_status(202);
    let approval = receipt.json()["approval_id"].as_str().unwrap().to_owned();
    app.post(format!("{API}/approvals/{approval}/approve"))
        .token(&admin)
        .json(json!({}))
        .await
        .assert_ok();
    let open = async || {
        let response = app.get(format!("{API}/approvals/{approval}")).token(&clerk).await;
        response.assert_ok();
        response.json()["data"]["result"]["open"].clone()
    };
    assert_eq!(open().await, current_record("new"));

    let id = approval.clone();
    app.scope(async move || {
        let stored = laravel::db::table("backroom_approvals")
            .filter(col("id").eq(id.clone()))
            .pluck::<Option<Value>>("result")
            .await?;
        let mut result = stored[0].clone().unwrap();
        result["open"] = old_record("new");
        laravel::db::table("backroom_approvals")
            .filter(col("id").eq(id))
            .update(laravel::db::Values::new().set("result", laravel::db::Json(result)))
            .await
    })
    .await
    .expect("result stored");
    assert_eq!(open().await, current_record("new"));
}

#[laravel::test(app = app)]
async fn the_mcp_panel_link_names_the_record_path(app: Application) {
    note(&app, "edit").await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let got = common::mcp_call(&app, &admin_agent, "linknotes_get", json!({ "id": "edit" })).await;
    assert_eq!(
        got["panel_url"],
        format!("http://localhost/admin/resources/{SLUG}/records/edit"),
        "{got}"
    );
}
