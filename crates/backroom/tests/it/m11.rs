//! Display names, action previews, the approvals inbox, audit titles and filters, the
//! governance window, and branding.

use crate::common;

use std::cell::Cell;
use std::collections::BTreeMap;

use crate::common::{User, count, token};
use backroom::prelude::*;
use laravel::db::{col, values};
use laravel::model::{create, model};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

#[model]
#[derive(Admin)]
pub struct Ticket {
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
impl ModelResource for Ticket {
    fn fields(f: &mut Fields<Self>) {
        f.field(Ticket::id);
        f.field(Ticket::title);
        f.field(Ticket::status);
        f.field(Ticket::priority);
        f.field(Ticket::internal_code).read_roles(["admin"]);
        f.field(Ticket::note).redact();
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk", "approver"], Ops::READ | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![escalate, recode, boom, guarded, explode, touch, quiet, archive]
    }
}

/// Only the admin roles' first may read a memo's title.
#[model]
#[derive(Admin)]
pub struct Memo {
    pub id: i64,
    pub title: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Memo {
    fn fields(f: &mut Fields<Self>) {
        f.field(Memo::title).read_roles(["admin"]);
    }
}

/// A vault's title is redacted in the audit.
#[model]
#[derive(Admin)]
pub struct Vault {
    pub id: i64,
    pub title: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Vault {
    fn fields(f: &mut Fields<Self>) {
        f.field(Vault::title).redact();
    }
}

fn plan_priority(_: &AdminContext, row: &Row, _: &Value) -> Value {
    let leaked = row.keys().any(|key| key != "id" && key != "priority");
    json!({ "priority": if leaked { "LEAK" } else { "high" }, "status": "ignored" })
}

/// Raises the tickets' priority.
#[backroom::action(
    mutating,
    roles("admin", "clerk"),
    approval(by("approver")),
    preview(plan_priority, Ticket::priority)
)]
async fn escalate(_tickets: Targets<Ticket>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Escalated."))
}

fn plan_code(_: &AdminContext, _: &Row, _: &Value) -> Value {
    json!({ "internal_code": "Z-9" })
}

/// Recodes the tickets.
#[backroom::action(
    mutating,
    roles("admin", "clerk"),
    approval(by("approver")),
    preview(plan_code, Ticket::internal_code)
)]
async fn recode(_tickets: Targets<Ticket>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Recoded."))
}

fn plan_boom(_: &AdminContext, _: &Row, _: &Value) -> Value {
    panic!("the preview broke")
}

/// Has a broken preview.
#[backroom::action(
    mutating,
    roles("admin"),
    approval(by("approver")),
    preview(plan_boom, Ticket::priority)
)]
async fn boom(_tickets: Targets<Ticket>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Boom."))
}

thread_local! {
    /// Makes `guarded` refuse. Each test runs on its own current-thread runtime.
    static REFUSE: Cell<bool> = const { Cell::new(false) };
}

fn code_gate(_: &AdminContext, row: &Row) -> Option<String> {
    REFUSE.get().then(|| {
        format!(
            "Code is {}.",
            row.get("internal_code").and_then(Value::as_str).unwrap_or("?")
        )
    })
}

/// Checks the code first.
#[backroom::action(
    mutating,
    roles("admin"),
    approval(by("approver")),
    can_run(code_gate, Ticket::internal_code)
)]
async fn guarded(_tickets: Targets<Ticket>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Guarded."))
}

/// Fails with a message only its requester should read.
#[backroom::action(mutating, roles("admin"), approval(by("approver")))]
async fn explode(_tickets: Targets<Ticket>) -> backroom::Result<ActionResponse> {
    Err(BackroomError::Validation {
        message: "Secret 42 is wrong.".into(),
        fields: BTreeMap::from([("code".to_owned(), vec!["Secret 42".into()])]),
    })
}

fn plan_nothing(_: &AdminContext, _: &Row, _: &Value) -> Value {
    Value::Null
}

/// Has a preview that plans nothing.
#[backroom::action(
    mutating,
    roles("admin"),
    approval(by("approver")),
    preview(plan_nothing, Ticket::priority)
)]
async fn quiet(_tickets: Targets<Ticket>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Quiet."))
}

/// Archives the tickets once an admin agrees.
#[backroom::action(mutating, roles("admin", "clerk"), approval(by("admin")))]
async fn archive(_tickets: Targets<Ticket>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Archived."))
}

/// Touches one ticket right away.
#[backroom::action(mutating, roles("admin"))]
async fn touch(_tickets: Targets<Ticket>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Touched."))
}

fn app() -> Application {
    common::configure_with(
        BackroomPanel::new("m11")
            .admin_roles(["admin", "auditor"])
            .names_from(User::name)
            .discover(module_path!()),
    )
    .create()
}

const API: &str = "/api/admin/v2";

