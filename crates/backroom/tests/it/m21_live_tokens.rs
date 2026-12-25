//! A human's token acts with its user's live roles (`token.roles ∩ live roles`), read-only
//! when either is; a refused user's token is `401`, and a request it left behind is refused when
//! it resumes. Trusted mints take plain human ids of users the resolver accepts.

use crate::common;

use backroom::approvals::{self, ApprovalStatus};
use backroom::prelude::*;
use backroom::security::tokens::{self, MintRequest};
use backroom::{BackroomPanel, PanelRuntime, QueueSpec};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

/// Users' roles are their comma-separated `role`; `readonly` among them makes them read-only, and
/// `nobody` is refused.
async fn resolve(user_id: Value) -> laravel::Result<Option<ResolvedHuman>> {
    let Some(id) = user_id.as_i64() else {
        return Ok(None);
    };
    let Some(user) = common::User::find(id).await? else {
        return Ok(None);
    };
    if user.role == "nobody" {
        return Ok(None);
    }
    let mut roles: Vec<String> = user.role.split(',').map(str::to_owned).collect();
    let read_only = roles.iter().any(|role| role == "readonly");
    roles.retain(|role| role != "readonly");
    let human = ResolvedHuman::new(roles);
    Ok(Some(if read_only { human.read_only() } else { human }))
}

fn app() -> Application {
    common::configure_with(common::panel().actor_resolver(resolve).resource(Escalating::resource())).create()
}

/// An action whose approval requirement depends on who asks: admins need a `peer`;
/// editors need `compliance` (`escalate`) or nothing (`settle`).
struct EscalatingAction {
    name: &'static str,
    editors_need: Option<&'static str>,
    queued: bool,
}

impl Action for EscalatingAction {
    type Input = NoInput;

    fn name(&self) -> &'static str {
        self.name
    }
    fn label(&self) -> &'static str {
        "Escalate"
    }
    fn description(&self) -> &'static str {
        "Needs a stronger approver for editors."
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::Mutating
    }
    fn approval(&self, ctx: &AdminContext) -> ApprovalPolicy {
        let role = if ctx.actor.has_role("admin") {
            Some("peer")
        } else {
            self.editors_need
        };
        match role {
            Some(role) => ApprovalPolicy::Required {
                approver_roles: vec![role.to_owned(), role.to_owned()],
                ttl_seconds: 3600,
            },
            None => ApprovalPolicy::None,
        }
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin", "editor"]
    }
    fn queue(&self) -> Option<QueueSpec> {
        self.queued.then(QueueSpec::new)
    }
    fn run<'a>(
        &'a self,
        _ctx: &'a AdminContext,
        _ids: Vec<String>,
        _input: NoInput,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async { Ok(ActionResponse::message("Done.")) })
    }
}

struct Escalating {
    store: ModelStore<common::Article>,
}

impl Escalating {
    fn resource() -> Self {
        Self {
            store: ModelStore::read_only(common::article_fields()),
        }
    }
}

impl Resource for Escalating {
    type Store = ModelStore<common::Article>;

    fn slug(&self) -> &'static str {
        "escalating"
    }
    fn label(&self) -> &'static str {
        "Escalating"
    }
    fn plural_label(&self) -> &'static str {
        "Escalating"
    }
    fn fields(&self) -> Vec<FieldDef> {
        common::article_fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn actions(&self) -> Vec<std::sync::Arc<dyn ErasedAction>> {
        vec![
            erase_action(EscalatingAction {
                name: "escalate",
                editors_need: Some("compliance"),
                queued: false,
            }),
            erase_action(EscalatingAction {
                name: "settle",
                editors_need: None,
                queued: false,
            }),
            erase_action(EscalatingAction {
                name: "escalate_later",
                editors_need: Some("compliance"),
                queued: true,
            }),
        ]
    }
    fn access<'a>(&'a self, ctx: &'a AdminContext, _op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async move {
            Ok(if ctx.actor.has_any_role(&["admin".to_owned(), "editor".to_owned()]) {
                Access::Allow
            } else {
                Access::Deny
            })
        })
    }
}

