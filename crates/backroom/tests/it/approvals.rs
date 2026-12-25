//! Typed actions and the transaction-safe approval engine on SQLite.

use crate::common;

use crate::common::{article, count};
use backroom::approvals::{self, ActionOutcome, ActionRequest, ApprovalStatus};
use backroom::prelude::*;
use backroom::security::tokens::{self, MintRequest};
use backroom::{BackroomResult, PanelRuntime};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

fn human(id: &str, roles: &[&str]) -> Actor {
    Actor::human(id).roles(roles.iter().copied())
}

/// A real token-authenticated agent, so approvals record and re-check its token.
async fn agent_with_token(actor_id: &str, roles: &[&str]) -> (Actor, String) {
    let mut request = MintRequest::new(actor_id, ActorKind::Agent)
        .actor_id(actor_id)
        .roles(roles.iter().copied());
    if roles.contains(&"admin") {
        // Only a person's own agent may hold the admin role.
        crate::common::register_token_user("user:owner", roles)
            .await
            .expect("owner made");
        request = request
            .actor_id(actor_id.replace("agent:", "agent:user:owner/"))
            .on_behalf_of("user:owner");
    }
    let minted = tokens::mint_trusted("test", request).await.expect("minted");
    let actor = tokens::authenticate(
        &laravel::resolve::<backroom::PanelRegistry>()
            .await
            .map(|registry| registry.default_panel().clone())
            .expect("panel"),
        minted.secret.expose(),
    )
    .await
    .expect("authenticated");
    (actor, minted.token.id)
}

async fn runtime() -> PanelRuntime {
    laravel::resolve::<backroom::PanelRegistry>()
        .await
        .map(|registry| registry.default_panel().clone())
        .expect("runtime")
}

fn request(ids: &[i64], input: serde_json::Value, key: Option<&str>) -> ActionRequest {
    {
        let mut action_request = ActionRequest::default();
        action_request.target_ids = ids.iter().map(ToString::to_string).collect();
        action_request.input = input;
        action_request.idempotency_key = key.map(str::to_owned);
        action_request
    }
}

async fn request_publish(actor: Actor, ids: &[i64], key: Option<&str>) -> BackroomResult<ActionOutcome> {
    let rt = runtime().await;
    let ctx = rt.context(actor, Surface::Mcp, "trace-request");
    approvals::run_action(
        &rt,
        &ctx,
        "articles",
        "publish",
        request(ids, json!({ "note": "ready" }), key),
    )
    .await
}

fn approval_id(outcome: &ActionOutcome) -> String {
    match outcome {
        ActionOutcome::PendingApproval(receipt) => {
            assert_eq!(receipt.status, "pending_approval");
            receipt.approval_id.clone()
        }
        other => panic!("expected a pending approval, got {other:?}"),
    }
}

async fn approve_as(actor: Actor, id: &str) -> BackroomResult<approvals::ApprovalView> {
    let rt = runtime().await;
    let ctx = rt.context(actor, Surface::Web, "trace-approve");
    approvals::approve(&rt, &ctx, id, Some("looks good".into())).await
}

async fn status_of(id: &str) -> ApprovalStatus {
    approvals::find(id).await.expect("query").expect("approval").status
}

