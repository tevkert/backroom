//! The demo's two AI agents, end to end: what they are refused, what they ask for, who decides it,
//! and what the audit log says afterwards. Then what goes wrong around them: a record that changes
//! underneath, a person who loses the role, a rejection, a client that leaves, a provider that fails.

use std::sync::{Arc, Mutex};

use app::assistant::scripted::{Answered, Move, Scripted};
use app::assistant::{Story, prepare, sign_in};
use app::models::{Article, ArticleStatus, RefundRequest, RefundStatus, User};
use backroom::ai::{Run, Stopped};
use backroom::audit::{AuditLog, Outcome};
use backroom::{AccessMode, Acting, Token};
use futures::StreamExt;
use futures::future::BoxFuture;
use laravel::ai::{Event, Response, StepRequest, StepStream, TextProvider, custom_provider};
use laravel::testing::prelude::*;
use laravel::testing::{TestRequest, TestResponse};
use serde_json::{Value, json};

const API: &str = "/admin/api/v2";

fn with_shop() -> Application {
    crate::common::configure().seed(app::seeders::shop).create()
}

// --- The people --------------------------------------------------------------------------------

/// Someone signed in to the panel in a browser.
pub(crate) struct Browser {
    session: TestResponse,
    identity: String,
}

impl Browser {
    pub(crate) async fn sign_in(app: &Application, email: &str) -> Self {
        let form = app.get("/login").await;
        let html = form.text();
        let start = html.find(r#"name="_token" value=""#).expect("a token field") + r#"name="_token" value=""#.len();
        let token = &html[start..start + html[start..].find('"').expect("a closing quote")];
        let session = app
            .post("/login")
            .with_cookies_from(&form)
            .form(json!({ "_token": token, "email": email, "password": "password" }))
            .await;
        session.assert_redirect();
        let schema = app.get(format!("{API}/schema")).with_cookies_from(&session).await;
        schema.assert_ok();
        Self {
            identity: schema.json()["identity"].as_str().expect("an identity").to_owned(),
            session,
        }
    }

    fn send(&self, request: TestRequest) -> TestRequest {
        request
            .with_cookies_from(&self.session)
            .header("sec-fetch-site", "same-origin")
            .header("accept", "application/json")
            .header("x-backroom-identity", &self.identity)
    }

    pub(crate) async fn get(&self, app: &Application, path: &str) -> TestResponse {
        self.send(app.get(format!("{API}{path}"))).await
    }

    pub(crate) async fn post(&self, app: &Application, path: &str, body: Value) -> TestResponse {
        // The panel's own script sends the token's cookie back in a header, encrypted as it came.
        let cookie = self.session.header("set-cookie").expect("a cookie");
        let token = cookie
            .strip_prefix("XSRF-TOKEN=")
            .and_then(|rest| rest.split(';').next())
            .expect("the token's cookie comes first")
            .replace("%3D", "=")
            .replace("%2B", "+")
            .replace("%2F", "/");
        self.send(app.post(format!("{API}{path}")))
            .header("x-xsrf-token", &token)
            .json(body)
            .await
    }

    /// Decides the request `id`: `approve` or `reject`.
    pub(crate) async fn decide(&self, app: &Application, id: &str, verdict: &str) -> TestResponse {
        self.send(app.post(format!("{API}/approvals/{id}/{verdict}")))
            .json(json!({ "reason": "I looked at it." }))
            .await
    }
}

async fn user(app: &Application, email: &'static str) -> User {
    app.scope(async move || User::query().filter(User::email.eq(email)).first().await)
        .await
        .expect("query")
        .expect("a seeded person")
}

async fn set_role(app: &Application, email: &'static str, role: &'static str) {
    app.scope(async move || User::query().filter(User::email.eq(email)).update().role(role).await)
        .await
        .expect("the role is set");
}

// --- The records -------------------------------------------------------------------------------

/// The one article in review.
pub(crate) async fn in_review(app: &Application) -> Article {
    app.scope(async || {
        Article::query()
            .filter(Article::slug.eq("agents-with-guardrails"))
            .first()
            .await
    })
    .await
    .expect("query")
    .expect("a seeded article")
}

async fn refund(app: &Application, id: i64) -> RefundRequest {
    app.scope(async move || RefundRequest::find(id).await)
        .await
        .expect("query")
        .expect("a refund request")
}

/// The seeded refund request with `status`.
async fn refund_with(app: &Application, status: RefundStatus) -> RefundRequest {
    app.scope(async move || {
        RefundRequest::query()
            .filter(RefundRequest::status.eq(status))
            .first()
            .await
    })
    .await
    .expect("query")
    .expect("a seeded refund request")
}

/// Someone else gives the article in review a new title.
async fn retitle() {
    Article::query()
        .filter(Article::slug.eq("agents-with-guardrails"))
        .update()
        .title("Agents with better guardrails")
        .updated_at(laravel::time::Timestamp::now() + laravel::time::Span::new().minutes(1))
        .await
        .expect("a new title");
}

async fn audit(app: &Application, event: &'static str) -> Vec<AuditLog> {
    app.scope(async move || {
        AuditLog::query()
            .filter(AuditLog::event.eq(event))
            .order_by(AuditLog::id)
            .get()
            .await
    })
    .await
    .expect("audit rows")
    .into_iter()
    .collect()
}

/// The one time `bot` was refused, as the audit log has it.
async fn refused(app: &Application, bot: &Acting) -> AuditLog {
    let id = bot.actor().id.clone();
    let mut rows = app
        .scope(async move || {
            AuditLog::query()
                .filter(AuditLog::actor_id.eq(id))
                .filter(AuditLog::outcome.eq(Outcome::Denied))
                .get()
                .await
        })
        .await
        .expect("audit rows")
        .into_iter();
    let row = rows.next().expect("a refusal");
    assert!(rows.next().is_none(), "one refusal");
    row
}

/// The requests in the inbox, whatever became of them.
pub(crate) async fn requests(app: &Application) -> Vec<Value> {
    let ada = Browser::sign_in(app, "admin@example.com").await;
    let inbox = ada.get(app, "/approvals").await;
    inbox.assert_ok();
    inbox.json()["data"].as_array().expect("requests").clone()
}

// --- The agents --------------------------------------------------------------------------------

async fn bot(app: &Application, story: Story) -> Acting {
    app.scope(async move || sign_in(story).await).await.expect("signed in")
}

async fn work(
    app: &Application,
    bot: &Acting,
    story: Story,
    model: impl TextProvider + 'static,
) -> (laravel::Result<Response>, Run) {
    let bot = bot.clone();
    app.scope(async move || {
        let (prompt, run) = prepare(&bot, story, custom_provider(model)).await?;
        Ok::<_, backroom::BackroomError>((prompt.await, run))
    })
    .await
    .expect("an agent")
}

fn answers(reply: &Response) -> Vec<Answered> {
    reply
        .steps
        .iter()
        .flat_map(|step| &step.tool_results)
        .map(Answered::from)
        .collect()
}

fn endings(answers: &[Answered]) -> Vec<(&str, &str)> {
    answers
        .iter()
        .map(|answered| (answered.tool.as_str(), answered.ending()))
        .collect()
}

/// `model`, with something that happens before its answer number `at` (from 0).
#[derive(Clone)]
struct Meanwhile {
    model: Scripted,
    at: usize,
    seen: Arc<Mutex<usize>>,
    work: Arc<Mutex<Option<BoxFuture<'static, ()>>>>,
}

impl Meanwhile {
    fn new(model: Scripted, at: usize, work: impl Future<Output = ()> + Send + 'static) -> Self {
        Self {
            model,
            at,
            seen: Arc::default(),
            work: Arc::new(Mutex::new(Some(Box::pin(work)))),
        }
    }
}

impl TextProvider for Meanwhile {
    async fn stream_step(&self, request: &StepRequest) -> laravel::Result<StepStream> {
        let now = {
            let mut seen = self.seen.lock().unwrap();
            *seen += 1;
            *seen - 1
        };
        if now == self.at {
            let work = self.work.lock().unwrap().take().expect("once");
            work.await;
        }
        self.model.stream_step(request).await
    }
}

/// A provider that is down.
#[derive(Clone)]
struct Down;

impl TextProvider for Down {
    async fn stream_step(&self, _: &StepRequest) -> laravel::Result<StepStream> {
        Err(laravel::Error::msg("the model is out of order"))
    }
}

// --- The stories -------------------------------------------------------------------------------

/// Mia's agent reads an article, is refused its date, asks to publish it and stops. Mia may not
/// approve that; Lena does, and it is published once. The log names all three.
#[laravel::test(app = crate::common::create)]
async fn an_agent_asks_and_an_admin_publishes(app: Application) {
    let article = in_review(&app).await;
    let bot = bot(&app, Story::Articles).await;
    let (reply, run) = work(&app, &bot, Story::Articles, Scripted::of(Story::Articles)).await;
    let answers = answers(&reply.expect("a reply"));
    assert_eq!(
        endings(&answers),
        [
            ("articles_list", "ok"),
            ("articles_get", "ok"),
            ("articles_update", "forbidden"),
            ("articles_action_publish", "waits for a person"),
        ]
    );
    let refusal = answers[2].answer.to_string();
    assert!(refusal.contains("published_at"), "{refusal}");
    assert_eq!(run.stopped(), Some(Stopped::PendingApproval));
    let pending = run.pending_approvals();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].approver_roles, ["admin"]);
    assert_eq!(pending[0].confirm_by, None);
    assert_eq!(in_review(&app).await.status, ArticleStatus::InReview);

    let id = &pending[0].approval_id;
    let mia = Browser::sign_in(&app, "mia@example.com").await;
    let refused = mia.decide(&app, id, "approve").await;
    refused.assert_forbidden();
    assert_eq!(
        refused.json()["error"]["key"],
        "refusal.human_approvers",
        "{}",
        refused.text()
    );
    assert_eq!(in_review(&app).await.status, ArticleStatus::InReview);

    let lena = Browser::sign_in(&app, "lena@example.com").await;
    let approved = lena.decide(&app, id, "approve").await;
    approved.assert_ok();
    assert_eq!(approved.json()["data"]["status"], "executed", "{}", approved.text());
    assert_eq!(in_review(&app).await.status, ArticleStatus::Published);
    // A second click changes nothing.
    let again = lena.decide(&app, id, "approve").await;
    assert!(again.status().is_client_error(), "{}", again.text());

    let (mia, lena) = (
        user(&app, "mia@example.com").await,
        user(&app, "lena@example.com").await,
    );
    let denied = self::refused(&app, &bot).await;
    assert_eq!(denied.resource_slug.as_deref(), Some("articles"), "{denied:?}");
    assert_eq!(denied.on_behalf_of, Some(format!("user:{}", mia.id)), "{denied:?}");
    let requested = audit(&app, "approval.requested").await;
    assert_eq!(requested.len(), 1);
    assert_eq!(requested[0].actor_id, bot.actor().id, "{requested:?}");
    assert_eq!(
        requested[0].on_behalf_of,
        Some(format!("user:{}", mia.id)),
        "{requested:?}"
    );
    let executed = audit(&app, "approval.executed").await;
    assert_eq!(executed.len(), 1);
    let row = &executed[0];
    assert_eq!(row.requested_by_id.as_deref(), Some(bot.actor().id.as_str()), "{row:?}");
    assert_eq!(row.on_behalf_of, Some(format!("user:{}", mia.id)), "{row:?}");
    assert_eq!(row.approved_by_id, Some(format!("user:{}", lena.id)), "{row:?}");
    assert_eq!(row.subject_id, Some(article.id.to_string()), "{row:?}");
}

