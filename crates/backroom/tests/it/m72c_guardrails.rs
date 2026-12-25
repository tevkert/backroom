//! Agent guardrails: rolling budgets charged at the kernel's write seams, the circuit breaker a
//! spent budget trips, and the person's clear that resets it.
//!
//! A charge commits beside the request, so every test here runs on its own scratch database.

use crate::common::{self, Article, PublishInput};
use backroom::prelude::*;
use backroom::tools::Toolset;
use backroom::{ActionBudget, Guardrails, QueueSpec};
use laravel::testing::{TestResponse, prelude::*};

const API: &str = "/api/admin/v2";

/// The articles again, with two throttled actions: `ping` (one per hour, refused without a trip)
/// and `sweep` (two per hour, tripping).
pub struct Throttled {
    store: ModelStore<Article>,
}

impl Resource for Throttled {
    type Store = ModelStore<Article>;

    fn slug(&self) -> &'static str {
        "throttled"
    }
    fn label(&self) -> &'static str {
        "Throttled"
    }
    fn plural_label(&self) -> &'static str {
        "Throttled"
    }
    fn fields(&self) -> Vec<FieldDef> {
        common::article_fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn actions(&self) -> Vec<std::sync::Arc<dyn ErasedAction>> {
        vec![
            erase_action(Ping),
            erase_action(Sweep),
            erase_action(Relay),
            erase_action(Later),
        ]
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

macro_rules! throttled_action {
    ($name:ident, $slug:literal, $budget:expr) => {
        pub struct $name;

        impl Action for $name {
            type Input = PublishInput;

            fn name(&self) -> &'static str {
                $slug
            }
            fn label(&self) -> &'static str {
                $slug
            }
            fn description(&self) -> &'static str {
                "Touches nothing."
            }
            fn side_effect(&self) -> SideEffect {
                SideEffect::Mutating
            }
            fn allowed_roles(&self) -> &'static [&'static str] {
                &["admin"]
            }
            fn budget(&self) -> Option<ActionBudget> {
                Some($budget)
            }
            fn run<'a>(
                &'a self,
                _ctx: &'a AdminContext,
                ids: Vec<String>,
                _input: PublishInput,
            ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
                Box::pin(async move { Ok(ActionResponse::updated(ids.len() as u64, ids.len() as u64)) })
            }
        }
    };
}

throttled_action!(Ping, "ping", ActionBudget::per_hour(1));
throttled_action!(Sweep, "sweep", ActionBudget::per_hour(2).trips());

/// A queued action, whose run a test cancels.
pub struct Later;

impl Action for Later {
    type Input = PublishInput;

    fn name(&self) -> &'static str {
        "later"
    }
    fn label(&self) -> &'static str {
        "later"
    }
    fn description(&self) -> &'static str {
        "Touches nothing, in the background."
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::Mutating
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin"]
    }
    fn queue(&self) -> Option<QueueSpec> {
        Some(QueueSpec::new())
    }
    fn run<'a>(
        &'a self,
        _ctx: &'a AdminContext,
        ids: Vec<String>,
        _input: PublishInput,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async move { Ok(ActionResponse::updated(ids.len() as u64, ids.len() as u64)) })
    }
}

/// The in-process handle `relay` writes through.
static RELAY: std::sync::OnceLock<Acting> = std::sync::OnceLock::new();

/// Sets the first target's `status` through [`RELAY`]: a write the token's agent may not make, so
/// the request it runs in is refused from inside an in-process call.
pub struct Relay;

impl Action for Relay {
    type Input = PublishInput;

    fn name(&self) -> &'static str {
        "relay"
    }
    fn label(&self) -> &'static str {
        "relay"
    }
    fn description(&self) -> &'static str {
        "Publishes the first target through an in-process call."
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::Mutating
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin"]
    }
    fn run<'a>(
        &'a self,
        _ctx: &'a AdminContext,
        ids: Vec<String>,
        _input: PublishInput,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async move {
            let acting = RELAY.get().expect("the relay's handle");
            acting
                .resource("articles")
                .update(&ids[0], json!({ "status": "published" }))
                .await?;
            Ok(ActionResponse::updated(1, 1))
        })
    }
}

/// The articles once more, read only by way of [`RELAY`]: its access check makes the refused
/// in-process write, so a plain read (which runs no admitted work) is refused from inside it.
pub struct Relayed {
    store: ModelStore<Article>,
}

impl Resource for Relayed {
    type Store = ModelStore<Article>;

    fn slug(&self) -> &'static str {
        "relayed"
    }
    fn label(&self) -> &'static str {
        "Relayed"
    }
    fn plural_label(&self) -> &'static str {
        "Relayed"
    }
    fn fields(&self) -> Vec<FieldDef> {
        common::article_fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn access<'a>(&'a self, _ctx: &'a AdminContext, _op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async move {
            let Some(acting) = RELAY.get() else {
                return Ok(Access::Deny);
            };
            let first = laravel::db::table("articles").value::<i64>("id").await?.unwrap_or(0);
            acting
                .resource("articles")
                .update(&first.to_string(), json!({ "status": "published" }))
                .await?;
            Ok(Access::Allow)
        })
    }
}