/// A person named `name` (their actor ID is `user:<id>`).
async fn person(app: &Application, name: &str, role: &str) -> String {
    let (name, email) = (name.to_owned(), format!("{}@example.com", name.to_lowercase()));
    let role = role.to_owned();
    let user = app
        .scope(async move || {
            create!(User {
                name: name.as_str(),
                email: email.as_str(),
                password: "password",
                role: role.as_str(),
            })
            .await
        })
        .await
        .expect("user created");
    format!("user:{}", user.id)
}

async fn ticket(app: &Application, admin: &str, title: &str, priority: &str) -> i64 {
    let response = app
        .post(format!("{API}/resources/tickets"))
        .token(admin)
        .json(json!({ "title": title, "status": "open", "priority": priority, "internal_code": "A-1", "note": "n" }))
        .await;
    response.assert_status(201);
    response.json()["data"]["id"].as_i64().expect("id")
}

async fn run(app: &Application, token: &str, action: &str, targets: &[i64]) -> TestResponse {
    let targets: Vec<String> = targets.iter().map(ToString::to_string).collect();
    app.post(format!("{API}/resources/tickets/actions/{action}"))
        .token(token)
        .json(json!({ "target_ids": targets, "input": {} }))
        .await
}

async fn request(app: &Application, token: &str, action: &str, targets: &[i64]) -> String {
    let response = run(app, token, action, targets).await;
    response.assert_status(202);
    response.json()["approval_id"].as_str().expect("id").to_owned()
}

async fn show(app: &Application, token: &str, id: &str) -> Value {
    let response = app.get(format!("{API}/approvals/{id}")).token(token).await;
    response.assert_ok();
    response.json()
}

async fn decide(app: &Application, token: &str, id: &str, decision: &str) -> TestResponse {
    app.post(format!("{API}/approvals/{id}/{decision}"))
        .token(token)
        .json(json!({ "reason": "Needs another pass" }))
        .await
}

#[laravel::test(app = app)]
async fn names_follow_the_kind_each_row_records(app: Application) {
    let ada = person(&app, "Ada", "admin").await;
    let bob = person(&app, "Bob", "approver").await;
    let cy = person(&app, "Cy", "clerk").await;
    let admin = token(&app, &ada, ActorKind::Human, &["admin"]).await;
    let approver = token(&app, &bob, ActorKind::Human, &["approver"]).await;
    // An agent token may carry any id, even one that looks like a person's.
    let imposter = token(&app, &cy, ActorKind::Agent, &["clerk"]).await;
    let helper = token(&app, "agent:helper", ActorKind::Agent, &["clerk"]).await;
    let one = ticket(&app, &admin, "Printer jam", "low").await;

    let id = request(&app, &imposter, "escalate", &[one]).await;
    let seen = show(&app, &admin, &id).await;
    assert_eq!(seen["actors"]["agent"][&cy], cy, "{seen}");
    assert!(
        seen["actors"]["human"].get(&cy).is_none(),
        "never Cy's name for an agent"
    );

    let decided = decide(&app, &approver, &id, "approve").await;
    decided.assert_ok();
    let decided = decided.json();
    assert_eq!(decided["data"]["decision_kind"], "approved");
    assert_eq!(decided["data"]["decided_by_id"], bob);
    assert_eq!(decided["actors"]["human"][&bob], "Bob");
    assert_eq!(decided["actors"]["agent"][&cy], cy);

    let executed = app
        .get(format!("{API}/audit?event=approval.executed"))
        .token(&admin)
        .await
        .json();
    let row = &executed["data"][0];
    assert_eq!(
        (&row["requested_by_id"], &row["requested_by_kind"]),
        (&json!(cy), &json!("agent"))
    );
    assert_eq!(executed["actors"]["agent"][&cy], cy);
    assert!(executed["actors"]["human"].get(&cy).is_none());
    assert_eq!(executed["actors"]["human"][&bob], "Bob", "the approver");

    run(&app, &helper, "escalate", &[one]).await.assert_status(202);
    let agents = app
        .get(format!("{API}/audit?actor_kind=agent"))
        .token(&admin)
        .await
        .json();
    let rows = agents["data"].as_array().expect("rows");
    assert!(
        !rows.is_empty() && rows.iter().all(|row| row["actor_kind"] == "agent"),
        "{agents}"
    );
    assert_eq!(agents["actors"]["agent"]["agent:helper"], "helper");

    let schema = app.get(format!("{API}/schema")).token(&admin).await.json();
    assert_eq!(schema["actor"]["display_name"], "Ada");

    let tokens = app.get(format!("{API}/tokens")).token(&admin).await.json();
    assert_eq!(tokens["actors"]["agent"]["agent:helper"], "helper");
    assert!(
        tokens["actors"]["human"].get("test").is_none(),
        "a trusted minter isn't a person: {tokens}"
    );
}

