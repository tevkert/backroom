//! Several panels in one application. The registry and mounts, panel-marked resources,
//! per-panel storage (tokens, approvals, runs, audit, notices, quotas), workers and chores of an
//! unregistered panel, per-panel commands and OAuth path issuers, and the boot refusals.
//!
//! The fixture has three panels over one database: `main` (`common::panel()`), `support` (its
//! own Bearer API, MCP and OAuth, and a `ModelResource<Support>` impl), and `portal`
//! (session-only).

use crate::common::{self, User};
use crate::m18b_impersonation::Browser;
use crate::m25_oauth::{API_RESOURCE, CLI_REDIRECT, allow, ask, code_for, pkce};

use backroom::ActorKind;
use backroom::approvals::ApprovalStatus;
use backroom::prelude::*;
use backroom::runs::RunStatus;
use backroom::security::tokens::{self, MintRequest};
use laravel::db::col;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const MAIN_API: &str = "/api/admin/v2";
const SUPPORT_API: &str = "/api/support/v1";
const MAIN_MCP: &str = "/api/admin/mcp";
const SUPPORT_MCP: &str = "/api/support/mcp";

// --- Fixture ------------------------------------------------------------------------------------

/// The models and resources the three panels discover; kept apart from [`loud`], whose marker
/// is malformed on purpose.
pub mod fixture {
    use backroom::prelude::*;
    use laravel::model::model;
    use laravel::time::Timestamp;

    pub const MODULE: &str = module_path!();

    /// The support panel's marker.
    pub struct Support;

    impl backroom::PanelMarker for Support {
        const ID: &'static str = "support";
    }

    /// An article seen as a ticket: one model, two resource definitions.
    #[model(table = "articles")]
    #[derive(Admin)]
    pub struct Ticket {
        pub id: i64,
        pub title: String,
        pub status: String,
        pub internal_notes: Option<String>,
        pub secret_token: Option<String>,
        pub related_id: Option<i64>,
        pub created_at: Timestamp,
        pub updated_at: Timestamp,
    }

    /// The unmarked definition: `main` and `portal` take it.
    #[backroom::resource]
    impl ModelResource for Ticket {
        fn options(options: &mut Options<Self>) {
            options.label("Ticket").plural_label("Tickets");
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }

        fn actions() -> Actions<Self> {
            actions![close_ticket]
        }
    }

    /// `support`'s own definition, with other labels, fields and actions.
    #[backroom::resource]
    impl ModelResource<Support> for Ticket {
        fn options(options: &mut Options<Self>) {
            options.label("Case").plural_label("Cases");
        }

        fn fields(fields: &mut Fields<Self>) {
            fields.remove(Ticket::internal_notes);
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }

        fn actions() -> Actions<Self> {
            actions![escalate]
        }
    }

    /// Closes tickets (`main`'s definition only).
    #[backroom::action(mutating, roles("admin"), queued)]
    async fn close_ticket(tickets: Targets<Ticket>) -> backroom::Result<ActionResponse> {
        let models = tickets.models().await?;
        Ok(ActionResponse::message(format!("{} closed", models.len())))
    }

    /// Escalates tickets (`support`'s definition only).
    #[backroom::action(mutating, roles("admin"), queued)]
    async fn escalate(tickets: Targets<Ticket>, progress: Progress) -> backroom::Result<ActionResponse> {
        let models = tickets.models().await?;
        // The worker reads its run back on `support` (a lookup on `main` would call it lost).
        progress.advance(models.len());
        progress.checkpoint().await?;
        Ok(ActionResponse::message(format!("{} escalated", models.len())))
    }
}

/// A resolver as `main`'s: a session user's roles, or a test token's.
fn with_resolver(panel: BackroomPanel) -> BackroomPanel {
    panel.actor_resolver(|user_id: Value| async move {
        let Some(id) = user_id.as_i64() else {
            return common::token_user(user_id).await;
        };
        Ok(User::find(id).await?.map(|user| common::user_roles(&user)))
    })
}

fn main_panel() -> BackroomPanel {
    common::panel().oauth(|o| o).discover(fixture::MODULE)
}

fn support_panel() -> BackroomPanel {
    with_resolver(
        BackroomPanel::new("Support desk")
            .id("support")
            .web_path("/support")
            .api(SUPPORT_API)
            .mcp(SUPPORT_MCP)
            .admin_roles(["admin"])
            .oauth(|o| o)
            .resource(common::ArticleResource::new())
            .discover(fixture::MODULE),
    )
}

fn portal_panel() -> BackroomPanel {
    with_resolver(
        BackroomPanel::new("Portal")
            .id("portal")
            .web_path("/portal")
            .admin_roles(["admin"])
            .discover(fixture::MODULE),
    )
}

fn app() -> Application {
    common::configure_panels(vec![main_panel(), support_panel(), portal_panel()]).create()
}

/// A Bearer token on `panel` for a person with `roles` (a `users` row too).
async fn token_on(app: &Application, panel: &'static str, actor_id: &str, roles: &[&str]) -> String {
    common::ensure_token_user(app, actor_id, ActorKind::Human, roles).await;
    let request = MintRequest::new(format!("{actor_id} on {panel}"), ActorKind::Human)
        .actor_id(actor_id)
        .roles(roles.iter().copied());
    app.scope(async move || tokens::mint_trusted_on(panel, "test", request).await)
        .await
        .expect("token minted")
        .secret
        .expose()
        .to_owned()
}

fn slugs(schema: &Value) -> Vec<String> {
    let mut slugs: Vec<String> = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .map(|resource| resource["slug"].as_str().expect("a slug").to_owned())
        .collect();
    slugs.sort();
    slugs
}

fn resource<'a>(schema: &'a Value, slug: &str) -> &'a Value {
    schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == slug)
        .unwrap_or_else(|| panic!("no {slug} in {schema}"))
}

async fn rows(app: &Application, sql: String) -> i64 {
    common::count_sql(app, sql).await
}

async fn mcp_tools(app: &Application, path: &str, raw: &str) -> TestResponse {
    app.post(path)
        .token(raw)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }))
        .header("accept", "application/json, text/event-stream")
        .await
}

// --- Routes and schemas -------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn each_panel_serves_its_own_resources(app: Application) {
    let main = token_on(&app, "main", "user:1", &["admin"]).await;
    let support = token_on(&app, "support", "user:2", &["admin"]).await;

    let schema = app.get(format!("{MAIN_API}/schema")).token(&main).await;
    assert_eq!(schema.status(), 200, "{}", schema.text());
    let schema = schema.json();
    assert_eq!(schema["panel"]["id"], "main");
    assert!(slugs(&schema).contains(&"tickets".to_owned()), "{schema}");
    assert_eq!(resource(&schema, "tickets")["label"], "Ticket");

    let schema = app.get(format!("{SUPPORT_API}/schema")).token(&support).await;
    assert_eq!(schema.status(), 200, "{}", schema.text());
    let schema = schema.json();
    assert_eq!(schema["panel"]["id"], "support");
    assert_eq!(schema["panel"]["brand"], "Support desk");
    assert_eq!(slugs(&schema), ["articles", "tickets"]);
    let tickets = resource(&schema, "tickets");
    assert_eq!(tickets["label"], "Case");
    assert!(!tickets.to_string().contains("internal_notes"), "{tickets}");
    assert!(tickets.to_string().contains("escalate"), "{tickets}");
    assert!(!tickets.to_string().contains("close_ticket"), "{tickets}");

    // The portal is session-only and takes the unmarked definition.
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let schema = app.get("/portal/api/v2/schema").acting_as(&ada).await;
    assert_eq!(schema.status(), 200, "{}", schema.text());
    let schema = schema.json();
    assert_eq!(schema["panel"]["id"], "portal");
    assert_eq!(slugs(&schema), ["tickets"]);
    assert_eq!(resource(&schema, "tickets")["label"], "Ticket");
}

#[laravel::test(app = app)]
async fn each_shell_bootstraps_its_own_panel(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    for (path, id, api, brand) in [
        ("/admin", "main", "/admin/api/v2", "Test Ops"),
        ("/support", "support", "/support/api/v2", "Support desk"),
        ("/portal", "portal", "/portal/api/v2", "Portal"),
    ] {
        let shell = app.get(path).acting_as(&ada).await;
        assert_eq!(shell.status(), 200, "{path}: {}", shell.text());
        let text = shell.text();
        for needle in [
            format!("\"panel\":\"{id}\""),
            format!("\"apiBase\":\"{api}\""),
            format!("\"brand\":\"{brand}\""),
        ] {
            assert!(text.contains(&needle), "{path}: {needle} in {text}");
        }
    }
}

#[laravel::test(app = app)]
async fn the_portal_has_no_bearer_routes(app: Application) {
    let raw = token_on(&app, "main", "user:1", &["admin"]).await;
    for path in [
        "/api/portal/v1/schema",
        "/.well-known/oauth-authorization-server/portal",
        "/.well-known/oauth-protected-resource/api/portal/v1",
    ] {
        let reply = app.get(path).token(&raw).await;
        assert_eq!(reply.status(), 404, "{path}: {}", reply.text());
    }
    assert_eq!(mcp_tools(&app, "/api/portal/mcp", &raw).await.status(), 404);
}