fn panel(configure: impl FnOnce(Guardrails) -> Guardrails) -> BackroomPanel {
    common::panel().guardrails(configure).resource(Throttled {
        store: ModelStore::read_only(common::article_fields()),
    })
}

async fn booted(panel: BackroomPanel) -> Application {
    let app = common::configure_scratch(panel).create();
    app.command("migrate").await.assert_successful();
    app
}

/// The token (mode `full`) of an admin's agent that may write articles.
async fn agent(app: &Application, name: &str) -> String {
    common::token(app, &format!("agent:{name}"), ActorKind::Agent, &["admin"]).await
}

/// The id of the token [`agent`] minted for `actor_id`.
async fn token_of(app: &Application, actor_id: String) -> String {
    let actor_id = common::admin_agent_id(&actor_id, &["admin"]);
    app.scope(async move || {
        laravel::db::table("backroom_tokens")
            .filter(laravel::db::col("actor_id").eq(actor_id))
            .value::<String>("id")
            .await
    })
    .await
    .expect("query")
    .expect("a token")
}

/// Renames a fresh article to `title`: one write of one record.
async fn write(app: &Application, token: &str, title: &str) -> TestResponse {
    let article = common::article(app, "fresh", "draft").await;
    app.patch(format!("{API}/resources/articles/records/{}", article.id))
        .token(token)
        .json(json!({ "title": title }))
        .await
}

async fn act(app: &Application, token: &str, slug: &str, action: &str, ids: &[i64], key: Option<&str>) -> TestResponse {
    let mut body = json!({ "target_ids": ids.iter().map(ToString::to_string).collect::<Vec<_>>(), "input": {} });
    if let Some(key) = key {
        body["idempotency_key"] = json!(key);
    }
    app.post(format!("{API}/resources/{slug}/actions/{action}"))
        .token(token)
        .json(body)
        .await
}

async fn guardrails(app: &Application, token: &str) -> Value {
    let reply = app.get(format!("{API}/guardrails")).token(token).await;
    assert_eq!(reply.status(), 200, "{}", reply.text());
    assert_eq!(reply.header("cache-control"), Some("private, no-store"));
    reply.json()["data"].clone()
}

async fn sql(app: &Application, statement: String) {
    app.scope(async move || {
        laravel::db::default_connection()?
            .query(laravel::db::AssertSqlSafe(statement))
            .unprepared()
            .await
    })
    .await
    .expect("statement");
}

async fn events(app: &Application, event: &str) -> i64 {
    common::count_sql(
        app,
        format!("SELECT COUNT(*) FROM backroom_audit_logs WHERE event = '{event}'"),
    )
    .await
}

#[laravel::test]
async fn a_spent_budget_refuses_then_trips_an_ownerless_agent_to_read_only() {
    let app = booted(panel(|g| g.mutations_per_hour(2))).await;
    let token = common::token(&app, "agent:writer", ActorKind::Agent, &["moderator"]).await;
    for title in ["one", "two"] {
        let made = write(&app, &token, title).await;
        assert_eq!(made.status(), 200, "{}", made.text());
    }
    let spent = write(&app, &token, "three").await;
    assert_eq!(spent.status(), 429, "{}", spent.text());
    let error = &spent.json()["error"];
    assert_eq!(error["code"], "budget_exceeded");
    assert_eq!(error["budget"], "mutations_per_hour");
    assert_eq!(error["limit"], 2);
    let wait = error["retry_after"].as_u64().expect("retry_after");
    assert!((1..=3600).contains(&wait), "{wait}");
    assert_eq!(spent.header("retry-after"), Some(wait.to_string().as_str()));
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM articles WHERE title = 'three'").await,
        0
    );

    // It is read-only now.
    let state = guardrails(&app, &token).await;
    assert_eq!(state["tripped"]["mode"], "read_only", "{state}");
    assert_eq!(state["tripped"]["reason"], "mutations_per_hour");
    assert_eq!(events(&app, "guardrail.exceeded").await, 1);
    assert_eq!(events(&app, "guardrail.tripped").await, 1);

    // Every write is refused as a read-only token's.
    let article = common::article(&app, "seeded", "draft").await;
    let refused = write(&app, &token, "four").await;
    assert_eq!(refused.status(), 403, "{}", refused.text());
    let update = app
        .patch(format!("{API}/resources/articles/records/{}", article.id))
        .token(&token)
        .json(json!({ "title": "renamed" }))
        .await;
    assert_eq!(update.status(), 403, "{}", update.text());
    let delete = app
        .delete(format!("{API}/resources/articles/records/{}", article.id))
        .token(&token)
        .await;
    assert_eq!(delete.status(), 403, "{}", delete.text());
    let action = act(&app, &token, "articles", "touch", &[article.id], None).await;
    assert_eq!(action.status(), 403, "{}", action.text());
    // Refused for its mode, not for the budget: no second exceeded row, no second trip.
    assert_eq!(events(&app, "guardrail.exceeded").await, 1);
    assert_eq!(events(&app, "guardrail.tripped").await, 1);
    // Reads go on.
    app.get(format!("{API}/resources/articles"))
        .token(&token)
        .await
        .assert_ok();
}