/// What the tool `name` answers over MCP.
async fn mcp(app: &Application, token: &str, name: &str, arguments: Value) -> Value {
    let reply = app
        .post("/api/admin/mcp")
        .token(token)
        .json(json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": name, "arguments": arguments },
        }))
        .header("accept", "application/json, text/event-stream")
        .await;
    reply.assert_ok();
    reply.json()["result"]["structuredContent"].clone()
}

/// MCP answers the same calls of the same token the same way.
#[laravel::test(app = crate::common::create)]
async fn mcp_answers_the_same(app: Application) {
    let mia = user(&app, "mia@example.com").await.id;
    let minted = app
        .scope(async move || {
            backroom::panel()
                .await?
                .mint(
                    Token::delegated(mia, "assistant")
                        .role("moderator")
                        .mode(AccessMode::Standard),
                )
                .await
        })
        .await
        .expect("minted");
    let (reply, _) = work(&app, &minted.acting, Story::Articles, Scripted::of(Story::Articles)).await;
    let reply = reply.expect("a reply");
    let answers = answers(&reply);
    // What the agent sent, for MCP to send again.
    let sent: Vec<Value> = reply
        .steps
        .iter()
        .flat_map(|step| &step.tool_results)
        .map(|result| result.arguments.clone())
        .collect();

    let call = async |name: &str, arguments: Value| mcp(&app, minted.secret.expose(), name, arguments).await;
    let refused = call("articles_update", sent[2].clone()).await;
    for key in ["code", "message"] {
        assert_eq!(refused["error"][key], answers[2].answer["error"][key], "{refused}");
    }
    let receipt = call("articles_action_publish", sent[3].clone()).await;
    assert!(receipt["approval_id"].is_string(), "{receipt}");
    assert_ne!(receipt["approval_id"], answers[3].answer["approval_id"]);
    for key in ["status", "approver_roles"] {
        assert_eq!(receipt[key], answers[3].answer[key], "{receipt}");
    }
}