thread_local! {
    static NAME_CALLS: Cell<usize> = const { Cell::new(0) };
}

fn failing_names_app() -> Application {
    common::configure_with(
        BackroomPanel::new("m11")
            .admin_roles(["admin", "auditor"])
            .actor_names(|ids: Vec<Value>| async move {
                NAME_CALLS.set(NAME_CALLS.get() + 1);
                assert!(!ids.is_empty(), "never called for no people");
                Err(laravel::Error::msg("the directory is down"))
            })
            .discover(module_path!()),
    )
    .create()
}

#[laravel::test(app = failing_names_app)]
async fn a_failing_name_resolver_falls_back_to_ids(app: Application) {
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let agent = token(&app, "agent:bot", ActorKind::Agent, &["clerk"]).await;
    let one = ticket(&app, &admin, "One", "low").await;
    request(&app, &agent, "escalate", &[one]).await;
    request(&app, &agent, "escalate", &[one]).await;

    NAME_CALLS.set(0);
    let audit = app.get(format!("{API}/audit")).token(&admin).await.json();
    assert_eq!(NAME_CALLS.get(), 1, "one batched call per response");
    assert_eq!(audit["actors"]["human"]["user:1"], "user:1");
    assert_eq!(audit["actors"]["agent"]["agent:bot"], "bot");

    NAME_CALLS.set(0);
    let agents = app
        .get(format!("{API}/audit?actor_kind=agent"))
        .token(&admin)
        .await
        .json();
    assert_eq!(NAME_CALLS.get(), 0, "no people, no call");
    assert_eq!(agents["actors"]["human"], json!({}));
}

#[laravel::test(app = app)]
async fn previews_plan_changes_for_viewers_who_may_read_them(app: Application) {
    let admin = token(&app, "user:ada", ActorKind::Human, &["admin"]).await;
    let clerk = token(&app, "user:clerk", ActorKind::Human, &["clerk"]).await;
    let approver = token(&app, "user:approver", ActorKind::Human, &["approver"]).await;
    let low = ticket(&app, &admin, "Low", "low").await;
    let high = ticket(&app, &admin, "High", "high").await;

    // The clerk may read `priority`: changes are stored, unchanged targets have no fields.
    let id = request(&app, &clerk, "escalate", &[low, high]).await;
    let seen = show(&app, &approver, &id).await;
    let preview = &seen["data"]["diff_preview"];
    assert_eq!(preview["changes_columns"], json!(["priority"]), "{preview}");
    assert_eq!(
        preview["changes"],
        json!([
            { "id": low.to_string(), "fields": { "priority": { "before": "low", "after": "high" } } },
            { "id": high.to_string(), "fields": {} },
        ]),
        "only declared columns reach the function, and undeclared keys are dropped"
    );

    // Planned changes over an admin-only column: hidden from the approver, shown to the admin.
    let coded = request(&app, &admin, "recode", &[low]).await;
    let for_approver = show(&app, &approver, &coded).await["data"]["diff_preview"].clone();
    assert!(for_approver.get("changes").is_none(), "{for_approver}");
    assert!(
        for_approver.get("changes_columns").is_none(),
        "hidden column names don't leak"
    );
    assert_eq!(for_approver["changes_hidden"], 1, "one column it can't read");
    let for_admin = show(&app, &admin, &coded).await["data"]["diff_preview"].clone();
    assert_eq!(
        for_admin["changes"][0]["fields"]["internal_code"],
        json!({ "before": "A-1", "after": "Z-9" })
    );

    // A requester who can't read a declared column gets no preview at all.
    let blind = request(&app, &clerk, "recode", &[low]).await;
    let stored = show(&app, &admin, &blind).await["data"]["diff_preview"].clone();
    assert!(
        stored.get("changes").is_none() && stored.get("changes_hidden").is_none(),
        "{stored}"
    );

    // A preview that plans nothing for any target stores none.
    let silent = request(&app, &admin, "quiet", &[low]).await;
    let stored = show(&app, &admin, &silent).await["data"]["diff_preview"].clone();
    assert!(stored.get("changes").is_none(), "{stored}");

    // A panicking preview stores none; the request still stands.
    let broken = request(&app, &admin, "boom", &[low]).await;
    let stored = show(&app, &admin, &broken).await["data"]["diff_preview"].clone();
    assert!(stored.get("changes").is_none(), "{stored}");
}