#[laravel::test]
async fn a_call_bigger_than_a_budget_is_refused_whole_and_never_trips() {
    let app = booted(panel(|g| g.targets_per_hour(2))).await;
    let token = agent(&app, "bulk").await;
    let mut ids = Vec::new();
    for title in ["a", "b", "c"] {
        ids.push(common::article(&app, title, "draft").await.id);
    }
    let refused = act(&app, &token, "articles", "touch", &ids, None).await;
    assert_eq!(refused.status(), 422, "{}", refused.text());
    let error = &refused.json()["error"];
    assert_eq!(error["code"], "budget_cost_exceeds_limit");
    assert_eq!(error["budget"], "targets_per_hour");
    assert_eq!(error["limit"], 2);
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM backroom_quotas WHERE name LIKE 'g.%'").await,
        0
    );
    assert!(guardrails(&app, &token).await["tripped"].is_null());
    // Two fit.
    act(&app, &token, "articles", "touch", &ids[..2], None)
        .await
        .assert_ok();
    let used = guardrails(&app, &token).await;
    assert_eq!(
        used["budgets"],
        json!([{ "name": "targets_per_hour", "limit": 2, "used": 2, "window_seconds": 3600 }]),
        "{used}"
    );
}

#[laravel::test]
async fn a_refused_budget_charges_none_of_the_others() {
    let app = booted(panel(|g| g.mutations_per_hour(10).targets_per_hour(2))).await;
    let token = agent(&app, "pair").await;
    let mut ids = Vec::new();
    for title in ["a", "b"] {
        ids.push(common::article(&app, title, "draft").await.id);
    }
    act(&app, &token, "articles", "touch", &ids, None).await.assert_ok();
    // `mutations_per_hour` has room, `targets_per_hour` doesn't: the call is refused whole, and
    // the mutation it would have counted is taken back with it.
    let spent = act(&app, &token, "articles", "touch", &ids[..1], None).await;
    assert_eq!(spent.status(), 429, "{}", spent.text());
    assert_eq!(spent.json()["error"]["budget"], "targets_per_hour");
    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM backroom_quotas WHERE name = 'g.mut' AND count = 1"
        )
        .await,
        1
    );
    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM backroom_quotas WHERE name = 'g.tgt' AND count = 2"
        )
        .await,
        1
    );
}

#[laravel::test]
async fn refusals_trip_the_denied_burst_but_a_throttle_never_counts() {
    let app = booted(panel(|g| g.denied_burst(2, std::time::Duration::from_secs(600)))).await;
    let token = agent(&app, "pinger").await;
    let article = common::article(&app, "target", "draft").await;
    // A non-tripping throttle's `429` isn't a refusal.
    act(&app, &token, "throttled", "ping", &[article.id], None)
        .await
        .assert_ok();
    for _ in 0..3 {
        let throttled = act(&app, &token, "throttled", "ping", &[article.id], None).await;
        assert_eq!(throttled.status(), 429, "{}", throttled.text());
        assert_eq!(throttled.json()["error"]["budget"], "action:throttled.ping");
    }
    assert!(guardrails(&app, &token).await["tripped"].is_null());
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM backroom_quotas WHERE name = 'g.deny'").await,
        0
    );
    assert_eq!(events(&app, "guardrail.exceeded").await, 1, "one row per spent window");

    // A token without the role is refused (`403`) on every call; the third one trips it.
    let nosy = common::token(&app, "agent:nosy", ActorKind::Agent, &["member"]).await;
    for _ in 0..3 {
        let refused = write(&app, &nosy, "nope").await;
        assert_eq!(refused.status(), 403, "{}", refused.text());
    }
    let state = guardrails(&app, &nosy).await;
    assert_eq!(state["tripped"]["reason"], "denied_burst", "{state}");
    assert_eq!(state["tripped"]["mode"], "read_only");
}