#[laravel::test(app = common::create)]
async fn pending_approval_is_approved_and_executed_as_the_requester(app: Application) {
    let draft = article(&app, "Draft", "draft").await;
    let (approval, published) = app
        .scope(async || {
            let (agent, token_id) = agent_with_token("agent:moderator", &["moderator"]).await;
            let outcome = request_publish(agent, &[draft.id], None).await.expect("requested");
            let id = approval_id(&outcome);
            let pending = approvals::find(&id).await.unwrap().unwrap();
            assert_eq!(pending.status, ApprovalStatus::Pending);
            assert_eq!(pending.requested_token_id.as_deref(), Some(token_id.as_str()));
            assert_eq!(
                pending.diff_preview.as_ref().unwrap()["targets"][0]["internal_notes"],
                "[REDACTED]"
            );
            let executed = approve_as(human("user:1", &["admin"]), &id).await.expect("approved");
            // The approve reply carries no free-form result; the row stores it.
            assert_eq!(executed.result, None);
            assert!(executed.result_withheld);
            let stored = approvals::find(&id).await.unwrap().unwrap();
            let published: Option<String> = laravel::db::table("articles")
                .filter(laravel::db::col("id").eq(draft.id))
                .value("status")
                .await
                .unwrap();
            (stored, published)
        })
        .await;
    assert_eq!(approval.status, ApprovalStatus::Executed);
    assert_eq!(approval.approved_by_id.as_deref(), Some("user:1"));
    assert_eq!(
        approval.result.as_ref().map(|result| result["result"].clone()),
        Some(json!({
            "published": 1,
            "ran_as": { "id": "agent:moderator", "kind": "agent", "roles": ["moderator"] },
        }))
    );
    assert_eq!(published.as_deref(), Some("published"));
    app.assert_database_has(
        "backroom_audit_logs",
        json!({ "event": "approval.executed", "outcome": "ok", "requested_by_id": "agent:moderator", "approved_by_id": "user:1" }),
    )
    .await;
    app.assert_database_has(
        "backroom_audit_logs",
        json!({ "event": "approval.requested", "outcome": "pending_approval", "actor_id": "agent:moderator", "surface": "mcp" }),
    )
    .await;
}

#[laravel::test(app = common::create)]
async fn a_stale_target_commits_the_stale_status_and_returns_409(app: Application) {
    let draft = article(&app, "Draft", "draft").await;
    let (error, status) = app
        .scope(async || {
            let (agent, _) = agent_with_token("agent:moderator", &["moderator"]).await;
            let id = approval_id(&request_publish(agent, &[draft.id], None).await.unwrap());
            laravel::db::table("articles")
                .filter(laravel::db::col("id").eq(draft.id))
                .update(laravel::db::Values::new().set("title", "Edited after the request"))
                .await
                .unwrap();
            let error = approve_as(human("user:1", &["admin"]), &id).await.unwrap_err();
            (error, status_of(&id).await)
        })
        .await;
    assert!(
        matches!(&error, BackroomError::Conflict(message) if message.starts_with("target_modified")),
        "{error:?}"
    );
    assert_eq!(error.status(), 409);
    assert_eq!(status, ApprovalStatus::Stale);
    assert_eq!(
        count(&app, "SELECT COUNT(*) FROM articles WHERE status = 'draft'").await,
        1
    );
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE event = 'approval.stale' AND outcome = 'error'"
        )
        .await,
        1
    );
}

#[laravel::test(app = common::create)]
async fn a_failing_action_rolls_back_and_is_marked_failed(app: Application) {
    let draft = article(&app, "Draft", "draft").await;
    let (error, approval) = app
        .scope(async || {
            let (agent, _) = agent_with_token("agent:moderator", &["moderator"]).await;
            let rt = runtime().await;
            let ctx = rt.context(agent, Surface::Api, "t");
            let outcome = approvals::run_action(&rt, &ctx, "articles", "fail", request(&[draft.id], json!({}), None))
                .await
                .unwrap();
            let id = approval_id(&outcome);
            let error = approve_as(human("user:1", &["admin"]), &id).await.unwrap_err();
            (error, approvals::find(&id).await.unwrap().unwrap())
        })
        .await;
    assert!(matches!(error, BackroomError::Conflict(_)), "{error:?}");
    assert_eq!(approval.status, ApprovalStatus::Failed);
    assert_eq!(approval.result.as_ref().unwrap()["error"]["code"], "conflict");
    assert!(approval.decided_at.is_some());
    assert_eq!(
        count(&app, "SELECT COUNT(*) FROM articles WHERE title = 'half-done'").await,
        0
    );
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE event = 'approval.executed' AND outcome = 'error'"
        )
        .await,
        1
    );
}