/// A panel without an actor resolver.
fn bare_app() -> Application {
    common::configure_without_resolver(
        BackroomPanel::new("main")
            .admin_roles(["admin"])
            .resource(common::ArticleResource::new()),
    )
    .create()
}

async fn set_role(app: &Application, id: i64, role: &str) {
    let role = role.to_owned();
    app.scope(async move || {
        laravel::db::table("users")
            .filter(laravel::db::col("id").eq(id))
            .update(laravel::db::values! { role: role })
            .await
    })
    .await
    .expect("role set");
}

async fn human_token(app: &Application, id: i64, roles: &[&str]) -> String {
    common::token(app, &format!("user:{id}"), ActorKind::Human, roles).await
}

#[laravel::test(app = app)]
async fn a_human_token_acts_with_its_users_live_roles(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let raw = human_token(&app, ada.id, &["admin", "moderator"]).await;
    let raw_agent = common::agent_of(&app, &raw).await;
    app.get(format!("{API}/resources/system-health"))
        .token(&raw)
        .await
        .assert_status(200);

    // Demoted: the token keeps only the roles she still holds.
    set_role(&app, ada.id, "moderator").await;
    let denied = app.get(format!("{API}/resources/system-health")).token(&raw).await;
    assert_eq!(denied.status(), 403, "{}", denied.text());
    app.get(format!("{API}/resources/articles"))
        .token(&raw)
        .await
        .assert_status(200);
    let whoami = common::mcp_call(&app, &raw_agent, "whoami", json!({})).await;
    let text = whoami.to_string();
    assert!(
        text.contains("moderator") && !text.contains("\\\"admin\\\""),
        "{whoami}"
    );

    // Refused by the resolver: 401, as an unknown token.
    set_role(&app, ada.id, "nobody").await;
    app.get(format!("{API}/resources/articles"))
        .token(&raw)
        .await
        .assert_status(401);
}

#[laravel::test(app = app)]
async fn a_read_only_user_makes_their_token_read_only(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let raw = human_token(&app, ada.id, &["admin"]).await;
    set_role(&app, ada.id, "admin,readonly").await;
    let write = app
        .post(format!("{API}/resources/articles"))
        .token(&raw)
        .json(json!({ "title": "New", "status": "draft" }))
        .await;
    assert_eq!(write.status(), 403, "{}", write.text());
    app.get(format!("{API}/resources/articles"))
        .token(&raw)
        .await
        .assert_status(200);
}

#[laravel::test(app = app)]
async fn an_empty_intersection_is_a_role_less_actor_not_a_401(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let raw = human_token(&app, ada.id, &["admin"]).await;
    // Readable by everyone.
    app.get(format!("{API}/resources/opaque"))
        .token(&raw)
        .await
        .assert_status(200);
    let refused = app.get(format!("{API}/resources/articles")).token(&raw).await;
    assert_eq!(refused.status(), 403, "{}", refused.text());
}

#[laravel::test(app = app)]
async fn a_request_left_by_a_demoted_user_is_refused_when_approved(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin,moderator").await;
    let bob = common::user(&app, "bob@example.com", "admin").await;
    let article = common::article(&app, "Draft", "draft").await;
    let requester = human_token(&app, ada.id, &["moderator"]).await;
    let approver = human_token(&app, bob.id, &["admin"]).await;
    let receipt = app
        .post(format!("{API}/resources/articles/actions/publish"))
        .token(&requester)
        .json(json!({ "target_ids": [article.id.to_string()], "input": {} }))
        .await;
    assert_eq!(receipt.status(), 202, "{}", receipt.text());
    let id = receipt.json()["approval_id"].as_str().expect("approval").to_owned();

    set_role(&app, ada.id, "editor").await;
    let approved = app
        .post(format!("{API}/approvals/{id}/approve"))
        .token(&approver)
        .json(json!({}))
        .await;
    assert_ne!(approved.status(), 200, "{}", approved.text());
    let stored = app
        .scope(async move || approvals::find(&id).await)
        .await
        .expect("read")
        .expect("approval");
    assert_eq!(stored.status, ApprovalStatus::Rejected, "denied on re-verification");
}

