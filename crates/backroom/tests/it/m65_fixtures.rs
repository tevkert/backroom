use crate::common;
use backroom::prelude::*;
use laravel::model::model;
use laravel::testing::{TestResponse, prelude::*};

pub const API: &str = "/api/admin/v2";

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema, laravel::Enum,
)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Pending,
    Confirmed,
    Cancelled,
    Dispatched,
}

#[model(table = "m65_tickets")]
#[derive(Admin)]
pub struct Ticket {
    pub id: i64,
    pub title: String,
    pub status: Status,
    pub assignee_id: Option<i64>,
    pub queue_id: Option<i64>,
    pub team_id: i64,
}

#[backroom::resource]
impl ModelResource for Ticket {
    fn options(o: &mut Options<Self>) {
        o.slug("tickets");
        o.transitions(Ticket::status, |t| {
            t.action(cancel)
                .from([Status::Pending, Status::Confirmed])
                .to(Status::Cancelled);
            t.action(private).from([Status::Pending]).to(Status::Cancelled);
            t.action(batch).from([Status::Pending]).to(Status::Confirmed);
            t.action(partial).from([Status::Pending]).to(Status::Confirmed);
            t.action(review).from([Status::Pending]).to(Status::Confirmed);
            t.action(later).from([Status::Pending]).to(Status::Confirmed);
            t.action(snapshot_only).from([Status::Pending]).to(Status::Confirmed);
            t.action(first_only).from([Status::Pending]).to(Status::Confirmed);
            t.action(some_later).from([Status::Pending]).to(Status::Confirmed);
            t.action(submit_file).from([Status::Pending]).to(Status::Confirmed);
            t.action(confirm).from([Status::Pending]).to(Status::Confirmed);
        });
        o.transitions(Ticket::assignee_id, |t| {
            t.action(reserve).from([None::<i64>]).to_actor();
            t.action(take).from([42_i64]).to_actor();
            t.action(claim).from_null().to_actor();
            t.action(release).from_actor().to_null();
        });
    }
    fn fields(f: &mut Fields<Self>) {
        f.field(Ticket::status)
            .read_only_on_update()
            .read_roles(["admin", "limited", "scoped"])
            .filterable(true);
        f.field(Ticket::team_id).default(1_i64).read_roles(["admin"]);
        f.field(Ticket::assignee_id).label("Assignee").read_only();
    }
    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["limited", "blind"], Ops::READ | Ops::ACTIONS | Ops::WRITE)
            .scope(
                ["scoped"],
                Ops::READ | Ops::ACTIONS,
                field(Ticket::status).eq(Status::Pending),
            )
    }
    async fn before_save(_: &AdminContext, save: &mut Save<'_, Self>) -> backroom::Result<()> {
        if save.get(Self::title).as_deref() == Some("hook") {
            save.set(Self::status, Status::Dispatched);
        }
        Ok(())
    }
    fn actions() -> Actions<Self> {
        actions![
            submit_file,
            confirm,
            claim,
            release,
            take,
            reserve,
            batch,
            partial,
            review,
            later,
            some_later,
            snapshot_only,
            first_only,
            cancel,
            private
        ]
    }
}

#[backroom::action(mutating, roles("admin", "blind", "scoped"))]
async fn confirm(ticket: One<Ticket>) -> backroom::Result<ActionResponse> {
    observed(&[ticket.model().await?])
}

#[backroom::action(mutating, roles("admin", "scoped"))]
async fn claim(_ticket: One<Ticket>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::updated(1, 1))
}

#[backroom::action(mutating, roles("admin"))]
async fn release(_ticket: One<Ticket>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::updated(1, 1))
}

pub fn panel() -> BackroomPanel {
    common::panel().discover(module_path!())
}
pub fn app() -> Application {
    common::configure_with(panel()).create()
}
pub async fn admin(app: &Application) -> String {
    common::token(app, "user:42", ActorKind::Human, &["admin"]).await
}