#[laravel::test(app = common::create)]
async fn a_revoked_requester_blocks_execution(app: Application) {
    let draft = article(&app, "Draft", "draft").await;
    let (error, status) = app
        .scope(async || {
            let (agent, token_id) = agent_with_token("agent:moderator", &["moderator"]).await;
            let id = approval_id(&request_publish(agent, &[draft.id], None).await.unwrap());
            tokens::revoke_trusted(&token_id).await.unwrap();
            let error = approve_as(human("user:1", &["admin"]), &id).await.unwrap_err();
            (error, status_of(&id).await)
        })
        .await;
    assert_eq!(error.status(), 403, "{error:?}");
    assert_eq!(status, ApprovalStatus::Rejected);
    assert_eq!(
        count(&app, "SELECT COUNT(*) FROM articles WHERE status = 'published'").await,
        0
    );
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE event = 'approval.denied' AND outcome = 'denied'"
        )
        .await,
        1
    );
}

#[laravel::test(app = common::create)]
async fn a_session_requester_is_re_resolved_live(app: Application) {
    let draft = article(&app, "Draft", "draft").await;
    let moderator = common::user(&app, "mod@example.com", "moderator").await;
    let (error, status) = app
        .scope(async || {
            let requester = human(&format!("user:{}", moderator.id), &["moderator"]);
            let id = approval_id(&request_publish(requester, &[draft.id], None).await.unwrap());
            laravel::db::table("users")
                .filter(laravel::db::col("id").eq(moderator.id))
                .update(laravel::db::Values::new().set("role", "nobody"))
                .await
                .unwrap();
            let error = approve_as(human("user:approver", &["admin"]), &id).await.unwrap_err();
            (error, status_of(&id).await)
        })
        .await;
    assert_eq!(error.status(), 403, "{error:?}");
    assert_eq!(status, ApprovalStatus::Rejected);
}

#[laravel::test(app = common::create)]
async fn agents_cannot_mint_tokens(app: Application) {
    let error = app
        .scope(async || {
            let (agent, _) = agent_with_token("agent:root", &["admin"]).await;
            let request = MintRequest::new("escalation", ActorKind::Agent)
                .actor_id("agent:other")
                .roles(["admin"]);
            let runtime = laravel::resolve::<backroom::PanelRegistry>()
                .await
                .map(|registry| registry.default_panel().clone())
                .unwrap();
            let ctx = runtime.context(agent, Surface::Api, "test");
            tokens::mint(&ctx, &["admin".to_owned()], request).await.unwrap_err()
        })
        .await;
    assert_eq!(error.status(), 403);
    assert_eq!(count(&app, "SELECT COUNT(*) FROM backroom_tokens").await, 1);
}

#[laravel::test(app = common::create)]
async fn idempotency_keys_replay_and_reject_mismatches(app: Application) {
    let first = article(&app, "First", "draft").await;
    let second = article(&app, "Second", "draft").await;
    let (a, b, mismatch, other_key) = app
        .scope(async || {
            let (agent, _) = agent_with_token("agent:moderator", &["moderator"]).await;
            let a = approval_id(&request_publish(agent.clone(), &[first.id], Some("k1")).await.unwrap());
            let b = approval_id(&request_publish(agent.clone(), &[first.id], Some("k1")).await.unwrap());
            let mismatch = request_publish(agent.clone(), &[second.id], Some("k1"))
                .await
                .unwrap_err();
            let other_key = approval_id(&request_publish(agent, &[first.id], Some("k2")).await.unwrap());
            (a, b, mismatch, other_key)
        })
        .await;
    assert_eq!(a, b);
    assert_eq!(mismatch.status(), 409);
    assert_ne!(a, other_key);
    assert_eq!(count(&app, "SELECT COUNT(*) FROM backroom_approvals").await, 2);
}