#[laravel::test(app = app)]
async fn acting_follows_the_users_roles_and_reports_its_creation_identity(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let acting = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            panel.mint(Token::human(ada.id).roles(["admin", "moderator"])).await
        })
        .await
        .expect("minted")
        .acting;
    assert_eq!(acting.actor().roles, vec!["admin".to_owned()], "never the stored roles");
    set_role(&app, ada.id, "moderator").await;
    let live = app
        .scope(async move || {
            acting
                .context()
                .await
                .map(|ctx| (ctx.actor.roles, acting.actor().roles.clone()))
        })
        .await
        .expect("context");
    assert_eq!(live.0, vec!["moderator".to_owned()], "context() is live");
    assert_eq!(live.1, vec!["admin".to_owned()], "actor() is as of creation");
}

#[laravel::test(app = app)]
async fn trusted_mints_take_plain_ids_of_users_the_resolver_accepts(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let nobody = common::user(&app, "nobody@example.com", "nobody").await;
    let ids = [
        format!("user:\"{}\"", ada.id),
        format!("user: {}", ada.id),
        format!("user:\" {} \"", ada.id),
        "user:".to_owned(),
        "user:null".to_owned(),
        "ops".to_owned(),
        format!("user:{}", nobody.id),
    ];
    for actor_id in ids {
        let request = MintRequest::new("t", ActorKind::Human)
            .actor_id(actor_id.clone())
            .roles(["admin"]);
        let error = app
            .scope(async move || tokens::mint_trusted("test", request).await)
            .await
            .expect_err("refused");
        assert_eq!(error.status().as_u16(), 422, "{actor_id}: {error}");
    }
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM backroom_tokens").await,
        0,
        "nothing minted"
    );
    let refused = app
        .scope(async move || backroom::panel().await?.mint(Token::human(nobody.id)).await)
        .await
        .expect_err("refused");
    assert_eq!(refused.status().as_u16(), 422, "{refused}");
}

#[laravel::test(app = app)]
async fn a_stored_human_id_that_doesnt_round_trip_is_401(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let raw = human_token(&app, ada.id, &["admin"]).await;
    let spelled = format!("user: {}", ada.id);
    app.scope(async move || {
        laravel::db::table("backroom_tokens")
            .update(laravel::db::values! { actor_id: spelled })
            .await
    })
    .await
    .expect("respelled");
    app.get(format!("{API}/resources/articles"))
        .token(&raw)
        .await
        .assert_status(401);
}

#[laravel::test(app = bare_app)]
async fn without_a_resolver_human_tokens_are_401_and_agents_still_work(app: Application) {
    let agent = common::token(&app, "agent:bot", ActorKind::Agent, &["moderator"]).await;
    let human = common::token(&app, "agent:soon-human", ActorKind::Agent, &["moderator"]).await;
    app.scope(async move || {
        laravel::db::table("backroom_tokens")
            .filter(laravel::db::col("actor_id").eq("agent:soon-human"))
            .update(laravel::db::values! { actor_id: "user:1", actor_kind: "human" })
            .await
    })
    .await
    .expect("made human");
    app.get(format!("{API}/resources/articles"))
        .token(&human)
        .await
        .assert_status(401);
    app.get(format!("{API}/resources/articles"))
        .token(&agent)
        .await
        .assert_status(200);
}