/// A preview stored before `changes_columns` existed, or with a key this version doesn't know,
/// still reads: only the projected preview is typed, with every key optional and unknown ones
/// left out, so an older row never loses its preview.
#[laravel::test(app = app)]
async fn an_older_stored_preview_still_reads(app: Application) {
    let admin = token(&app, "user:ada", ActorKind::Human, &["admin"]).await;
    let low = ticket(&app, &admin, "Low", "low").await;
    let id = request(&app, &admin, "recode", &[low]).await;
    let stored = show(&app, &admin, &id).await["data"]["diff_preview"].clone();
    let mut older = stored.as_object().cloned().expect("a stored preview");
    older.remove("changes_columns");
    older.insert("legacy_note".to_owned(), json!("from an older version"));
    let key = id.clone();
    app.scope(async move || {
        laravel::db::table("backroom_approvals")
            .filter(col("id").eq(key))
            .update(values! { diff_preview: laravel::db::Value::json(Value::Object(older)) })
            .await
    })
    .await
    .expect("the stored preview rewritten");
    let preview = show(&app, &admin, &id).await["data"]["diff_preview"].clone();
    assert_eq!(preview["targets"], stored["targets"], "{preview}");
    assert_eq!(preview["input"], stored["input"], "{preview}");
    assert!(
        preview.get("legacy_note").is_none(),
        "an unknown key is left out: {preview}"
    );
    // Without `changes_columns` nobody can tell which columns the changes read: hidden, counted
    // by the fields they change.
    assert!(preview.get("changes").is_none(), "{preview}");
    assert_eq!(preview["changes_hidden"], 1, "{preview}");
}

#[laravel::test(app = app)]
async fn the_inbox_pages_over_visible_requests_by_effective_status(app: Application) {
    let admin = token(&app, "user:ada", ActorKind::Human, &["admin"]).await;
    let mine = token(&app, "agent:mine", ActorKind::Agent, &["clerk"]).await;
    let theirs = token(&app, "agent:theirs", ActorKind::Agent, &["clerk"]).await;
    let one = ticket(&app, &admin, "One", "low").await;
    let mut own = Vec::new();
    for _ in 0..3 {
        own.push(request(&app, &mine, "escalate", &[one]).await);
        request(&app, &theirs, "escalate", &[one]).await;
    }

    let mut paged = Vec::new();
    for page in 1..=3 {
        let body = app
            .get(format!("{API}/approvals?view=waiting&per_page=1&page={page}"))
            .token(&mine)
            .await
            .json();
        assert_eq!(body["data"].as_array().map(Vec::len), Some(1), "{body}");
        assert_eq!(body["has_more"], page < 3, "page {page}: {body}");
        paged.push(body["data"][0]["id"].as_str().expect("id").to_owned());
    }
    assert_eq!(paged, own, "oldest first, only visible rows, none twice");

    for (query, field) in [
        ("view=bogus", "view"),
        ("view=waiting&status=executed", "status"),
        ("view=history&status=pending", "status"),
        ("limit=x", "limit"),
    ] {
        let response = app.get(format!("{API}/approvals?{query}")).token(&admin).await;
        response.assert_status(422);
        assert!(response.text().contains(field), "{query}: {}", response.text());
    }
    let legacy = app.get(format!("{API}/approvals")).token(&admin).await.json();
    assert_eq!(legacy["data"].as_array().map(Vec::len), Some(6));
    assert!(legacy.get("page").is_none() && legacy.get("actors").is_some());

    // Past the deadline, nothing is waiting and History holds them as expired.
    app.travel(std::time::Duration::from_secs(2 * 3600));
    let waiting = app
        .get(format!("{API}/approvals?view=waiting"))
        .token(&admin)
        .await
        .json();
    assert_eq!(waiting["data"], json!([]));
    let expired = app
        .get(format!("{API}/approvals?view=history&status=expired&per_page=100"))
        .token(&admin)
        .await
        .json();
    assert_eq!(expired["data"].as_array().map(Vec::len), Some(6), "{expired}");
    assert!(
        expired["data"]
            .as_array()
            .expect("rows")
            .iter()
            .all(|row| row["status"] == "expired" && row["decision_kind"] == "expired")
    );
    let legacy = app
        .get(format!("{API}/approvals?status=expired"))
        .token(&admin)
        .await
        .json();
    assert_eq!(legacy["data"].as_array().map(Vec::len), Some(6));

    // A decision on an overdue request still records the expiry.
    let approver = token(&app, "user:approver", ActorKind::Human, &["approver"]).await;
    decide(&app, &approver, &own[0], "approve").await.assert_status(410);
    assert_eq!(
        common::count_sql(
            &app,
            format!(
                "SELECT COUNT(*) FROM backroom_approvals WHERE id = '{}' AND status = 'expired'",
                own[0]
            )
        )
        .await,
        1
    );
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE event = 'approval.expired'"
        )
        .await,
        1
    );
}