// --- Tokens -------------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_token_works_only_on_its_own_panel(app: Application) {
    let main = token_on(&app, "main", "user:1", &["admin"]).await;
    let support = token_on(&app, "support", "user:2", &["admin"]).await;

    for (path, raw, status) in [
        (format!("{MAIN_API}/schema"), &main, 200),
        (format!("{SUPPORT_API}/schema"), &main, 401),
        (format!("{SUPPORT_API}/schema"), &support, 200),
        (format!("{MAIN_API}/schema"), &support, 401),
    ] {
        let reply = app.get(&path).token(raw).await;
        assert_eq!(reply.status(), status, "{path}: {}", reply.text());
    }
    let (main_agent, support_agent) = (
        common::agent_of(&app, &main).await,
        common::agent_of(&app, &support).await,
    );
    for (path, raw, status) in [
        (MAIN_MCP, &main_agent, 200),
        (SUPPORT_MCP, &main_agent, 401),
        (SUPPORT_MCP, &support_agent, 200),
        (MAIN_MCP, &support_agent, 401),
    ] {
        let reply = mcp_tools(&app, path, raw).await;
        assert_eq!(reply.status(), status, "{path}: {}", reply.text());
    }
    // Each challenge points at its own resource's metadata.
    let refused = app.get(format!("{SUPPORT_API}/schema")).token(&main).await;
    assert!(
        refused
            .header("www-authenticate")
            .is_some_and(|value| value.contains("/.well-known/oauth-protected-resource/api/support/v1")),
        "{:?}",
        refused.header("www-authenticate")
    );
}

#[laravel::test(app = app)]
async fn a_tokens_twins_find_and_revoke_only_on_their_panel(app: Application) {
    let raw = token_on(&app, "support", "user:2", &["admin"]).await;
    let outcome = app
        .scope(async move || {
            let id: String = laravel::db::table("backroom_tokens")
                .filter(col("panel").eq("support"))
                .value("id")
                .await?
                .expect("a token");
            let on_main = tokens::find(&id).await?.is_some();
            let on_support = tokens::find_on("support", &id).await?.is_some();
            let revoked_on_main = tokens::revoke_trusted_on("main", &id).await.is_err();
            Ok::<_, BackroomError>((on_main, on_support, revoked_on_main))
        })
        .await
        .expect("lookups");
    assert_eq!(outcome, (false, true, true));
    let still = app.get(format!("{SUPPORT_API}/schema")).token(&raw).await;
    assert_eq!(still.status(), 200, "{}", still.text());
}

// --- Approvals, audit, notices ------------------------------------------------------------------

/// Asks `api` to publish `article` as `raw`, with idempotency key `key`.
async fn request_publish(app: &Application, api: &str, raw: &str, article: i64, key: &str) -> String {
    let receipt = app
        .post(format!("{api}/resources/articles/actions/publish"))
        .token(raw)
        .json(json!({ "target_ids": [article.to_string()], "input": {}, "idempotency_key": key }))
        .await;
    assert_eq!(receipt.status(), 202, "{}", receipt.text());
    receipt.json()["approval_id"].as_str().expect("an approval").to_owned()
}

#[laravel::test(app = app)]
async fn approvals_live_on_their_own_panel(app: Application) {
    let article = common::article(&app, "Draft", "draft").await;
    let main_mod = token_on(&app, "main", "user:11", &["moderator"]).await;
    let support_mod = token_on(&app, "support", "user:11", &["moderator"]).await;
    let main_admin = token_on(&app, "main", "user:12", &["admin"]).await;
    let support_admin = token_on(&app, "support", "user:12", &["admin"]).await;

    // The same person, action and key on two panels: two requests, two ledger entries.
    let on_main = request_publish(&app, MAIN_API, &main_mod, article.id, "same-key").await;
    let on_support = request_publish(&app, SUPPORT_API, &support_mod, article.id, "same-key").await;
    assert_ne!(on_main, on_support);
    // A replay on each panel finds its own.
    assert_eq!(
        request_publish(&app, MAIN_API, &main_mod, article.id, "same-key").await,
        on_main
    );
    assert_eq!(
        request_publish(&app, SUPPORT_API, &support_mod, article.id, "same-key").await,
        on_support
    );
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_approvals WHERE panel = 'support'".into()
        )
        .await,
        1
    );

    // Each panel sees only its own.
    for (api, raw, own, other) in [
        (MAIN_API, &main_admin, &on_main, &on_support),
        (SUPPORT_API, &support_admin, &on_support, &on_main),
    ] {
        let list = app.get(format!("{api}/approvals")).token(raw).await;
        assert_eq!(list.status(), 200, "{}", list.text());
        let ids: Vec<String> = list.json()["data"]
            .as_array()
            .expect("approvals")
            .iter()
            .filter_map(|row| row["id"].as_str().map(str::to_owned))
            .collect();
        assert_eq!(ids, std::slice::from_ref(own), "{api}");
        let path = format!("{api}/approvals/{other}");
        assert_eq!(app.get(&path).token(raw).await.status(), 404, "{path}");
        let foreign = app
            .post(format!("{api}/approvals/{other}/approve"))
            .token(raw)
            .json(json!({}))
            .await;
        assert_eq!(foreign.status(), 404, "{}", foreign.text());
    }
    // Nor does its requester take it back from the other one.
    let foreign = app
        .post(format!("{MAIN_API}/approvals/{on_support}/withdraw"))
        .token(&main_mod)
        .json(json!({}))
        .await;
    assert_eq!(foreign.status(), 404, "{}", foreign.text());

    // Approving on `support` runs there.
    let approved = app
        .post(format!("{SUPPORT_API}/approvals/{on_support}/approve"))
        .token(&support_admin)
        .json(json!({}))
        .await;
    assert_eq!(approved.status(), 200, "{}", approved.text());
    let id = on_support.clone();
    let stored = app
        .scope(async move || backroom::approvals::find_on("support", &id).await)
        .await
        .expect("read")
        .expect("approval");
    assert_eq!(stored.status, ApprovalStatus::Executed);
    let id = on_main.clone();
    let untouched = app
        .scope(async move || backroom::approvals::find(&id).await)
        .await
        .expect("read")
        .expect("approval");
    assert_eq!(untouched.status, ApprovalStatus::Pending);

    // The audit trail of each request stays on its panel.
    for panel in ["main", "support"] {
        assert!(
            rows(
                &app,
                format!("SELECT COUNT(*) FROM backroom_audit_logs WHERE panel = '{panel}'")
            )
            .await
                > 0,
            "{panel}"
        );
    }
    let ada = common::user(&app, "ada@example.com", "admin").await;
    for (path, own) in [
        ("/admin/api/v2/audit", &on_main),
        ("/support/api/v2/audit", &on_support),
    ] {
        let audit = app.get(path).acting_as(&ada).await;
        assert_eq!(audit.status(), 200, "{path}: {}", audit.text());
        let text = audit.text();
        assert!(text.contains(own.as_str()), "{path}: {text}");
        let other = if own == &on_main { &on_support } else { &on_main };
        assert!(!text.contains(other.as_str()), "{path}: {text}");
    }
}

#[laravel::test(app = app)]
async fn notices_stay_on_their_panel(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    app.scope(async || {
        backroom::Notice::new("For support")
            .panel("support")
            .to_roles(["admin"])
            .send()
            .await?;
        backroom::Notice::new("For main").to_roles(["admin"]).send().await
    })
    .await
    .expect("sent");

    for (web, own, other) in [
        ("/admin", "For main", "For support"),
        ("/support", "For support", "For main"),
    ] {
        let list = app.get(format!("{web}/api/v2/notifications")).acting_as(&ada).await;
        assert_eq!(list.status(), 200, "{web}: {}", list.text());
        let text = list.text();
        assert!(text.contains(own), "{web}: {text}");
        assert!(!text.contains(other), "{web}: {text}");
        let inbox = app.get(format!("{web}/api/v2/inbox")).acting_as(&ada).await;
        assert_eq!(inbox.status(), 200, "{web}: {}", inbox.text());
    }
    let portal = app.get("/portal/api/v2/notifications").acting_as(&ada).await;
    assert_eq!(portal.status(), 200, "{}", portal.text());
    assert!(!portal.text().contains("For "), "{}", portal.text());

    // Read-all on `main` leaves `support`'s unread.
    let read = app
        .post("/admin/api/v2/notifications/read-all")
        .acting_as(&ada)
        .header("sec-fetch-site", "same-origin")
        .json(json!({}))
        .await;
    assert!(read.status().is_success(), "{}", read.text());
    for (web, unread) in [("/admin", 0), ("/support", 1)] {
        let inbox = app.get(format!("{web}/api/v2/inbox")).acting_as(&ada).await.json();
        assert_eq!(inbox["notifications_unread"], unread, "{web}: {inbox}");
    }
}

#[laravel::test(app = app)]
async fn one_request_on_two_panels_notifies_both(app: Application) {
    let article = common::article(&app, "Draft", "draft").await;
    let main_mod = token_on(&app, "main", "user:11", &["moderator"]).await;
    let support_mod = token_on(&app, "support", "user:11", &["moderator"]).await;
    request_publish(&app, MAIN_API, &main_mod, article.id, "k1").await;
    request_publish(&app, SUPPORT_API, &support_mod, article.id, "k2").await;
    for panel in ["main", "support"] {
        assert_eq!(
            rows(
                &app,
                format!("SELECT COUNT(*) FROM backroom_notifications WHERE panel = '{panel}'")
            )
            .await,
            1,
            "{panel}"
        );
    }
}

// --- Runs and workers ---------------------------------------------------------------------------