#[laravel::test(app = app)]
async fn inspect_reports_a_refused_human_token(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let id = app
        .scope(async move || {
            let panel: PanelRuntime = backroom::panel().await?;
            Ok::<_, BackroomError>(panel.mint(Token::human(ada.id).role("admin")).await?.record.id)
        })
        .await
        .expect("minted");
    set_role(&app, ada.id, "nobody").await;
    app.command(&format!("backroom:inspect articles --token {id}"))
        .await
        .assert_exit_code(3)
        .assert_output_contains("refused");
}

/// Requests `action` on a fresh article as Ada (`admin,editor`) and demotes her to `editor`; Bob
/// (`peer`) then approves.
async fn approve_after_demotion(app: &Application, action: &str) -> (laravel::testing::TestResponse, String) {
    let ada = common::user(app, "ada@example.com", "admin,editor").await;
    let bob = common::user(app, "bob@example.com", "peer").await;
    let article = common::article(app, "Draft", "draft").await;
    let requester = human_token(app, ada.id, &["admin", "editor"]).await;
    let approver = human_token(app, bob.id, &["peer"]).await;
    let receipt = app
        .post(format!("{API}/resources/escalating/actions/{action}"))
        .token(&requester)
        .json(json!({ "target_ids": [article.id.to_string()], "input": {} }))
        .await;
    assert_eq!(receipt.status(), 202, "{}", receipt.text());
    let id = receipt.json()["approval_id"].as_str().expect("approval").to_owned();
    set_role(app, ada.id, "editor").await;
    let approved = app
        .post(format!("{API}/approvals/{id}/approve"))
        .token(&approver)
        .json(json!({}))
        .await;
    (approved, id)
}

async fn stored_status(app: &Application, id: String) -> ApprovalStatus {
    app.scope(async move || approvals::find(&id).await)
        .await
        .expect("read")
        .expect("approval")
        .status
}

#[laravel::test(app = app)]
async fn a_changed_approval_requirement_refuses_the_approved_request(app: Application) {
    let (approved, id) = approve_after_demotion(&app, "escalate").await;
    assert_eq!(approved.status(), 403, "{}", approved.text());
    assert_eq!(
        approved.json()["error"]["key"],
        "refusal.approval_requirement_changed",
        "{}",
        approved.text()
    );
    assert_eq!(stored_status(&app, id).await, ApprovalStatus::Rejected, "denied");
}

#[laravel::test(app = app)]
async fn a_requirement_that_went_away_still_runs(app: Application) {
    let (approved, id) = approve_after_demotion(&app, "settle").await;
    assert_eq!(approved.status(), 200, "{}", approved.text());
    assert_eq!(stored_status(&app, id).await, ApprovalStatus::Executed);
}

#[laravel::test(app = app)]
async fn deciding_past_the_deadline_is_410(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let bob = common::user(&app, "bob@example.com", "admin").await;
    let requester = human_token(&app, ada.id, &["admin"]).await;
    let approver = human_token(&app, bob.id, &["admin"]).await;
    let mut ids = Vec::new();
    for title in ["One", "Two"] {
        let article = common::article(&app, title, "draft").await;
        let receipt = app
            .post(format!("{API}/resources/articles/actions/publish"))
            .token(&requester)
            .json(json!({ "target_ids": [article.id.to_string()], "input": {} }))
            .await;
        assert_eq!(receipt.status(), 202, "{}", receipt.text());
        ids.push(receipt.json()["approval_id"].as_str().expect("approval").to_owned());
    }
    app.travel_to(laravel::now().timestamp() + jiff::SignedDuration::from_hours(2));
    for (id, decision) in ids.iter().zip(["reject", "approve"]) {
        let decided = app
            .post(format!("{API}/approvals/{id}/{decision}"))
            .token(&approver)
            .json(json!({}))
            .await;
        assert_eq!(decided.status(), 410, "{decision}: {}", decided.text());
        assert_eq!(
            stored_status(&app, id.clone()).await,
            ApprovalStatus::Expired,
            "{decision}"
        );
    }
}