#[laravel::test(app = app)]
async fn decisions_say_who_and_how_and_keep_machine_messages_to_those_allowed(app: Application) {
    let admin = token(&app, "user:ada", ActorKind::Human, &["admin"]).await;
    let other_admin = token(&app, "user:grace", ActorKind::Human, &["admin"]).await;
    let approver = token(&app, "user:approver", ActorKind::Human, &["approver"]).await;
    let agent = token(&app, "agent:bot", ActorKind::Agent, &["clerk"]).await;
    let one = ticket(&app, &admin, "One", "low").await;

    // Rejected by a person, with a note.
    let id = request(&app, &admin, "escalate", &[one]).await;
    decide(&app, &approver, &id, "reject").await.assert_ok();
    let seen = show(&app, &admin, &id).await["data"].clone();
    assert_eq!(
        (&seen["decision_kind"], &seen["decided_by_id"], &seen["decision_reason"]),
        (
            &json!("rejected"),
            &json!("user:approver"),
            &json!("Needs another pass")
        )
    );
    assert_eq!(seen["approved_by_id"], Value::Null);

    // Refused on re-verification: the reason comes from a column the approver can't read.
    let id = request(&app, &admin, "guarded", &[one]).await;
    REFUSE.set(true);
    let refused = decide(&app, &approver, &id, "approve").await;
    REFUSE.set(false);
    refused.assert_status(403);
    assert!(
        refused.text().contains("no longer allowed") && !refused.text().contains("A-1"),
        "{}",
        refused.text()
    );
    let for_approver = show(&app, &approver, &id).await["data"].clone();
    assert_eq!(for_approver["decision_kind"], "refused");
    assert_eq!(for_approver["decided_by_id"], "user:approver");
    // The generic refusal counts the refused records.
    assert_eq!(
        for_approver["decision_reason"],
        "It was no longer allowed when it was approved: 1 of its records was refused."
    );
    assert_eq!(for_approver["result"], Value::Null, "{for_approver}");
    let reason = |body: &Value| body["decision_reason"].as_str().unwrap_or_default().to_owned();
    let for_requester = show(&app, &admin, &id).await["data"].clone();
    assert!(reason(&for_requester).contains("Code is A-1."), "{for_requester}");
    let for_reader = show(&app, &other_admin, &id).await["data"].clone();
    assert!(
        reason(&for_reader).contains("Code is A-1."),
        "an admin may read the can_run column: {for_reader}"
    );

    // Failed: the message (and its fields) only for the requester.
    let id = request(&app, &admin, "explode", &[one]).await;
    let failed = decide(&app, &approver, &id, "approve").await;
    failed.assert_status(422);
    let body = failed.json();
    assert_eq!(body["error"]["message"], "It failed when it ran.");
    assert!(body["error"].get("fields").is_none(), "{body}");
    assert!(!failed.text().contains("Secret 42"), "{}", failed.text());
    let for_approver = show(&app, &approver, &id).await["data"].clone();
    assert_eq!(for_approver["decision_kind"], "failed");
    assert_eq!(for_approver["decision_reason"], "It failed when it ran.");
    assert_eq!(for_approver["result"]["error"]["message"], "It failed when it ran.");
    let for_other_admin = show(&app, &other_admin, &id).await["data"].clone();
    assert_eq!(for_other_admin["decision_reason"], "It failed when it ran.");
    let for_requester = show(&app, &admin, &id).await["data"].clone();
    assert_eq!(for_requester["decision_reason"], "Secret 42 is wrong.");

    // Who may decide, and why not.
    let id = request(&app, &agent, "escalate", &[one]).await;
    let reason = |body: Value| body["data"]["decision"].clone();
    assert_eq!(
        reason(show(&app, &approver, &id).await),
        json!({ "can_decide": true, "reason": null })
    );
    assert_eq!(
        reason(show(&app, &admin, &id).await),
        json!({ "can_decide": false, "reason": "Needs Approver.", "reason_code": "role" })
    );
    assert_eq!(
        reason(show(&app, &agent, &id).await),
        json!({ "can_decide": false, "reason": "Only people can decide.", "reason_code": "not_human" })
    );
    let dual = token(&app, "user:dual", ActorKind::Human, &["clerk", "approver"]).await;
    let own = request(&app, &dual, "escalate", &[one]).await;
    assert_eq!(
        reason(show(&app, &dual, &own).await),
        json!({ "can_decide": false, "reason": "You asked for this; another approver must decide.", "reason_code": "self" })
    );

    // Provenance: surface and trace for everyone who sees it; the token name for managers and
    // the token's own actor.
    let provenance = |body: Value| body["data"]["provenance"].clone();
    let by_admin = provenance(show(&app, &admin, &id).await);
    assert_eq!(by_admin["surface"], "api");
    assert!(by_admin["trace_id"].is_string());
    assert_eq!(by_admin["token_name"], "agent:bot token");
    assert_eq!(
        provenance(show(&app, &agent, &id).await)["token_name"],
        "agent:bot token"
    );
    assert_eq!(provenance(show(&app, &approver, &id).await)["token_name"], Value::Null);
}