#[laravel::test(app = common::create)]
async fn expired_approvals_commit_expired_and_return_410(app: Application) {
    let draft = article(&app, "Draft", "draft").await;
    let id = app
        .scope(async || {
            let (agent, _) = agent_with_token("agent:moderator", &["moderator"]).await;
            approval_id(&request_publish(agent, &[draft.id], None).await.unwrap())
        })
        .await;
    let later: Timestamp = laravel::now().timestamp() + jiff::SignedDuration::from_hours(2);
    app.travel_to(later);
    let (error, status) = app
        .scope(async || {
            let error = approve_as(human("user:1", &["admin"]), &id).await.unwrap_err();
            (error, status_of(&id).await)
        })
        .await;
    assert_eq!(error.status(), 410, "{error:?}");
    assert_eq!(status, ApprovalStatus::Expired);
}

#[laravel::test(app = common::create)]
async fn only_other_human_approvers_decide(app: Application) {
    let draft = article(&app, "Draft", "draft").await;
    // A request that runs later needs a requester the resolver can re-resolve.
    common::user(&app, "admin@example.com", "admin").await;
    let statuses = app
        .scope(async || {
            let admin = human("user:1", &["admin"]);
            let id = approval_id(&request_publish(admin.clone(), &[draft.id], None).await.unwrap());
            let own = approve_as(admin, &id).await.unwrap_err().status().as_u16();
            let (agent_admin, _) = agent_with_token("agent:root", &["admin"]).await;
            let agent = approve_as(agent_admin, &id).await.unwrap_err().status().as_u16();
            let mut read_only = human("user:2", &["admin"]);
            read_only.access_mode = AccessMode::from_read_only(true);
            let viewer = approve_as(read_only, &id).await.unwrap_err().status().as_u16();
            let editor = approve_as(human("user:3", &["editor"]), &id)
                .await
                .unwrap_err()
                .status()
                .as_u16();

            let rt = runtime().await;
            let ctx = rt.context(human("user:4", &["admin"]), Surface::Web, "t");
            let rejected = approvals::reject(&rt, &ctx, &id, Some("not yet".into())).await.unwrap();
            let again = approve_as(human("user:4", &["admin"]), &id)
                .await
                .unwrap_err()
                .status()
                .as_u16();
            (own, agent, viewer, editor, rejected.status, again)
        })
        .await;
    // An agent, even one holding `admin`, sees only its own requests: another's is `404`.
    assert_eq!(statuses, (403, 404, 403, 404, ApprovalStatus::Rejected, 409));
}

#[laravel::test(app = common::create)]
async fn approvals_are_only_visible_to_requesters_and_approvers(app: Application) {
    let draft = article(&app, "Draft", "draft").await;
    let visible = app
        .scope(async || {
            let (agent, _) = agent_with_token("agent:moderator", &["moderator"]).await;
            let (other_agent, _) = agent_with_token("agent:other", &["moderator"]).await;
            request_publish(agent.clone(), &[draft.id], None).await.unwrap();
            let rt = runtime().await;
            let list = async |actor: Actor| {
                let ctx = rt.context(actor, Surface::Api, "t");
                approvals::list(&rt, &ctx, {
                    let mut approval_filter = approvals::ApprovalFilter::default();
                    approval_filter.limit = 50;
                    approval_filter
                })
                .await
                .unwrap()
                .len()
            };
            (
                list(agent).await,
                list(other_agent).await,
                list(human("user:1", &["admin"])).await,
                list(human("user:9", &["editor"])).await,
            )
        })
        .await;
    assert_eq!(visible, (1, 0, 1, 0));
}