/// What Otto's agent may do in his name and can be undone, it does at once.
#[laravel::test(app = with_shop)]
async fn an_agent_declines_a_refund_in_its_persons_name(app: Application) {
    let waiting = refund_with(&app, RefundStatus::Pending).await;
    let target = waiting.id;
    let bot = bot(&app, Story::Refunds).await;
    let model = Scripted::new(move |past| match past {
        [] => Move::Call(
            "refund-requests_action_decline",
            json!({ "target_ids": [target.to_string()], "input": { "note": "Please send us a photo." } }),
        ),
        _ => Move::Say("I declined it.".to_owned()),
    });
    let (reply, run) = work(&app, &bot, Story::Refunds, model).await;
    let answers = answers(&reply.expect("a reply"));
    assert_eq!(endings(&answers), [("refund-requests_action_decline", "ok")]);
    assert!(run.pending_approvals().is_empty());
    let declined = refund(&app, waiting.id).await;
    assert_eq!(declined.status, RefundStatus::Declined);
    assert!(declined.decision_note.expect("a note").contains("photo"));
}

/// Otto's agent may not decide a request twice. Money goes back only when he says so: nobody else
/// finds the request, and no token of his can confirm it.
#[laravel::test(app = with_shop)]
async fn a_refund_waits_for_the_agents_person(app: Application) {
    let waiting = refund_with(&app, RefundStatus::Pending).await;
    let bot = bot(&app, Story::Refunds).await;
    let (reply, run) = work(&app, &bot, Story::Refunds, Scripted::of(Story::Refunds)).await;
    let answers = answers(&reply.expect("a reply"));
    assert_eq!(
        endings(&answers),
        [
            ("refund-requests_list", "ok"),
            ("refund-requests_action_approve", "forbidden"),
            ("refund-requests_action_approve", "waits for a person"),
        ]
    );
    assert!(answers[1].answer.to_string().contains("Already decided."));
    let denied = refused(&app, &bot).await;
    assert_eq!(denied.action_name.as_deref(), Some("approve"), "{denied:?}");
    assert_eq!(run.stopped(), Some(Stopped::PendingApproval));
    let otto = user(&app, "ops@example.com").await.id;
    let pending = run.pending_approvals();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].confirm_by, Some(format!("user:{otto}")));
    assert!(pending[0].approver_roles.is_empty());
    let id = &pending[0].approval_id;

    let lena = Browser::sign_in(&app, "lena@example.com").await;
    lena.decide(&app, id, "approve").await.assert_not_found();
    let own = app
        .scope(async move || backroom::panel().await?.mint(Token::human(otto).role("ops")).await)
        .await
        .expect("minted");
    app.post(format!("/api/admin/v2/approvals/{id}/approve"))
        .token(own.secret.expose())
        .json(json!({}))
        .await
        .assert_not_found();
    assert_eq!(refund(&app, waiting.id).await.status, RefundStatus::Pending);

    let session = Browser::sign_in(&app, "ops@example.com").await;
    let confirmed = session.decide(&app, id, "approve").await;
    confirmed.assert_ok();
    assert_eq!(confirmed.json()["data"]["status"], "executed", "{}", confirmed.text());
    assert_eq!(refund(&app, waiting.id).await.status, RefundStatus::Approved);
}

