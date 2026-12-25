//! `changes_hidden` is a count everywhere: an action dry run counts the previewed columns the
//! caller may not read, and an approval's preview counts the planned columns the viewer may not
//! read (an older row without `changes_columns` counts the fields its changes touch, never `0`).

use backroom::ActorKind;
use backroom::prelude::*;
use laravel::db::{col, values};
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

use crate::common;

/// A ticket (the m11 fixture's table) whose code and note only admins read.
#[model(table = "tickets")]
#[derive(Admin)]
pub struct Card {
    pub id: i64,
    pub title: String,
    pub status: String,
    pub priority: String,
    pub internal_code: Option<String>,
    pub note: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Card {
    fn fields(f: &mut Fields<Self>) {
        f.field(Card::id);
        f.field(Card::title);
        f.field(Card::status);
        f.field(Card::priority);
        f.field(Card::internal_code).read_roles(["admin"]);
        f.field(Card::note).read_roles(["admin"]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk", "approver"], Ops::READ | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![replan]
    }
}

/// Plans two changes over three previewed columns: the note keeps its value.
fn plan(_: &AdminContext, _: &Row, _: &Value) -> Value {
    json!({ "priority": "high", "internal_code": "Z-9", "note": "n" })
}

/// Replans the cards.
#[backroom::action(
    mutating,
    roles("admin", "clerk"),
    approval(by("approver")),
    preview(plan, Card::priority, Card::internal_code, Card::note)
)]
async fn replan(_cards: Targets<Card>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Replanned."))
}

/// A ticket whose key is for people.
#[model(table = "tickets")]
#[derive(Admin)]
pub struct Slip {
    pub id: i64,
    pub title: String,
    pub status: String,
    pub priority: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Slip {
    fn fields(f: &mut Fields<Self>) {
        f.field(Slip::id).human_only();
        f.field(Slip::title).searchable(true);
        f.field(Slip::status);
        f.field(Slip::priority);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk"], Ops::READ | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![rush]
    }
}

fn urgent(_: &AdminContext, _: &Row, _: &Value) -> Value {
    json!({ "priority": "high" })
}

/// Rushes every slip a query matches.
#[backroom::action(
    mutating,
    roles("admin", "clerk"),
    queued,
    max_targets = 1_000,
    preview(urgent, Slip::priority)
)]
async fn rush(_slips: Targets<Slip>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Rushed."))
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

const API: &str = "/api/admin/v2";

async fn card(app: &Application, admin: &str) -> String {
    let response = app
        .post(format!("{API}/resources/cards"))
        .token(admin)
        .json(json!({ "title": "One", "status": "open", "priority": "low", "internal_code": "A-1", "note": "n" }))
        .await;
    response.assert_status(201);
    response.json()["data"]["id"].to_string()
}

#[laravel::test(app = app)]
async fn an_action_dry_run_counts_the_previewed_columns_the_caller_cant_read(app: Application) {
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let clerk = common::token(&app, "user:2", ActorKind::Human, &["clerk"]).await;
    let id = card(&app, &admin).await;
    let body = json!({ "target_ids": [id], "input": {} });
    let dry = |token: String| {
        let (app, body) = (&app, body.clone());
        async move {
            let reply = app
                .post(format!("{API}/resources/cards/actions/replan/dry-run"))
                .token(&token)
                .json(body)
                .await;
            reply.assert_ok();
            reply.json()
        }
    };

    let hidden = dry(clerk).await;
    assert_eq!(hidden["changes_hidden"], 2, "two of three columns: {hidden}");
    assert_eq!(hidden["changes"], Value::Null, "{hidden}");

    let shown = dry(admin).await;
    assert_eq!(shown["changes_hidden"], 0, "{shown}");
    assert_eq!(
        shown["changes"][0]["fields"],
        json!({
            "priority": { "before": "low", "after": "high" },
            "internal_code": { "before": "A-1", "after": "Z-9" },
        }),
        "{shown}"
    );
}

/// A query's matches are news to whoever sent it, so their keys show only to one who may read them.
#[laravel::test(app = app)]
async fn an_all_matching_dry_run_names_no_key_its_caller_cant_read(app: Application) {
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let clerk = common::token(&app, "user:2", ActorKind::Human, &["clerk"]).await;
    let agent = common::token(&app, "agent:clerk", ActorKind::Agent, &["clerk"]).await;
    let id = card(&app, &admin).await;
    let dry = |token: String, body: Value| {
        let app = &app;
        async move {
            let reply = app
                .post(format!("{API}/resources/slips/actions/rush/dry-run"))
                .token(&token)
                .json(body)
                .await;
            reply.assert_ok();
            reply.json()
        }
    };
    let matching = json!({ "target_query": { "q": "One" }, "input": {} });
    let shown = dry(clerk, matching.clone()).await;
    assert_eq!(shown["changes"][0]["id"], id.as_str(), "{shown}");
    let hidden = dry(agent.clone(), matching).await;
    assert_eq!(hidden["targets"]["matched"], 1, "{hidden}");
    assert_eq!(hidden["changes"], Value::Null, "{hidden}");
    // One it named itself is no news.
    let named = dry(agent, json!({ "target_ids": [id.clone()], "input": {} })).await;
    assert_eq!(named["changes"][0]["id"], id.as_str(), "{named}");
}

#[laravel::test(app = app)]
async fn an_approval_preview_counts_the_planned_columns_the_viewer_cant_read(app: Application) {
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let approver = common::token(&app, "user:3", ActorKind::Human, &["approver"]).await;
    let id = card(&app, &admin).await;
    let requested = app
        .post(format!("{API}/resources/cards/actions/replan"))
        .token(&admin)
        .json(json!({ "target_ids": [id], "input": {} }))
        .await;
    requested.assert_status(202);
    let approval = requested.json()["approval_id"]
        .as_str()
        .expect("an approval")
        .to_owned();
    let preview = |token: String| {
        let (app, approval) = (&app, approval.clone());
        async move {
            let reply = app.get(format!("{API}/approvals/{approval}")).token(&token).await;
            reply.assert_ok();
            reply.json()["data"]["diff_preview"].clone()
        }
    };

    let for_approver = preview(approver.clone()).await;
    assert_eq!(for_approver["changes_hidden"], 2, "{for_approver}");
    assert!(for_approver.get("changes").is_none(), "{for_approver}");
    assert!(for_approver.get("changes_columns").is_none(), "{for_approver}");
    let for_admin = preview(admin.clone()).await;
    assert!(for_admin.get("changes_hidden").is_none(), "{for_admin}");

    // A row stored before `changes_columns` existed: nobody can tell which columns its changes
    // read, so they are hidden from everyone and counted by the fields they change.
    let mut older = for_admin.as_object().cloned().expect("a preview");
    older.remove("changes_columns");
    let key = approval.clone();
    app.scope(async move || {
        laravel::db::table("backroom_approvals")
            .filter(col("id").eq(key))
            .update(values! { diff_preview: laravel::db::Value::json(Value::Object(older)) })
            .await
    })
    .await
    .expect("the stored preview rewritten");
    for token in [admin, approver] {
        let older = preview(token).await;
        assert_eq!(older["changes_hidden"], 2, "two changed fields: {older}");
        assert!(older.get("changes").is_none(), "{older}");
    }
}