#[laravel::test(app = common::create)]
async fn actions_without_approval_run_in_a_transaction_with_their_audit(app: Application) {
    let draft = article(&app, "Draft", "draft").await;
    let doomed = article(&app, "Doomed", "draft").await;
    let published = article(&app, "Live", "published").await;
    let results = app
        .scope(async || {
            let rt = runtime().await;
            let moderator = rt.context(human("user:7", &["moderator"]), Surface::Api, "t");
            let run = async |ctx: &AdminContext, action: &str, ids: &[i64], input: serde_json::Value| {
                approvals::run_action(&rt, ctx, "articles", action, request(ids, input, None)).await
            };
            let ok = run(&moderator, "touch", &[draft.id], json!({})).await.unwrap();
            let out_of_scope = run(&moderator, "touch", &[draft.id, published.id], json!({}))
                .await
                .unwrap_err();
            let invalid = run(&moderator, "touch", &[draft.id], json!({ "note": 5 }))
                .await
                .unwrap_err();
            let failed = run(&moderator, "touch", &[draft.id], json!({ "note": "fail" }))
                .await
                .unwrap_err();
            let mut viewer = human("user:8", &["admin"]);
            viewer.access_mode = AccessMode::from_read_only(true);
            let read_only = run(&rt.context(viewer, Surface::Api, "t"), "touch", &[draft.id], json!({}))
                .await
                .unwrap_err();
            let outsider = run(
                &rt.context(human("user:9", &["editor"]), Surface::Api, "t"),
                "touch",
                &[draft.id],
                json!({}),
            )
            .await
            .unwrap_err();
            let (agent, _) = agent_with_token("agent:moderator", &["moderator"]).await;
            let agent_purge = run(&rt.context(agent, Surface::Mcp, "t"), "purge", &[doomed.id], json!({}))
                .await
                .unwrap();
            let unknown = run(&moderator, "nope", &[draft.id], json!({})).await.unwrap_err();
            let code = |error: BackroomError| error.status().as_u16();
            (
                ok,
                code(out_of_scope),
                code(invalid),
                code(failed),
                code(read_only),
                code(outsider),
                agent_purge,
                code(unknown),
            )
        })
        .await;
    // An outcome may carry a secret, so it isn't `PartialEq`: compare its stored form.
    match results.0 {
        ActionOutcome::Completed { response } => assert_eq!(
            response.stored(),
            ActionResponse::from(json!({ "touched": 1 })).stored()
        ),
        other => panic!("expected a completed outcome, got {other:?}"),
    }
    assert_eq!(
        (results.1, results.2, results.3, results.4, results.5, results.7),
        (404, 422, 422, 403, 403, 404)
    );
    assert!(
        matches!(results.6, ActionOutcome::Completed { .. }),
        "a destructive action that declares no approval waits for nobody"
    );
    assert_eq!(
        count(&app, "SELECT COUNT(*) FROM articles WHERE status = 'in_review'").await,
        1
    );
    assert_eq!(
        count(&app, "SELECT COUNT(*) FROM articles WHERE status = 'bogus'").await,
        0
    );
    assert_eq!(count(&app, "SELECT COUNT(*) FROM articles").await, 2);
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE event = 'action.executed' AND outcome = 'ok'"
        )
        .await,
        2
    );
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(untagged)]
#[allow(dead_code)]
enum Ambiguous {
    Number(i64),
    Text(String),
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[allow(dead_code)]
struct AmbiguousInput {
    value: Ambiguous,
}

struct AmbiguousAction;

impl Action for AmbiguousAction {
    type Input = AmbiguousInput;

    fn name(&self) -> &'static str {
        "ambiguous"
    }
    fn label(&self) -> &'static str {
        "Ambiguous"
    }
    fn description(&self) -> &'static str {
        "Has an untagged union input."
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::ReadOnly
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin"]
    }
    fn run<'a>(
        &'a self,
        _: &'a AdminContext,
        _: Vec<String>,
        _: AmbiguousInput,
    ) -> BoxFuture<'a, BackroomResult<ActionResponse>> {
        Box::pin(async { Ok(ActionResponse::default()) })
    }
}

struct AmbiguousResource {
    store: ModelStore<common::Article>,
}

impl Resource for AmbiguousResource {
    type Store = ModelStore<common::Article>;

    fn slug(&self) -> &'static str {
        "ambiguous"
    }
    fn label(&self) -> &'static str {
        "Ambiguous"
    }
    fn plural_label(&self) -> &'static str {
        "Ambiguous"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![FieldDef::new("id", FieldType::Integer)]
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn actions(&self) -> Vec<std::sync::Arc<dyn ErasedAction>> {
        vec![erase_action(AmbiguousAction)]
    }
}