// --- What changes underneath -------------------------------------------------------------------

/// A write with the version the agent read is refused once someone else saved, with the version now;
/// with that one it goes through.
#[laravel::test(app = crate::common::create)]
async fn an_update_after_someone_elses_is_read_again(app: Application) {
    let bot = bot(&app, Story::Articles).await;
    let id = in_review(&app).await.id.to_string();
    let model = Scripted::new(move |past| {
        let update = |version: &Value| {
            Move::Call(
                "articles_update",
                json!({ "id": id, "body": "Why approvals matter, with an example.", "expected_version": version }),
            )
        };
        match past {
            [] => Move::Call("articles_get", json!({ "id": id })),
            [read] => update(&read.answer["version"]),
            [_, refused] => update(&refused.answer["error"]["current_version"]),
            _ => Move::Say("Done.".to_owned()),
        }
    });
    let (reply, run) = work(&app, &bot, Story::Articles, Meanwhile::new(model, 1, retitle())).await;
    assert_eq!(
        endings(&answers(&reply.expect("a reply"))),
        [
            ("articles_get", "ok"),
            ("articles_update", "record_changed"),
            ("articles_update", "ok"),
        ]
    );
    assert_eq!(run.stopped(), None);
    let article = in_review(&app).await;
    assert_eq!(article.title, "Agents with better guardrails");
    assert_eq!(article.body, "Why approvals matter, with an example.");
}