/// The audit log's `SELECT`s that `work` runs.
async fn audit_selects<T>(app: &Application, work: impl AsyncFnOnce() -> T) -> (T, Vec<String>) {
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let listening = std::sync::Arc::clone(&seen);
    app.scope(async move || {
        laravel::db::listen(move |query| {
            let sql = query.sql.to_ascii_lowercase();
            if sql.trim_start().starts_with("select") && sql.contains("backroom_audit_logs") {
                listening.lock().unwrap().push(sql);
            }
        });
    })
    .await;
    seen.lock().unwrap().clear();
    let answer = work().await;
    let selects = seen.lock().unwrap().clone();
    (answer, selects)
}

/// A request's surface and trace are its own: read without the audit log, and still there once
/// that is pruned. A request stored without them reads its audit row, by the index's leading column.
#[laravel::test(app = app)]
async fn provenance_is_read_from_the_request(app: Application) {
    let admin = token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let approver = token(&app, "user:approver", ActorKind::Human, &["approver"]).await;
    let ids = [
        ticket(&app, &admin, "One", "low").await,
        ticket(&app, &admin, "Two", "low").await,
        ticket(&app, &admin, "Three", "low").await,
    ];
    let stored = request(&app, &admin, "escalate", &[ids[0]]).await;
    let older = request(&app, &admin, "escalate", &[ids[1]]).await;
    let partial = request(&app, &admin, "escalate", &[ids[2]]).await;
    let provenance = |body: Value| body["data"]["provenance"].clone();
    let before = [
        provenance(show(&app, &admin, &stored).await),
        provenance(show(&app, &admin, &older).await),
        provenance(show(&app, &admin, &partial).await),
    ];
    // The columns selected name the slug too: only the conditions count.
    let by_slug = |sql: &str| {
        let sql = sql.to_lowercase();
        sql.split_once(" where ")
            .is_some_and(|(_, wheres)| wheres.contains("resource_slug"))
    };
    let set_null = async |id: &str, columns: &[&str]| {
        let id = id.to_owned();
        let values = columns
            .iter()
            .fold(values! {}, |values, column| values.set(*column, None::<String>));
        app.scope(async move || {
            laravel::db::table("backroom_approvals")
                .filter(col("id").eq(id))
                .update(values)
                .await
        })
        .await
        .unwrap();
    };

    let (pending, selects) = audit_selects(&app, async || {
        app.get(format!("{API}/approvals")).token(&approver).await.json()
    })
    .await;
    assert_eq!(pending["data"].as_array().map(Vec::len), Some(3), "{pending}");
    assert_eq!(
        selects,
        Vec::<String>::new(),
        "a page of new requests reads no audit row"
    );

    set_null(&older, &["surface", "trace_id"]).await;
    set_null(&partial, &["trace_id"]).await;
    for (id, was) in [(&older, &before[1]), (&partial, &before[2])] {
        let (seen, selects) = audit_selects(&app, async || show(&app, &admin, id).await).await;
        assert_eq!(&provenance(seen), was);
        assert!(!selects.is_empty());
        assert!(selects.iter().all(|sql| by_slug(sql)), "{selects:?}");
    }

    decide(&app, &approver, &stored, "reject").await.assert_ok();
    let (rejected, selects) = audit_selects(&app, async || show(&app, &admin, &stored).await).await;
    assert_eq!(rejected["data"]["decided_by_id"], "user:approver", "{rejected}");
    assert_eq!(selects.len(), 1, "{selects:?}");
    assert!(by_slug(&selects[0]), "{selects:?}");

    app.scope(async || laravel::db::table("backroom_audit_logs").delete().await)
        .await
        .unwrap();
    assert_eq!(provenance(show(&app, &admin, &stored).await), before[0]);
    let gone = provenance(show(&app, &admin, &older).await);
    assert_eq!((&gone["surface"], &gone["trace_id"]), (&Value::Null, &Value::Null));
}

async fn audit(app: &Application, token: &str, query: &str) -> Value {
    let response = app.get(format!("{API}/audit?{query}")).token(token).await;
    response.assert_ok();
    response.json()
}

async fn title_of(app: &Application, event: &str, resource: &str) -> Value {
    let admin = token(app, "user:titles", ActorKind::Human, &["admin"]).await;
    let rows = audit(app, &admin, &format!("event={event}&resource={resource}")).await;
    rows["data"][0]["subject_title"].clone()
}