#[laravel::test]
async fn untagged_union_inputs_stop_the_application_from_booting() {
    let panel = BackroomPanel::new("bad").resource(AmbiguousResource {
        store: ModelStore::read_only(vec![FieldDef::new("id", FieldType::Integer)]),
    });
    let error = crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel);
        })
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string();
    assert!(
        error.contains("ambiguous") && error.contains("field `value`") && error.contains("untagged"),
        "{error}"
    );
}

#[laravel::test(app = common::create)]
async fn approval_previews_follow_the_viewers_field_permissions(app: Application) {
    let draft = article(&app, "Draft", "draft").await;
    let (agent_view, admin_view, listed) = app
        .scope(async || {
            laravel::db::table("articles")
                .filter(laravel::db::col("id").eq(draft.id))
                .update(laravel::db::Values::new().set("related_id", 42_i64))
                .await
                .unwrap();
            let (agent, _) = agent_with_token("agent:moderator", &["moderator"]).await;
            let id = approval_id(&request_publish(agent.clone(), &[draft.id], None).await.unwrap());
            let rt = runtime().await;
            let agent_ctx = rt.context(agent, Surface::Api, "t");
            let agent_view = approvals::get(&rt, &agent_ctx, &id).await.unwrap();
            let listed = approvals::list(&rt, &agent_ctx, {
                let mut approval_filter = approvals::ApprovalFilter::default();
                approval_filter.limit = 10;
                approval_filter
            })
            .await
            .unwrap();
            let admin_ctx = rt.context(human("user:approver", &["admin"]), Surface::Web, "t");
            let admin_view = approvals::get(&rt, &admin_ctx, &id).await.unwrap();
            (agent_view, admin_view, listed)
        })
        .await;
    let target = |approval: &backroom::Approval| approval.diff_preview.as_ref().unwrap()["targets"][0].clone();
    assert!(
        target(&agent_view).get("related_id").is_none(),
        "{:?}",
        target(&agent_view)
    );
    assert!(target(&listed[0]).get("related_id").is_none());
    assert_eq!(target(&agent_view)["title"], "Draft");
    assert_eq!(target(&admin_view)["related_id"], 42);
    assert_eq!(target(&admin_view)["internal_notes"], "[REDACTED]");
}

#[laravel::test(app = common::create)]
async fn replays_survive_actions_that_move_targets_out_of_scope(app: Application) {
    let draft = article(&app, "Draft", "draft").await;
    let (id, replay) = app
        .scope(async || {
            let (agent, _) = agent_with_token("agent:moderator", &["moderator"]).await;
            let id = approval_id(&request_publish(agent.clone(), &[draft.id], Some("k1")).await.unwrap());
            approve_as(human("user:approver", &["admin"]), &id).await.unwrap();
            (id, request_publish(agent, &[draft.id], Some("k1")).await)
        })
        .await;
    match replay {
        Ok(ActionOutcome::PendingApproval(receipt)) => {
            assert_eq!(receipt.approval_id, id);
            assert_eq!(receipt.status, "executed");
        }
        other => panic!("expected the executed receipt, got {other:?}"),
    }
}

#[laravel::test(app = common::create)]
async fn failed_approvals_never_persist_internal_error_details(app: Application) {
    let first = article(&app, "One", "draft").await;
    let second = article(&app, "Two", "draft").await;
    let approval = app
        .scope(async || {
            let (agent, _) = agent_with_token("agent:moderator", &["moderator"]).await;
            let rt = runtime().await;
            let ctx = rt.context(agent, Surface::Api, "t");
            let outcome = approvals::run_action(
                &rt,
                &ctx,
                "articles",
                "fail",
                request(&[first.id, second.id], json!({}), None),
            )
            .await
            .unwrap();
            let id = approval_id(&outcome);
            approve_as(human("user:approver", &["admin"]), &id).await.unwrap_err();
            approvals::find(&id).await.unwrap().unwrap()
        })
        .await;
    assert_eq!(approval.status, ApprovalStatus::Failed);
    let persisted = format!("{:?} {:?}", approval.decision_reason, approval.result);
    assert!(!persisted.contains("private detail"), "{persisted}");
    assert_eq!(approval.result.as_ref().unwrap()["error"]["code"], "internal_error");
}