/// A request for an article that changed since the agent read it isn't made.
#[laravel::test(app = crate::common::create)]
async fn nothing_waits_for_an_article_the_agent_misread(app: Application) {
    let bot = bot(&app, Story::Articles).await;
    let story = Scripted::of(Story::Articles);
    // Before the request itself: after the list, the article and the refusal.
    let (reply, run) = work(&app, &bot, Story::Articles, Meanwhile::new(story, 3, retitle())).await;
    let answers = answers(&reply.expect("a reply"));
    assert_eq!(answers.last().expect("a call").ending(), "stale_context");
    assert_eq!(run.stopped(), None);
    assert_eq!(run.pending_approvals(), []);
    assert_eq!(requests(&app).await, Vec::<Value>::new());
}

/// An approval is for the article as it was: one that changed since isn't published.
#[laravel::test(app = crate::common::create)]
async fn an_approval_of_a_changed_article_publishes_nothing(app: Application) {
    let id = asked(&app).await;
    app.scope(async || retitle().await).await;
    let lena = Browser::sign_in(&app, "lena@example.com").await;
    lena.decide(&app, &id, "approve").await.assert_conflict();
    let request = lena.get(&app, &format!("/approvals/{id}")).await.json()["data"].clone();
    assert_eq!(request["status"], "stale", "{request}");
    assert_eq!(request["decision_reason"], "target_modified", "{request}");
    assert_eq!(in_review(&app).await.status, ArticleStatus::InReview);
}