#[laravel::test(app = app)]
async fn audit_rows_keep_safe_titles_and_filter_by_everything(app: Application) {
    let admin = token(&app, "user:ada", ActorKind::Human, &["admin"]).await;
    let approver = token(&app, "user:approver", ActorKind::Human, &["approver"]).await;
    let clerk = token(&app, "user:clerk", ActorKind::Human, &["clerk"]).await;
    let one = ticket(&app, &admin, "Printer jam", "low").await;
    assert_eq!(title_of(&app, "resource.created", "tickets").await, "Printer jam");

    app.patch(format!("{API}/resources/tickets/records/{one}"))
        .token(&admin)
        .json(json!({ "title": "Printer fixed" }))
        .await
        .assert_ok();
    assert_eq!(title_of(&app, "resource.updated", "tickets").await, "Printer fixed");
    run(&app, &admin, "touch", &[one]).await.assert_ok();
    assert_eq!(title_of(&app, "action.executed", "tickets").await, "Printer fixed");
    let id = request(&app, &admin, "escalate", &[one]).await;
    assert_eq!(title_of(&app, "approval.requested", "tickets").await, "Printer fixed");
    decide(&app, &approver, &id, "reject").await.assert_ok();
    assert_eq!(title_of(&app, "approval.rejected", "tickets").await, "Printer fixed");
    let id = request(&app, &admin, "explode", &[one]).await;
    decide(&app, &approver, &id, "approve").await.assert_status(422);
    assert_eq!(title_of(&app, "approval.executed", "tickets").await, "Printer fixed");
    app.delete(format!("{API}/resources/tickets/records/{one}"))
        .token(&admin)
        .await
        .assert_status(204);
    assert_eq!(title_of(&app, "resource.deleted", "tickets").await, "Printer fixed");

    // An admin role that can't read the title, or a redacted title: no title is kept.
    app.post(format!("{API}/resources/memos"))
        .token(&admin)
        .json(json!({ "title": "Layoffs" }))
        .await
        .assert_status(201);
    assert_eq!(title_of(&app, "resource.created", "memos").await, Value::Null);
    app.post(format!("{API}/resources/vaults"))
        .token(&admin)
        .json(json!({ "title": "Keys" }))
        .await
        .assert_status(201);
    assert_eq!(title_of(&app, "resource.created", "vaults").await, Value::Null);

    app.post(format!("{API}/resources/tickets"))
        .token(&clerk)
        .json(json!({ "title": "No", "status": "open", "priority": "low" }))
        .await
        .assert_forbidden();
    let denied = audit(&app, &admin, "outcome=denied").await;
    assert!(
        denied["total"].as_u64() >= Some(1)
            && denied["data"]
                .as_array()
                .expect("rows")
                .iter()
                .all(|row| row["outcome"] == "denied")
    );
    let either = audit(&app, &admin, "outcome=denied,error").await;
    assert!(either["total"].as_u64() > denied["total"].as_u64(), "{either}");
    let humans = audit(&app, &admin, "actor_kind=human&surface=api,mcp").await;
    assert!(
        humans["data"]
            .as_array()
            .expect("rows")
            .iter()
            .all(|row| row["actor_kind"] == "human" && row["surface"] == "api")
    );
    let trace = denied["data"][0]["trace_id"].as_str().expect("trace").to_owned();
    let traced = audit(&app, &admin, &format!("trace={trace}")).await;
    assert!(
        traced["data"]
            .as_array()
            .expect("rows")
            .iter()
            .all(|row| row["trace_id"] == trace.as_str())
    );
    let token_id = denied["data"][0]["token_id"].as_str().expect("token").to_owned();
    let by_token = audit(&app, &admin, &format!("token={token_id}")).await;
    assert!(by_token["total"].as_u64() >= Some(1));
    let future = audit(&app, &admin, "from=2999-01-01T00:00:00Z").await;
    assert_eq!(future["total"], 0);
    let past = audit(&app, &admin, "to=2000-01-01T00:00:00Z").await;
    assert_eq!(past["total"], 0);
    for (query, field) in [
        ("outcome=great", "outcome"),
        ("surface=fax", "surface"),
        ("actor_kind=robot", "actor_kind"),
        ("from=yesterday", "from"),
    ] {
        let response = app.get(format!("{API}/audit?{query}")).token(&admin).await;
        response.assert_status(422);
        assert!(response.text().contains(field), "{query}: {}", response.text());
    }

    // The governance tiles link to audit queries over the same window.
    let agent = token(&app, "agent:bot", ActorKind::Agent, &["clerk"]).await;
    let two = ticket(&app, &admin, "Two", "low").await;
    request(&app, &agent, "escalate", &[two]).await;
    run(&app, &agent, "touch", &[two]).await.assert_forbidden();
    let row = app.get(format!("{API}/governance")).token(&admin).await.json()["data"].clone();
    let window = |value: &Value| value.as_str().expect("timestamp").replace('+', "%2B");
    let (from, to) = (window(&row["window"]["from"]), window(&row["window"]["to"]));
    let refused = audit(&app, &admin, &format!("outcome=denied&from={from}&to={to}")).await;
    assert_eq!(refused["total"], row["refused"], "{row}");
    let agents = audit(
        &app,
        &admin,
        &format!("actor_kind=agent&outcome=ok,error,pending_approval&from={from}&to={to}"),
    )
    .await;
    assert_eq!(agents["total"], row["agent_actions"], "{row}");
}