/// An approval-born run with neither its frozen approver roles nor its approval row
/// starts under no granted requirement, so an action that needs approval now is refused (fail
/// closed).
#[laravel::test(app = app)]
async fn a_run_whose_approval_is_gone_is_refused_at_start(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let bob = common::user(&app, "bob@example.com", "peer").await;
    let article = common::article(&app, "Draft", "draft").await;
    let requester = human_token(&app, ada.id, &["admin"]).await;
    let approver = human_token(&app, bob.id, &["peer"]).await;
    let queue = app.scope(async || laravel::queue::fake()).await;
    let receipt = app
        .post(format!("{API}/resources/escalating/actions/escalate_later"))
        .token(&requester)
        .json(json!({ "target_ids": [article.id.to_string()], "input": {} }))
        .await;
    assert_eq!(receipt.status(), 202, "{}", receipt.text());
    let id = receipt.json()["approval_id"].as_str().expect("approval").to_owned();
    let approved = app
        .post(format!("{API}/approvals/{id}/approve"))
        .token(&approver)
        .json(json!({}))
        .await;
    assert_eq!(approved.status(), 200, "{}", approved.text());
    let run_id = approved.json()["data"]["run_id"]
        .as_str()
        .expect("handed off")
        .to_owned();
    drop(queue);
    app.scope(async move || {
        laravel::db::table("backroom_approvals")
            .filter(laravel::db::col("id").eq(id))
            .delete()
            .await
    })
    .await
    .expect("approval deleted");
    // A run from before the roles were frozen on it.
    let cleared = run_id.clone();
    app.scope(async move || {
        laravel::db::table("backroom_runs")
            .filter(laravel::db::col("id").eq(cleared))
            .update(laravel::db::values! { approver_roles_json: Option::<String>::None })
            .await
    })
    .await
    .expect("roles cleared");
    let started = run_id.clone();
    app.scope(async move || backroom::runs::execute(&started).await)
        .await
        .expect("executed");
    let run = app
        .scope(async move || backroom::runs::find(&run_id).await)
        .await
        .expect("read")
        .expect("run");
    assert_eq!(run.status, backroom::runs::RunStatus::Denied, "{run:?}");
    let error = run.error_json.unwrap_or_default();
    assert!(error.contains("approval_requirement_changed"), "{error}");
}

/// An `Acting` mint resolves the new token's person in its own transaction, so a
/// person the resolver refuses gets `422 actor_id` and no token is left behind.
#[laravel::test(app = app)]
async fn an_acting_mint_for_a_refused_person_leaves_no_token(app: Application) {
    let gone = common::user(&app, "gone@example.com", "nobody").await;
    let refused = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let admin = Actor::human(format!("user:{}", gone.id)).roles(["admin"]);
            panel
                .acting_as(admin)
                .mint(Token::human(gone.id).roles(["admin"]))
                .await
        })
        .await
        .expect_err("refused");
    assert_eq!(refused.status().as_u16(), 422, "{refused}");
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM backroom_tokens").await,
        0,
        "rolled back"
    );
}

/// Minting an already expired token is `422 expires_at`, not a resolver refusal.
#[laravel::test(app = app)]
async fn an_acting_mint_of_an_expired_token_names_its_expiry(app: Application) {
    let refused = app
        .scope(async move || {
            let past = laravel::now()
                .timestamp()
                .checked_sub(laravel::time::SignedDuration::from_hours(1))
                .expect("past");
            backroom::panel()
                .await?
                .mint(Token::service("svc").expires_at(past))
                .await
        })
        .await
        .expect_err("refused");
    assert_eq!(refused.status().as_u16(), 422, "{refused}");
    assert!(format!("{refused:?}").contains("expires_at"), "{refused:?}");
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM backroom_tokens").await,
        0,
        "rolled back"
    );
}