/// The id of the request Mia's agent makes.
async fn asked(app: &Application) -> String {
    let bot = bot(app, Story::Articles).await;
    let (_, run) = work(app, &bot, Story::Articles, Scripted::of(Story::Articles)).await;
    run.pending_approvals()[0].approval_id.clone()
}

/// An agent has no more rights than the person it works for has at that moment.
#[laravel::test(app = crate::common::create)]
async fn an_agent_loses_what_its_person_loses(app: Application) {
    let bot = bot(&app, Story::Articles).await;
    let demoted = async {
        User::query()
            .filter(User::email.eq("mia@example.com"))
            .update()
            .role("writer")
            .await
            .expect("another role");
    };
    let story = Meanwhile::new(Scripted::of(Story::Articles), 3, demoted);
    let (reply, run) = work(&app, &bot, Story::Articles, story).await;
    let answers = answers(&reply.expect("a reply"));
    let last = answers.last().expect("a call");
    assert_eq!(
        (last.tool.as_str(), last.ending()),
        ("articles_action_publish", "not_found")
    );
    assert_eq!(run.pending_approvals(), []);
    assert_eq!(in_review(&app).await.status, ArticleStatus::InReview);

    // The same between the request and the approval.
    set_role(&app, "mia@example.com", "moderator").await;
    let id = asked(&app).await;
    set_role(&app, "mia@example.com", "writer").await;
    let lena = Browser::sign_in(&app, "lena@example.com").await;
    lena.decide(&app, &id, "approve").await.assert_forbidden();
    let request = lena.get(&app, &format!("/approvals/{id}")).await.json()["data"].clone();
    assert_eq!(request["status"], "rejected", "{request}");
    assert_eq!(request["decision_kind"], "refused", "{request}");
    assert_eq!(in_review(&app).await.status, ArticleStatus::InReview);
}