async fn boot_error(panel: BackroomPanel) -> String {
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(move |providers| {
            providers.add(panel);
        })
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

#[laravel::test]
async fn branding_is_checked_at_boot() {
    let base = || BackroomPanel::new("brand").admin_roles(["admin"]);
    for (panel, expected) in [
        (base().logo("javascript:alert(1)"), "logo"),
        (base().logo("//evil.example/logo.svg"), "logo"),
        (base().accent("#12"), "accent"),
        (base().accent("indigo"), "accent"),
        (base().environment("  "), "environment"),
        (
            base().environment_warning("a much too long environment name"),
            "environment",
        ),
    ] {
        let error = boot_error(panel).await;
        assert!(error.contains(expected), "{expected}: {error}");
    }
}

fn branded() -> Application {
    common::configure_with(
        BackroomPanel::new("brand")
            .admin_roles(["admin"])
            .roles_from(User::role)
            .logo("/images/acme.svg")
            .accent("#4f46e5")
            .environment_warning("production"),
    )
    .create()
}

#[laravel::test(app = branded)]
async fn the_bootstrap_carries_the_branding(app: Application) {
    let admin = common::user(&app, "admin@example.com", "admin").await;
    let shell = app.get("/admin").acting_as(&admin).await;
    shell.assert_ok();
    let text = shell.text();
    for expected in [
        r#""logo":"/images/acme.svg""#,
        r##""accent":"#4f46e5""##,
        r#""environment":{"label":"production","warning":true}"#,
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
}

#[laravel::test(app = app)]
async fn an_agent_sharing_a_persons_id_is_not_that_person(app: Application) {
    // Ada holds both roles; each of her tokens acts with its own.
    common::ensure_token_user(&app, "user:ada", ActorKind::Human, &["admin", "approver"]).await;
    let admin = token(&app, "user:ada", ActorKind::Human, &["admin"]).await;
    let approver = token(&app, "user:approver", ActorKind::Human, &["approver"]).await;
    let twin = token(&app, "user:ada", ActorKind::Agent, &["clerk"]).await;
    let one = ticket(&app, &admin, "One", "low").await;

    // The person's own failed request: the agent with the same id sees neither it nor its message.
    let id = request(&app, &admin, "explode", &[one]).await;
    decide(&app, &approver, &id, "approve").await.assert_status(422);
    app.get(format!("{API}/approvals/{id}"))
        .token(&twin)
        .await
        .assert_not_found();
    let listed = app.get(format!("{API}/approvals")).token(&twin).await.json();
    assert_eq!(listed["data"], json!([]), "{listed}");

    // The agent's own request: the person with the same id is not its requester.
    let theirs = request(&app, &twin, "escalate", &[one]).await;
    let seen = show(&app, &twin, &theirs).await["data"].clone();
    assert_eq!(seen["provenance"]["token_name"], "user:ada token");
    let dual = token(&app, "user:ada", ActorKind::Human, &["approver"]).await;
    let by_person = show(&app, &dual, &theirs).await["data"].clone();
    assert_eq!(
        by_person["provenance"]["token_name"],
        Value::Null,
        "not the token's actor"
    );
    assert_eq!(
        by_person["decision"]["can_decide"], true,
        "a different principal may decide"
    );
}

#[laravel::test(app = app)]
async fn history_pages_only_over_requests_the_viewer_may_see(app: Application) {
    let admin = token(&app, "user:ada", ActorKind::Human, &["admin"]).await;
    let clerk = token(&app, "user:clerk", ActorKind::Human, &["clerk"]).await;
    let approver = token(&app, "user:approver", ActorKind::Human, &["approver"]).await;
    let one = ticket(&app, &admin, "One", "low").await;
    let mut visible = Vec::new();
    for _ in 0..3 {
        visible.push(request(&app, &clerk, "escalate", &[one]).await);
        // Only admins decide archives, so the approver never sees these.
        request(&app, &clerk, "archive", &[one]).await;
        request(&app, &clerk, "archive", &[one]).await;
    }
    app.travel(std::time::Duration::from_secs(2 * 3600));

    let mut seen = Vec::new();
    for page in 1..=3 {
        let body = app
            .get(format!("{API}/approvals?view=history&per_page=1&page={page}"))
            .token(&approver)
            .await
            .json();
        assert_eq!(body["data"].as_array().map(Vec::len), Some(1), "page {page}: {body}");
        assert_eq!(body["has_more"], page < 3, "page {page}: {body}");
        seen.push(body["data"][0]["id"].as_str().expect("id").to_owned());
    }
    visible.reverse();
    assert_eq!(seen, visible, "newest first, only visible rows, none twice");
    let past = app
        .get(format!("{API}/approvals?view=history&per_page=1&page=4"))
        .token(&approver)
        .await
        .json();
    assert_eq!((&past["data"], &past["has_more"]), (&json!([]), &json!(false)));
}