#[laravel::test(app = common::create)]
async fn errors_before_the_action_runs_leave_the_approval_pending(app: Application) {
    let draft = article(&app, "Draft", "draft").await;
    let moderator = common::user(&app, "mod@example.com", "moderator").await;
    let (error, status) = app
        .scope(async || {
            let requester = human(&format!("user:{}", moderator.id), &["moderator"]);
            let id = approval_id(&request_publish(requester, &[draft.id], None).await.unwrap());
            laravel::db::table("users")
                .filter(laravel::db::col("id").eq(moderator.id))
                .update(laravel::db::Values::new().set("role", "flaky"))
                .await
                .unwrap();
            let error = approve_as(human("user:approver", &["admin"]), &id).await.unwrap_err();
            (error, status_of(&id).await)
        })
        .await;
    assert_eq!(error.status(), 500, "{error:?}");
    assert_eq!(status, ApprovalStatus::Pending);
}

#[laravel::test(app = common::create)]
async fn overdue_approvals_cannot_be_rejected(app: Application) {
    let draft = article(&app, "Draft", "draft").await;
    let id = app
        .scope(async || {
            let (agent, _) = agent_with_token("agent:moderator", &["moderator"]).await;
            approval_id(&request_publish(agent, &[draft.id], None).await.unwrap())
        })
        .await;
    app.travel_to(laravel::now().timestamp() + jiff::SignedDuration::from_hours(2));
    let (error, status, empty) = app
        .scope(async || {
            let rt = runtime().await;
            let ctx = rt.context(human("user:approver", &["admin"]), Surface::Web, "t");
            let error = approvals::reject(&rt, &ctx, &id, None).await.unwrap_err();
            let empty = approvals::list(&rt, &ctx, {
                let mut approval_filter = approvals::ApprovalFilter::default();
                approval_filter.limit = 0;
                approval_filter
            })
            .await
            .unwrap()
            .len();
            (error, status_of(&id).await, empty)
        })
        .await;
    assert_eq!(error.status(), 410, "{error:?}");
    assert_eq!(status, ApprovalStatus::Expired);
    assert_eq!(empty, 0);
}

#[laravel::test(app = common::create)]
async fn token_records_never_expose_their_hash_and_keep_their_traits(app: Application) {
    article(&app, "Draft", "draft").await;
    let (debug, hash, round_trip, approvals_equal) = app
        .scope(async || {
            let (agent, token_id) = agent_with_token("agent:moderator", &["moderator"]).await;
            let record = tokens::find(&token_id).await.unwrap().unwrap();
            let stored_hash: String = laravel::db::table(tokens::TABLE)
                .filter(laravel::db::col("id").eq(token_id.as_str()))
                .value("token_hash")
                .await
                .unwrap()
                .unwrap();
            let round_trip: tokens::TokenRecord =
                serde_json::from_value(serde_json::to_value(&record).unwrap()).unwrap();
            let rt = runtime().await;
            let id = {
                let ctx = rt.context(agent, Surface::Api, "t");
                let article = laravel::db::table("articles").value::<i64>("id").await.unwrap();
                match article {
                    Some(article_id) => Some(approval_id(
                        &approvals::run_action(
                            &rt,
                            &ctx,
                            "articles",
                            "publish",
                            request(&[article_id], json!({}), None),
                        )
                        .await
                        .unwrap(),
                    )),
                    None => None,
                }
            };
            let approvals_equal = match id {
                Some(id) => {
                    let approval = approvals::find(&id).await.unwrap().unwrap();
                    approval == approval.clone()
                }
                None => false,
            };
            (
                format!("{record:?}"),
                stored_hash,
                round_trip == record,
                approvals_equal,
            )
        })
        .await;
    assert!(!debug.contains(&hash), "{debug}");
    assert!(round_trip);
    assert!(approvals_equal);
}