async fn queue_on(app: &Application, api: &str, raw: &str, action: &str, ticket: i64) -> TestResponse {
    app.post(format!("{api}/resources/tickets/actions/{action}"))
        .token(raw)
        .json(json!({ "target_ids": [ticket.to_string()], "input": {} }))
        .await
}

#[laravel::test(app = app)]
async fn a_queued_run_uses_its_own_panels_definition(app: Application) {
    let ticket = common::article(&app, "Ticket", "draft").await;
    let main = token_on(&app, "main", "user:1", &["admin"]).await;
    let support = token_on(&app, "support", "user:2", &["admin"]).await;

    // Each panel has only its own action.
    assert_eq!(
        queue_on(&app, MAIN_API, &main, "escalate", ticket.id).await.status(),
        404
    );
    assert_eq!(
        queue_on(&app, SUPPORT_API, &support, "close_ticket", ticket.id)
            .await
            .status(),
        404
    );

    let queued = queue_on(&app, SUPPORT_API, &support, "escalate", ticket.id).await;
    assert_eq!(queued.status(), 202, "{}", queued.text());
    let run_id = queued.json()["run_id"].as_str().expect("a run").to_owned();
    let run = app.get(format!("{SUPPORT_API}/runs/{run_id}")).token(&support).await;
    assert_eq!(run.status(), 200, "{}", run.text());
    assert_eq!(run.json()["data"]["status"], "succeeded", "{}", run.text());
    assert!(run.text().contains("1 escalated"), "{}", run.text());
    // Not visible on `main`.
    assert_eq!(
        app.get(format!("{MAIN_API}/runs/{run_id}")).token(&main).await.status(),
        404
    );
    let id = run_id.clone();
    let found = app
        .scope(async move || {
            Ok::<_, BackroomError>((
                backroom::runs::find(&id).await?.is_some(),
                backroom::runs::find_on("support", &id).await?.is_some(),
            ))
        })
        .await
        .expect("finds");
    assert_eq!(found, (false, true));
}

#[laravel::test(app = app)]
async fn a_run_of_an_unregistered_panel_ends_panel_unavailable(app: Application) {
    let ticket = common::article(&app, "Ticket", "draft").await;
    let support = token_on(&app, "support", "user:2", &["admin"]).await;
    let queue = app.scope(async || laravel::queue::fake()).await;
    let queued = queue_on(&app, SUPPORT_API, &support, "escalate", ticket.id).await;
    assert_eq!(queued.status(), 202, "{}", queued.text());
    let run_id = queued.json()["run_id"].as_str().expect("a run").to_owned();
    assert_eq!(queue.pushed::<backroom::runs::RunJob>().len(), 1);

    // The panel goes away: its rows name a panel no longer registered, and the push was lost.
    let id = run_id.clone();
    app.scope(async move || {
        let old = laravel::now()
            .timestamp()
            .checked_sub(laravel::time::SignedDuration::from_secs(600))?;
        laravel::db::table("backroom_runs")
            .filter(col("id").eq(id))
            .update(laravel::db::values! { panel: "gone", dispatched_at: old })
            .await?;
        laravel::db::table("backroom_quotas")
            .filter(col("panel").eq("support"))
            .update(laravel::db::values! { panel: "gone" })
            .await
    })
    .await
    .expect("moved");
    let quota = "SELECT COALESCE(SUM(count), 0) FROM backroom_quotas WHERE name = 'runs' AND panel = 'gone'";
    assert_eq!(rows(&app, quota.into()).await, 1);
    let audits = rows(&app, "SELECT COUNT(*) FROM backroom_audit_logs".into()).await;

    let done = app
        .scope(async || backroom::runs::reconcile().await)
        .await
        .expect("reconciled");
    assert_eq!(done.redispatched, 0, "{done:?}");
    assert_eq!(queue.pushed::<backroom::runs::RunJob>().len(), 1, "never redispatched");
    let id = run_id.clone();
    let run = app
        .scope(async move || backroom::runs::find_on("gone", &id).await)
        .await
        .expect("read")
        .expect("the run");
    assert_eq!(run.status, RunStatus::Failed);
    assert!(
        run.error_json
            .as_deref()
            .is_some_and(|text| text.contains("panel_unavailable")),
        "{:?}",
        run.error_json
    );
    assert_eq!(rows(&app, quota.into()).await, 0, "the run slot is released");
    assert_eq!(
        rows(&app, "SELECT COUNT(*) FROM backroom_audit_logs".into()).await,
        audits,
        "no audit row"
    );

    // A delivery that still arrives runs nothing.
    drop(queue);
    let id = run_id.clone();
    app.scope(async move || backroom::runs::execute(&id).await)
        .await
        .expect("executed");
    assert_eq!(
        app.scope(async move || backroom::runs::find_on("gone", &run_id).await)
            .await
            .expect("read")
            .expect("the run")
            .status,
        RunStatus::Failed
    );
}

#[laravel::test(app = app)]
async fn an_approval_of_an_unregistered_panel_expires_without_a_runtime(app: Application) {
    let article = common::article(&app, "Draft", "draft").await;
    let support_mod = token_on(&app, "support", "user:11", &["moderator"]).await;
    let id = request_publish(&app, SUPPORT_API, &support_mod, article.id, "gone").await;
    let audits = rows(&app, "SELECT COUNT(*) FROM backroom_audit_logs".into()).await;
    let notices = rows(&app, "SELECT COUNT(*) FROM backroom_notifications".into()).await;
    let moved = id.clone();
    app.scope(async move || {
        let past = laravel::now()
            .timestamp()
            .checked_sub(laravel::time::SignedDuration::from_secs(60))?;
        laravel::db::table("backroom_approvals")
            .filter(col("id").eq(moved))
            .update(laravel::db::values! { panel: "gone", expires_at: past })
            .await
    })
    .await
    .expect("moved");
    let expired = app
        .scope(async || backroom::approvals::expire_overdue().await)
        .await
        .expect("expired");
    assert_eq!(expired, 1);
    let stored = app
        .scope(async move || backroom::approvals::find_on("gone", &id).await)
        .await
        .expect("read")
        .expect("approval");
    assert_eq!(stored.status, ApprovalStatus::Expired);
    assert_eq!(
        rows(&app, "SELECT COUNT(*) FROM backroom_audit_logs".into()).await,
        audits
    );
    assert_eq!(
        rows(&app, "SELECT COUNT(*) FROM backroom_notifications".into()).await,
        notices
    );
}

#[laravel::test(app = app)]
async fn expiring_a_support_approval_audits_on_support(app: Application) {
    let article = common::article(&app, "Draft", "draft").await;
    let support_mod = token_on(&app, "support", "user:11", &["moderator"]).await;
    let id = request_publish(&app, SUPPORT_API, &support_mod, article.id, "late").await;
    let moved = id.clone();
    app.scope(async move || {
        let past = laravel::now()
            .timestamp()
            .checked_sub(laravel::time::SignedDuration::from_secs(60))?;
        laravel::db::table("backroom_approvals")
            .filter(col("id").eq(moved))
            .update(laravel::db::values! { expires_at: past })
            .await
    })
    .await
    .expect("aged");
    let expired = app
        .scope(async || backroom::approvals::expire_overdue().await)
        .await
        .expect("expired");
    assert_eq!(expired, 1);
    assert_eq!(
        rows(
            &app,
            format!(
                "SELECT COUNT(*) FROM backroom_audit_logs WHERE panel = 'support' AND event = 'approval.expired' \
                 AND record_id = '{id}'"
            )
        )
        .await,
        1
    );
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE panel = 'main' AND event = 'approval.expired'".into()
        )
        .await,
        0
    );
}

// --- Isolation of each panel's rows ------------------------------------------------------------

/// The ids of `table`'s rows on `panel`.
async fn ids_on(app: &Application, table: &'static str, panel: &'static str) -> Vec<String> {
    app.scope(async move || {
        laravel::db::table(table)
            .filter(col("panel").eq(panel))
            .pluck::<String>("id")
            .await
    })
    .await
    .expect("ids")
}

#[laravel::test(app = app)]
async fn tokens_are_listed_and_revoked_on_their_own_panel(app: Application) {
    token_on(&app, "main", "user:21", &["editor"]).await;
    token_on(&app, "support", "user:22", &["editor"]).await;
    let main_admin = token_on(&app, "main", "user:1", &["admin"]).await;
    let support_admin = token_on(&app, "support", "user:2", &["admin"]).await;
    let (main_ids, support_ids) = (
        ids_on(&app, "backroom_tokens", "main").await,
        ids_on(&app, "backroom_tokens", "support").await,
    );
    for (api, raw, own, other) in [
        (MAIN_API, &main_admin, &main_ids, &support_ids),
        (SUPPORT_API, &support_admin, &support_ids, &main_ids),
    ] {
        let list = app.get(format!("{api}/tokens")).token(raw).await;
        assert_eq!(list.status(), 200, "{api}: {}", list.text());
        let mut listed: Vec<String> = list.json()["data"]
            .as_array()
            .expect("tokens")
            .iter()
            .filter_map(|token| token["id"].as_str().map(str::to_owned))
            .collect();
        listed.sort();
        let mut expected = own.clone();
        expected.sort();
        assert_eq!(listed, expected, "{api}");
        for id in other {
            let path = format!("{api}/tokens/{id}");
            let refused = app.delete(&path).token(raw).await;
            assert_eq!(refused.status(), 404, "{path}: {}", refused.text());
        }
    }
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_tokens WHERE revoked_at IS NOT NULL".into()
        )
        .await,
        0
    );
    // Revoking on its own panel works.
    let id = &support_ids[0];
    let revoked = app
        .delete(format!("{SUPPORT_API}/tokens/{id}"))
        .token(&support_admin)
        .await;
    assert!(revoked.status().is_success(), "{}", revoked.text());
}