#[laravel::test]
async fn a_tripping_action_throttle_trips_and_its_clear_resets_only_that_bucket() {
    let app = booted(panel(|g| g.mutations_per_hour(100))).await;
    let token = agent(&app, "sweeper").await;
    let id = token_of(&app, "agent:sweeper".to_owned()).await;
    let article = common::article(&app, "dust", "draft").await;
    act(&app, &token, "throttled", "ping", &[article.id], None)
        .await
        .assert_ok();
    for _ in 0..2 {
        act(&app, &token, "throttled", "sweep", &[article.id], None)
            .await
            .assert_ok();
    }
    let spent = act(&app, &token, "throttled", "sweep", &[article.id], None).await;
    assert_eq!(spent.status(), 429, "{}", spent.text());
    let state = guardrails(&app, &token).await;
    let reason = state["tripped"]["reason"].as_str().expect("tripped").to_owned();
    assert!(reason.starts_with("action:"), "{state}");

    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let cleared = app
        .post(format!("{API}/tokens/{id}/clear-trip"))
        .token(&admin)
        .json(json!({}))
        .await;
    assert_eq!(cleared.status(), 200, "{}", cleared.text());
    assert!(cleared.json()["data"]["tripped"].is_null());
    assert_eq!(cleared.json()["data"]["access_mode"], "full");
    // The tripping throttle and the panel budgets start over; `ping`'s window stays.
    let quotas = common::count_sql(
        &app,
        format!("SELECT COUNT(*) FROM backroom_quotas WHERE actor_id = '{id}' AND name LIKE 'a:%'"),
    )
    .await;
    assert_eq!(quotas, 1);
    let ping = act(&app, &token, "throttled", "ping", &[article.id], None).await;
    assert_eq!(ping.status(), 429, "{}", ping.text());
    act(&app, &token, "throttled", "sweep", &[article.id], None)
        .await
        .assert_ok();
    assert_eq!(events(&app, "guardrail.cleared").await, 1);

    // Once cleared, it isn't tripped: a second clear is `409`.
    let again = app
        .post(format!("{API}/tokens/{id}/clear-trip"))
        .token(&admin)
        .json(json!({}))
        .await;
    assert_eq!(again.status(), 409, "{}", again.text());
}

#[laravel::test]
async fn only_a_person_clears_a_trip() {
    let app = booted(panel(|g| g.mutations_per_hour(1))).await;
    let token = agent(&app, "tripped").await;
    let id = token_of(&app, "agent:tripped".to_owned()).await;
    sql(
        &app,
        format!("UPDATE backroom_tokens SET tripped_mode = 'read_only', tripped_reason = 'mutations_per_hour' WHERE id = '{id}'"),
    )
    .await;
    let other = common::token(&app, "agent:peer", ActorKind::Agent, &["admin"]).await;
    let service = common::token(&app, "service:ops", ActorKind::Service, &["moderator"]).await;
    for (caller, status) in [(&token, 403), (&other, 403), (&service, 403)] {
        let refused = app
            .post(format!("{API}/tokens/{id}/clear-trip"))
            .token(caller)
            .json(json!({}))
            .await;
        assert_eq!(refused.status(), status, "{}", refused.text());
    }
    let editor = common::token(&app, "user:2", ActorKind::Human, &["editor"]).await;
    let hidden = app
        .post(format!("{API}/tokens/{id}/clear-trip"))
        .token(&editor)
        .json(json!({}))
        .await;
    assert_eq!(hidden.status(), 404, "{}", hidden.text());
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let listed = app.get(format!("{API}/tokens")).token(&admin).await;
    listed.assert_ok();
    let row = listed.json()["data"]
        .as_array()
        .expect("tokens")
        .iter()
        .find(|row| row["id"] == id.as_str())
        .cloned()
        .expect("listed");
    assert_eq!(row["tripped"]["mode"], "read_only");
    assert_eq!(row["can_clear_trip"], true);
    let governance = app.get(format!("{API}/governance")).token(&admin).await;
    assert_eq!(governance.json()["data"]["tripped_tokens"], 1, "{}", governance.text());
    app.post(format!("{API}/tokens/{id}/clear-trip"))
        .token(&admin)
        .json(json!({}))
        .await
        .assert_ok();
    let governance = app.get(format!("{API}/governance")).token(&admin).await;
    assert_eq!(governance.json()["data"]["tripped_tokens"], 0);
}

#[laravel::test]
async fn a_stored_trip_that_isnt_narrower_is_refused_outright() {
    let app = booted(panel(|g| g.mutations_per_hour(5))).await;
    let token = agent(&app, "odd").await;
    let id = token_of(&app, "agent:odd".to_owned()).await;
    for stored in ["full", "standard", "supervised", "auto", "garbage"] {
        sql(
            &app,
            format!("UPDATE backroom_tokens SET tripped_mode = '{stored}' WHERE id = '{id}'"),
        )
        .await;
        let refused = app.get(format!("{API}/guardrails")).token(&token).await;
        assert_eq!(refused.status(), 401, "{stored}: {}", refused.text());
        let read = app.get(format!("{API}/resources/articles")).token(&token).await;
        assert_eq!(read.status(), 401, "{stored}: {}", read.text());
    }
}

#[laravel::test]
async fn a_delegated_agent_freezes_and_its_person_hears_of_it() {
    let app = booted(panel(|g| g.mutations_per_hour(1))).await;
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let minted = app
        .scope(async move || {
            backroom::panel()
                .await?
                .mint(
                    Token::delegated(ada.id, "helper")
                        .roles(["admin"])
                        .mode(AccessMode::Standard),
                )
                .await
        })
        .await
        .expect("minted");
    let token = minted.secret.expose().to_owned();
    write(&app, &token, "first").await.assert_status(200);
    write(&app, &token, "second").await.assert_status(429);
    let state = guardrails(&app, &token).await;
    assert_eq!(state["tripped"]["mode"], "read_only", "{state}");
    let refused = write(&app, &token, "third").await;
    assert_eq!(refused.status(), 403, "{}", refused.text());
    // The person it acts for hears of it, once.
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM backroom_notifications").await,
        1
    );
    assert_eq!(
        common::count_sql(
            &app,
            format!(
                "SELECT COUNT(*) FROM backroom_notification_recipients WHERE value = 'user:{}'",
                ada.id
            )
        )
        .await,
        1
    );
}