pub async fn seed(app: &Application, title: &str) -> String {
    let title = title.to_owned();
    app.scope(async move || {
        laravel::db::table("m65_tickets")
            .insert_get_id(laravel::db::values! {title: title}, "id")
            .await
    })
    .await
    .unwrap()
    .to_string()
}

pub async fn read(app: &Application, id: &str) -> Ticket {
    let key = id.parse::<i64>().unwrap();
    app.scope(async move || Ticket::query().filter(Ticket::id.eq(key)).first().await)
        .await
        .unwrap()
        .unwrap()
}

pub async fn act(app: &Application, token: &str, action: &str, ids: &[&str]) -> TestResponse {
    app.post(format!("{API}/resources/tickets/actions/{action}"))
        .token(token)
        .json(json!({"target_ids":ids,"input":{}}))
        .await
}

// Observe the body even when its transaction rolls back. Each scenario uses its own title.
static SEEN: std::sync::LazyLock<std::sync::Mutex<Vec<String>>> = std::sync::LazyLock::new(Default::default);
pub fn seen(title: &str) -> usize {
    SEEN.lock().unwrap().iter().filter(|s| s.as_str() == title).count()
}
fn observed(rows: &[Ticket]) -> backroom::Result<ActionResponse> {
    for ticket in rows {
        SEEN.lock().unwrap().push(ticket.title.clone());
        assert_eq!(ticket.status, Status::Confirmed);
        if ticket.title.starts_with("error-") {
            return Err(BackroomError::Internal("body failed".into()));
        }
    }
    Ok(ActionResponse::updated(rows.len() as u64, rows.len() as u64))
}

#[backroom::action(mutating, roles("admin", "scoped"))]
async fn batch(tickets: Targets<Ticket>) -> backroom::Result<ActionResponse> {
    observed(&tickets.models().await?)
}
#[backroom::action(mutating, roles("admin"), on_refusal = skip_and_report)]
async fn partial(tickets: Targets<Ticket>) -> backroom::Result<ActionResponse> {
    observed(&tickets.models().await?)
}
#[backroom::action(mutating, roles("admin", "scoped"), approval(by("admin")))]
async fn review(tickets: Targets<Ticket>) -> backroom::Result<ActionResponse> {
    observed(&tickets.models().await?)
}
#[backroom::action(mutating, roles("admin"), queued)]
async fn snapshot_only(tickets: Targets<Ticket>) -> backroom::Result<ActionResponse> {
    let count = tickets.models().await?.len() as u64;
    Ok(ActionResponse::updated(count, count))
}

#[backroom::action(mutating, roles("admin"), queued)]
async fn first_only(tickets: Targets<Ticket>) -> backroom::Result<ActionResponse> {
    // Repeating a checked write on one key must not hide a missing write on another.
    for _ in 0..2 {
        tickets.chunks(1)[0]
            .run(async |rows: Vec<Ticket>| Ok::<_, BackroomError>(rows.len() as u64))
            .await?;
    }
    Ok(ActionResponse::message("Done"))
}

async fn in_chunks(tickets: Targets<Ticket>) -> backroom::Result<ActionResponse> {
    for chunk in tickets.chunks(3) {
        chunk
            .run(async |rows: Vec<Ticket>| {
                observed(&rows)?;
                Ok::<_, BackroomError>(rows.len() as u64)
            })
            .await?;
    }
    Ok(ActionResponse::message("Done"))
}

#[backroom::action(mutating, roles("admin", "scoped"), queued, max_targets = 1_000)]
async fn later(tickets: Targets<Ticket>) -> backroom::Result<ActionResponse> {
    in_chunks(tickets).await
}
#[backroom::action(mutating, roles("admin"), queued, on_refusal = skip_and_report)]
async fn some_later(tickets: Targets<Ticket>) -> backroom::Result<ActionResponse> {
    in_chunks(tickets).await
}