/// The inbox counts, the governance summary and `has_oauth_tokens` read their own panel's rows.
#[laravel::test(app = app)]
async fn counts_and_summaries_read_their_own_panel(app: Application) {
    let article = common::article(&app, "Draft", "draft").await;
    let ticket = common::article(&app, "Ticket", "draft").await;
    let support_mod = token_on(&app, "support", "user:11", &["moderator"]).await;
    request_publish(&app, SUPPORT_API, &support_mod, article.id, "waiting").await;
    let main_admin = token_on(&app, "main", "user:5", &["admin"]).await;
    let support_admin = token_on(&app, "support", "user:5", &["admin"]).await;
    let queue = app.scope(async || laravel::queue::fake()).await;
    let queued = queue_on(&app, SUPPORT_API, &support_admin, "escalate", ticket.id).await;
    assert_eq!(queued.status(), 202, "{}", queued.text());
    drop(queue);

    for (api, raw, waiting, active) in [(MAIN_API, &main_admin, 0, 0), (SUPPORT_API, &support_admin, 1, 1)] {
        let inbox = app.get(format!("{api}/inbox")).token(raw).await;
        assert_eq!(inbox.status(), 200, "{api}: {}", inbox.text());
        let inbox = inbox.json();
        assert_eq!(inbox["approvals_waiting"], waiting, "{api}: {inbox}");
        assert_eq!(inbox["runs_active"], active, "{api}: {inbox}");
        let governance = app.get(format!("{api}/governance")).token(raw).await;
        assert_eq!(governance.status(), 200, "{api}: {}", governance.text());
        let governance = governance.json();
        assert_eq!(governance["data"]["waiting"]["count"], waiting, "{api}: {governance}");
    }

    // An app connection on `support` is `support`'s alone.
    app.scope(async || {
        let request = MintRequest::new("connected app", ActorKind::Agent)
            .actor_id("agent:app")
            .roles(["member"]);
        let minted = tokens::mint_trusted_on("support", "test", request).await?;
        laravel::db::table("backroom_tokens")
            .filter(col("id").eq(minted.token.id.clone()))
            .update(laravel::db::values! { oauth_client_id: "backroom-cli", on_behalf_of: "user:5" })
            .await
    })
    .await
    .expect("connected");
    for (api, raw, connected) in [(MAIN_API, &main_admin, false), (SUPPORT_API, &support_admin, true)] {
        let schema = app.get(format!("{api}/schema")).token(raw).await.json();
        assert_eq!(schema["actor"]["has_oauth_tokens"], connected, "{api}");
    }
}

#[laravel::test(app = app)]
async fn a_notice_is_read_only_on_its_own_panel(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    app.scope(async || {
        backroom::Notice::new("For support")
            .panel("support")
            .to_roles(["admin"])
            .send()
            .await
    })
    .await
    .expect("sent");
    let id = ids_on(&app, "backroom_notifications", "support").await.remove(0);
    let foreign = app
        .post(format!("/admin/api/v2/notifications/{id}/read"))
        .acting_as(&ada)
        .header("sec-fetch-site", "same-origin")
        .json(json!({}))
        .await;
    assert_eq!(foreign.status(), 404, "{}", foreign.text());
    let own = app
        .post(format!("/support/api/v2/notifications/{id}/read"))
        .acting_as(&ada)
        .header("sec-fetch-site", "same-origin")
        .json(json!({}))
        .await;
    assert!(own.status().is_success(), "{}", own.text());
}

/// The same actor's run quota counts per panel.
#[laravel::test(app = app)]
async fn run_quotas_are_counted_per_panel(app: Application) {
    let ticket = common::article(&app, "Ticket", "draft").await;
    let main = token_on(&app, "main", "user:5", &["admin"]).await;
    let support = token_on(&app, "support", "user:5", &["admin"]).await;
    let queue = app.scope(async || laravel::queue::fake()).await;
    for (api, raw, action) in [
        (MAIN_API, &main, "close_ticket"),
        (SUPPORT_API, &support, "escalate"),
        (SUPPORT_API, &support, "escalate"),
    ] {
        let queued = queue_on(&app, api, raw, action, ticket.id).await;
        assert_eq!(queued.status(), 202, "{}", queued.text());
    }
    drop(queue);
    for (panel, count) in [("main", 1), ("support", 2)] {
        assert_eq!(
            rows(
                &app,
                format!(
                    "SELECT COALESCE(SUM(count), 0) FROM backroom_quotas WHERE panel = '{panel}' \
                     AND actor_id = 'user:5' AND name = 'runs'"
                )
            )
            .await,
            count,
            "{panel}"
        );
    }
}

/// A `support` run is cancelled only on `support`, queued or running.
#[laravel::test(app = app)]
async fn a_support_run_is_cancelled_on_support(app: Application) {
    let ticket = common::article(&app, "Ticket", "draft").await;
    let main = token_on(&app, "main", "user:5", &["admin"]).await;
    let support = token_on(&app, "support", "user:5", &["admin"]).await;
    let queue = app.scope(async || laravel::queue::fake()).await;
    let mut ids = Vec::new();
    for _ in 0..2 {
        let queued = queue_on(&app, SUPPORT_API, &support, "escalate", ticket.id).await;
        assert_eq!(queued.status(), 202, "{}", queued.text());
        ids.push(queued.json()["run_id"].as_str().expect("a run").to_owned());
    }
    drop(queue);
    // The second one is running.
    let running = ids[1].clone();
    app.scope(async move || {
        laravel::db::table("backroom_runs")
            .filter(col("id").eq(running))
            .update(laravel::db::values! { status: "running", attempt: 1_i64, started_at: laravel::now().timestamp(), heartbeat_at: laravel::now().timestamp() })
            .await
    })
    .await
    .expect("running");
    for id in &ids {
        let path = format!("{MAIN_API}/runs/{id}/cancel");
        assert_eq!(app.post(&path).token(&main).await.status(), 404, "{path}");
    }
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_runs WHERE cancel_requested_at IS NOT NULL".into()
        )
        .await,
        0
    );
    for id in &ids {
        let path = format!("{SUPPORT_API}/runs/{id}/cancel");
        let cancelled = app.post(&path).token(&support).await;
        assert!(cancelled.status().is_success(), "{path}: {}", cancelled.text());
    }
    let queued = &ids[0];
    assert_eq!(
        rows(
            &app,
            format!("SELECT COUNT(*) FROM backroom_runs WHERE id = '{queued}' AND status = 'cancelled'")
        )
        .await,
        1
    );
    let running = &ids[1];
    assert_eq!(
        rows(
            &app,
            format!(
                "SELECT COUNT(*) FROM backroom_runs WHERE id = '{running}' AND status = 'running' \
                 AND cancel_requested_at IS NOT NULL"
            )
        )
        .await,
        1
    );
}

/// A `support` run whose worker was lost ends there: audited and notified on `support`.
#[laravel::test(app = app)]
async fn a_lost_support_run_ends_on_support(app: Application) {
    let ticket = common::article(&app, "Ticket", "draft").await;
    let support = token_on(&app, "support", "user:5", &["admin"]).await;
    let queue = app.scope(async || laravel::queue::fake()).await;
    let queued = queue_on(&app, SUPPORT_API, &support, "escalate", ticket.id).await;
    assert_eq!(queued.status(), 202, "{}", queued.text());
    let run_id = queued.json()["run_id"].as_str().expect("a run").to_owned();
    drop(queue);
    let id = run_id.clone();
    app.scope(async move || {
        let old = laravel::now()
            .timestamp()
            .checked_sub(laravel::time::SignedDuration::from_secs(600))?;
        laravel::db::table("backroom_runs")
            .filter(col("id").eq(id))
            .update(laravel::db::values! { status: "running", attempt: 1_i64, started_at: old, heartbeat_at: old })
            .await
    })
    .await
    .expect("lost");
    let done = app
        .scope(async || backroom::runs::reconcile().await)
        .await
        .expect("reconciled");
    assert_eq!(done.worker_lost, 1, "{done:?}");
    for (panel, count) in [("support", 1), ("main", 0)] {
        assert_eq!(
            rows(
                &app,
                format!(
                    "SELECT COUNT(*) FROM backroom_audit_logs WHERE panel = '{panel}' \
                     AND event = 'action.executed' AND record_id = '{run_id}'"
                )
            )
            .await,
            count,
            "audit on {panel}"
        );
        assert_eq!(
            rows(
                &app,
                format!("SELECT COUNT(*) FROM backroom_notifications WHERE panel = '{panel}' AND run_id = '{run_id}'")
            )
            .await,
            count,
            "notice on {panel}"
        );
    }
}

// --- Registry and helpers -----------------------------------------------------------------------

#[laravel::test(app = app)]
async fn the_registry_names_every_panel(app: Application) {
    let outcome = app
        .scope(async || {
            let default = backroom::panel().await?;
            let support = backroom::panel_named("support").await?;
            let missing = backroom::panel_named("nowhere")
                .await
                .err()
                .map(|error| error.status().as_u16());
            Ok::<_, BackroomError>((
                default.id().to_owned(),
                support.id().to_owned(),
                support.api_path(),
                support.mcp_path(),
                support.issuer(),
                missing,
            ))
        })
        .await
        .expect("registry");
    assert_eq!(outcome.0, "main");
    assert_eq!(outcome.1, "support");
    assert_eq!(outcome.2.as_deref(), Some(SUPPORT_API));
    assert_eq!(outcome.3.as_deref(), Some(SUPPORT_MCP));
    assert_eq!(outcome.4.as_deref(), Some("http://localhost/support"));
    assert_eq!(outcome.5, Some(404));
}