/// The agent finds out about a rejection the next time it runs.
#[laravel::test(app = crate::common::create)]
async fn a_rejected_request_publishes_nothing(app: Application) {
    let bot = bot(&app, Story::Articles).await;
    let (_, run) = work(&app, &bot, Story::Articles, Scripted::of(Story::Articles)).await;
    let id = run.pending_approvals()[0].approval_id.clone();
    let lena = Browser::sign_in(&app, "lena@example.com").await;
    lena.decide(&app, &id, "reject").await.assert_ok();
    assert_eq!(in_review(&app).await.status, ArticleStatus::InReview);

    let model = Scripted::new(move |past| match past {
        [] => Move::Call("approvals_get", json!({ "id": id })),
        [read] => Move::Say(read.answer.to_string()),
        _ => unreachable!("it has answered"),
    });
    let (reply, _) = work(&app, &bot, Story::Articles, model).await;
    let text = reply.expect("a reply").text;
    assert!(text.contains(r#""status":"rejected""#), "{text}");
    assert!(text.contains("I looked at it."), "{text}");
}

// --- What fails around them --------------------------------------------------------------------

/// Reads Mia's agent, played by `model`, as a stream until it has read the answer of `tool` and
/// `then` is over; then leaves.
async fn leave_after(
    app: &Application,
    bot: &Acting,
    model: impl TextProvider + 'static,
    tool: &'static str,
    then: impl Future<Output = ()> + Send + 'static,
) {
    let bot = bot.clone();
    let left = app
        .scope(async move || {
            let (prompt, _) = prepare(&bot, Story::Articles, custom_provider(model)).await?;
            let mut events = prompt.stream();
            while let Some(event) = events.next().await {
                if matches!(event.expect("an event"), Event::ToolResult { result, .. } if result.name == tool) {
                    then.await;
                    return Ok::<_, backroom::BackroomError>(true);
                }
            }
            Ok(false)
        })
        .await
        .expect("an agent");
    assert!(left, "the stream ended before `{tool}` answered");
}

/// A client that disconnects ends the run where it is: while the model thinks, nothing more
/// happens; after a request was made, it is there, and the next run finds it.
#[laravel::test(app = crate::common::create)]
async fn a_client_that_leaves_loses_nothing(app: Application) {
    let bot = bot(&app, Story::Articles).await;
    // The model thinks until nobody listens: the run is over once it stops.
    let (begins, begun) = tokio::sync::oneshot::channel::<()>();
    let (thinks, stops) = tokio::sync::oneshot::channel::<()>();
    let forever = async move {
        let _thinks = thinks;
        begins.send(()).expect("the client is still there");
        std::future::pending().await
    };
    let thinking = Meanwhile::new(Scripted::of(Story::Articles), 3, forever);
    leave_after(&app, &bot, thinking, "articles_update", async {
        begun.await.expect("the model thinks");
    })
    .await;
    let stopped = tokio::time::timeout(std::time::Duration::from_secs(10), stops).await;
    assert!(stopped.expect("the model stops").is_err());
    assert_eq!(audit(&app, "approval.requested").await.len(), 0);

    let model = Scripted::of(Story::Articles);
    leave_after(&app, &bot, model, "articles_action_publish", async {}).await;
    assert_eq!(audit(&app, "approval.requested").await.len(), 1);
    let waiting = requests(&app).await;
    assert_eq!(waiting.len(), 1);

    // The approvals an agent made are its own to list.
    let model = Scripted::new(|past| match past {
        [] => Move::Call("approvals_list", json!({})),
        [listed, ..] => Move::Say(listed.answer.to_string()),
    });
    let mine = app
        .scope(async move || {
            let agent = laravel::ai::agent("You look after your requests.");
            let prompt = agent
                .prompt("What waits?")
                .provider(custom_provider(model))
                .model("scripted");
            let (prompt, _) = bot.tools().only(["approvals_list"]).ai().await?.attach(prompt);
            Ok::<_, backroom::BackroomError>(prompt.await?.text)
        })
        .await
        .expect("a reply");
    assert!(mine.contains(waiting[0]["id"].as_str().expect("an id")), "{mine}");
}

/// A model that is down is the agent's problem alone.
#[laravel::test(app = crate::common::create)]
async fn the_panel_works_while_the_model_is_down(app: Application) {
    let bot = bot(&app, Story::Articles).await;
    let (reply, run) = work(&app, &bot, Story::Articles, Down).await;
    assert!(reply.expect_err("an error").to_string().contains("out of order"));
    assert!(!run.changed());

    let ada = Browser::sign_in(&app, "admin@example.com").await;
    ada.get(&app, "/resources/articles").await.assert_ok();
    app.get("/admin").with_cookies_from(&ada.session).await.assert_ok();
    let mia = user(&app, "mia@example.com").await.id;
    let token = app
        .scope(async move || {
            backroom::panel()
                .await?
                .mint(Token::delegated(mia, "elsewhere").role("moderator"))
                .await
        })
        .await
        .expect("minted")
        .secret;
    let listed = mcp(&app, token.expose(), "articles_list", json!({})).await;
    assert!(listed["data"].is_array(), "{listed}");
    app.command("backroom:prune").await.assert_successful();
}

/// A model that asks to publish `article`, with or without a key.
fn asking(article: String, key: Option<&'static str>) -> Scripted {
    Scripted::new(move |past| match past {
        [] => {
            let mut arguments = json!({ "target_ids": [article], "reason": "Reviewed." });
            if let Some(key) = key {
                arguments["idempotency_key"] = json!(key);
            }
            Move::Call("articles_action_publish", arguments)
        }
        _ => Move::Say("I asked.".to_owned()),
    })
}

/// The ids of the requests that a job makes in two tries, each signing in anew.
async fn tried_twice(app: &Application, key: Option<&'static str>) -> [String; 2] {
    let article = in_review(app).await.id.to_string();
    let mut ids = Vec::new();
    for _ in 0..2 {
        let bot = bot(app, Story::Articles).await.trace("job-7");
        let (reply, run) = work(app, &bot, Story::Articles, asking(article.clone(), key)).await;
        reply.expect("a reply");
        ids.push(run.pending_approvals()[0].approval_id.clone());
    }
    ids.try_into().expect("two tries")
}

/// A job that runs twice asks once, when its call carries a key of the job's own.
#[laravel::test(app = crate::common::create)]
async fn a_repeated_job_asks_once(app: Application) {
    let ids = tried_twice(&app, Some("job-7")).await;
    assert_eq!(ids[0], ids[1]);
    assert_eq!(requests(&app).await.len(), 1);
    let requested = audit(&app, "approval.requested").await;
    assert_eq!(requested.len(), 1, "{requested:?}");
    assert_eq!(requested[0].trace_id, "job-7");
    let lena = Browser::sign_in(&app, "lena@example.com").await;
    let approved = lena.decide(&app, &ids[0], "approve").await;
    approved.assert_ok();
    assert_eq!(approved.json()["data"]["status"], "executed", "{}", approved.text());
    let executed = audit(&app, "approval.executed").await;
    assert_eq!(executed.len(), 1);
    assert_eq!(executed[0].outcome, Outcome::Ok);
    assert_eq!(in_review(&app).await.status, ArticleStatus::Published);
}

/// Without a key, asking twice is two requests.
#[laravel::test(app = crate::common::create)]
async fn two_runs_without_a_key_ask_twice(app: Application) {
    let [first, second] = tried_twice(&app, None).await;
    assert_ne!(first, second);
    assert_eq!(requests(&app).await.len(), 2);
}

/// The id of the one request that the agent of `email` has made.
async fn asked_by(app: &Application, email: &'static str) -> String {
    let owner = format!("user:{}", user(app, email).await.id);
    let requested = audit(app, "approval.requested").await;
    let mut own = requested.iter().filter(|row| row.on_behalf_of.as_ref() == Some(&owner));
    let row = own.next().expect("a request");
    assert!(own.next().is_none(), "one request");
    row.record_id.clone().expect("its id")
}

/// `demo:agent` tells both stories, and where a person decides.
#[laravel::test(app = with_shop)]
async fn the_command_shows_what_the_agent_did(app: Application) {
    let articles = app.command("demo:agent").await;
    let mia = asked_by(&app, "mia@example.com").await;
    articles
        .assert_successful()
        .assert_output_contains("articles_list: ok")
        .assert_output_contains("articles_get: ok")
        .assert_output_contains("articles_update: forbidden")
        .assert_output_contains("articles_action_publish: waits for a person")
        .assert_output_contains(&format!("An admin decides: http://localhost/admin/approvals/{mia}"));
    let refunds = app.command("demo:agent refunds").await;
    let otto = asked_by(&app, "ops@example.com").await;
    refunds
        .assert_successful()
        .assert_output_contains("refund-requests_list: ok")
        .assert_output_contains("refund-requests_action_approve: forbidden")
        .assert_output_contains("Already decided.")
        .assert_output_contains("refund-requests_action_approve: waits for a person")
        .assert_output_contains(&format!(
            "The person it works for confirms: http://localhost/admin/approvals/{otto}"
        ));
    // With no article in review and no refund request open, nothing is left to ask for.
    app.scope(async || {
        RefundRequest::query()
            .filter(RefundRequest::status.eq(RefundStatus::Pending))
            .update()
            .status(RefundStatus::Declined)
            .await?;
        Article::query()
            .filter(Article::status.eq(ArticleStatus::InReview))
            .update()
            .status(ArticleStatus::Published)
            .await
    })
    .await
    .expect("published");
    app.command("demo:agent")
        .await
        .assert_successful()
        .assert_output_contains("No article is in review.")
        .assert_output_contains("Nothing is left to decide.");
    app.command("demo:agent refunds")
        .await
        .assert_successful()
        .assert_output_contains("refund-requests_action_approve: forbidden")
        .assert_output_contains("No refund request waits. Nothing is left to decide.");
    let unknown = app.command("demo:agent poems").await;
    unknown.assert_failed();
    assert!(unknown.error_output().contains("`articles`, `refunds`"));
}
