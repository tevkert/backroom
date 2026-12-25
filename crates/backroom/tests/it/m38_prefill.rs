//! `prefill = path`: the input values an action suggests for one record, read through the
//! caller's projection, behind the same gates as running it, and checked against the input
//! schema before they leave.

use crate::common;

use backroom::prelude::*;
use laravel::db::Values;
use laravel::model::model;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";
/// The session API the panel's own screens use.
const SESSION_API: &str = "/admin/api/v2";
const HEADER: &str = "x-backroom-identity";

#[model(table = "m38_tasks")]
#[derive(Admin)]
pub struct Task {
    pub id: i64,
    pub title: String,
    pub status: String,
    pub vendor_id: Option<i64>,
    pub note: Option<String>,
}

#[backroom::resource]
impl ModelResource for Task {
    fn options(o: &mut Options<Self>) {
        o.slug("tasks");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Task::note).read_roles(["admin"]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().scope(["clerk"], Ops::READ | Ops::ACTIONS, field(Task::status).ne("closed"))
    }

    fn actions() -> Actions<Self> {
        actions![refund, refund_admin, attach, plain, refund_all]
    }
}

/// The amount is the title's length; the reason repeats the note when the caller reads it.
async fn suggest(_: &AdminContext, task: Picked<'_, Task>) -> backroom::Result<Prefill> {
    let title = task.get(Task::title).unwrap_or_default();
    Ok(match title.as_str() {
        "badkey" => Prefill::new().set("nope", 1),
        "badvalue" => Prefill::new().set("amount", "lots"),
        "fraction" => Prefill::new().set("amount", 2.5),
        _ => {
            let note = match task.get(Task::note) {
                Some(Some(note)) => note,
                Some(None) => "no note".to_owned(),
                None => "unseen".to_owned(),
            };
            Prefill::new().set("amount", title.len()).set("reason", note)
        }
    })
}

fn not_locked(_: &AdminContext, row: &Row) -> Option<String> {
    (row.get("status") == Some(&json!("locked"))).then(|| "This task is locked.".to_owned())
}

/// Refunds one task.
#[backroom::action(
    mutating,
    roles("admin", "clerk"),
    prefill = suggest,
    can_run(not_locked, Task::status)
)]
async fn refund(
    task: One<Task>,
    #[input] amount: i64,
    #[input] reason: Option<String>,
) -> backroom::Result<ActionResponse> {
    let _ = (task, amount, reason);
    Ok(ActionResponse::message("Refunded."))
}

/// `refund`, for admins only.
#[backroom::action(mutating, roles("admin"), prefill = suggest)]
async fn refund_admin(
    task: One<Task>,
    #[input] amount: i64,
    #[input] reason: Option<String>,
) -> backroom::Result<ActionResponse> {
    let _ = (task, amount, reason);
    Ok(ActionResponse::message("Refunded."))
}

/// `refund`, on any selection.
#[backroom::action(mutating, roles("admin", "clerk"), prefill = suggest)]
async fn refund_all(
    tasks: Targets<Task>,
    #[input] amount: i64,
    #[input] reason: Option<String>,
) -> backroom::Result<ActionResponse> {
    let _ = (tasks, amount, reason);
    Ok(ActionResponse::message("Refunded."))
}

async fn suggest_file(_: &AdminContext, _: Picked<'_, Task>) -> backroom::Result<Prefill> {
    Ok(Prefill::new().set(
        "file",
        serde_json::json!({ "upload": "upl_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" }),
    ))
}

/// A prefill can't pick a file for the person.
#[backroom::action(
    mutating,
    roles("admin"),
    prefill = suggest_file,
    uploads(file = ActionUpload::new(Accept::PDF))
)]
async fn attach(task: One<Task>, #[input] file: Upload) -> backroom::Result<ActionResponse> {
    let _ = (task, file);
    Ok(ActionResponse::message("Attached."))
}