/// No site resolves a panel from the container.
#[test]
fn the_crate_never_resolves_a_panel_from_the_container() {
    fn visit(dir: &std::path::Path, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).expect("a source directory") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                visit(&path, found);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let text = std::fs::read_to_string(&path).expect("a source file");
                for needle in [
                    "Inject<PanelRuntime>",
                    "resolve::<PanelRuntime>",
                    "Inject<crate::PanelRuntime>",
                    "resolve::<crate::PanelRuntime>",
                ] {
                    if text.contains(needle) {
                        found.push(format!("{}: {needle}", path.display()));
                    }
                }
            }
        }
    }
    let mut found = Vec::new();
    visit(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut found,
    );
    assert!(found.is_empty(), "{found:#?}");
}

// --- Commands -----------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn commands_take_a_panel(app: Application) {
    common::ensure_token_user(&app, "user:5", ActorKind::Human, &["admin"]).await;
    let minted = app
        .command("backroom:token user:5 --kind human --role admin --panel support --expires-in-days 7")
        .await;
    minted.assert_successful();
    let raw = minted
        .output()
        .split_whitespace()
        .find(|word| word.starts_with("bkrm_"))
        .expect("a token")
        .to_owned();
    assert_eq!(app.get(format!("{SUPPORT_API}/schema")).token(&raw).await.status(), 200);
    assert_eq!(app.get(format!("{MAIN_API}/schema")).token(&raw).await.status(), 401);

    let id: String = app
        .scope(async || {
            laravel::db::table("backroom_tokens")
                .filter(col("panel").eq("support"))
                .value("id")
                .await
        })
        .await
        .expect("query")
        .expect("a token");
    // `main` treats another panel's token as not found.
    app.command(&format!("backroom:token-revoke {id}"))
        .await
        .assert_failed();
    assert_eq!(app.get(format!("{SUPPORT_API}/schema")).token(&raw).await.status(), 200);
    app.command(&format!("backroom:token-revoke {id} --panel support"))
        .await
        .assert_successful();
    assert_eq!(app.get(format!("{SUPPORT_API}/schema")).token(&raw).await.status(), 401);

    let unknown = app
        .command("backroom:token user:5 --kind human --role admin --panel nowhere")
        .await;
    unknown.assert_failed();
    let said = format!("{}{}", unknown.output(), unknown.error_output());
    for id in ["`nowhere`", "main", "support", "portal"] {
        assert!(said.contains(id), "{said}");
    }
    app.command("backroom:files:sweep --panel nowhere")
        .await
        .assert_failed();
    app.command("backroom:files:sweep").await.assert_successful();
    let inspected = app
        .command("backroom:inspect tickets --kind agent --role admin --mode standard --panel support")
        .await;
    inspected.assert_successful();
    assert!(inspected.output().contains("escalate"), "{}", inspected.output());
    let inspected = app
        .command("backroom:inspect tickets --kind agent --role admin --mode standard")
        .await;
    inspected.assert_successful();
    assert!(inspected.output().contains("close_ticket"), "{}", inspected.output());
}

// --- OAuth --------------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn each_panel_is_its_own_oauth_issuer(app: Application) {
    for (web, issuer, api, mcp) in [
        ("/admin", "http://localhost/admin", MAIN_API, MAIN_MCP),
        ("/support", "http://localhost/support", SUPPORT_API, SUPPORT_MCP),
    ] {
        let server = app.get(format!("/.well-known/oauth-authorization-server{web}")).await;
        assert_eq!(server.status(), 200, "{web}: {}", server.text());
        let body = server.json();
        assert_eq!(body["issuer"], issuer);
        assert_eq!(body["token_endpoint"], format!("{issuer}/oauth/token"));
        assert_eq!(body["backroom_resources"]["api"], format!("http://localhost{api}"));
        assert_eq!(body["backroom_resources"]["mcp"], format!("http://localhost{mcp}"));
        for path in [api, mcp] {
            let doc = app.get(format!("/.well-known/oauth-protected-resource{path}")).await;
            assert_eq!(doc.status(), 200, "{path}: {}", doc.text());
            assert_eq!(doc.json()["resource"], format!("http://localhost{path}"));
            assert_eq!(doc.json()["authorization_servers"], json!([issuer]));
        }
    }
    for path in [
        "/.well-known/oauth-authorization-server",
        "/.well-known/oauth-protected-resource",
    ] {
        assert_eq!(app.get(path).await.status(), 404, "{path}");
    }
}

#[laravel::test(app = app)]
async fn oauth_credentials_stay_on_their_panel(app: Application) {
    // A client registered at `main` is unknown at `support`.
    let registered = app
        .post("/admin/oauth/register")
        .json(json!({ "redirect_uris": ["http://127.0.0.1:9000/cb"], "client_name": "Main app" }))
        .await;
    assert_eq!(registered.status(), 201, "{}", registered.text());
    let client = registered.json()["client_id"].as_str().expect("a client").to_owned();
    let p = pkce("cross");
    let q = ask(
        &client,
        "http://127.0.0.1:9000/cb",
        &p,
        "http://localhost/api/support/v1",
        "",
    );
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let foreign = app
        .get(format!("/support/api/v2/oauth/authorize?{q}"))
        .acting_as(&ada)
        .await;
    assert_ne!(foreign.status(), 200, "{}", foreign.text());

    // A code issued at `main` is refused at `support` and still redeems at `main`.
    let browser = Browser::sign_in(&app, &ada).await;
    let p = pkce("main");
    let code = code_for(
        &app,
        &browser,
        &ask("backroom-cli", CLI_REDIRECT, &p, API_RESOURCE, ""),
        allow(),
    )
    .await;
    let form = [
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("code_verifier", p.verifier.as_str()),
        ("client_id", "backroom-cli"),
        ("redirect_uri", CLI_REDIRECT),
        ("resource", API_RESOURCE),
    ];
    let refused = app.post("/support/oauth/token").form(form).await;
    assert_eq!(refused.status(), 400, "{}", refused.text());
    assert_eq!(refused.json()["error"], "invalid_grant", "{}", refused.text());
    let granted = app.post("/admin/oauth/token").form(form).await;
    assert_eq!(granted.status(), 200, "{}", granted.text());
    let raw = granted.json()["access_token"].as_str().expect("a token").to_owned();
    assert_eq!(app.get(format!("{MAIN_API}/schema")).token(&raw).await.status(), 200);

    // Revoking it at `support` is a no-op `200`.
    let revoked = app
        .post("/support/oauth/revoke")
        .form([("token", raw.as_str()), ("client_id", "backroom-cli")])
        .await;
    assert_eq!(revoked.status(), 200, "{}", revoked.text());
    assert_eq!(app.get(format!("{MAIN_API}/schema")).token(&raw).await.status(), 200);
    let revoked = app
        .post("/admin/oauth/revoke")
        .form([("token", raw.as_str()), ("client_id", "backroom-cli")])
        .await;
    assert_eq!(revoked.status(), 200, "{}", revoked.text());
    assert_eq!(app.get(format!("{MAIN_API}/schema")).token(&raw).await.status(), 401);
}

fn capped() -> Application {
    let cap = |o: backroom::oauth::OAuth| o.max_clients(2).registrations_per_source(2);
    common::configure_panels(vec![
        common::panel().oauth(cap),
        with_resolver(
            BackroomPanel::new("Support desk")
                .id("support")
                .web_path("/support")
                .api(SUPPORT_API)
                .admin_roles(["admin"])
                .oauth(cap),
        ),
    ])
    .create()
}

/// The client cap, the per-source window and eviction count each panel's own clients.
#[laravel::test(app = capped)]
async fn the_client_cap_is_counted_per_panel(app: Application) {
    let register = |web: &'static str, ip: [u8; 4], name: &'static str| {
        app.post(format!("{web}/oauth/register"))
            .with_ip(std::net::IpAddr::from(ip))
            .json(json!({ "redirect_uris": ["http://127.0.0.1:9000/cb"], "client_name": name }))
    };
    for name in ["Main 1", "Main 2"] {
        let reply = register("/admin", [10, 0, 0, 1], name).await;
        assert_eq!(reply.status(), 201, "{}", reply.text());
    }
    assert_eq!(register("/admin", [10, 0, 0, 1], "Main 3").await.status(), 429);
    // The same source has a fresh window, and a free registry, on `support`.
    for (ip, name) in [([10, 0, 0, 1], "Support 1"), ([10, 0, 0, 2], "Support 2")] {
        let reply = register("/support", ip, name).await;
        assert_eq!(reply.status(), 201, "{}", reply.text());
    }
    for web in ["/admin", "/support"] {
        let full = register(web, [10, 0, 0, 3], "Late").await;
        assert_eq!(full.status(), 400, "{web}: {}", full.text());
        assert_eq!(full.json()["error"], "invalid_client_metadata");
    }
    for panel in ["main", "support"] {
        assert_eq!(
            rows(
                &app,
                format!("SELECT COUNT(*) FROM backroom_oauth_clients WHERE panel = '{panel}'")
            )
            .await,
            2,
            "{panel}"
        );
    }
}