#[laravel::test]
async fn a_tripped_agent_is_told_to_stop_and_a_retained_toolset_sees_the_trip() {
    let app = booted(panel(|g| g.mutations_per_hour(5))).await;
    let minted = app
        .scope(async || backroom::panel().await?.mint(common::admin_agent("kept").await).await)
        .await
        .expect("minted");
    let raw = minted.secret.expose().to_owned();
    let id = minted.record.id.clone();
    let article = common::article(&app, "kept", "draft").await;
    let who = common::mcp_call(&app, &raw, "whoami", json!({})).await;
    assert!(who["guardrails"]["tripped"].is_null(), "{who}");
    assert_eq!(who["guardrails"]["budgets"][0]["name"], "mutations_per_hour", "{who}");

    let acting = minted.acting;
    let key = article.id.to_string();
    app.scope(async move || {
        let rt = backroom::panel().await?;
        let ctx = acting.context().await?;
        let tools = Toolset::new(&rt, &ctx);
        let args = |title: &str| json!({ "id": key, "title": title }).as_object().cloned().unwrap();
        tools.call("articles_update", args("before")).await?;
        laravel::db::table("backroom_tokens")
            .filter(laravel::db::col("id").eq(id.clone()))
            .update(laravel::db::values! { tripped_mode: "read_only", tripped_reason: "mutations_per_hour" })
            .await?;
        // The toolset's context was resolved before the trip; its writes see the trip all the same.
        let refused = tools.call("articles_update", args("after")).await.err();
        assert!(matches!(refused, Some(BackroomError::Forbidden(_))), "{refused:?}");
        // A narrowed toolset names the trip too, for the tools it checks before their arguments.
        let narrowed = acting.tools().only(["approvals_withdraw"]);
        let args = json!({ "id": "a-1" });
        let refused = narrowed.call("approvals_withdraw", args.clone()).await.err();
        assert!(
            refused
                .as_ref()
                .is_some_and(|error| format!("{error:?}").contains("refusal.guardrail_tripped")),
            "{refused:?}"
        );
        let refused = narrowed.call("runs_cancel", args).await.err();
        assert!(matches!(refused, Some(BackroomError::NotFound)), "{refused:?}");
        Ok::<_, BackroomError>(())
    })
    .await
    .expect("toolset");
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM articles WHERE title = 'after'").await,
        0
    );

    // A stored mode backroom doesn't know refuses a retained toolset's write as it does a new call.
    let bot = app
        .scope(async || {
            backroom::panel()
                .await?
                .mint(common::admin_agent("retained").await)
                .await
        })
        .await
        .expect("minted");
    let (key, id, acting) = (article.id.to_string(), bot.record.id.clone(), bot.acting);
    app.scope(async move || {
        let rt = backroom::panel().await?;
        let ctx = acting.context().await?;
        let tools = Toolset::new(&rt, &ctx);
        let args = |title: &str| json!({ "id": key, "title": title }).as_object().cloned().unwrap();
        tools.call("articles_update", args("its own")).await?;
        laravel::db::table("backroom_tokens")
            .filter(laravel::db::col("id").eq(id))
            .update(laravel::db::values! { access_mode: "auto" })
            .await?;
        let refused = tools.call("articles_update", args("after")).await.err();
        assert!(matches!(refused, Some(BackroomError::Unauthenticated)), "{refused:?}");
        Ok::<_, BackroomError>(())
    })
    .await
    .expect("toolset");
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM articles WHERE title = 'after'").await,
        0
    );

    // Over MCP, a write tool its own mode would offer says why it's gone.
    let hint = common::mcp_call(
        &app,
        &raw,
        "articles_update",
        json!({ "id": article.id.to_string(), "title": "again" }),
    )
    .await;
    assert_eq!(hint["error"]["key"], "refusal.guardrail_tripped", "{hint}");
    let who = common::mcp_call(&app, &raw, "whoami", json!({})).await;
    assert_eq!(who["guardrails"]["tripped"]["mode"], "read_only", "{who}");
}

/// Trips token `id` as a spent budget does, or (without a mode) clears it.
async fn set_trip(app: &Application, id: &str, mode: Option<&str>) {
    let value = mode.map_or_else(|| "NULL".to_owned(), |mode| format!("'{mode}'"));
    let reason = mode.map_or("NULL", |_| "'mutations_per_hour'");
    sql(
        app,
        format!("UPDATE backroom_tokens SET tripped_mode = {value}, tripped_reason = {reason} WHERE id = '{id}'"),
    )
    .await;
}

