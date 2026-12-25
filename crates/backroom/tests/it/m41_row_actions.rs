//! A list's live `row_actions` (`with=row_actions`): what each row offers, decided as a run
//! decides it, at a bounded number of statements per page whatever its size, and failing closed.

use crate::common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::common::{User, token};
use backroom::prelude::*;
use backroom::security::FilterExpr;
use backroom::security::enforce::ListRequest;
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

#[model(table = "m41_tasks")]
#[derive(Admin)]
pub struct Task {
    pub id: i64,
    pub title: String,
    pub status: String,
    pub secret: Option<String>,
    pub deleted_at: Option<Timestamp>,
}

fn only_drafts(_: &AdminContext, row: &Row) -> Option<String> {
    (row.get("status") != Some(&json!("draft"))).then(|| "Only a draft can start.".to_owned())
}

fn started(_: &AdminContext, row: &Row) -> bool {
    row.get("status") == Some(&json!("started"))
}

fn secret_set(_: &AdminContext, row: &Row) -> Option<Refusal> {
    row.get("secret")
        .is_none_or(Value::is_null)
        .then(|| Refusal::new("No secret to check."))
}

#[backroom::action(
    mutating,
    roles("admin", "member", "narrow", "d3", "broken"),
    can_run(only_drafts, Task::status)
)]
async fn start(_tasks: Targets<Task>) -> backroom::Result<Value> {
    Ok(Value::Null)
}

#[backroom::action(
    mutating,
    roles("admin", "member", "narrow", "d3", "broken"),
    can_run_if(started, Task::status)
)]
async fn finish(_tasks: Targets<Task>) -> backroom::Result<Value> {
    Ok(Value::Null)
}

#[backroom::action(read_only, roles("admin", "member", "narrow", "d3", "broken"))]
async fn peek(_tasks: Targets<Task>) -> backroom::Result<Value> {
    Ok(Value::Null)
}

#[backroom::action(mutating, roles("admin", "member", "narrow", "d3", "broken"))]
async fn note(_tasks: Targets<Task>) -> backroom::Result<Value> {
    Ok(Value::Null)
}

#[backroom::action(mutating, roles("admin", "member"), can_run(secret_set, Task::secret))]
async fn check_secret(_tasks: Targets<Task>) -> backroom::Result<Value> {
    Ok(Value::Null)
}

#[backroom::action(mutating, roles("admin", "member"), approval(by("admin")))]
async fn escalate(_tasks: Targets<Task>) -> backroom::Result<Value> {
    Ok(Value::Null)
}

#[backroom::action(mutating, roles("admin", "member"), queued)]
async fn crunch(_tasks: Targets<Task>) -> backroom::Result<Value> {
    Ok(Value::Null)
}

#[backroom::action(mutating, roles("admin", "member"), reveals)]
async fn rotate(_task: One<Task>, _call: CallKey) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Rotated.").reveal(Secret::new("Key", "k-1")))
}

#[backroom::action(mutating, roles("admin", "member"), show(detail))]
async fn detail_only(_task: One<Task>) -> backroom::Result<Value> {
    Ok(Value::Null)
}

#[backroom::action(mutating, roles("admin", "member"), show(bulk))]
async fn bulk_only(_tasks: Targets<Task>) -> backroom::Result<Value> {
    Ok(Value::Null)
}

/// The row-placed actions that aren't built-ins: what `row_actions` may carry.
const ROW_PLACED: [&str; 8] = [
    "start",
    "finish",
    "peek",
    "note",
    "check_secret",
    "escalate",
    "crunch",
    "rotate",
];

#[backroom::resource]
impl ModelResource for Task {
    fn fields(f: &mut Fields<Self>) {
        f.field(Task::id);
        f.field(Task::title);
        f.field(Task::status);
        f.field(Task::secret).read_roles(["admin"]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["member", "broken"], Ops::READ | Ops::ACTIONS)
            .allow(["narrow"], Ops::READ)
            .allow(["member"], Ops::DELETE | Ops::RESTORE | Ops::FORCE_DELETE)
            .scope(["narrow"], Ops::ACTIONS, field(Task::status).ne("done"))
            .scope(["d3"], Ops::READ | Ops::ACTIONS, field(Task::status).ne("done"))
    }