/// No prefill.
#[backroom::action(mutating, roles("admin", "clerk"))]
async fn plain(task: One<Task>, #[input] amount: i64) -> backroom::Result<ActionResponse> {
    let _ = (task, amount);
    Ok(ActionResponse::message("Plain."))
}

/// A task whose note is a PDF.
#[model(table = "m38_tasks")]
#[derive(Admin)]
pub struct FiledTask {
    pub id: i64,
    pub title: String,
    pub status: String,
    pub note: Option<String>,
}

#[backroom::resource]
impl ModelResource for FiledTask {
    fn options(o: &mut Options<Self>) {
        o.slug("filed_tasks");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(FiledTask::note).file(Accept::PDF).directory("notes");
    }

    fn actions() -> Actions<Self> {
        actions![quote_note]
    }
}

/// Copies whatever the hook sees of the note into the text.
async fn note_text(_: &AdminContext, task: Picked<'_, FiledTask>) -> backroom::Result<Prefill> {
    let note = (*task).get("note").map(Value::to_string).unwrap_or_default();
    Ok(Prefill::new().set("text", note))
}

/// Quotes a task's note.
#[backroom::action(mutating, roles("admin"), prefill = note_text)]
async fn quote_note(task: One<FiledTask>, #[input] text: String) -> backroom::Result<ActionResponse> {
    let _ = (task, text);
    Ok(ActionResponse::message("Quoted."))
}

/// The people an admin may view as.
pub struct People {
    store: ModelStore<common::User>,
}

fn people_fields() -> Vec<FieldDef> {
    vec![
        FieldDef::new("id", FieldType::Integer),
        FieldDef::new("name", FieldType::String),
        FieldDef::new("role", FieldType::String),
    ]
}

impl Resource for People {
    type Store = ModelStore<common::User>;

    fn slug(&self) -> &'static str {
        "people"
    }
    fn label(&self) -> &'static str {
        "Person"
    }
    fn plural_label(&self) -> &'static str {
        "People"
    }
    fn fields(&self) -> Vec<FieldDef> {
        people_fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn access<'a>(&'a self, ctx: &'a AdminContext, _op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async move {
            Ok(if ctx.actor.has_role("admin") {
                Access::Allow
            } else {
                Access::Deny
            })
        })
    }
}

fn app() -> Application {
    common::configure_with(
        common::panel()
            .discover(module_path!())
            .resource(People {
                store: ModelStore::read_only(people_fields()),
            })
            .impersonation::<common::User>(|i| i.auth_key(common::User::id).roles(["admin"]).writes(false)),
    )
    .create()
}

/// Tasks by title: `Refund` (open, noted), `locked` (locked), `gone` (closed), `badkey`,
/// `badvalue` and `fraction` (open). Returns their ids in that order.
async fn seed(app: &Application) -> Vec<i64> {
    let rows = [
        ("Refund", "open", Some("late")),
        ("locked", "locked", None),
        ("gone", "closed", None),
        ("badkey", "open", None),
        ("badvalue", "open", None),
        ("fraction", "open", None),
    ];
    app.scope(async move || -> laravel::Result<Vec<i64>> {
        common::insert_rows(
            "m38_tasks",
            rows.iter()
                .map(|(title, status, note)| {
                    Values::new()
                        .set("title", (*title).to_owned())
                        .set("status", (*status).to_owned())
                        .set("note", note.map(str::to_owned))
                })
                .collect(),
        )
        .await?;
        let mut ids = Vec::new();
        for (title, _, _) in rows {
            ids.push(
                laravel::db::table("m38_tasks")
                    .filter(laravel::db::col("title").eq(title))
                    .value::<i64>("id")
                    .await?
                    .expect("a task"),
            );
        }
        Ok(ids)
    })
    .await
    .expect("seed")
}

async fn prefill(app: &Application, token: &str, action: &str, id: impl std::fmt::Display) -> TestResponse {
    app.get(format!("{API}/resources/tasks/actions/{action}/prefill/{id}"))
        .token(token)
        .await
}