/// The status and the error's key of each write `token` tries over REST, by name.
async fn refused_writes(
    app: &Application,
    token: &str,
    article: i64,
    run: &str,
    approval: &str,
) -> Vec<(&'static str, u16, String)> {
    let record = format!("{API}/resources/articles/records/{article}");
    let title = json!({ "title": "renamed" });
    let ids = json!({ "target_ids": [article.to_string()], "input": {} });
    let post = |path: String, body: Value| app.post(format!("{API}{path}")).token(token).json(body);
    let replies = vec![
        (
            "update",
            app.patch(record.clone()).token(token).json(title.clone()).await,
        ),
        ("delete", app.delete(record).token(token).await),
        ("create", post("/resources/articles".into(), title.clone()).await),
        ("dry run", post("/resources/articles/dry-run".into(), title).await),
        (
            "action",
            post("/resources/articles/actions/touch".into(), ids.clone()).await,
        ),
        (
            "action dry run",
            post("/resources/articles/actions/touch/dry-run".into(), ids).await,
        ),
        ("cancel", post(format!("/runs/{run}/cancel"), json!({})).await),
        (
            "withdraw",
            post(format!("/approvals/{approval}/withdraw"), json!({})).await,
        ),
        (
            "notify",
            post(
                "/notifications".into(),
                json!({ "to_roles": ["admin"], "title": "Hello" }),
            )
            .await,
        ),
        (
            "upload",
            crate::m39_fixtures::post_upload(app, token, "articles", "cover", "a.txt", b"a").await,
        ),
    ];
    replies
        .into_iter()
        .map(|(name, reply)| {
            let key = reply.json()["error"]["key"].as_str().unwrap_or_default().to_owned();
            (name, reply.status().as_u16(), key)
        })
        .collect()
}

#[laravel::test]
async fn every_rest_write_a_trip_refuses_names_the_trip() {
    let app = booted(
        panel(|g| g.mutations_per_hour(50)).agent_notifications(|n| n.from(["admin", "moderator"]).to(["admin"])),
    )
    .await;
    let token = agent(&app, "stopped").await;
    let id = token_of(&app, "agent:stopped".to_owned()).await;
    let article = common::article(&app, "theirs", "draft").await.id;
    let queued = act(&app, &token, "throttled", "later", &[article], None).await;
    let run = queued.json()["run_id"].as_str().expect("a run").to_owned();
    let waiting = act(&app, &token, "articles", "publish", &[article], None).await;
    let approval = waiting.json()["approval_id"].as_str().expect("an approval").to_owned();

    set_trip(&app, &id, Some("read_only")).await;
    for (write, status, key) in refused_writes(&app, &token, article, &run, &approval).await {
        assert_eq!((status, key.as_str()), (403, "refusal.guardrail_tripped"), "{write}");
    }
    // Its other reads go on, and its trip is where it looks for it.
    app.get(format!("{API}/resources/articles"))
        .token(&token)
        .await
        .assert_ok();
    assert_eq!(guardrails(&app, &token).await["tripped"]["mode"], "read_only");

    // A token that is read-only by itself has nothing a clear would give back: its trip isn't why.
    sql(
        &app,
        format!("UPDATE backroom_tokens SET access_mode = 'read_only' WHERE id = '{id}'"),
    )
    .await;
    for tripped in [Some("read_only"), None] {
        set_trip(&app, &id, tripped).await;
        for (write, status, key) in refused_writes(&app, &token, article, &run, &approval).await {
            assert_eq!(status, 403, "{write}: {key}");
            assert_ne!(key, "refusal.guardrail_tripped", "{write}, tripped: {tripped:?}");
        }
    }

    // Its own mode back and the trip cleared, it writes again.
    sql(
        &app,
        format!("UPDATE backroom_tokens SET access_mode = 'full' WHERE id = '{id}'"),
    )
    .await;
    write(&app, &token, "after").await.assert_status(200);
}

#[laravel::model::model(table = "m44_categories")]
#[derive(Admin)]
pub struct TrippedCategory {
    pub id: i64,
    pub name: String,
    pub position: i32,
}

#[backroom::resource]
impl ModelResource for TrippedCategory {
    fn fields(f: &mut Fields<Self>) {
        f.field(TrippedCategory::name);
        f.field(TrippedCategory::position);
    }