#[backroom::action(mutating, roles("admin"), queued)]
async fn reserve(ticket: One<Ticket>) -> backroom::Result<ActionResponse> {
    ticket
        .run(async |row: Ticket| {
            assert!(row.assignee_id.is_some());
            Ok::<_, BackroomError>(())
        })
        .await?;
    Ok(ActionResponse::updated(1, 1))
}
#[backroom::action(mutating, roles("admin"))]
async fn take(_ticket: One<Ticket>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::updated(1, 1))
}

fn check(_: &AdminContext, row: &Row) -> Option<String> {
    assert_eq!(row.len(), 2);
    assert!(row.contains_key("title") && row.contains_key("id"));
    (row["title"] == "held").then(|| "On hold.".to_owned())
}
fn plan(_: &AdminContext, row: &Row, _: &Value) -> Value {
    assert_eq!(row.len(), 2);
    assert!(row.contains_key("title") && row.contains_key("id"));
    json!({"title":"Gone","status":"pending"})
}

#[backroom::action(
    mutating,
    roles("admin", "limited"),
    can_run(check, Ticket::title),
    preview(plan, Ticket::title)
)]
async fn cancel(_ticket: One<Ticket>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::updated(1, 1))
}

fn private_plan(_: &AdminContext, row: &Row, _: &Value) -> Value {
    assert!(row.contains_key("team_id") && !row.contains_key("status"));
    json!({"team_id":2})
}

#[backroom::action(mutating, roles("admin", "limited"), preview(private_plan, Ticket::team_id))]
async fn private(_ticket: One<Ticket>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::updated(1, 1))
}

#[model(table = "m65_tickets")]
#[derive(Admin)]
pub struct CopyTicket {
    pub id: i64,
    pub status: Status,
    pub title: String,
}
#[backroom::resource]
impl ModelResource for CopyTicket {
    fn options(o: &mut Options<Self>) {
        o.slug("copies");
    }
    fn fields(f: &mut Fields<Self>) {
        f.field(Self::status).read_only();
    }
    fn policy() -> Policy<Self> {
        Policy::admins()
    }
    async fn before_save(_: &AdminContext, save: &mut Save<'_, Self>) -> backroom::Result<()> {
        if save.get(Self::title).as_deref() == Some("hook") {
            save.set(Self::status, Status::Dispatched);
        }
        Ok(())
    }
}

pub async fn approve(app: &Application, id: &str) -> TestResponse {
    let token = common::token(app, "user:43", ActorKind::Human, &["admin"]).await;
    app.post(format!("{API}/approvals/{id}/approve"))
        .token(&token)
        .json(json!({}))
        .await
}

pub async fn queued(app: &Application, token: &str, action: &str, ids: &[&str]) -> String {
    let fake = app.scope(async || laravel::queue::fake()).await;
    let reply = act(app, token, action, ids).await;
    drop(fake);
    assert_eq!(reply.status(), 202, "{}", reply.text());
    reply.json()["run_id"].as_str().expect("queued").to_owned()
}

pub async fn deliver(app: &Application, id: &str) -> backroom::runs::Run {
    let id = id.to_owned();
    app.scope(async move || {
        backroom::runs::execute(&id).await.unwrap();
        backroom::runs::find(&id).await.unwrap().unwrap()
    })
    .await
}

pub async fn set(id: i64, status: &'static str) {
    laravel::db::table("m65_tickets")
        .filter(laravel::db::col("id").eq(id))
        .update(laravel::db::values! {status:status})
        .await
        .unwrap();
}
pub async fn miss<F: Future>(id: &str, fut: F) -> F::Output {
    let id = id.parse().unwrap();
    backroom::testing::before_transition_guard(move || set(id, "cancelled"), fut).await
}

#[backroom::action(mutating, roles("admin"), uploads(file = ActionUpload::new(Accept::text(["csv"]))))]
async fn submit_file(_ticket: One<Ticket>, #[input] file: Upload) -> backroom::Result<ActionResponse> {
    panic!("missed guard ran the body with {}", file.name())
}