async fn writes(app: &Application) -> (i64, i64) {
    (
        common::count_sql(app, "SELECT COUNT(*) FROM backroom_audit_logs".to_owned()).await,
        common::count_sql(app, "SELECT COUNT(*) FROM backroom_runs".to_owned()).await,
    )
}

// --- P1 / P4 -----------------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn prefill_reads_the_record_as_the_caller_sees_it(app: Application) {
    let ids = seed(&app).await;
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let clerk = common::token(&app, "user:clerk", ActorKind::Human, &["clerk"]).await;
    let before = writes(&app).await;

    let admin_view = prefill(&app, &admin, "refund", ids[0]).await;
    admin_view.assert_ok();
    assert_eq!(admin_view.json(), json!({ "data": { "amount": 6, "reason": "late" } }));
    let cache = admin_view.header("cache-control").unwrap_or_default();
    assert!(cache.contains("no-store"), "{cache}");
    let clerk_view = prefill(&app, &clerk, "refund", ids[0]).await;
    clerk_view.assert_ok();
    assert_eq!(
        clerk_view.json()["data"],
        json!({ "amount": 6, "reason": "unseen" }),
        "the clerk's projection has no note"
    );
    assert_eq!(writes(&app).await, before, "a prefill writes nothing");

    let schema = app.get(format!("{API}/schema")).token(&admin).await.json();
    let actions = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == "tasks")
        .and_then(|res| res["actions"].as_array())
        .cloned()
        .expect("actions");
    let flag = |name: &str| {
        actions
            .iter()
            .find(|entry| entry["name"] == name)
            .map(|entry| entry["prefill"].clone())
    };
    assert_eq!(flag("refund"), Some(json!(true)));
    assert_eq!(flag("plain"), Some(json!(false)));
}

// --- P2: the gates ---------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn prefill_answers_only_where_the_action_could_run(app: Application) {
    let ids = seed(&app).await;
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let clerk = common::token(&app, "user:clerk", ActorKind::Human, &["clerk"]).await;
    // A record outside the clerk's scope, or none at all.
    prefill(&app, &clerk, "refund", ids[2]).await.assert_status(404);
    prefill(&app, &admin, "refund", 999_999).await.assert_status(404);
    // An action without a prefill, an unknown one, a built-in.
    prefill(&app, &admin, "plain", ids[0]).await.assert_status(404);
    prefill(&app, &admin, "nope", ids[0]).await.assert_status(404);
    prefill(&app, &admin, "delete", ids[0]).await.assert_status(404);
    // An action the clerk can't run.
    prefill(&app, &clerk, "refund_admin", ids[0]).await.assert_status(403);
    // Its `can_run` refuses the record, with the reason.
    let locked = prefill(&app, &admin, "refund", ids[1]).await;
    locked.assert_status(403);
    assert_eq!(locked.json()["error"]["message"], "This task is locked.");
    // A targets action prefills one record too.
    prefill(&app, &clerk, "refund_all", ids[0]).await.assert_ok();
}

// --- P3: a prefill that breaks the input schema -----------------------------------------------------

#[laravel::test(app = app)]
async fn a_prefill_outside_the_input_schema_is_the_apps_bug(app: Application) {
    let ids = seed(&app).await;
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    // An unknown key, a string and a fraction for an integer, a value for an upload.
    for (id, action) in [
        (ids[3], "refund"),
        (ids[4], "refund"),
        (ids[5], "refund"),
        (ids[0], "attach"),
    ] {
        prefill(&app, &admin, action, id).await.assert_status(500);
    }
}

// --- P5: a read-only impersonation reads it ------------------------------------------------------