// --- Files --------------------------------------------------------------------------------------

/// A file table per panel: memos belong to `main`, documents to `support`.
pub mod files_fx {
    use backroom::prelude::*;
    use laravel::model::model;
    use laravel::time::Timestamp;

    use super::fixture::Support;

    pub const MODULE: &str = module_path!();

    /// `main`'s marker, so `support` (discovering this module too) doesn't take memos.
    pub struct Main;

    impl backroom::PanelMarker for Main {
        const ID: &'static str = "main";
    }

    #[model(table = "m26a_memos")]
    #[derive(Admin)]
    pub struct Memo {
        pub id: i64,
        pub title: String,
        pub attachment: Option<String>,
        pub created_at: Timestamp,
        pub updated_at: Timestamp,
    }

    #[backroom::resource]
    impl ModelResource<Main> for Memo {
        fn fields(f: &mut Fields<Self>) {
            f.field(Memo::attachment).file(Accept::PDF);
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }

    #[model(table = "m26a_documents")]
    #[derive(Admin)]
    pub struct Document {
        pub id: i64,
        pub title: String,
        pub attachment: Option<String>,
        pub created_at: Timestamp,
        pub updated_at: Timestamp,
    }

    /// `main`'s slug on purpose: an upload is claimed on its own panel, not by its slug.
    #[backroom::resource]
    impl ModelResource<Support> for Document {
        fn options(o: &mut Options<Self>) {
            o.slug("memos");
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(Document::attachment).file(Accept::PDF);
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }
}

/// `support`'s resource over `main`'s memo table, without its file field.
pub mod trespass {
    use backroom::prelude::*;

    use super::files_fx::Memo;
    use super::fixture::Support;

    pub const MODULE: &str = module_path!();

    #[backroom::resource]
    impl ModelResource<Support> for Memo {
        fn fields(f: &mut Fields<Self>) {
            f.remove(Memo::attachment);
        }
    }
}

/// Both panels with `namespace`: the same one (the default) leaves only the panel to tell their
/// uploads apart.
fn files_app_in(namespace: &str) -> Application {
    let namespace = namespace.to_owned();
    common::configure_panels(vec![
        common::panel().discover(files_fx::MODULE),
        with_resolver(
            BackroomPanel::new("Support desk")
                .id("support")
                .web_path("/support")
                .api(SUPPORT_API)
                .mcp(SUPPORT_MCP)
                .admin_roles(["admin"])
                .uploads(move |u| u.namespace(namespace.clone()).mcp_inline(256))
                .discover(files_fx::MODULE),
        ),
    ])
    .create()
}

fn files_app() -> Application {
    files_app_in("backroom")
}

fn files_app_desk() -> Application {
    files_app_in("desk")
}

async fn upload_on(app: &Application, api: &str, raw: &str, resource: &str) -> String {
    let (content_type, body) =
        crate::m17_files_fixtures::upload_form(resource, "attachment", "a.pdf", &crate::m17_files_fixtures::pdf());
    let reply = app
        .post(format!("{api}/uploads"))
        .token(raw)
        .header("content-type", content_type)
        .body(body)
        .await;
    assert_eq!(reply.status(), 201, "{}", reply.text());
    reply.json()["upload"].as_str().expect("an upload token").to_owned()
}

#[laravel::test(app = files_app)]
async fn uploads_are_claimed_and_swept_per_panel(app: Application) {
    let _disk = crate::m17_files_fixtures::fake_local(&app).await;
    let main = token_on(&app, "main", "user:1", &["admin"]).await;
    // The same person on both panels.
    let support = token_on(&app, "support", "user:1", &["admin"]).await;

    let upload = upload_on(&app, SUPPORT_API, &support, "memos").await;
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_uploads WHERE panel = 'support' AND object_key LIKE 'backroom/%'".into()
        )
        .await,
        1
    );
    // Another panel's upload token is the field's `422`, as a missing one.
    let foreign = app
        .post(format!("{MAIN_API}/resources/memos"))
        .token(&main)
        .json(json!({ "title": "Memo", "attachment": { "upload": upload } }))
        .await;
    assert_eq!(foreign.status(), 422, "{}", foreign.text());
    assert!(
        foreign.text().contains("This upload has expired or was already used"),
        "{}",
        foreign.text()
    );

    // Sweeping `main`, even far in the future, leaves `support`'s upload alone.
    let later = laravel::time::Timestamp::now()
        .checked_add(laravel::time::SignedDuration::from_hours(24 * 30))
        .expect("in range");
    let swept = app
        .scope(async move || {
            let main = backroom::panel_named("main").await?;
            backroom::files::sweep(&main, later, 500).await
        })
        .await
        .expect("swept");
    assert_eq!(swept, backroom::files::Swept::default());

    // It is still `support`'s to claim.
    let made = app
        .post(format!("{SUPPORT_API}/resources/memos"))
        .token(&support)
        .json(json!({ "title": "Document", "attachment": { "upload": upload } }))
        .await;
    assert_eq!(made.status(), 201, "{}", made.text());
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_uploads WHERE panel = 'support' AND status = 'attached'".into()
        )
        .await,
        1
    );

    // `main`'s record with the same slug, field and id holding `support`'s attached key is bound
    // to nothing: no metadata, no download, no audit name, and clearing it discards nothing.
    let id = made.json()["data"]["id"].clone();
    let key = column_where(&app, "backroom_uploads", "object_key", "support")
        .await
        .remove(0);
    let (record, foreign_key) = (id.as_i64().expect("an integer id"), key.clone());
    app.scope(async move || {
        let now = laravel::time::Timestamp::now();
        laravel::db::table("m26a_memos")
            .insert(laravel::db::values! {
                id: record,
                title: "Foreign",
                attachment: foreign_key,
                created_at: now,
                updated_at: now,
            })
            .await
    })
    .await
    .expect("seeded");
    let shown = app
        .get(format!("{MAIN_API}/resources/memos/records/{record}"))
        .token(&main)
        .await;
    assert_eq!(shown.status(), 200, "{}", shown.text());
    assert_ne!(shown.json()["data"]["attachment"]["name"], "a.pdf", "{}", shown.text());
    let download = app
        .get(format!("{MAIN_API}/resources/memos/records/{record}/files/attachment"))
        .token(&main)
        .await;
    assert_eq!(download.status(), 404, "{}", download.text());
    let cleared = app
        .patch(format!("{MAIN_API}/resources/memos/records/{record}"))
        .token(&main)
        .json(json!({ "attachment": null }))
        .await;
    assert_eq!(cleared.status(), 200, "{}", cleared.text());
    assert_eq!(
        column_where(&app, "backroom_uploads", "status", "support").await,
        ["attached"],
        "support's upload isn't discarded"
    );
    let befores: Vec<String> = app
        .scope(async || {
            use backroom::audit::AuditLog;
            AuditLog::query()
                .filter(AuditLog::panel.eq("main") & AuditLog::event.eq("resource.updated"))
                .get()
                .await
        })
        .await
        .expect("audit")
        .into_iter()
        .filter_map(|row| row.before.map(|before| before.to_string()))
        .collect();
    assert_eq!(befores.len(), 1, "{befores:?}");
    assert!(
        !befores[0].contains("a.pdf"),
        "main's audit names no file of support's: {befores:?}"
    );

    // Its download grant is `support`'s: `main`'s grant route doesn't know it.
    let agent = common::agent_of(&app, &support).await;
    let reply = app
        .post(SUPPORT_MCP)
        .token(&agent)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "memos_file", "arguments": { "id": id, "field": "attachment" } } }))
        .header("accept", "application/json, text/event-stream")
        .await;
    assert_eq!(reply.status(), 200, "{}", reply.text());
    let error = reply.json()["result"]["structuredContent"]["error"].clone();
    assert_eq!(error["code"], "too_large", "{error}");
    assert_eq!(
        error["route"],
        format!("{SUPPORT_API}/resources/memos/records/{id}/files/attachment"),
        "{error}"
    );
    let url = error["download_url"].as_str().expect("a grant").to_owned();
    assert!(url.starts_with("http://localhost/api/support/files/"), "{url}");
    let path = url.strip_prefix("http://localhost").expect("same origin").to_owned();
    let secret = path.rsplit('/').next().expect("a secret").to_owned();
    assert_eq!(app.get(format!("/api/admin/files/{secret}")).await.status(), 404);
    assert_eq!(app.get(&path).await.status(), 200);
}

fn mcp_only_app() -> Application {
    common::configure_panels(vec![
        common::panel().discover(files_fx::MODULE),
        with_resolver(
            BackroomPanel::new("Support desk")
                .id("support")
                .web_path("/support")
                .mcp(SUPPORT_MCP)
                .admin_roles(["admin"])
                .uploads(|u| u.namespace("desk").mcp_inline(256))
                .discover(files_fx::MODULE),
        ),
    ])
    .create()
}