    fn actions() -> Actions<Self> {
        actions![
            start,
            finish,
            peek,
            note,
            check_secret,
            escalate,
            crunch,
            rotate,
            detail_only,
            bulk_only
        ]
    }

    /// `narrow`'s `peek` has a scope of its own and its `note` none; `broken`'s `peek` names a
    /// column that doesn't exist, so checking it fails.
    async fn access(ctx: &AdminContext, op: Op, decided: Access) -> Result<Access, BackroomError> {
        Ok(match &op {
            Op::Action(name) if ctx.actor.has_role("narrow") && name == "peek" => {
                Access::Scope(FilterExpr::eq("status", "draft"))
            }
            Op::Action(name) if ctx.actor.has_role("narrow") && name == "note" => Access::Allow,
            Op::Action(name) if ctx.actor.has_role("broken") && name == "peek" => {
                Access::Scope(FilterExpr::eq("no_such_column", "x"))
            }
            _ => decided,
        })
    }
}

/// The same rows, with a key only admins may read.
#[model(table = "m41_tasks")]
#[derive(Admin)]
pub struct Sealed {
    pub id: i64,
    pub title: String,
    pub status: String,
}

#[backroom::action(mutating, roles("admin", "member"))]
async fn stamp(_rows: Targets<Sealed>) -> backroom::Result<Value> {
    Ok(Value::Null)
}

#[backroom::resource]
impl ModelResource for Sealed {
    fn fields(f: &mut Fields<Self>) {
        f.field(Sealed::id).read_roles(["admin"]);
        f.field(Sealed::title);
        f.field(Sealed::status);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["member"], Ops::READ | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![stamp]
    }
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

/// The people one may view the panel as (the impersonation button needs their rows).
struct People {
    store: ModelStore<User>,
}

fn people_fields() -> Vec<FieldDef> {
    vec![
        FieldDef::new("id", FieldType::Integer),
        FieldDef::new("name", FieldType::String),
    ]
}

impl Resource for People {
    type Store = ModelStore<User>;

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
    fn access<'a>(
        &'a self,
        ctx: &'a AdminContext,
        _op: Op,
    ) -> futures::future::BoxFuture<'a, Result<Access, BackroomError>> {
        let admin = ctx.actor.has_role("admin");
        Box::pin(async move { Ok(if admin { Access::Allow } else { Access::Deny }) })
    }
}

fn view_as_panel(writes: bool) -> BackroomPanel {
    common::panel()
        .discover(module_path!())
        .resource(People {
            store: ModelStore::read_only(people_fields()),
        })
        .impersonation::<User>(|i| i.auth_key(User::id).roles(["admin"]).writes(writes))
}

fn read_only_view_app() -> Application {
    common::configure_with(view_as_panel(false)).create()
}

fn writing_view_app() -> Application {
    common::configure_with(view_as_panel(true)).create()
}

const API: &str = "/api/admin/v2";
const SESSION: &str = "/admin/api/v2";