    fn options(o: &mut Options<Self>) {
        o.slug("tripped-categories");
        o.title(TrippedCategory::name);
        o.default_sort(TrippedCategory::position, Direction::Asc);
        o.reorderable(TrippedCategory::position);
        o.duplicate();
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[laravel::test]
async fn reorder_and_duplicate_name_the_trip() {
    let app = booted(panel(|g| g.mutations_per_hour(50)).discover(module_path!())).await;
    let token = agent(&app, "reord").await;
    let id = token_of(&app, "agent:reord".to_owned()).await;
    let first = app
        .post(format!("{API}/resources/tripped-categories"))
        .token(&token)
        .json(json!({ "name": "Alpha", "position": 10 }))
        .await
        .json()["data"]["id"]
        .as_i64()
        .expect("first id");
    let second = app
        .post(format!("{API}/resources/tripped-categories"))
        .token(&token)
        .json(json!({ "name": "Beta", "position": 20 }))
        .await
        .json()["data"]["id"]
        .as_i64()
        .expect("second id");
    let article = common::article(&app, "undup", "draft").await.id;

    set_trip(&app, &id, Some("read_only")).await;
    let reordered = app
        .patch(format!("{API}/resources/tripped-categories/reorder"))
        .token(&token)
        .json(json!({ "id": second, "before": first }))
        .await;
    assert_eq!(reordered.status(), 403, "{}", reordered.text());
    assert_eq!(reordered.json()["error"]["key"], "refusal.guardrail_tripped");

    let dup = app
        .get(format!("{API}/resources/tripped-categories/records/{first}/duplicate"))
        .token(&token)
        .await;
    assert_eq!(dup.status(), 403, "{}", dup.text());
    assert_eq!(dup.json()["error"]["key"], "refusal.guardrail_tripped");

    // Undeclared duplication keeps its 404 even when tripped.
    app.get(format!("{API}/resources/articles/records/{article}/duplicate"))
        .token(&token)
        .await
        .assert_not_found();

    // A token read-only on its own keeps the generic refusals.
    sql(
        &app,
        format!("UPDATE backroom_tokens SET access_mode = 'read_only' WHERE id = '{id}'"),
    )
    .await;
    let reordered = app
        .patch(format!("{API}/resources/tripped-categories/reorder"))
        .token(&token)
        .json(json!({ "id": second, "before": first }))
        .await;
    assert_eq!(reordered.status(), 403, "{}", reordered.text());
    assert_eq!(reordered.json()["error"]["key"], "refusal.reorder");

    let dup = app
        .get(format!("{API}/resources/tripped-categories/records/{first}/duplicate"))
        .token(&token)
        .await;
    assert_eq!(dup.status(), 403, "{}", dup.text());
    assert_eq!(dup.json()["error"]["key"], "refusal.create");
}

#[laravel::test(app = crate::m39_fixtures::app)]
async fn an_import_a_trip_refuses_names_the_trip(app: Application) {
    // A panel without guardrails honours a stored trip too.
    let token = agent(&app, "importer").await;
    let id = token_of(&app, "agent:importer".to_owned()).await;
    set_trip(&app, &id, Some("read_only")).await;
    let refused = app
        .post(format!("{API}/resources/orders/actions/@import_check"))
        .token(&token)
        .json(json!({ "input": { "file": { "upload": "upl_none" } } }))
        .await;
    assert_eq!(refused.status(), 403, "{}", refused.text());
    assert_eq!(refused.json()["error"]["key"], "refusal.guardrail_tripped");
}

/// An in-process call is refused as a request is, unless its own code asked for read-only.
#[laravel::test]
async fn an_acting_write_a_trip_refuses_names_the_trip() {
    let app = booted(panel(|g| g.mutations_per_hour(50))).await;
    let article = common::article(&app, "theirs", "draft").await;
    let minted = app
        .scope(async || backroom::panel().await?.mint(common::admin_agent("inside").await).await)
        .await
        .expect("minted");
    set_trip(&app, &minted.record.id, Some("read_only")).await;
    let (key, id, acting) = (article.id.to_string(), minted.record.id.clone(), minted.acting);
    app.scope(async move || {
        let key_of = |error: Option<BackroomError>| {
            let error = error.expect("refused");
            assert!(error.is_forbidden(), "{error:?}");
            format!("{error:?}")
        };
        let title = json!({ "title": "x" });
        let refused = key_of(acting.resource("articles").update(&key, title.clone()).await.err());
        assert!(refused.contains("refusal.guardrail_tripped"), "{refused}");
        let rt = backroom::panel().await?;
        let held = Actor::agent("agent:inside").token(id).access_mode(AccessMode::ReadOnly);
        let refused = key_of(rt.acting_as(held).resource("articles").update(&key, title).await.err());
        assert!(refused.contains("refusal.read_only"), "{refused}");
        Ok::<_, BackroomError>(())
    })
    .await
    .expect("calls");
}

/// A person's read-only state isn't their agent's trip.
#[laravel::test]
async fn a_read_only_owners_tripped_agent_is_refused_for_its_mode() {
    let app = booted(panel(|g| g.mutations_per_hour(50))).await;
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let owner = ada.id;
    let minted = app
        .scope(async move || {
            backroom::panel()
                .await?
                .mint(Token::delegated(owner, "helper").roles(["admin"]))
                .await
        })
        .await
        .expect("minted");
    let token = minted.secret.expose().to_owned();
    set_trip(&app, &minted.record.id, Some("read_only")).await;
    let refused = write(&app, &token, "one").await;
    assert_eq!(
        refused.json()["error"]["key"],
        "refusal.guardrail_tripped",
        "{}",
        refused.text()
    );
    sql(
        &app,
        format!("UPDATE users SET role = 'admin,readonly' WHERE id = {owner}"),
    )
    .await;
    let refused = write(&app, &token, "two").await;
    assert_eq!(
        refused.json()["error"]["key"],
        "refusal.read_only",
        "{}",
        refused.text()
    );
}

#[laravel::test]
async fn an_acting_call_counts_its_refusal_once() {
    let app = booted(panel(|g| g.denied_burst(2, std::time::Duration::from_secs(600)))).await;
    let minted = app
        .scope(async || {
            backroom::panel()
                .await?
                .mint(Token::agent("outsider").role("member"))
                .await
        })
        .await
        .expect("minted");
    let raw = minted.secret.expose().to_owned();
    let article = common::article(&app, "theirs", "draft").await;
    let acting = std::sync::Arc::new(minted.acting);
    let refuse = |acting: std::sync::Arc<Acting>| {
        let key = article.id.to_string();
        app.scope(async move || {
            let refused = acting
                .resource("articles")
                .update(&key, json!({ "title": "x" }))
                .await
                .err();
            assert!(refused.as_ref().is_some_and(BackroomError::is_forbidden), "{refused:?}");
            Ok::<_, BackroomError>(())
        })
    };
    for _ in 0..2 {
        refuse(acting.clone()).await.expect("refused");
    }
    assert!(guardrails(&app, &raw).await["tripped"].is_null());
    refuse(acting.clone()).await.expect("refused");
    assert_eq!(guardrails(&app, &raw).await["tripped"]["reason"], "denied_burst");
}

#[laravel::test]
async fn a_refusal_inside_a_refused_request_counts_once() {
    let app = booted(
        panel(|g| g.denied_burst(5, std::time::Duration::from_secs(600))).resource(Relayed {
            store: ModelStore::read_only(common::article_fields()),
        }),
    )
    .await;
    let minted = app
        .scope(async || {
            backroom::panel()
                .await?
                .mint(Token::agent("relay").role("moderator"))
                .await
        })
        .await
        .expect("minted");
    let raw = minted.secret.expose().to_owned();
    assert!(RELAY.set(minted.acting).is_ok(), "one relay per test binary");
    let article = common::article(&app, "relayed", "draft").await;
    // The in-process call is refused inside the request, and the request with it: one refusal,
    // from an action's body (work the request already paid for) and from a plain read alike.
    let refused = act(&app, &raw, "throttled", "relay", &[article.id], None).await;
    assert_eq!(refused.status(), 403, "{}", refused.text());
    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM backroom_quotas WHERE name = 'g.deny' AND count = 1"
        )
        .await,
        1
    );
    let read = app.get(format!("{API}/resources/relayed")).token(&raw).await;
    assert_eq!(read.status(), 403, "{}", read.text());
    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM backroom_quotas WHERE name = 'g.deny' AND count = 2"
        )
        .await,
        1
    );
}