/// A panel with MCP and no Bearer API names no HTTP route: `uploads_create` has no upload
/// hint, and `too_large` no `route`.
#[laravel::test(app = mcp_only_app)]
async fn an_mcp_only_panel_names_no_http_route(app: Application) {
    // The same person on both panels, through their own agent here.
    let support = common::agent_of(&app, &token_on(&app, "support", "user:1", &["admin"]).await).await;
    let listed = mcp_tools(&app, SUPPORT_MCP, &support).await;
    assert_eq!(listed.status(), 200, "{}", listed.text());
    let tools = listed.json()["result"]["tools"].clone();
    let upload = tools
        .as_array()
        .expect("tools")
        .iter()
        .find(|tool| tool["name"] == "uploads_create")
        .unwrap_or_else(|| panic!("uploads_create in {tools}"))
        .clone();
    let description = upload["description"].as_str().expect("a description");
    assert!(!description.contains("/uploads"), "{description}");
    assert!(!description.contains("POST"), "{description}");

    let reply = app
        .post(SUPPORT_MCP)
        .token(&support)
        .json(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
            "name": "uploads_create",
            "arguments": { "resource": "memos", "field": "attachment",
                "file": { "name": "big.pdf", "data": "A".repeat(400) } } } }))
        .header("accept", "application/json, text/event-stream")
        .await;
    assert_eq!(reply.status(), 200, "{}", reply.text());
    let error = reply.json()["result"]["structuredContent"]["error"].clone();
    assert_eq!(error["code"], "too_large", "{error}");
    assert!(error.get("route").is_none_or(Value::is_null), "{error}");

    // `memos_file` says no HTTP route, and its `too_large` has none but still a working grant.
    let file_tool = tools
        .as_array()
        .expect("tools")
        .iter()
        .find(|tool| tool["name"] == "memos_file")
        .unwrap_or_else(|| panic!("memos_file in {tools}"))
        .clone();
    let description = file_tool["description"].as_str().expect("a description");
    assert!(!description.contains("HTTP route"), "{description}");
    // A file above the MCP limit, stored through the session's upload route.
    let _disk = crate::m17_files_fixtures::fake_local(&app).await;
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let (content_type, body) =
        crate::m17_files_fixtures::upload_form("memos", "attachment", "a.pdf", &crate::m17_files_fixtures::pdf());
    let uploaded = app
        .post("/support/api/v2/uploads")
        .acting_as(&ada)
        .header("sec-fetch-site", "same-origin")
        .header("content-type", content_type)
        .body(body)
        .await;
    assert_eq!(uploaded.status(), 201, "{}", uploaded.text());
    let token = uploaded.json()["upload"].as_str().expect("an upload token").to_owned();
    let made = app
        .post("/support/api/v2/resources/memos")
        .acting_as(&ada)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "title": "Big", "attachment": { "upload": token } }))
        .await;
    assert_eq!(made.status(), 201, "{}", made.text());
    let id = made.json()["data"]["id"].clone();
    let reply = app
        .post(SUPPORT_MCP)
        .token(&support)
        .json(json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": { "name": "memos_file", "arguments": { "id": id, "field": "attachment" } } }))
        .header("accept", "application/json, text/event-stream")
        .await;
    assert_eq!(reply.status(), 200, "{}", reply.text());
    let error = reply.json()["result"]["structuredContent"]["error"].clone();
    assert_eq!(error["code"], "too_large", "{error}");
    assert!(error.get("route").is_none_or(Value::is_null), "{error}");
    let url = error["download_url"].as_str().expect("a grant").to_owned();
    let path = url.strip_prefix("http://localhost").expect("same origin").to_owned();
    assert_eq!(app.get(&path).await.status(), 200, "{path}");
}

/// A key under any panel's namespace is managed everywhere, before any upload: on `main`,
/// a `desk/` key is an unbound managed file (named by its label), not an unmanaged one.
#[laravel::test(app = files_app_desk)]
async fn every_panels_namespace_is_managed_app_wide(app: Application) {
    let _disk = crate::m17_files_fixtures::fake_local(&app).await;
    let main = token_on(&app, "main", "user:1", &["admin"]).await;
    let made = app
        .post(format!("{MAIN_API}/resources/memos"))
        .token(&main)
        .json(json!({ "title": "Memo" }))
        .await;
    assert_eq!(made.status(), 201, "{}", made.text());
    let id = made.json()["data"]["id"].as_i64().expect("an id");
    app.scope(async move || {
        laravel::db::table("m26a_memos")
            .filter(col("id").eq(id))
            .update(laravel::db::values! { attachment: "desk/memos/attachment/01abc/file.pdf" })
            .await
    })
    .await
    .expect("seeded");
    // Serving runs the stale check first, which records the namespaces the ledger knows (none).
    let download = app
        .get(format!("{MAIN_API}/resources/memos/records/{id}/files/attachment"))
        .token(&main)
        .await;
    assert_eq!(download.status(), 404, "{}", download.text());
    let shown = app
        .get(format!("{MAIN_API}/resources/memos/records/{id}"))
        .token(&main)
        .await;
    assert_eq!(shown.status(), 200, "{}", shown.text());
    let name = shown.json()["data"]["attachment"]["name"]
        .as_str()
        .expect("a name")
        .to_owned();
    assert!(!name.ends_with(".pdf"), "a managed key is named by its label: {name}");
}

#[tokio::test]
async fn a_table_with_managed_files_belongs_to_one_panel() {
    let error = boot_error(vec![
        BackroomPanel::new("Main").discover(files_fx::MODULE),
        BackroomPanel::new("Support")
            .id("support")
            .web_path("/support")
            .discover(trespass::MODULE),
    ])
    .await;
    for needle in ["m26a_memos", "`main`", "`support`", "attachment"] {
        assert!(error.contains(needle), "{needle} in {error}");
    }
    // Another spelling of the same table (SQLite, and MySQL on some systems, fold case).
    let error = boot_error(vec![
        BackroomPanel::new("Main").discover(files_fx::MODULE),
        BackroomPanel::new("Support")
            .id("support")
            .web_path("/support")
            .discover(shouting_table::MODULE),
    ])
    .await;
    for needle in ["m26a_memos", "`main`", "`support`"] {
        assert!(error.contains(needle), "{needle} in {error}");
    }
}

/// `support`'s model over `main`'s memo table, spelled in capitals, with its own file field.
pub mod shouting_table {
    use backroom::prelude::*;
    use laravel::model::model;
    use laravel::time::Timestamp;

    pub const MODULE: &str = module_path!();

    #[model(table = "M26A_MEMOS")]
    #[derive(Admin)]
    pub struct ShoutedMemo {
        pub id: i64,
        pub title: String,
        pub attachment: Option<String>,
        pub created_at: Timestamp,
        pub updated_at: Timestamp,
    }

    #[backroom::resource]
    impl ModelResource for ShoutedMemo {
        fn fields(f: &mut Fields<Self>) {
            f.field(ShoutedMemo::attachment).file(Accept::PDF);
        }
    }
}

// --- Boot refusals ------------------------------------------------------------------------------

async fn boot_error(panels: Vec<BackroomPanel>) -> String {
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            for panel in panels {
                providers.add(panel);
            }
        })
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

fn bare(id: &str, web: &str) -> BackroomPanel {
    BackroomPanel::new(id).id(id).web_path(web)
}

#[tokio::test]
async fn misconfigured_panels_are_refused_at_boot() {
    let cases: Vec<(&str, Vec<BackroomPanel>, &[&str])> = vec![
        (
            "one id twice",
            vec![BackroomPanel::new("One"), BackroomPanel::new("Two").web_path("/two")],
            &["`One`", "`Two`", "`main`"],
        ),
        ("a bad id", vec![bare("Bad Id", "/bad")], &["Bad Id", "[a-z]"]),
        (
            "equal web paths",
            vec![BackroomPanel::new("Main"), bare("ops", "/admin")],
            &["/admin", "overlaps"],
        ),
        (
            "a web path under another",
            vec![BackroomPanel::new("Main"), bare("ops", "/admin/ops")],
            &["/admin", "/admin/ops"],
        ),
        (
            "an API path under another panel's",
            vec![BackroomPanel::new("Main"), bare("ops", "/ops").api("/api/admin/v2/ops")],
            &["/api/admin/v2", "/api/admin/v2/ops"],
        ),
        (
            "an API path outside /api",
            vec![bare("ops", "/ops").api("/ops-api")],
            &["/ops-api", "/api/"],
        ),
        (
            "an MCP path with a parameter",
            vec![bare("ops", "/ops").mcp("/api/{tenant}/mcp")],
            &["literal"],
        ),
        (
            "an API beneath another panel's MCP",
            vec![
                BackroomPanel::new("Main").mcp("/api/tools"),
                bare("ops", "/ops").api("/api/tools/v1"),
            ],
            &["`/api/tools`", "`/api/tools/v1`"],
        ),
        (
            "an MCP beneath its own panel's API",
            vec![bare("ops", "/ops").api("/api/ops").mcp("/api/ops/mcp")],
            &["`/api/ops`", "`/api/ops/mcp`"],
        ),
        (
            "a web path under /.well-known",
            vec![
                BackroomPanel::new("Main"),
                bare("ops", "/.well-known/oauth-authorization-server/admin"),
            ],
            &["/.well-known"],
        ),
        (
            "a root web path among several",
            vec![BackroomPanel::new("Main"), bare("ops", "/")],
            &["`/`"],
        ),
        (
            "OAuth without a Bearer mount",
            vec![BackroomPanel::new("Main"), bare("ops", "/ops").oauth(|o| o)],
            &[".oauth(..)", "`ops`"],
        ),
        (
            "personal tokens without a Bearer mount",
            vec![BackroomPanel::new("Main"), bare("ops", "/ops").personal_tokens(|p| p)],
            &[".personal_tokens(..)"],
        ),
    ];
    for (case, panels, needles) in cases {
        let error = boot_error(panels).await;
        for needle in needles {
            assert!(error.contains(needle), "{case}: {needle} in {error}");
        }
    }
}