#[laravel::test(app = app)]
async fn a_read_only_impersonation_reads_the_prefill(app: Application) {
    let ids = seed(&app).await;
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let mia = common::user(&app, "mia@example.com", "clerk").await;
    let login = app.post(format!("/test-login/{}", lena.id)).await;
    login.assert_ok();
    let identity = |schema: &Value| schema["identity"].as_str().expect("an identity").to_owned();
    let mine = app.get(format!("{SESSION_API}/schema")).with_cookies_from(&login).await;
    assert_eq!(mine.status(), 200, "{}", mine.text());
    let mine = mine.json();
    let started = app
        .post(format!("{SESSION_API}/impersonation"))
        .with_cookies_from(&login)
        .header("sec-fetch-site", "same-origin")
        .header(HEADER, identity(&mine))
        .json(json!({ "record_id": mia.id.to_string() }))
        .await;
    assert_eq!(started.status(), 200, "{}", started.text());
    let as_mia = identity(&started.json());
    let read = app
        .get(format!(
            "{SESSION_API}/resources/tasks/actions/refund/prefill/{}",
            ids[0]
        ))
        .with_cookies_from(&login)
        .header(HEADER, &as_mia)
        .await;
    read.assert_ok();
    assert_eq!(
        read.json()["data"],
        json!({ "amount": 6, "reason": "unseen" }),
        "as the clerk sees it"
    );
}

// --- P6: MCP ----------------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn agents_read_the_prefill_through_a_tool(app: Application) {
    let ids = seed(&app).await;
    let agent = common::token(&app, "agent:clerk", ActorKind::Agent, &["clerk"]).await;
    let tools = common::mcp_tools(&app, &agent).await;
    let tool = tools
        .iter()
        .find(|tool| tool["name"] == "tasks_prefill")
        .expect("a prefill tool");
    assert_eq!(tool["annotations"]["readOnlyHint"], true, "{tool}");
    let actions = &tool["inputSchema"]["properties"]["action"]["enum"];
    assert_eq!(actions, &json!(["refund", "refund_all"]), "{tool}");
    let called = common::mcp_call(
        &app,
        &agent,
        "tasks_prefill",
        json!({ "action": "refund", "id": ids[0].to_string() }),
    )
    .await;
    assert_eq!(called, json!({ "data": { "amount": 6, "reason": "unseen" } }));
    let hidden = common::mcp_call(
        &app,
        &agent,
        "tasks_prefill",
        json!({ "action": "refund", "id": ids[2].to_string() }),
    )
    .await;
    assert!(hidden.get("data").is_none(), "outside the agent's scope: {hidden}");
}

// --- A file column reaches the hook as a read shows it -------------------------------------------

#[laravel::test(app = app)]
async fn a_prefill_never_sees_a_stored_file_key(app: Application) {
    use crate::m17_files_fixtures as fx;

    let _disk = fx::fake_local(&app).await;
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let uploaded = fx::post(
        &app,
        &admin,
        fx::upload_form("filed_tasks", "note", "brief.pdf", &fx::pdf()),
    )
    .await;
    uploaded.assert_status(201);
    let token = uploaded.json()["upload"].as_str().expect("a token").to_owned();
    let created = app
        .post(format!("{API}/resources/filed_tasks"))
        .token(&admin)
        .json(json!({ "title": "Filed", "status": "open", "note": { "upload": token } }))
        .await;
    assert_eq!(created.status(), 201, "{}", created.text());
    let id = created.json()["data"]["id"].as_i64().expect("an id");
    let key = app
        .scope(async move || {
            laravel::db::table("m38_tasks")
                .filter(laravel::db::col("id").eq(id))
                .value::<Option<String>>("note")
                .await
        })
        .await
        .expect("read")
        .flatten()
        .expect("a stored key");
    let reply = app
        .get(format!("{API}/resources/filed_tasks/actions/quote_note/prefill/{id}"))
        .token(&admin)
        .await;
    reply.assert_ok();
    let text = reply.text();
    assert!(!text.contains(&key), "the stored key {key} reached the reply: {text}");
    assert!(text.contains("brief.pdf"), "the hook sees the read value: {text}");
}