#[laravel::test]
async fn a_repeated_idempotency_key_is_charged_once() {
    let app = booted(panel(|g| g.mutations_per_hour(3))).await;
    let token = agent(&app, "careful").await;
    let article = common::article(&app, "once", "draft").await;
    act(&app, &token, "articles", "touch", &[article.id], Some("same"))
        .await
        .assert_ok();
    let replay = act(&app, &token, "articles", "touch", &[article.id], Some("same")).await;
    assert_eq!(replay.status(), 409, "{}", replay.text());
    let state = guardrails(&app, &token).await;
    assert_eq!(state["budgets"][0]["used"], 1, "{state}");
}

#[laravel::test]
async fn people_and_exempt_services_are_never_charged() {
    let app = booted(panel(|g| g.mutations_per_hour(1))).await;
    let person = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let service = common::token(&app, "service:sync", ActorKind::Service, &["moderator"]).await;
    for title in ["a", "b", "c"] {
        write(&app, &person, title).await.assert_status(200);
        write(&app, &service, title).await.assert_status(200);
    }
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM backroom_quotas WHERE name LIKE 'g.%'").await,
        0
    );
    // A service is budgeted once the panel says so.
    let app = booted(panel(|g| g.mutations_per_hour(1).services(true))).await;
    let service = common::token(&app, "service:sync", ActorKind::Service, &["moderator"]).await;
    write(&app, &service, "a").await.assert_status(200);
    write(&app, &service, "b").await.assert_status(429);
}

#[laravel::test]
async fn the_sweep_prunes_old_guardrail_windows_and_keeps_the_rest() {
    let app = booted(panel(|g| g.mutations_per_hour(5))).await;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let old = now - 3 * 86_400;
    sql(
        &app,
        format!(
            "INSERT INTO backroom_quotas (panel, actor_kind, actor_id, name, window_start, count) VALUES \
             ('main', 'token', 't', 'g.mut', {old}, 3), \
             ('main', 'token', 't', 'a:00000000', {old}, 1), \
             ('main', 'token', 't', 'g.key:0000000000000000', 0, {old}), \
             ('main', 'token', 't', 'g.key:1111111111111111', 0, {now}), \
             ('main', 'token', 't', 'g.mut', {now}, 1), \
             ('main', 'agent', 't', 'runs', {old}, 1)"
        ),
    )
    .await;
    app.command("backroom:files:sweep").await.assert_successful();
    let left = common::count(&app, "SELECT COUNT(*) FROM backroom_quotas").await;
    assert_eq!(left, 3);
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM backroom_quotas WHERE name = 'runs'").await,
        1
    );
}