#[tokio::test]
async fn a_switched_off_mount_is_still_validated() {
    // SAFETY-free: the switch is read from the app's own environment.
    let error = crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("APP_ENV", "testing"),
            ("DATABASE_URL", "sqlite::memory:"),
            ("BACKROOM_API_ENABLED", "false"),
        ])
        .with_providers(|providers| {
            providers.add(BackroomPanel::new("Main"));
            providers.add(bare("ops", "/ops").api("/api/admin/v2"));
        })
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string();
    assert!(error.contains("/api/admin/v2"), "{error}");
}

fn api_off() -> Application {
    common::configure_panels(vec![main_panel(), support_panel()])
        .with_envs([("BACKROOM_API_ENABLED", "false")])
        .create()
}

/// A switched-off mount isn't routed (no `401` challenge: nothing answers there), while
/// the panel's other mounts are.
#[laravel::test(app = api_off)]
async fn a_switched_off_mount_is_not_routed(app: Application) {
    for path in [format!("{MAIN_API}/schema"), format!("{SUPPORT_API}/schema")] {
        assert_eq!(app.get(&path).await.status(), 404, "{path}");
    }
    for path in [MAIN_MCP, SUPPORT_MCP] {
        assert_eq!(app.post(path).json(json!({})).await.status(), 401, "{path}");
    }
}

/// A marked resource whose marker id is malformed; only [`a_marker_with_a_bad_id_is_refused`]
/// discovers it.
pub mod loud {
    use backroom::prelude::*;
    use laravel::model::model;
    use laravel::time::Timestamp;

    pub const MODULE: &str = module_path!();

    pub struct Shouting;

    impl backroom::PanelMarker for Shouting {
        const ID: &'static str = "LOUD";
    }

    #[model(table = "articles")]
    #[derive(Admin)]
    pub struct Loud {
        pub id: i64,
        pub title: String,
        pub created_at: Timestamp,
        pub updated_at: Timestamp,
    }

    #[backroom::resource]
    impl ModelResource<Shouting> for Loud {}
}

#[tokio::test]
async fn a_marker_with_a_bad_id_is_refused() {
    let error = boot_error(vec![BackroomPanel::new("Main").discover(loud::MODULE)]).await;
    assert!(error.contains("LOUD"), "{error}");
}

// --- A lone root panel -------------------------------------------------------------------------

fn root_app() -> Application {
    common::configure_panels(vec![common::panel().web_path("/").oauth(|o| o)]).create()
}

/// A lone panel at `/`: its shell is the fallback, so `/vendor` assets and its own routes
/// win, an unknown `/.well-known` document is a `404` (never a sign-in), and discovery works.
#[laravel::test(app = root_app)]
async fn a_root_panel_serves_its_shell_as_the_fallback(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    for path in ["/", "/resources/articles", "/deep/link/page"] {
        let shell = app.get(path).acting_as(&ada).await;
        assert_eq!(shell.status(), 200, "{path}: {}", shell.text());
        assert!(
            shell.text().contains("\"apiBase\":\"/api/v2\""),
            "{path}: {}",
            shell.text()
        );
    }
    let anonymous = app.get("/deep/link/page").await;
    assert_ne!(anonymous.status(), 200, "{}", anonymous.text());
    assert_ne!(anonymous.status(), 404, "{}", anonymous.text());
    // The shell never answers under the asset prefix: the rest of it is a plain `404`, signed in or
    // not, with no cookie.
    for reply in [
        app.get("/vendor/backroom/index.html").await,
        app.get("/vendor/backroom/index.html").acting_as(&ada).await,
    ] {
        assert_eq!(reply.status(), 404, "{}", reply.text());
        assert_eq!(reply.header("set-cookie"), None);
        assert!(!reply.text().contains("backroom-bootstrap"), "{}", reply.text());
    }
    // Discovery: the issuer's document, and unknown documents are plain 404s, signed in or not.
    let server = app.get("/.well-known/oauth-authorization-server").await;
    assert_eq!(server.status(), 200, "{}", server.text());
    assert_eq!(server.json()["issuer"], "http://localhost");
    for path in [
        "/.well-known/oauth-authorization-server/admin",
        "/.well-known/openid-configuration",
        "/.well-known",
    ] {
        assert_eq!(app.get(path).await.status(), 404, "{path}");
        assert_eq!(app.get(path).acting_as(&ada).await.status(), 404, "{path}");
    }
    // The session API is the panel's own, not the shell.
    let schema = app.get("/api/v2/schema").acting_as(&ada).await;
    assert_eq!(schema.status(), 200, "{}", schema.text());
    assert!(schema.json().get("resources").is_some(), "{}", schema.text());
    // An unknown API path isn't a page load either: laravel-rust 0.3.0's `/api/{fallback}` answers
    // it with a JSON 404, and backroom's API group still answers its own unknown paths.
    for path in ["/api/nope", "/api/v2/nope"] {
        let reply = app.get(path).acting_as(&ada).await;
        assert_eq!(reply.status(), 404, "{path}: {}", reply.text());
        assert!(!reply.text().contains("\"apiBase\""), "{path}: {}", reply.text());
        assert!(reply.json().is_object(), "{path}: {}", reply.text());
    }
    // A write to an unknown path isn't a page load.
    for method in ["POST", "PUT", "DELETE"] {
        let reply = match method {
            "POST" => app.post("/deep/link/page").acting_as(&ada).await,
            "PUT" => app.put("/deep/link/page").acting_as(&ada).await,
            _ => app.delete("/deep/link/page").acting_as(&ada).await,
        };
        assert_eq!(reply.status(), 404, "{method}: {}", reply.text());
    }
    assert_eq!(app.post("/deep/link/page").await.status(), 404);
}

// --- Actor-tenant bindings ----------------------------------------------------------------------

/// `ops`'s own tenant-bound resource over `m22b_reads`' projects.
pub mod tenant_fx {
    use backroom::prelude::*;

    use crate::m22b_reads::Project;

    pub const MODULE: &str = module_path!();

    pub struct Ops;

    impl backroom::PanelMarker for Ops {
        const ID: &'static str = "ops";
    }

    #[backroom::resource]
    impl ModelResource<Ops> for Project {
        fn options(o: &mut Options<Self>) {
            o.tenant(Project::team_id);
        }

        fn fields(f: &mut Fields<Self>) {
            f.only((Project::title, Project::team_id));
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }
}

fn tenancy_app() -> Application {
    let main = crate::m22b_reads::panel();
    // Only its own projects resource: `main` owns the fixture's managed-file table.
    let ops = with_resolver(
        BackroomPanel::new("Ops")
            .id("ops")
            .web_path("/ops")
            .api("/api/ops/v1")
            .admin_roles(["admin"])
            .tenancy(Tenancy::claim("team_id").exempt(["platform"]))
            .discover(tenant_fx::MODULE),
    );
    common::configure_panels(vec![main, ops]).create()
}

/// One agent id binds to a tenant per panel: `main`'s binding doesn't refuse `ops`'s.
#[laravel::test(app = tenancy_app)]
async fn an_actors_tenant_binding_is_per_panel(app: Application) {
    crate::m22b_reads::seed(&app).await;
    let mut raws = Vec::new();
    for (panel, team) in [("main", 1), ("ops", 2)] {
        let request = MintRequest::new(format!("twin on {panel}"), ActorKind::Agent)
            .actor_id("agent:twin")
            .roles(["member"])
            .claims(backroom::claims::Claims::from_json(&json!({ "team_id": team })).expect("claims"));
        let minted = app
            .scope(async move || tokens::mint_trusted_on(panel, "test", request).await)
            .await
            .unwrap_or_else(|error| panic!("{panel}: {error:?}"));
        raws.push(minted.secret.expose().to_owned());
    }
    for (panel, tenant) in [("main", "i:1"), ("ops", "i:2")] {
        assert_eq!(
            column_where(&app, "backroom_actor_tenants", "tenant", panel).await,
            [tenant],
            "{panel}"
        );
    }
    for (path, raw) in [
        (format!("{MAIN_API}/resources/projects"), &raws[0]),
        ("/api/ops/v1/schema".to_owned(), &raws[1]),
    ] {
        let reply = app.get(&path).token(raw).await;
        assert_eq!(reply.status(), 200, "{path}: {}", reply.text());
    }
}

/// `table`'s `column` values on `panel`.
async fn column_where(
    app: &Application,
    table: &'static str,
    column: &'static str,
    panel: &'static str,
) -> Vec<String> {
    app.scope(async move || {
        laravel::db::table(table)
            .filter(col("panel").eq(panel))
            .pluck::<String>(column)
            .await
    })
    .await
    .expect("query")
}

#[laravel::test(app = app)]
async fn openapi_selects_the_bearer_mount_even_with_shared_slugs(app: Application) {
    for selection in ["", "--panel portal"] {
        app.command(&format!(
            "backroom:openapi {selection} --kind human --surface api --role admin"
        ))
        .await
        .assert_exit_code(2);
    }
    for (panel, base) in [("main", MAIN_API), ("support", SUPPORT_API)] {
        let run = app
            .command(&format!(
                "backroom:openapi --panel {panel} --kind human --surface api --role admin"
            ))
            .await;
        run.assert_successful();
        let doc: Value = serde_json::from_str(run.output()).unwrap();
        assert_eq!(doc["servers"][0]["url"], base);
        assert!(doc["paths"]["/resources/articles"]["get"].is_object());
    }
}