/// `count` tasks cycling through draft, started and done; every third has a secret.
async fn seed(app: &Application, count: usize) -> Vec<String> {
    app.scope(async move || {
        let statuses = ["draft", "started", "done"];
        let rows = (0..count)
            .map(|index| {
                let row = laravel::db::Values::new()
                    .set("title", format!("T-{index:03}"))
                    .set("status", statuses[index % 3]);
                if index % 3 == 0 { row.set("secret", "s") } else { row }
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

/// Counts statements from the moment it is installed: those on the tasks table, or every one.
struct Statements(Arc<AtomicUsize>);

impl Statements {
    async fn install(app: &Application) -> Self {
        Self::install_where(app, |sql| sql.contains("m41_tasks")).await
    }

    /// Every statement: the owner's and the token's lookups too.
    async fn install_all(app: &Application) -> Self {
        Self::install_where(app, |_| true).await
    }

    async fn install_where(app: &Application, counts: fn(&str) -> bool) -> Self {
        let seen = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&seen);
        app.scope(async move || {
            laravel::db::listen(move |query| {
                if counts(&query.sql) {
                    counted.fetch_add(1, Ordering::SeqCst);
                }
            });
        })
        .await;
        Self(seen)
    }

    /// The statements one list request costs, and its body.
    async fn list(&self, app: &Application, token: &str, query: &str) -> (usize, Value) {
        let before = self.0.load(Ordering::SeqCst);
        let listed = app.get(format!("{API}/resources/tasks?{query}")).token(token).await;
        listed.assert_ok();
        (self.0.load(Ordering::SeqCst) - before, listed.json())
    }
}

fn keys(value: &Value) -> Vec<String> {
    value
        .as_object()
        .map(|map| map.keys().cloned().collect())
        .unwrap_or_default()
}

#[laravel::test(app = app)]
async fn unscoped_row_actions_cost_no_statement(app: Application) {
    seed(&app, 25).await;
    let admin = token(&app, "user:41", ActorKind::Human, &["admin"]).await;
    let counted = Statements::install(&app).await;
    let (bare, plain) = counted.list(&app, &admin, "per_page=25").await;
    let (asked, body) = counted.list(&app, &admin, "per_page=25&with=row_actions").await;
    assert_eq!(asked, bare, "no statement for unscoped actions: {asked} vs {bare}");
    assert!(plain.get("row_actions").is_none(), "{plain}");
    let row_actions = body["row_actions"].as_object().expect("row actions");
    assert_eq!(row_actions.len(), 25);
    for (key, offered) in row_actions {
        let mut names = keys(offered);
        names.sort();
        let mut expected = ROW_PLACED.to_vec();
        expected.sort_unstable();
        assert_eq!(names, expected, "row {key}: {offered}");
    }
    // Each answer is `null` or the check's reason, the predicate's keyed one included.
    let row = |status: &str| {
        body["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["status"] == status)
            .map(|row| row_actions[&row["id"].to_string()].clone())
            .unwrap()
    };
    assert_eq!(row("draft")["start"], Value::Null);
    assert_eq!(row("started")["start"], "Only a draft can start.");
    assert_eq!(row("started")["finish"], Value::Null);
    assert_eq!(row("draft")["finish"], "This action isn't available for this record.");
}

#[laravel::test(app = app)]
async fn scopes_the_list_already_applied_cost_no_statement(app: Application) {
    seed(&app, 25).await;
    let d3 = token(&app, "user:43", ActorKind::Human, &["d3"]).await;
    let counted = Statements::install(&app).await;
    let (bare, _) = counted.list(&app, &d3, "per_page=25").await;
    let (asked, body) = counted.list(&app, &d3, "per_page=25&with=row_actions").await;
    assert_eq!(asked, bare, "the list's own scope holds for every row: {body}");
    let row_actions = body["row_actions"].as_object().expect("row actions");
    assert!(!row_actions.is_empty());
    assert!(
        row_actions
            .values()
            .all(|offered| offered.get("peek") == Some(&Value::Null)),
        "{body}"
    );
}

#[laravel::test(app = app)]
async fn each_distinct_scope_costs_one_statement_whatever_the_page_size(app: Application) {
    seed(&app, 25).await;
    let narrow = token(&app, "user:44", ActorKind::Human, &["narrow"]).await;
    let counted = Statements::install(&app).await;
    for per_page in [5, 25] {
        let (bare, _) = counted.list(&app, &narrow, &format!("per_page={per_page}")).await;
        let (asked, body) = counted
            .list(&app, &narrow, &format!("per_page={per_page}&with=row_actions"))
            .await;
        // `start` and `finish` share one scope, `peek` has another and `note` none: two reads.
        assert_eq!(asked, bare + 2, "per_page={per_page}: {asked} vs {bare}: {body}");
    }
}

#[laravel::test(app = app)]
async fn a_row_out_of_reach_has_no_entry(app: Application) {
    seed(&app, 6).await;
    let narrow = token(&app, "user:45", ActorKind::Human, &["narrow"]).await;
    let member = token(&app, "user:46", ActorKind::Human, &["member"]).await;
    let bot = token(&app, "agent:47", ActorKind::Agent, &["member"]).await;
    let listed = app
        .get(format!("{API}/resources/tasks?with=row_actions"))
        .token(&narrow)
        .await;
    listed.assert_ok();
    let body = listed.json();
    for row in body["data"].as_array().unwrap() {
        let offered = &body["row_actions"][row["id"].to_string()];
        let status = row["status"].as_str().unwrap();
        // Out of the action's scope: no entry at all, not even a reason.
        assert_eq!(offered.get("start").is_some(), status != "done", "{status}: {offered}");
        assert_eq!(offered.get("peek").is_some(), status == "draft", "{status}: {offered}");
        assert!(offered.get("note").is_some(), "{status}: {offered}");
        // Without the role: on no row.
        assert!(offered.get("escalate").is_none(), "{offered}");
    }
    // A member can't read `secret`: `check_secret` is on no row, and missing from nothing else.
    let listed = app
        .get(format!("{API}/resources/tasks?with=row_actions"))
        .token(&member)
        .await;
    let body = listed.json();
    let row_actions = body["row_actions"].as_object().unwrap();
    assert!(
        row_actions
            .values()
            .all(|offered| offered.get("check_secret").is_none() && offered.get("rotate").is_some()),
        "{body}"
    );
    // A secret goes to a person: an agent's rows don't offer it.
    let listed = app
        .get(format!("{API}/resources/tasks?with=row_actions"))
        .token(&bot)
        .await;
    let body = listed.json();
    assert!(
        body["row_actions"]
            .as_object()
            .unwrap()
            .values()
            .all(|offered| offered.get("rotate").is_none() && offered.get("start").is_some()),
        "{body}"
    );
}

#[laravel::test(app = app)]
async fn each_row_offers_what_its_record_page_offers(app: Application) {
    let ids = seed(&app, 9).await;
    for (actor, roles) in [
        ("user:48", &["admin"][..]),
        ("user:49", &["member"][..]),
        ("user:50", &["narrow"][..]),
        ("agent:51", &["member"][..]),
    ] {
        let kind = if actor.starts_with("agent:") {
            ActorKind::Agent
        } else {
            ActorKind::Human
        };
        let raw = token(&app, actor, kind, roles).await;
        let listed = app
            .get(format!("{API}/resources/tasks?with=row_actions&per_page=25"))
            .token(&raw)
            .await
            .json();
        for id in &ids {
            let record = app
                .get(format!("{API}/resources/tasks/records/{id}"))
                .token(&raw)
                .await
                .json();
            let on_page: serde_json::Map<String, Value> = record["actions"]
                .as_object()
                .unwrap()
                .iter()
                .filter(|(name, _)| ROW_PLACED.contains(&name.as_str()))
                .map(|(name, reason)| (name.clone(), reason.clone()))
                .collect();
            assert_eq!(
                listed["row_actions"][id],
                Value::Object(on_page),
                "{actor}, row {id}: {listed}"
            );
        }
    }
}

#[laravel::test(app = app)]
async fn row_actions_are_asked_for(app: Application) {
    seed(&app, 3).await;
    let member = token(&app, "user:52", ActorKind::Human, &["member"]).await;
    let counted = Statements::install(&app).await;
    let (bare, plain) = counted.list(&app, &member, "").await;
    let (other, unknown) = counted.list(&app, &member, "with=pending,nonsense").await;
    assert!(plain.get("row_actions").is_none(), "{plain}");
    assert!(
        unknown.get("row_actions").is_none(),
        "an unknown `with` is ignored: {unknown}"
    );
    assert_eq!(other, bare);
    let (_, asked) = counted.list(&app, &member, "with=nonsense,row_actions").await;
    assert!(asked["row_actions"].is_object(), "{asked}");

    // In process, the same flag answers the same map.
    let listed = app
        .scope(async || {
            let panel = backroom::panel().await?;
            let acting = panel.acting_as(Actor::human("user:52").roles(["member"]));
            let mut request = ListRequest::default();
            request.with_row_actions = true;
            acting.resource("tasks").list(request).await
        })
        .await
        .expect("listed");
    assert_eq!(
        serde_json::to_value(listed.page.row_actions).unwrap(),
        asked["row_actions"]
    );
    // And so does the public read function.
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let read = app
        .scope(async move || {
            let ctx = runtime.context(Actor::human("user:52").roles(["member"]), Surface::Api, "t");
            let mut request = ListRequest::default();
            request.with_row_actions = true;
            backroom::security::enforce::list(&runtime, &ctx, "tasks", request).await
        })
        .await
        .expect("read");
    assert_eq!(serde_json::to_value(read.row_actions).unwrap(), asked["row_actions"]);
}

#[laravel::test(app = app)]
async fn trashed_rows_offer_built_ins_and_live_rows_their_own(app: Application) {
    let ids = seed(&app, 3).await;
    let member = token(&app, "user:53", ActorKind::Human, &["member"]).await;
    let member_agent = common::agent_of(&app, &member).await;
    app.delete(format!("{API}/resources/tasks/records/{}", ids[0]))
        .token(&member)
        .await
        .assert_status(204);
    let built_ins = json!({ "@restore": null, "@force_delete": null });

    let only = app
        .get(format!("{API}/resources/tasks?trashed=only&with=row_actions"))
        .token(&member)
        .await
        .json();
    assert_eq!(
        only["row_actions"],
        json!({ ids[0].clone(): built_ins.clone() }),
        "{only}"
    );
    let mcp = common::mcp_call(&app, &member_agent, "tasks_list", json!({ "trashed": "only" })).await;
    assert_eq!(mcp["row_actions"], only["row_actions"], "{mcp}");

    let with = app
        .get(format!("{API}/resources/tasks?trashed=with&with=row_actions"))
        .token(&member)
        .await
        .json();
    assert_eq!(with["row_actions"][&ids[0]], built_ins, "{with}");
    for live in &ids[1..] {
        let offered = &with["row_actions"][live];
        assert!(
            offered.get("note").is_some() && offered.get("@restore").is_none(),
            "{with}"
        );
    }

    let plain = app
        .get(format!("{API}/resources/tasks?trashed=with"))
        .token(&member)
        .await
        .json();
    assert_eq!(
        keys(&plain["row_actions"]),
        [ids[0].clone()],
        "only trashed rows: {plain}"
    );
}

#[laravel::test(app = app)]
async fn a_failed_check_offers_nothing_and_keeps_the_list(app: Application) {
    seed(&app, 4).await;
    let broken = token(&app, "user:54", ActorKind::Human, &["broken"]).await;
    let listed = app
        .get(format!("{API}/resources/tasks?with=row_actions"))
        .token(&broken)
        .await;
    listed.assert_ok();
    let body = listed.json();
    let row_actions = body["row_actions"].as_object().expect("row actions");
    assert_eq!(row_actions.len(), 4, "{body}");
    assert!(row_actions.values().all(|offered| offered == &json!({})), "{body}");
}

#[laravel::test(app = app)]
async fn an_unreadable_key_has_no_row_actions(app: Application) {
    seed(&app, 2).await;
    let member = token(&app, "user:55", ActorKind::Human, &["member"]).await;
    let listed = app
        .get(format!("{API}/resources/sealeds?with=row_actions"))
        .token(&member)
        .await;
    listed.assert_ok();
    let body = listed.json();
    assert!(body.get("row_actions").is_none(), "{body}");
    let admin = token(&app, "user:56", ActorKind::Human, &["admin"]).await;
    let body = app
        .get(format!("{API}/resources/sealeds?with=row_actions"))
        .token(&admin)
        .await
        .json();
    assert_eq!(
        body["row_actions"].as_object().map(serde_json::Map::len),
        Some(2),
        "{body}"
    );
}

#[laravel::test(app = app)]
async fn a_trimmed_column_still_decides(app: Application) {
    seed(&app, 3).await;
    let member = token(&app, "user:57", ActorKind::Human, &["member"]).await;
    let full = app
        .get(format!("{API}/resources/tasks?with=row_actions"))
        .token(&member)
        .await
        .json();
    let trimmed = app
        .get(format!("{API}/resources/tasks?with=row_actions&fields=title"))
        .token(&member)
        .await
        .json();
    assert!(trimmed["data"][0].get("status").is_none(), "{trimmed}");
    assert_eq!(trimmed["row_actions"], full["row_actions"]);
    assert!(
        trimmed["row_actions"]
            .as_object()
            .unwrap()
            .values()
            .any(|offered| offered["start"].is_string()),
        "{trimmed}"
    );
}

#[laravel::test(app = app)]
async fn a_delegated_token_costs_no_more(app: Application) {
    seed(&app, 10).await;
    let owner = common::user(&app, "d3-owner@example.com", "d3").await;
    let minted = app
        .scope(async move || {
            backroom::panel()
                .await?
                .mint(Token::delegated(owner.id, "helper").roles(["d3"]))
                .await
        })
        .await
        .expect("minted");
    let delegated = minted.secret.expose().to_owned();
    let direct = token(&app, "agent:58", ActorKind::Agent, &["d3"]).await;
    let counted = Statements::install_all(&app).await;
    // The token's first use costs statements of its own (its lookup, its last-used stamp).
    counted.list(&app, &delegated, "per_page=10").await;
    let (bare, _) = counted.list(&app, &delegated, "per_page=10").await;
    let (asked, body) = counted.list(&app, &delegated, "per_page=10&with=row_actions").await;
    assert_eq!(asked, bare, "an owner ceiling adds no statement: {body}");
    let (_, own) = counted.list(&app, &direct, "per_page=10&with=row_actions").await;
    assert_eq!(body["row_actions"], own["row_actions"]);
}

// --- view-as ---------------------------------------------------------------------------------

/// A signed-in session viewing the panel as `member`, the list's and a record's actions.
async fn viewed_as(app: &Application) -> (Value, Value) {
    let ids = seed(app, 3).await;
    let admin = common::user(app, "lena-41@example.com", "admin").await;
    let member = common::user(app, "mia-41@example.com", "member").await;
    let login = app.post(format!("/test-login/{}", admin.id)).await;
    login.assert_ok();
    let identity = |response: &laravel::testing::TestResponse| response.json()["identity"].as_str().map(str::to_owned);
    let schema = app.get(format!("{SESSION}/schema")).with_cookies_from(&login).await;
    let mut current = identity(&schema).expect("identity");
    let started = app
        .post(format!("{SESSION}/impersonation"))
        .with_cookies_from(&login)
        .header("sec-fetch-site", "same-origin")
        .header("x-backroom-identity", &current)
        .json(json!({ "record_id": member.id.to_string() }))
        .await;
    started.assert_ok();
    current = identity(&started).expect("new identity");
    let list = app
        .get(format!("{SESSION}/resources/tasks?with=row_actions"))
        .with_cookies_from(&login)
        .header("x-backroom-identity", &current)
        .await;
    list.assert_ok();
    let record = app
        .get(format!("{SESSION}/resources/tasks/records/{}", ids[0]))
        .with_cookies_from(&login)
        .header("x-backroom-identity", &current)
        .await;
    record.assert_ok();
    (
        list.json()["row_actions"][&ids[0]].clone(),
        record.json()["actions"].clone(),
    )
}

#[laravel::test(app = read_only_view_app)]
async fn a_read_only_view_offers_only_reads(app: Application) {
    let (row, record) = viewed_as(&app).await;
    assert_eq!(keys(&row), ["peek"], "{row}");
    let record_names = keys(&record);
    assert!(record_names.contains(&"peek".to_owned()), "{record}");
    for absent in ["start", "note", "escalate", "crunch", "rotate", "detail_only"] {
        assert!(!record_names.contains(&absent.to_owned()), "{absent}: {record}");
    }
}

#[laravel::test(app = writing_view_app)]
async fn a_view_never_offers_what_waits_queues_or_reveals(app: Application) {
    let (row, record) = viewed_as(&app).await;
    for (offered, what) in [(&row, "row"), (&record, "record")] {
        let names = keys(offered);
        for present in ["start", "finish", "peek", "note"] {
            assert!(names.contains(&present.to_owned()), "{what} {present}: {offered}");
        }
        for absent in ["escalate", "crunch", "rotate"] {
            assert!(!names.contains(&absent.to_owned()), "{what} {absent}: {offered}");
        }
    }
}
