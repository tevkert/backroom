//! The first walkthrough: the moderator agent edits a draft and asks to publish it over MCP, a human
//! admin signs in through the login form and approves it in the session API the SPA uses, and the
//! audit log records both actors.

use app::models::{Article, ArticleStatus};
use backroom::audit::AuditLog;
use backroom::{AccessMode, ActorKind, Token};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

async fn moderator_token(app: &Application) -> String {
    token_for(app, "agent:moderator-agent", ActorKind::Agent, &["moderator"]).await
}

async fn article(app: &Application, slug: &'static str) -> Article {
    app.scope(async move || Article::query().filter(Article::slug.eq(slug)).first().await)
        .await
        .expect("query")
        .expect("seeded article")
}

/// The `_token` hidden field of the login form.
fn form_token(html: &str) -> String {
    let start = html.find(r#"name="_token" value=""#).expect("token field") + r#"name="_token" value=""#.len();
    html[start..start + html[start..].find('"').expect("closing quote")].to_owned()
}

#[laravel::test(app = crate::common::create)]
async fn an_agent_requests_and_a_human_approves_publishing(app: Application) {
    let agent = moderator_token(&app).await;
    let draft = article(&app, "hello-backroom").await;
    let draft_url = format!("{API}/resources/articles/records/{}", draft.id);

    // The agent sees only unpublished articles (the walkthrough's two and the writer's two), and
    // never the internal notes.
    let listed = app.get(format!("{API}/resources/articles")).token(&agent).await;
    listed.assert_ok();
    let rows = listed.json()["data"].as_array().expect("rows").clone();
    assert_eq!(rows.len(), 4, "{rows:?}");
    assert!(
        rows.iter()
            .all(|row| row["status"] != "published" && row.get("internal_notes").is_none())
    );

    // It can't publish through CRUD, but it may edit the draft's title.
    for forbidden in [
        json!({ "status": "published" }),
        json!({ "status": "in_review" }),
        json!({ "published_at": "2026-12-02T00:00:00Z" }),
    ] {
        app.patch(&draft_url)
            .token(&agent)
            .json(forbidden)
            .await
            .assert_forbidden();
    }
    app.patch(&draft_url)
        .token(&agent)
        .json(json!({ "title": "Hello, backroom (edited by the agent)" }))
        .await
        .assert_ok();
    let edited = article(&app, "hello-backroom").await;
    assert_eq!(edited.title, "Hello, backroom (edited by the agent)");
    assert_eq!(edited.status, ArticleStatus::Draft);

    // A write that names the version it read fails once someone else has saved.
    let version = app.get(&draft_url).token(&agent).await.json()["version"]
        .as_str()
        .expect("a version")
        .to_owned();
    app.patch(&draft_url)
        .token(&agent)
        .header("if-match", &version)
        .json(json!({ "body": "Why approvals matter, with an example." }))
        .await
        .assert_ok();
    let stale = app
        .patch(&draft_url)
        .token(&agent)
        .header("if-match", &version)
        .json(json!({ "body": "An older draft." }))
        .await;
    stale.assert_status(409);
    assert_eq!(stale.json()["error"]["code"], "record_changed");

    // It asks to publish over MCP and gets a pending receipt.
    let call = app
        .post("/api/admin/mcp")
        .token(&agent)
        .json(json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "articles_action_publish", "arguments": { "target_ids": [draft.id.to_string()], "reason": "Ready to go." } },
        }))
        .header("accept", "application/json, text/event-stream")
        .await;
    call.assert_ok();
    let receipt = call.json()["result"]["structuredContent"].clone();
    assert_eq!(receipt["status"], "pending_approval", "{receipt}");
    let approval_id = receipt["approval_id"].as_str().expect("approval id").to_owned();

    // It reads the article metrics over MCP: both use columns it may read.
    let metrics = app
        .post("/api/admin/mcp")
        .token(&agent)
        .json(json!({
            "jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": { "name": "metrics", "arguments": { "resource": "articles" } },
        }))
        .header("accept", "application/json, text/event-stream")
        .await;
    metrics.assert_ok();
    let names: Vec<String> = metrics.json()["result"]["structuredContent"]["items"]
        .as_array()
        .expect("metrics")
        .iter()
        .filter_map(|metric| metric["metric"].as_str().map(str::to_owned))
        .collect();
    assert_eq!(names, ["awaiting_review", "published"], "{}", metrics.text());

    // The admin signs in through the real form, with the form's CSRF token.
    let guest = app.get("/admin").await;
    guest.assert_redirect_to("/login");
    let form = app.get("/login").with_cookies_from(&guest).await;
    form.assert_ok();
    let signed_in = app
        .post("/login")
        .with_cookies_from(&form)
        .form(json!({ "_token": form_token(&form.text()), "email": "admin@example.com", "password": "password" }))
        .await;
    signed_in.assert_redirect_to("/admin");

    let shell = app.get("/admin").with_cookies_from(&signed_in).await;
    shell.assert_ok();
    assert!(shell.text().contains("id=\"backroom-bootstrap\""));
    // Every session request carries the identity the shell was rendered for.
    let identity = identity(&app, &signed_in).await;

    // The inbox (the SPA's session API) shows the request; the admin approves it.
    let session_page = app.get("/login").with_cookies_from(&signed_in).await;
    let csrf = form_token(&session_page.text());
    let inbox = app
        .get("/admin/api/v2/approvals?status=pending")
        .with_cookies_from(&signed_in)
        .header("x-backroom-identity", &identity)
        .header("accept", "application/json")
        .await;
    inbox.assert_ok();
    let pending: Vec<Value> = inbox.json()["data"].as_array().expect("approvals").clone();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0]["requested_by_id"], "agent:moderator-agent");

    let request = app
        .get(format!("/admin/api/v2/approvals/{approval_id}"))
        .with_cookies_from(&signed_in)
        .header("x-backroom-identity", &identity)
        .header("accept", "application/json")
        .await
        .json();
    assert_eq!(request["actors"]["agent"]["agent:moderator-agent"], "moderator-agent");
    assert_eq!(request["data"]["provenance"]["surface"], "mcp", "{request}");
    assert_eq!(request["data"]["request_reason"], "Ready to go.", "{request}");
    assert_eq!(
        request["data"]["diff_preview"]["changes"][0]["fields"]["status"],
        json!({ "before": "draft", "after": "published" }),
        "{request}"
    );
    let schema = app
        .get("/admin/api/v2/schema")
        .with_cookies_from(&signed_in)
        .header("x-backroom-identity", &identity)
        .header("accept", "application/json")
        .await
        .json();
    assert_eq!(schema["actor"]["display_name"], "Ada Admin");

    // The article's page shows the request in its banner.
    let banner = app
        .get(format!(
            "/admin/api/v2/approvals?status=pending&resource=articles&record={}",
            draft.id
        ))
        .with_cookies_from(&signed_in)
        .header("x-backroom-identity", &identity)
        .header("accept", "application/json")
        .await;
    banner.assert_ok();
    assert_eq!(banner.json()["data"][0]["id"], approval_id.as_str());
    // The record answers with the same requests in one response (`with=pending`), named
    // on the session only.
    let record = app
        .get(format!(
            "/admin/api/v2/resources/articles/records/{}?with=pending",
            draft.id
        ))
        .with_cookies_from(&signed_in)
        .header("x-backroom-identity", &identity)
        .header("accept", "application/json")
        .await;
    record.assert_ok();
    let record = record.json();
    assert_eq!(record["pending"]["data"][0]["id"], approval_id.as_str(), "{record}");
    assert_eq!(
        record["pending"]["actors"]["agent"]["agent:moderator-agent"],
        "moderator-agent"
    );
    assert!(record["data"]["title"].is_string(), "the record itself is unchanged");
    let bearer = app
        .get(format!("{API}/resources/articles/records/{}?with=pending", draft.id))
        .token(&agent)
        .await
        .json();
    assert_eq!(bearer["pending"]["data"][0]["id"], approval_id.as_str(), "{bearer}");
    assert!(bearer["pending"].get("actors").is_none(), "no names off the session");

    // The dashboard's governance row counts it as waiting for this admin.
    let governance = app
        .get("/admin/api/v2/governance")
        .with_cookies_from(&signed_in)
        .header("x-backroom-identity", &identity)
        .header("accept", "application/json")
        .await;
    governance.assert_ok();
    assert_eq!(
        governance.json()["data"]["waiting"]["count"],
        1,
        "{}",
        governance.text()
    );

    let approved = app
        .post(format!("/admin/api/v2/approvals/{approval_id}/approve"))
        .with_cookies_from(&signed_in)
        .header("x-backroom-identity", &identity)
        .header("sec-fetch-site", "cross-site")
        .header("x-csrf-token", &csrf)
        .json(json!({ "reason": "Looks good." }))
        .header("accept", "application/json")
        .await;
    approved.assert_ok();
    assert_eq!(approved.json()["data"]["status"], "executed", "{}", approved.text());
    let decider = approved.json()["data"]["decided_by_id"]
        .as_str()
        .expect("decider")
        .to_owned();
    assert_eq!(approved.json()["actors"]["human"][&decider], "Ada Admin");
    // The approve reply carries no result: stored output is the requester's alone.
    assert_eq!(approved.json()["data"]["result"], Value::Null, "{}", approved.text());
    assert_eq!(approved.json()["data"]["result_withheld"], true, "{}", approved.text());

    let published = article(&app, "hello-backroom").await;
    assert_eq!(published.status, ArticleStatus::Published);
    assert!(published.published_at.is_some());

    // Publishing it again is refused with the reason, before any approval is requested.
    let again = app
        .post("/admin/api/v2/resources/articles/actions/publish")
        .with_cookies_from(&signed_in)
        .header("x-backroom-identity", &identity)
        .header("sec-fetch-site", "cross-site")
        .header("x-csrf-token", &csrf)
        .json(json!({ "target_ids": [draft.id.to_string()], "input": {} }))
        .header("accept", "application/json")
        .await;
    again.assert_forbidden();
    assert!(again.text().contains("Already published."), "{}", again.text());

    // The article's Activity has the request and the approved run, in order.
    let activity = app
        .get(format!("/admin/api/v2/audit?resource=articles&record={}", draft.id))
        .with_cookies_from(&signed_in)
        .header("x-backroom-identity", &identity)
        .header("accept", "application/json")
        .await;
    activity.assert_ok();
    let events: Vec<String> = activity.json()["data"]
        .as_array()
        .expect("rows")
        .iter()
        .rev()
        .filter_map(|row| row["event"].as_str().map(str::to_owned))
        .collect();
    let requested = events.iter().position(|event| event == "approval.requested");
    let executed = events.iter().position(|event| event == "approval.executed");
    assert!(requested.is_some() && requested < executed, "{events:?}");

    // The author's page lists the article (the Articles tab's query).
    let schema = app
        .get("/admin/api/v2/schema")
        .with_cookies_from(&signed_in)
        .header("x-backroom-identity", &identity)
        .header("accept", "application/json")
        .await;
    let users = schema.json()["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == "users")
        .cloned()
        .expect("users");
    assert_eq!(users["related"][0]["key"], "related.articles.author_id");
    let author = published.author_id.expect("seeded with an author");
    let written = app
        .get(format!(
            "/admin/api/v2/resources/articles?filter[author_id][eq]={author}&per_page=10"
        ))
        .with_cookies_from(&signed_in)
        .header("x-backroom-identity", &identity)
        .header("accept", "application/json")
        .await;
    written.assert_ok();
    assert!(
        written.json()["data"]
            .as_array()
            .expect("rows")
            .iter()
            .any(|row| row["id"] == json!(draft.id))
    );

    // The audit log names both actors on the execution.
    let rows = app
        .scope(async || {
            AuditLog::query()
                .filter(AuditLog::action_name.eq("publish"))
                .get()
                .await
        })
        .await
        .expect("audit rows");
    let executed = rows
        .iter()
        .find(|row| row.approved_by_id.is_some())
        .expect("an audit row for the approved execution");
    assert_eq!(executed.requested_by_id.as_deref(), Some("agent:moderator-agent"));
    assert!(
        executed
            .approved_by_id
            .as_deref()
            .is_some_and(|id| id.starts_with("user:"))
    );
    assert!(rows.iter().any(|row| row.actor_id == "agent:moderator-agent"));

    // Once published, the article leaves the agent's scope.
    app.get(&draft_url).token(&agent).await.assert_not_found();
}

#[laravel::test(app = crate::common::create)]
async fn the_dashboard_widgets_and_health_store_resolve(app: Application) {
    let ops = app
        .scope(async || {
            app::models::User::query()
                .filter(app::models::User::email.eq("ops@example.com"))
                .first()
                .await
        })
        .await
        .expect("query")
        .expect("seeded ops user");
    let widgets = app
        .get("/admin/api/v2/widgets")
        .acting_as(&ops)
        .header("accept", "application/json")
        .await;
    widgets.assert_ok();
    let ids: Vec<String> = widgets.json()["data"]
        .as_array()
        .expect("widgets")
        .iter()
        .map(|widget| widget["id"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(
        ids,
        [
            "shop-pulse",
            "metric:orders:revenue",
            "order-status-strip",
            "metric:orders:orders_placed",
            "gift-orders",
            "order-revenue",
            "metric:orders:daily_revenue",
            "metric:orders:orders_by_status",
            "metric:orders:status_mix",
            "status-days",
            "price-stock",
            "metric:orders:orders_this_month",
            "metric:orders:refunds_this_month",
            "supplier-products",
            "latest-orders",
            "runtime-health",
            "metric:products:on_sale",
            "metric:products:running_low",
            "metric:products:units_in_stock",
            "metric:products:average_price",
            "metric:orders:revenue_per_week",
        ],
        "ops sees the shop and health widgets and the shop's dashboard metrics in layout order, not the \
         admin-only widgets"
    );

    let health = app
        .get("/admin/api/v2/resources/system-health")
        .acting_as(&ops)
        .header("accept", "application/json")
        .await;
    health.assert_ok();
    let checks: Vec<String> = health.json()["data"]
        .as_array()
        .expect("checks")
        .iter()
        .map(|check| check["id"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(checks, ["database", "migrations", "uptime", "version"]);
    app.get("/admin/api/v2/resources/articles")
        .acting_as(&ops)
        .header("accept", "application/json")
        .await
        .assert_forbidden();
}

async fn user(app: &Application, email: &'static str) -> app::models::User {
    app.scope(async move || {
        app::models::User::query()
            .filter(app::models::User::email.eq(email))
            .first()
            .await
    })
    .await
    .expect("query")
    .expect("seeded user")
}

/// A token of the seeded admin's own agent, with their role.
async fn admins_agent(app: &Application) -> String {
    app.scope(async || {
        backroom::panel()
            .await?
            .mint(Token::delegated(1, "helper").role("admin"))
            .await
    })
    .await
    .expect("token minted")
    .secret
    .expose()
    .to_owned()
}

/// A token minted through the public kernel API (`PanelRuntime::mint`).
async fn token_for(app: &Application, actor_id: &str, kind: ActorKind, roles: &[&str]) -> String {
    let (_, name) = actor_id.split_once(':').expect("kind:name");
    let token = match kind {
        ActorKind::Agent => Token::agent(name),
        ActorKind::Service => Token::service(name),
        ActorKind::Human => Token::human(name.parse::<i64>().map_or_else(|_| json!(name), |id| json!(id))),
        other => panic!("no token for a {other:?}"),
    }
    .roles(roles.iter().copied())
    .name(actor_id);
    app.scope(async move || backroom::panel().await?.mint(token).await)
        .await
        .expect("token minted")
        .secret
        .expose()
        .to_owned()
}

#[laravel::test(app = crate::common::create)]
async fn moderators_are_not_offered_create_or_delete(app: Application) {
    let agent = moderator_token(&app).await;
    let listed = app
        .post("/api/admin/mcp")
        .token(&agent)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }))
        .header("accept", "application/json, text/event-stream")
        .await;
    listed.assert_ok();
    let names: Vec<String> = listed.json()["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .map(|tool| tool["name"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert!(names.contains(&"articles_update".to_owned()), "{names:?}");
    assert!(!names.contains(&"articles_create".to_owned()), "{names:?}");
    assert!(!names.contains(&"articles_delete".to_owned()), "{names:?}");
    app.post(format!("{API}/resources/articles"))
        .token(&agent)
        .json(json!({ "title": "Draft", "body": "Body" }))
        .await
        .assert_forbidden();

    let export = app
        .get(format!("{API}/resources/articles/export?format=csv"))
        .token(&agent)
        .await;
    export.assert_ok();
    let csv = export.text();
    assert!(
        csv.contains("hello-backroom") && !csv.contains("release-notes-0-1"),
        "{csv}"
    );
}

#[laravel::test(app = crate::common::create)]
async fn every_admin_widget_resolves_and_agents_never_read_the_audit_log(app: Application) {
    let admin = user(&app, "admin@example.com").await;
    let widgets = app
        .get("/admin/api/v2/widgets")
        .acting_as(&admin)
        .header("accept", "application/json")
        .await;
    widgets.assert_ok();
    let entries = widgets.json()["data"].as_array().expect("widgets").clone();
    assert_eq!(
        entries.len(),
        27,
        "thirteen widgets and fourteen dashboard metrics (articles, orders, products)"
    );
    assert!(
        entries
            .iter()
            .any(|entry| entry["id"] == "metric:articles:awaiting_review" && entry["data"]["kind"] == "value"),
        "{entries:?}"
    );
    assert!(
        entries
            .iter()
            .all(|entry| entry.get("data").is_some() && entry.get("error").is_none()),
        "{entries:?}"
    );

    let robot = admins_agent(&app).await;
    app.get(format!("{API}/audit")).token(&robot).await.assert_forbidden();
    // A widget that declares neither what it reads nor `unscoped` is for people: an admin's agent
    // gets the others, never the audit or approvals.
    let seen = app.get(format!("{API}/widgets")).token(&robot).await;
    seen.assert_ok();
    let widgets: Vec<String> = seen.json()["data"]
        .as_array()
        .expect("widgets")
        .iter()
        .filter_map(|entry| entry["id"].as_str())
        .filter(|id| !id.starts_with("metric"))
        .map(str::to_owned)
        .collect();
    assert_eq!(
        widgets,
        [
            "shop-pulse",
            "order-status-strip",
            "slow-report",
            "gift-orders",
            "order-revenue",
            "status-days",
            "price-stock",
            "supplier-products",
            "latest-orders",
            "runtime-health",
            "article-activity"
        ]
    );
}

#[laravel::test(app = crate::common::create)]
async fn expired_requests_are_not_counted_as_waiting(app: Application) {
    let agent = moderator_token(&app).await;
    let draft = article(&app, "hello-backroom").await;
    app.post(format!("{API}/resources/articles/actions/publish"))
        .token(&agent)
        .json(json!({ "target_ids": [draft.id.to_string()] }))
        .await
        .assert_status(202);
    let admin = user(&app, "admin@example.com").await;
    let pending = async |app: &Application| {
        let widgets = app
            .get("/admin/api/v2/widgets")
            .acting_as(&admin)
            .header("accept", "application/json")
            .await;
        let entries = widgets.json()["data"].clone();
        entries
            .as_array()
            .and_then(|entries| entries.iter().find(|entry| entry["id"] == "pending-approvals"))
            .map(|entry| entry["data"]["value"].clone())
            .unwrap_or_default()
    };
    assert_eq!(pending(&app).await, 1);
    app.travel_to(laravel::now().timestamp() + laravel::time::SignedDuration::from_hours(2));
    assert_eq!(pending(&app).await, 0);
}

#[laravel::test(app = crate::common::create)]
async fn a_failed_sign_in_explains_itself_and_sign_out_ends_the_session(app: Application) {
    let form = app.get("/login").await;
    let failed = app
        .post("/login")
        .with_cookies_from(&form)
        .form(json!({ "_token": form_token(&form.text()), "email": "admin@example.com", "password": "wrong" }))
        .await;
    failed.assert_redirect();
    let again = app.get("/login").with_cookies_from(&failed).await;
    assert!(again.text().contains(r#"class="error""#), "{}", again.text());

    let fresh = app.get("/login").await;
    let signed_in = app
        .post("/login")
        .with_cookies_from(&fresh)
        .form(json!({ "_token": form_token(&fresh.text()), "email": "admin@example.com", "password": "password" }))
        .await;
    // With no intended page, sign-in lands in the panel.
    signed_in.assert_redirect_to("/admin");
    let shell = app.get("/admin").with_cookies_from(&signed_in).await;
    assert!(shell.text().contains(r#""logoutUrl":"/logout""#));
    let token = form_token(&app.get("/login").with_cookies_from(&signed_in).await.text());
    let signed_out = app
        .post("/logout")
        .with_cookies_from(&signed_in)
        .header("sec-fetch-site", "cross-site")
        .header("x-csrf-token", &token)
        .await;
    signed_out.assert_redirect_to("/login");
    app.get("/admin")
        .with_cookies_from(&signed_out)
        .await
        .assert_redirect_to("/login");
}

/// The list walkthrough's data: the shop and about 300,000 page views (only this test seeds them).
async fn lists_data(app: &Application) {
    app.scope(async || {
        app::seeders::shop().await?;
        app::seeders::page_views().await
    })
    .await
    .expect("seeded");
}

fn resource<'a>(schema: &'a Value, slug: &str) -> &'a Value {
    schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == slug)
        .expect("resource")
}

#[laravel::test(app = crate::common::create)]
async fn lists_fit_real_tables(app: Application) {
    lists_data(&app).await;
    let admin = token_for(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let ops = token_for(&app, "user:2", ActorKind::Human, &["ops"]).await;
    // A human token acts as a real user (`roles_from`), so the pricing person exists.
    let pricing_id = app
        .scope(async || {
            laravel::model::create!(app::models::User {
                name: "Pricing",
                email: "pricing@example.com",
                password: "password",
                role: "pricing",
            })
            .await
            .map(|user| user.id)
        })
        .await
        .expect("pricing user");
    let pricing = token_for(&app, &format!("user:{pricing_id}"), ActorKind::Human, &["pricing"]).await;
    let moderator = moderator_token(&app).await;
    let get = |raw: &str, path: &str| {
        let app = &app;
        let (raw, path) = (raw.to_owned(), path.to_owned());
        async move { app.get(format!("{API}{path}")).token(&raw).await }
    };

    // The orders home opens on the unpaid view, grouped by status; the API with no arguments
    // returns every order.
    let schema = get(&admin, "/schema").await.json();
    assert_eq!(resource(&schema, "orders")["home"], "?view=unpaid&group_by=status");
    let all = get(&admin, "/resources/orders").await.json();
    let unpaid = get(&admin, "/resources/orders?view=unpaid").await.json();
    assert!(
        all["total"].as_u64() > unpaid["total"].as_u64(),
        "{} {}",
        all["total"],
        unpaid["total"]
    );

    // `/badges` counts unpaid orders.
    let badges = get(&admin, "/badges").await.json();
    assert_eq!(badges["data"]["orders"]["count"], unpaid["total"], "{badges}");
    assert_eq!(badges["data"]["orders"]["view"], "unpaid");

    // A sparse get keeps the key, the title, and the version of a full one.
    let id = all["data"][0]["id"].as_str().expect("id").to_owned();
    let full = get(&admin, &format!("/resources/orders/records/{id}")).await.json();
    let sparse = get(&admin, &format!("/resources/orders/records/{id}?fields=number,status"))
        .await
        .json();
    assert_eq!(sparse["version"], full["version"]);
    let keys: Vec<&str> = sparse["data"]
        .as_object()
        .expect("data")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys, ["id", "number", "status"]);

    // The moderator's MCP list takes a view and a toggle, and is refused a hidden filter.
    let listed = app
        .post("/api/admin/mcp")
        .token(&moderator)
        .json(
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "articles_list",
            "arguments": { "view": "in_review", "filters": { "unassigned": true } } } }),
        )
        .header("accept", "application/json, text/event-stream")
        .await
        .json();
    let text = listed["result"]["content"][0]["text"].as_str().expect("text");
    let result: Value = serde_json::from_str(text).expect("json");
    assert!(result["data"].is_array(), "{result}");
    let pricing_bot = token_for(&app, "agent:pricing-bot", ActorKind::Agent, &["pricing"]).await;
    let refused = app
        .post("/api/admin/mcp")
        .token(&pricing_bot)
        .json(
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "orders_list",
            "arguments": { "filters": { "customer": "x@example.net" } } } }),
        )
        .header("accept", "application/json, text/event-stream")
        .await
        .json();
    let text = refused["result"]["content"][0]["text"].as_str().unwrap_or_default();
    let refusal: Value = serde_json::from_str(text).expect("json");
    assert_eq!(refusal["error"]["code"], "forbidden", "{refusal}");
    assert_eq!(
        refusal["error"]["message"], "You can't filter by `customer`.",
        "the hidden-field answer"
    );

    // Ops sees the customer domain; the pricing role doesn't.
    let ops_rows = get(&ops, "/resources/orders?per_page=50").await.json();
    assert!(
        ops_rows["data"][0]["customer_domain"].is_string(),
        "{}",
        ops_rows["data"][0]
    );
    let pricing_rows = get(&pricing, "/resources/orders?per_page=50").await.json();
    assert!(pricing_rows["data"][0].get("customer_domain").is_none());

    // Page views: a capped total and an exact `has_more`.
    let views = get(&admin, "/resources/page-views").await.json();
    assert_eq!(views["total_exact"], false);
    assert_eq!(views["total"], 10_000);
    assert_eq!(views["has_more"], true);

    // An archived supplier is a 404.
    let archived = app
        .scope(async || {
            app::models::Supplier::query()
                .filter(app::models::Supplier::archived_at.is_not_null())
                .first()
                .await
        })
        .await
        .expect("query")
        .expect("an archived supplier");
    get(&admin, &format!("/resources/suppliers/records/{}", archived.id))
        .await
        .assert_not_found();

    // Searching orders for `A-10` is a prefix search; products for `12` finds product 12, not 112.
    let prefixed = get(&admin, "/resources/orders?q=A-10&per_page=100").await.json();
    let numbers: Vec<&str> = prefixed["data"]
        .as_array()
        .expect("rows")
        .iter()
        .filter_map(|row| row["number"].as_str())
        .collect();
    assert!(!numbers.is_empty(), "orders A-1001… exist: {prefixed}");
    assert!(numbers.iter().all(|number| number.starts_with("A-10")), "{numbers:?}");
    // The twelfth product by id (ids keep counting between tests on a server).
    let first = get(&admin, "/resources/products?sort=id&per_page=12").await.json();
    let twelfth = first["data"][11]["id"].as_i64().expect("a twelfth product");
    let wider: i64 = format!("1{twelfth}").parse().expect("id");
    let products = get(&admin, &format!("/resources/products?q={twelfth}")).await.json();
    let ids: Vec<i64> = products["data"]
        .as_array()
        .expect("rows")
        .iter()
        .filter_map(|row| row["id"].as_i64())
        .collect();
    assert!(ids.contains(&twelfth) && !ids.contains(&wider), "{ids:?}");
    let hits = get(&admin, &format!("/search?q={twelfth}")).await.json();
    assert!(
        hits["data"]
            .as_array()
            .expect("hits")
            .iter()
            .any(|hit| hit["id"] == twelfth),
        "{hits}"
    );

    // An export of page views streams every row for an admin and is the bounded 422 for the
    // moderator (an agent past its export limit); the audit log has the one completed export. The
    // `backroom export` CLI over the same contract is covered in `backroom-cli`'s tests.
    let streamed = get(&admin, "/resources/page-views/export?format=jsonl").await;
    streamed.assert_ok();
    let lines = streamed.text().lines().filter(|line| !line.is_empty()).count();
    assert!(lines > 10_000, "{lines}");
    let refused = get(&moderator, "/resources/page-views/export?format=jsonl").await;
    refused.assert_status(422);
    let body = refused.text();
    assert!(
        body.contains("validation_failed") && body.contains("more than 10,000 rows"),
        "{body}"
    );
    let audit = get(&admin, "/audit?event=resource.exported").await.json();
    let rows: Vec<(Value, Value)> = audit["data"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| (row["outcome"].clone(), row["after"]["rows"].clone()))
        .collect();
    assert_eq!(rows, [(json!("ok"), json!(lines))], "the refused export isn't audited");

    // The seeded page views and orders fill every new chart.
    let metrics = get(&admin, "/metrics/page-views").await.json();
    let item = |name: &str| {
        metrics["data"]
            .as_array()
            .and_then(|items| items.iter().find(|item| item["metric"] == name))
            .unwrap_or_else(|| panic!("{name}: {metrics}"))
            .clone()
    };
    let today = item("views_today");
    assert_eq!(today["data"]["x"]["type"], "instant", "{today}");
    assert_ne!(today["data"]["total"], json!(0), "{today}");
    assert_eq!(today["period"]["timezone"], "Europe/Amsterdam", "{today}");
    let visitors = item("visitors");
    assert_eq!(
        visitors["data"]["value"],
        json!(15),
        "every seeded user visits within a week: {visitors}"
    );
    let paths = item("top_paths");
    assert_eq!(
        paths["data"]["categories"].as_array().map(Vec::len),
        Some(8),
        "seven paths and Other, in eight slots: {paths}"
    );
    let referrers = item("referrers");
    let labels: Vec<&str> = referrers["data"]["series"]
        .as_array()
        .expect("series")
        .iter()
        .filter_map(|series| series["label"].as_str())
        .collect();
    assert_eq!(labels.len(), 5, "five slots: Empty, three hosts and Other: {referrers}");
    assert!(labels.contains(&"Empty") && labels.contains(&"Other"), "{labels:?}");

    let customers = get(&admin, "/metrics/orders/customers").await.json();
    assert_ne!(customers["data"]["data"]["total"], json!(0), "{customers}");
    let strip = get(&admin, "/resources/orders/list-widgets?view=unpaid").await.json();
    let strip = strip["data"].as_array().unwrap_or_else(|| panic!("{strip}")).clone();
    assert_eq!(strip.len(), 2, "{strip:?}");
    for widget in &strip {
        assert!(widget.get("error").is_none(), "{widget}");
    }
    // The synced strip counts the unpaid view's rows.
    assert_eq!(
        strip[0]["data"]["stats"][0]["card"]["value"], unpaid["total"],
        "{}",
        strip[0]
    );

    // The stacked status chart's header total counts every status.
    let days = get(&admin, "/widgets/status-days").await.json();
    let chart = &days["data"]["data"];
    let number = |value: &Value| {
        value
            .as_i64()
            .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
            .unwrap_or(0)
    };
    let totals: i64 = chart["totals"]
        .as_array()
        .unwrap_or_else(|| panic!("{days}"))
        .iter()
        .map(number)
        .sum();
    assert!(totals > 0, "{days}");
    assert_eq!(number(&chart["total"]), totals, "{days}");
}

/// The ids of a manifest's `dashboard.items`.
fn dashboard_ids(schema: &Value) -> Vec<String> {
    schema["dashboard"]["items"]
        .as_array()
        .expect("dashboard items")
        .iter()
        .filter_map(|item| item["id"].as_str().map(str::to_owned))
        .collect()
}

/// The dashboard layout, widget visibility through roles, agents and declared reads, the
/// item universe on every surface.
#[laravel::test(app = crate::common::create)]
async fn the_dashboard_follows_the_builder_and_each_widgets_reads(app: Application) {
    let admin = user(&app, "admin@example.com").await;
    let schema = app
        .get("/admin/api/v2/schema")
        .acting_as(&admin)
        .header("accept", "application/json")
        .await
        .json();
    let restock = &schema["dashboard"]["resource_lists"][0];
    assert_eq!(restock["query"], "view=restock");
    assert_eq!(restock["columns"], json!(["name", "sku", "stock"]));
    let ids = dashboard_ids(&schema);
    assert_eq!(
        ids[..8],
        [
            "governance:waiting",
            "governance:agent_actions",
            "governance:refused",
            "governance:active_tokens",
            "shop-pulse",
            "metric:orders:revenue",
            "order-status-strip",
            "pending-approvals",
        ],
        "governance first, then the builder's order: {ids:?}"
    );
    let rest = ids
        .iter()
        .position(|id| id == "runtime-health")
        .expect("runtime health")
        + 1;
    assert_eq!(
        ids[rest..rest + 5],
        [
            "metric:articles:published",
            "metric:products:on_sale",
            "metric:products:running_low",
            "metric:products:units_in_stock",
            "metric:products:average_price"
        ],
        "`.rest()` adds what isn't placed where it stands (the published chart), and the builder's \
         items after it follow it: {ids:?}"
    );
    assert_eq!(
        ids[ids.len() - 3..],
        [
            "metric:orders:revenue_per_week",
            "article-activity",
            "recent-audit-events"
        ],
        "the builder's items after `.rest()` follow it"
    );
    let items = schema["dashboard"]["items"].as_array().expect("items");
    let audit = items
        .iter()
        .find(|item| item["id"] == "recent-audit-events")
        .expect("audit");
    assert_eq!((&audit["span"], &audit["rows"]), (&json!("full"), &json!(3)));
    let daily = items
        .iter()
        .find(|item| item["id"] == "metric:orders:daily_revenue")
        .expect("daily");
    assert_eq!(
        (&daily["span"], &daily["rows"], &daily["shape"]),
        (&json!(2), &json!(2), &json!("chart"))
    );
    let weekly = items
        .iter()
        .find(|item| item["id"] == "metric:orders:revenue_per_week")
        .expect("revenue per week");
    assert_eq!(weekly["span"], 2, "a size set after `.rest()` applies");
    assert_eq!(schema["dashboard"]["columns"], 4);
    assert_eq!(schema["dashboard"]["poll"], 60);

    // An ops bot and an admin's agent see `order_revenue` (their policy lets them read what it
    // declares) and `runtime_health` (`unscoped`), never `pending_approvals`, which declares neither.
    let ops_bot = token_for(&app, "agent:ops-bot", ActorKind::Agent, &["ops"]).await;
    for agent in [&ops_bot, &admins_agent(&app).await] {
        let ids = dashboard_ids(&app.get(format!("{API}/schema")).token(agent).await.json());
        assert!(ids.contains(&"order-revenue".to_owned()), "{ids:?}");
        assert!(ids.contains(&"runtime-health".to_owned()), "{ids:?}");
        assert!(!ids.contains(&"pending-approvals".to_owned()), "{ids:?}");
    }
    let moderator = moderator_token(&app).await;
    let ids = dashboard_ids(&app.get(format!("{API}/schema")).token(&moderator).await.json());
    for hidden in ["order-revenue", "runtime-health", "pending-approvals"] {
        assert!(!ids.contains(&hidden.to_owned()), "{hidden}: {ids:?}");
    }

    // One item: a chart of 14 days in euros for the ops bot; 404 for the moderator, and for a
    // hidden widget before its bogus range is read.
    let revenue = app
        .get(format!("{API}/widgets/order-revenue?range=14d"))
        .token(&ops_bot)
        .await;
    revenue.assert_ok();
    let chart = revenue.json()["data"]["data"].clone();
    assert_eq!(chart["kind"], "chart");
    assert_eq!(chart["categories"].as_array().map(Vec::len), Some(14));
    assert_eq!(
        chart["format"],
        json!({ "type": "currency", "code": "EUR", "minor_units": true })
    );
    app.get(format!("{API}/widgets/order-revenue?range=14d"))
        .token(&moderator)
        .await
        .assert_not_found();
    app.get(format!("{API}/widgets/pending-approvals?range=bogus"))
        .token(&ops_bot)
        .await
        .assert_not_found();

    // A dashboard metric by its item id answers like the list's entry for it.
    let one = app
        .get("/admin/api/v2/widgets/metric%3Aorders%3Arevenue")
        .acting_as(&admin)
        .header("accept", "application/json")
        .await;
    one.assert_ok();
    let mut listed = app
        .get("/admin/api/v2/widgets?ids=metric:orders:revenue")
        .acting_as(&admin)
        .header("accept", "application/json")
        .await
        .json()["data"][0]
        .clone();
    let mut one = one.json()["data"].clone();
    for item in [&mut one, &mut listed] {
        item.as_object_mut().expect("item").remove("computed_at");
    }
    assert_eq!(one, listed);

    // MCP `widgets`: structured items, one text line per item.
    let call = app
        .post("/api/admin/mcp")
        .token(&ops_bot)
        .json(json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "widgets", "arguments": { "ids": ["order-revenue"], "range": "14d" } },
        }))
        .header("accept", "application/json, text/event-stream")
        .await;
    call.assert_ok();
    let result = call.json()["result"].clone();
    assert_eq!(
        result["structuredContent"]["items"][0]["id"], "order-revenue",
        "{result}"
    );
    assert!(result["structuredContent"]["items"][0].get("actors").is_none());
    let text = result["content"][0]["text"].as_str().unwrap_or_default();
    assert!(
        text.starts_with("Order revenue (14 days): 14 daily buckets × 1 series, total "),
        "{text}"
    );
    assert!(text.ends_with(" EUR"), "{text}");
}

// --- Relations in the demo ------------------------------------------------------------------------

/// The relations walkthrough's data: the shop, then its relations (tags, "see also" links, product
/// categories, two trashed products and one taken off sale after it sold).
async fn relations_data(app: &Application) {
    app.scope(async || {
        app::seeders::shop().await?;
        app::seeders::relations().await
    })
    .await
    .expect("seeded");
}

/// A product by SKU, trashed or not.
async fn product_by_sku(app: &Application, sku: &'static str) -> app::models::Product {
    use app::models::Product;
    app.scope(async move || Product::query().filter(Product::sku.eq(sku)).first().await)
        .await
        .expect("query")
        .expect("seeded product")
}

/// The newest of the product's orders.
async fn newest_order_of(app: &Application, product_id: i64) -> app::models::Order {
    use app::models::Order;
    app.scope(async move || {
        Order::query()
            .filter(Order::product_id.eq(product_id))
            .order_by(Order::placed_on.desc())
            .first()
            .await
    })
    .await
    .expect("query")
    .expect("an order of the product")
}

/// A tag's key by name.
async fn tag_id(app: &Application, name: &'static str) -> i64 {
    use app::models::Tag;
    app.scope(async move || Tag::query().filter(Tag::name.eq(name)).first().await)
        .await
        .expect("query")
        .expect("seeded tag")
        .id
}

/// A list's rows.
fn rows(page: &Value) -> &[Value] {
    page["data"].as_array().map_or(&[], Vec::as_slice)
}

/// A list's `key` column, as text.
fn column(page: &Value, key: &str) -> Vec<String> {
    rows(page)
        .iter()
        .map(|row| row[key].as_str().map_or_else(|| row[key].to_string(), str::to_owned))
        .collect()
}

/// The row whose `name` is `name`.
fn named(page: &Value, name: &str) -> Value {
    rows(page)
        .iter()
        .find(|row| row["name"] == name)
        .cloned()
        .unwrap_or_else(|| panic!("no {name} in {page}"))
}

/// Dotted columns, counts and sums, tags, related articles, the latest panel and the
/// categories tab, each read inside the viewer's own scope.
#[laravel::test(app = crate::common::create)]
async fn relations_read_inside_each_viewers_scope(app: Application) {
    relations_data(&app).await;
    let admin = token_for(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let ops = token_for(&app, "user:2", ActorKind::Human, &["ops"]).await;
    let moderator = moderator_token(&app).await;
    let get = |raw: &str, path: &str| {
        let app = &app;
        let (raw, path) = (raw.to_owned(), path.to_owned());
        async move {
            let response = app.get(format!("{API}{path}")).token(&raw).await;
            response.assert_ok();
            response.json()
        }
    };

    // Dotted columns: orders show their product's name and its supplier's (two hops), sort by the
    // name, and search both.
    // Sorts read live products only, so the trashed products' orders (whose names an admin still
    // reads) sort with the empty names, first.
    let sorted = get(&admin, "/resources/orders?sort=product_name&per_page=200").await;
    let names = column(&sorted, "product_name");
    assert!(
        !names.is_empty() && names.iter().all(|name| name != "null"),
        "{names:?}"
    );
    // They sort as empty names: first on SQLite and MySQL, last on PostgreSQL, where
    // this first page holds none of them, and a descending sort starts with them instead.
    let trashed_names = ["Enamel pin set", "Sage side table"];
    let trashed = |name: &String| trashed_names.contains(&name.as_str());
    let live = names.iter().position(|name| !trashed(name));
    let (first, rest) = names.split_at(live.unwrap_or(names.len()));
    assert!(!rest.is_empty(), "{names:?}");
    assert_eq!(first.is_empty(), app::testing::nulls_last(), "{names:?}");
    assert!(!rest.iter().any(trashed), "{names:?}");
    assert!(
        rest.windows(2).all(|pair| pair[0] <= pair[1]),
        "sorted by the product's name: {rest:?}"
    );
    let descending = get(&admin, "/resources/orders?sort=-product_name&per_page=200").await;
    let descending = column(&descending, "product_name");
    let first_live = descending.iter().find(|name| !trashed(name));
    assert_eq!(first_live.map(String::as_str), Some("Wool throw"), "{descending:?}");
    let mugs = get(&admin, "/resources/orders?q=Stoneware&per_page=100").await;
    assert!(!rows(&mugs).is_empty(), "{mugs}");
    assert!(
        rows(&mugs).iter().all(|row| row["product_name"] == "Stoneware mug"),
        "{mugs}"
    );
    let paper = get(
        &admin,
        "/resources/orders?q=Paperworks&per_page=100&fields=number,supplier_name",
    )
    .await;
    assert!(!rows(&paper).is_empty(), "{paper}");
    assert!(
        rows(&paper).iter().all(|row| row["supplier_name"] == "Paperworks Co."),
        "{paper}"
    );

    // `ops` lists only products on sale and has no trash access: the trashed product's orders and
    // the off-sale product's show it no name, while the admin (who may restore products) reads
    // both. The orders themselves are the same for both.
    let trashed = product_by_sku(&app, app::seeders::TRASHED[0]).await;
    assert!(trashed.deleted_at.is_some() && trashed.active);
    let off_sale = product_by_sku(&app, app::seeders::OFF_SALE).await;
    assert!(off_sale.deleted_at.is_none() && !off_sale.active);
    for (product, name) in [(&trashed, "Enamel pin set"), (&off_sale, "Wool throw")] {
        let order = newest_order_of(&app, product.id).await;
        let path = format!("/resources/orders/records/{}", order.id);
        assert_eq!(get(&admin, &path).await["data"]["product_name"], name);
        let seen = get(&ops, &path).await;
        assert_eq!(seen["data"]["product_name"], Value::Null, "{seen}");
        assert_eq!(
            seen["data"]["product_id"],
            json!(product.id),
            "the key is the order's own"
        );
    }
    let throws = get(&ops, "/resources/orders?q=Wool%20throw&per_page=100").await;
    assert_eq!(throws["total"], 0, "search stays inside ops' products: {throws}");

    // Counts are of what each viewer can see, and never of trashed rows: Northwind's off-sale throw
    // counts for the admin, not for ops; Brightline's trashed pin set counts for neither.
    let admin_suppliers = get(&admin, "/resources/suppliers?sort=-products&per_page=50").await;
    let ops_suppliers = get(&ops, "/resources/suppliers?sort=-products&per_page=50").await;
    let counts: Vec<i64> = rows(&admin_suppliers)
        .iter()
        .filter_map(|row| row["products"].as_i64())
        .collect();
    assert_eq!(counts.len(), rows(&admin_suppliers).len(), "{admin_suppliers}");
    assert!(
        counts.windows(2).all(|pair| pair[0] >= pair[1]),
        "sorted by the count: {counts:?}"
    );
    let northwind = (
        named(&admin_suppliers, "Northwind Textiles"),
        named(&ops_suppliers, "Northwind Textiles"),
    );
    assert_eq!(
        (&northwind.0["products"], &northwind.1["products"]),
        (&json!(4), &json!(3))
    );
    assert!(
        northwind.1["units_in_stock"].as_i64() < northwind.0["units_in_stock"].as_i64(),
        "{northwind:?}"
    );
    assert_eq!(
        named(&admin_suppliers, "Brightline Goods")["products"],
        3,
        "the trashed pin set isn't counted"
    );

    // Users count the articles they wrote.
    let ada = get(&admin, "/resources/users/records/1").await;
    assert_eq!(ada["data"]["articles"], 3, "{ada}");

    // Tags: keys on the row with labels beside them, a `has` filter ([trim-1]: the SPA's filter
    // bar offers it as a chip), the `featured_tag` toggle, and the "Untagged" view.
    let (agents, security) = (tag_id(&app, "agents").await, tag_id(&app, "security").await);
    let guardrails = article(&app, "agents-with-guardrails").await;
    let record = get(&admin, &format!("/resources/articles/records/{}", guardrails.id)).await;
    let keys = record["data"]["tags"].as_array().cloned().unwrap_or_default();
    assert!(!keys.is_empty(), "{record}");
    for key in &keys {
        assert!(
            record["labels"]["tags"][key.to_string()].is_string(),
            "a label per tag: {record}"
        );
    }
    let tagged = get(
        &admin,
        &format!("/resources/articles?filter[tags][has]={agents},{security}"),
    )
    .await;
    assert!(!rows(&tagged).is_empty(), "{tagged}");
    for row in rows(&tagged) {
        let keys = row["tags"].as_array().expect("tags are on the index");
        assert!(
            keys.contains(&json!(agents)) || keys.contains(&json!(security)),
            "{row}"
        );
    }
    let without = get(&admin, &format!("/resources/articles?filter[tags][has_none]={agents}")).await;
    assert!(!rows(&without).is_empty(), "{without}");
    assert!(
        rows(&without)
            .iter()
            .all(|row| !row["tags"].as_array().expect("tags").contains(&json!(agents)))
    );
    let featured = get(&admin, "/resources/articles?filter[featured_tag]=true").await;
    assert!(featured["total"].as_u64() > Some(0), "{featured}");
    let untagged = get(&admin, "/resources/articles?view=untagged").await;
    assert_eq!(column(&untagged, "slug"), ["hello-backroom"], "{untagged}");
    // The moderator agent reads tags and the featured toggle (both opted in for agents), but not
    // the "Untagged" view (people only).
    let seen = get(&moderator, &format!("/resources/articles/records/{}", guardrails.id)).await;
    assert_eq!(seen["data"]["tags"], json!(keys), "{seen}");
    get(&moderator, "/resources/articles?filter[featured_tag]=true").await;
    app.get(format!("{API}/resources/articles?view=untagged"))
        .token(&moderator)
        .await
        .assert_forbidden();

    // Related articles (a read-only self-relation) and the author's email (admins only).
    let notes = article(&app, "release-notes-0-1").await;
    let record = get(&admin, &format!("/resources/articles/records/{}", notes.id)).await;
    assert_eq!(record["data"]["related_articles"], json!([guardrails.id]), "{record}");
    assert_eq!(record["data"]["author_email"], "admin@example.com");
    assert!(seen["data"].get("author_email").is_none(), "{seen}");

    // The latest panel ([trim-2]: the SPA shows it on Details): the manifest publishes the child
    // list's query as a template, and running it returns the product's latest order.
    let schema = get(&admin, "/schema").await;
    let products = resource(&schema, "products");
    let related = products["related"].as_array().cloned().unwrap_or_default();
    let panel = related
        .iter()
        .find(|list| list["kind"] == "latest")
        .unwrap_or_else(|| panic!("a latest panel: {products}"));
    assert_eq!(
        (&panel["label"], &panel["resource"]),
        (&json!("Latest order"), &json!("orders"))
    );
    let template = panel["query_template"].as_str().unwrap_or_default();
    assert_eq!(template, "filter[product_id][eq]={key}&sort=-placed_on&per_page=1");
    let mug = product_by_sku(&app, "CER-0201").await;
    let query = template.replace("{key}", &mug.id.to_string());
    let latest = get(&admin, &format!("/resources/orders?{query}")).await;
    let newest = newest_order_of(&app, mug.id).await;
    assert_eq!(rows(&latest).len(), 1, "{latest}");
    assert_eq!(rows(&latest)[0]["placed_on"], json!(newest.placed_on.to_string()));

    // The categories tab: the product's categories with their pivot columns. The inverse side
    // (read-only) lists the category's products, and categories count theirs.
    assert!(
        related
            .iter()
            .any(|list| list["kind"] == "many" && list["relation"] == "categories"),
        "{products}"
    );
    let tab = get(
        &admin,
        &format!("/resources/products/records/{}/relations/categories", mug.id),
    )
    .await;
    assert_eq!(column(&tab, "name"), ["Kitchen"], "{tab}");
    let kitchen = rows(&tab)[0]["id"].to_string();
    assert_eq!(tab["pivot"][&kitchen]["position"], 2, "the towel came first: {tab}");
    assert!(tab["pivot"][&kitchen]["created_at"].is_string(), "{tab}");
    let inverse = get(
        &admin,
        &format!("/resources/categories/records/{kitchen}/relations/products?per_page=50"),
    )
    .await;
    assert!(
        column(&inverse, "name").contains(&"Stoneware mug".to_owned()),
        "{inverse}"
    );
    let categories = get(&admin, "/resources/categories?per_page=50").await;
    let gifts = named(&categories, "Gifts");
    assert!(
        gifts["product_count"].as_i64() > gifts["featured_products"].as_i64(),
        "the trashed pin set isn't counted, and fewer are on sale: {gifts}"
    );
    assert_eq!(named(&categories, "Engineering")["product_count"], 0);
}

/// A category's key by name.
async fn category_id(app: &Application, name: &'static str) -> i64 {
    use app::models::Category;
    app.scope(async move || Category::query().filter(Category::name.eq(name)).first().await)
        .await
        .expect("query")
        .expect("seeded category")
        .id
}

/// The distinct parents (`column`) of a pivot's rows.
async fn linked_parents(app: &Application, table: &'static str, column: &'static str) -> usize {
    app.scope(async move || {
        let rows = laravel::db::table(table).select([column]).into_query().select().await?;
        rows.iter()
            .map(|row| row.try_get::<i64>(0))
            .collect::<laravel::Result<std::collections::BTreeSet<_>>>()
    })
    .await
    .expect("pivot rows")
    .len()
}

/// The last position in a category (`0` when it's empty).
async fn last_position(app: &Application, category: i64) -> i64 {
    app.scope(async move || {
        laravel::db::table("category_product")
            .filter(laravel::db::col("category_id").eq(category))
            .max::<i64>("position")
            .await
    })
    .await
    .expect("max position")
    .unwrap_or(0)
}

/// The relations walkthrough, the write side. Seeding wrote the tags and placements through the kernel,
/// so each is a `relation.attached` row, and the "see also" links (laravel's `attach`, the one
/// exception) aren't. The moderator agent tags an article with a delta; an admin attaches a
/// category on a product's categories tab and the products' `after_attach` hook puts it in the
/// category's next free slot; `pricing-bot`'s attach runs at once, while the detach by Ada's own
/// agent (the pivot holds data) answers `202` and runs when she confirms it; and each write is a
/// relation audit row.
/// No step here belongs to a trim: they are API calls, and the field editor and the tab's
/// Attach / Detach that send them aren't trimmable.
#[laravel::test(app = crate::common::create)]
async fn relations_write_through_the_kernel_with_a_hook_a_confirmation_and_audit_rows(app: Application) {
    relations_data(&app).await;
    let admin = token_for(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let moderator = moderator_token(&app).await;
    let pricing = token_for(&app, "agent:pricing-bot", ActorKind::Agent, &["pricing"]).await;
    let get = |raw: &str, path: &str| {
        let app = &app;
        let (raw, path) = (raw.to_owned(), path.to_owned());
        async move {
            let response = app.get(format!("{API}{path}")).token(&raw).await;
            response.assert_ok();
            response.json()
        }
    };
    let audit = |event: &'static str, slug: &'static str, id: i64| {
        let get = &get;
        let admin = admin.clone();
        async move {
            let page = get(
                &admin,
                &format!("/audit?event={event}&resource={slug}&record={id}&per_page=100"),
            )
            .await;
            let mut rows = rows(&page).to_vec();
            rows.reverse();
            rows
        }
    };

    // Seeding: one `relation.attached` row per tagged article and per placed product, by Ada.
    for (slug, table, column) in [
        ("articles", "article_tag", "article_id"),
        ("products", "category_product", "product_id"),
    ] {
        let page = get(
            &admin,
            &format!("/audit?event=relation.attached&resource={slug}&per_page=1"),
        )
        .await;
        assert_eq!(
            page["total"],
            json!(linked_parents(&app, table, column).await),
            "{slug}: {page}"
        );
        assert_eq!(rows(&page)[0]["actor_id"], "user:1", "{page}");
    }
    let guardrails = article(&app, "agents-with-guardrails").await;
    let seeded = audit("relation.attached", "articles", guardrails.id).await;
    let tags = get(&admin, &format!("/resources/articles/records/{}", guardrails.id)).await["data"]["tags"].clone();
    assert_eq!(seeded.len(), 1, "{seeded:?}");
    assert_eq!(seeded[0]["after"]["relation"], "tags");
    assert_eq!(seeded[0]["after"]["ids"], tags);

    // The moderator agent tags the article in review with a delta (`articles_update`'s `tags`).
    let security = tag_id(&app, "security").await;
    assert!(!tags.as_array().expect("tags").contains(&json!(security)), "{tags}");
    let tagged = app
        .patch(format!("{API}/resources/articles/records/{}", guardrails.id))
        .token(&moderator)
        .json(json!({ "tags": { "add": [security] } }))
        .await;
    tagged.assert_ok();
    assert!(
        tagged.json()["data"]["tags"]
            .as_array()
            .expect("tags")
            .contains(&json!(security)),
        "{}",
        tagged.text()
    );
    let rows_now = audit("relation.attached", "articles", guardrails.id).await;
    let last = rows_now.last().expect("the moderator's row");
    assert_eq!(
        (&last["actor_id"], &last["after"]["ids"]),
        (&json!("agent:moderator-agent"), &json!([security]))
    );

    // An admin attaches Gifts to the mug on its categories tab (what the tab's Attach sends): the
    // hook puts the mug after Gifts' last product.
    let mug = product_by_sku(&app, "CER-0201").await;
    let (kitchen, gifts, home) = (
        category_id(&app, "Kitchen").await,
        category_id(&app, "Gifts").await,
        category_id(&app, "Home").await,
    );
    let builtin = |token: &str, op: &str, category: i64| {
        app.post(format!("{API}/resources/products/actions/%40{op}.categories"))
            .token(token)
            .json(json!({ "target_ids": [mug.id.to_string()], "input": { "ids": [category] } }))
    };
    let slot = last_position(&app, gifts).await + 1;
    let attached = builtin(&admin, "attach", gifts).await;
    attached.assert_ok();
    assert_eq!(
        attached.json()["result"]["attached"],
        json!([gifts]),
        "{}",
        attached.text()
    );
    let tab = get(
        &admin,
        &format!("/resources/products/records/{}/relations/categories", mug.id),
    )
    .await;
    assert_eq!(
        tab["pivot"][gifts.to_string()]["position"],
        slot,
        "the next free slot: {tab}"
    );
    assert!(tab["pivot"][gifts.to_string()]["created_at"].is_string(), "{tab}");

    // `pricing-bot`'s attach runs at once. The detach by Ada's own agent waits for her, since the
    // pivot holds data, and runs, as the agent, once she confirms it.
    let helper = app
        .scope(async || {
            let token = Token::delegated(1, "catalog").role("admin").mode(AccessMode::Standard);
            backroom::panel().await?.mint(token).await
        })
        .await
        .expect("minted")
        .secret
        .expose()
        .to_owned();
    let slot = last_position(&app, home).await + 1;
    builtin(&pricing, "attach", home).await.assert_ok();
    let tab = get(
        &admin,
        &format!("/resources/products/records/{}/relations/categories", mug.id),
    )
    .await;
    assert_eq!(tab["pivot"][home.to_string()]["position"], slot, "{tab}");
    let asked = builtin(&helper, "detach", kitchen).await;
    asked.assert_status(202);
    assert_eq!(asked.json()["status"], "pending_approval", "{}", asked.text());
    let approval = asked.json()["approval_id"].as_str().expect("an approval id").to_owned();
    let tab = get(
        &admin,
        &format!("/resources/products/records/{}/relations/categories", mug.id),
    )
    .await;
    assert_eq!(
        column(&tab, "name"),
        ["Kitchen", "Home", "Gifts"],
        "nothing changed yet, in the categories' own order: {tab}"
    );
    let ada = user(&app, "admin@example.com").await;
    let approved = app
        .post(format!("/admin/api/v2/approvals/{approval}/approve"))
        .acting_as(&ada)
        .json(json!({ "reason": "Kitchen is for tableware only." }))
        .await;
    approved.assert_ok();
    assert_eq!(approved.json()["data"]["status"], "executed", "{}", approved.text());
    let tab = get(
        &admin,
        &format!("/resources/products/records/{}/relations/categories", mug.id),
    )
    .await;
    assert_eq!(column(&tab, "name"), ["Home", "Gifts"], "{tab}");

    // The mug's relation audit rows: Ada's seeding and attach, the bot's attach, and the confirmed
    // detach, recorded as her agent's with who confirmed it.
    let attached = audit("relation.attached", "products", mug.id).await;
    let who: Vec<(&Value, &Value)> = attached
        .iter()
        .map(|row| (&row["actor_id"], &row["after"]["ids"]))
        .collect();
    assert_eq!(
        who,
        [
            (&json!("user:1"), &json!([kitchen])),
            (&json!("user:1"), &json!([gifts])),
            (&json!("agent:pricing-bot"), &json!([home])),
        ]
    );
    let detached = audit("relation.detached", "products", mug.id).await;
    assert_eq!(detached.len(), 1, "{detached:?}");
    let row = &detached[0];
    assert_eq!(
        row["after"],
        json!({ "relation": "categories", "ids": [kitchen], "titles": { kitchen.to_string(): "Kitchen" } }),
        "titles are added for the reader: {row}"
    );
    assert_eq!(
        (&row["actor_id"], &row["requested_by_id"], &row["approved_by_id"]),
        (
            &json!("agent:user:1/catalog"),
            &json!("agent:user:1/catalog"),
            &json!("user:1")
        )
    );
}

// --- Rich and reactive forms in the demo -----------------------------------------------------------

/// A field of a manifest resource by name.
fn field_of<'a>(resource: &'a Value, name: &str) -> &'a Value {
    resource["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["x-admin"]["name"] == name)
        .unwrap_or_else(|| panic!("no field {name}"))
}

/// An order by number.
async fn order_numbered(app: &Application, number: &'static str) -> app::models::Order {
    use app::models::Order;
    app.scope(async move || Order::query().filter(Order::number.eq(number)).first().await)
        .await
        .expect("query")
        .expect("seeded order")
}

/// The first order matching `gift` and `status`, newest first.
async fn some_order(app: &Application, gift: bool, status: app::models::OrderStatus) -> app::models::Order {
    use app::models::Order;
    app.scope(async move || {
        Order::query()
            .filter(Order::gift.eq(gift) & Order::status.eq(status) & Order::number.ne("A-1002"))
            .order_by(Order::placed_on.desc())
            .first()
            .await
    })
    .await
    .expect("query")
    .expect("a seeded order")
}

/// Signs `email` in through the login form: the session's cookies, and its CSRF token.
async fn signed_in(app: &Application, email: &str) -> (laravel::testing::TestResponse, String) {
    let guest = app.get("/admin").await;
    let form = app.get("/login").with_cookies_from(&guest).await;
    let session = app
        .post("/login")
        .with_cookies_from(&form)
        .form(json!({ "_token": form_token(&form.text()), "email": email, "password": "password" }))
        .await;
    session.assert_redirect_to("/admin");
    let page = app.get("/login").with_cookies_from(&session).await;
    let csrf = form_token(&page.text());
    (session, csrf)
}

/// The identity `session`'s shell was rendered for (every session request carries it).
async fn identity(app: &Application, session: &laravel::testing::TestResponse) -> String {
    let shell = app.get("/admin").with_cookies_from(session).await;
    shell.assert_ok();
    let html = shell.text();
    let start = html.find(r#""identity":""#).expect("an identity") + r#""identity":""#.len();
    html[start..start + html[start..].find('"').expect("closing quote")].to_owned()
}

/// `error.paths` of a `422`, as `(field, path, message)`.
fn problems(body: &Value) -> Vec<(String, Value, String)> {
    body["error"]["paths"]
        .as_array()
        .map(|paths| {
            paths
                .iter()
                .map(|entry| {
                    (
                        entry["field"].as_str().unwrap_or_default().to_owned(),
                        entry["path"].clone(),
                        entry["message"].as_str().unwrap_or_default().to_owned(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Rich forms, one step per row: every shape with its layout on products, Markdown, a struct, a toggle
/// and required-when-shown on articles, clearing and its refusal on orders, a `Date` toggle and a
/// single-column panel on suppliers, a Markdown action input, and the seeded legacy values. These
/// are API steps; the SPA editors they stand for carry their trim tags.
#[laravel::test(app = crate::common::create)]
async fn rich_forms_show_every_shape_condition_and_layout(app: Application) {
    relations_data(&app).await;
    let admin = token_for(&app, "user:1", ActorKind::Human, &["admin"]).await;
    // Ops people write orders only in the panel (an ops token only reads), so they use the session.
    let (ops, csrf) = signed_in(&app, "ops@example.com").await;
    let identity = identity(&app, &ops).await;
    let ops_patch = |path: String, body: Value| {
        let (app, ops, csrf, identity) = (&app, &ops, csrf.clone(), &identity);
        async move {
            app.patch(format!("/admin/api/v2{path}"))
                .with_cookies_from(ops)
                .header("x-backroom-identity", identity)
                .header("x-csrf-token", &csrf)
                .header("accept", "application/json")
                .json(body)
                .await
        }
    };
    let schema = app.get(format!("{API}/schema")).token(&admin).await;
    schema.assert_ok();
    let schema = schema.json();

    // Products: two tabs, a three-column "Basics", the "Status" aside and a collapsed "Internal"
    // with its description ([trim-4]: the collapse and the description are presentation).
    let products = resource(&schema, "products");
    let layout = &products["layout"];
    assert_eq!(
        layout["tabs"],
        json!([{ "key": "catalog", "label": "Catalog" }, { "key": "attributes", "label": "Attributes" }])
    );
    let panel = |name: &str| {
        layout["panels"]
            .as_array()
            .expect("panels")
            .iter()
            .find(|panel| panel["name"] == name)
            .cloned()
            .unwrap_or_else(|| panic!("no panel {name}: {layout}"))
    };
    assert_eq!(
        (&panel("Basics")["columns"], &panel("Basics")["tab"]),
        (&json!(3), &json!("catalog"))
    );
    assert_eq!(panel("Status")["aside"], true);
    assert_eq!(
        (&panel("Internal")["collapsed"], &panel("Internal")["description"]),
        (&json!(true), &json!("Admins only. Never shown to agents or services."))
    );
    assert_eq!(layout["wide"], true, "tabs and an aside make the form wide");
    // Pricing, with the restock times as an untitled group under it, beside a one-column
    // Inventory: one row of two stacks, 3:2.
    let place = |stack: u8, weight: u8| json!({ "key": "row-1", "stack": stack, "weight": weight });
    assert_eq!(panel("Pricing")["row"], place(0, 3));
    assert_eq!(
        (&panel("restock")["group"], &panel("restock")["row"]),
        (&json!(true), &place(0, 3))
    );
    assert_eq!(
        (&panel("Inventory")["row"], &panel("Inventory")["columns"]),
        (&place(1, 2), &json!(1))
    );
    for (name, home) in [
        ("price", "Pricing"),
        ("restock_cutoff", "restock"),
        ("next_delivery_at", "restock"),
        ("stock", "Inventory"),
    ] {
        assert_eq!(field_of(products, name)["x-admin"]["panel"], home, "{name}");
    }
    // Every shape ([trim-1]: key-value's editor; [trim-2]: the repeater's reordering), the toggle,
    // and `specs` still raw JSON for contrast.
    let kinds: Vec<(&str, &Value)> = ["variants", "attributes", "channels", "labels", "specs"]
        .into_iter()
        .map(|name| (name, &field_of(products, name)["x-admin"]["kind"]))
        .collect();
    assert_eq!(
        kinds,
        [
            ("variants", &json!("repeater")),
            ("attributes", &json!("key_value")),
            ("channels", &json!("multi_select")),
            ("labels", &json!("tags")),
            ("specs", &json!("raw_json")),
        ]
    );
    let channels = field_of(products, "channels").to_string();
    assert!(
        channels.contains("Web shop") && channels.contains("Shop floor"),
        "{channels}"
    );
    assert_eq!(field_of(products, "discontinued_on")["x-admin"]["toggle"], true);

    // The seed: products with 0, 1 and 12 variants, and the first product's ten labels (over the
    // new cap of eight: a legacy value that reads, and can't be saved unchanged).
    let first = app
        .scope(async || {
            app::models::Product::query()
                .order_by(app::models::Product::id)
                .first()
                .await
        })
        .await
        .expect("query")
        .expect("a product");
    let (variants, labels) = (first.variants.0.clone(), first.labels.0.clone());
    assert_eq!((variants.len(), labels.len()), (12, 10));
    let all = app
        .scope(async || app::models::Product::query().get().await)
        .await
        .expect("query");
    for count in [0, 1, 12] {
        assert!(
            all.iter().any(|product| product.variants.0.len() == count),
            "no product with {count} variants"
        );
    }
    assert!(first.deleted_at.is_none(), "the first product is live");
    let product_url = format!("{API}/resources/products/records/{}", first.id);
    let read = app.get(&product_url).token(&admin).await;
    read.assert_ok();
    assert_eq!(read.json()["data"]["labels"].as_array().map(Vec::len), Some(10));
    {
        let resaved = app
            .patch(&product_url)
            .token(&admin)
            .json(json!({ "labels": labels }))
            .await;
        resaved.assert_status(422);
        app.patch(&product_url)
            .token(&admin)
            .json(json!({ "name": "Renamed with its legacy labels" }))
            .await
            .assert_ok();
        // A nested problem answers by path ([trim-2] doesn't apply: paths are the kernel's).
        let mut broken = variants.clone();
        broken[3].sku = String::new();
        let refused = app
            .patch(&product_url)
            .token(&admin)
            .json(json!({ "variants": broken }))
            .await;
        refused.assert_status(422);
        let found = problems(&refused.json());
        assert!(
            found
                .iter()
                .any(|(field, path, _)| field == "variants" && *path == json!([3, "sku"])),
            "{found:?}"
        );
    }

    // Articles: a Markdown body, the `seo` struct, the "Featured" toggle, and the review note,
    // shown (and required) only while the article is in review.
    let articles = resource(&schema, "articles");
    assert_eq!(field_of(articles, "body")["x-admin"]["display"]["type"], "markdown");
    assert_eq!(field_of(articles, "seo")["x-admin"]["kind"], "struct");
    assert_eq!(field_of(articles, "featured_since")["x-admin"]["toggle"], true);
    assert_eq!(
        field_of(articles, "review_note")["x-admin"]["visible_when"],
        json!({ "op": "eq", "col": "status", "val": "in_review" })
    );
    let release = article(&app, "release-notes-0-1").await;
    assert!(release.featured_since.is_some() && release.seo.is_some());
    let draft = article(&app, "hello-backroom").await;
    let draft_url = format!("{API}/resources/articles/records/{}", draft.id);
    let unnoted = app
        .patch(&draft_url)
        .token(&admin)
        .json(json!({ "status": "in_review" }))
        .await;
    unnoted.assert_status(422);
    assert!(
        unnoted.json()["error"]["fields"]["review_note"].is_array(),
        "{}",
        unnoted.text()
    );
    app.patch(&draft_url)
        .token(&admin)
        .json(json!({ "status": "in_review", "review_note": "Check the intro." }))
        .await
        .assert_ok();
    let long = app
        .patch(&draft_url)
        .token(&admin)
        .json(json!({ "seo": { "title": "x".repeat(71) } }))
        .await;
    long.assert_status(422);
    assert!(
        problems(&long.json())
            .iter()
            .any(|(field, path, _)| field == "seo" && *path == json!(["title"])),
        "{}",
        long.text()
    );

    // Orders: the gift message shows while gift wrap is on and is cleared when it goes off; ops
    // switch gift wrap but can't write the message, so their switch-off is refused.
    let orders = resource(&schema, "orders");
    assert_eq!(field_of(orders, "gift_message")["x-admin"]["clear_when_hidden"], true);
    let gift = some_order(&app, true, app::models::OrderStatus::Shipped).await;
    assert_eq!(gift.gift_message.as_deref(), Some("Happy birthday!"));
    let gift_url = format!("{API}/resources/orders/records/{}", gift.id);
    let refused = ops_patch(
        format!("/resources/orders/records/{}", gift.id),
        json!({ "gift": false }),
    )
    .await;
    refused.assert_status(403);
    assert!(
        refused.text().contains("gift_message"),
        "the refusal names the field: {}",
        refused.text()
    );
    let cleared = app.patch(&gift_url).token(&admin).json(json!({ "gift": false })).await;
    cleared.assert_ok();
    assert_eq!(
        cleared.json()["data"]["gift_message"],
        Value::Null,
        "{}",
        cleared.text()
    );
    // The seeded legacy order keeps its hidden message until a write touches `gift`.
    let stale = order_numbered(&app, "A-1002").await;
    assert_eq!(
        (stale.gift, stale.gift_message.as_deref()),
        (false, Some("Congratulations!"))
    );
    let stale_url = format!("{API}/resources/orders/records/{}", stale.id);
    let unrelated = app.patch(&stale_url).token(&admin).json(json!({ "quantity": 2 })).await;
    unrelated.assert_ok();
    assert_eq!(unrelated.json()["data"]["gift_message"], "Congratulations!");
    // A refund needs its reason.
    let pending = some_order(&app, false, app::models::OrderStatus::Pending).await;
    let pending_path = format!("/resources/orders/records/{}", pending.id);
    let unexplained = ops_patch(pending_path.clone(), json!({ "status": "refunded" })).await;
    unexplained.assert_status(422);
    assert!(
        unexplained.json()["error"]["fields"]["refund_reason"].is_array(),
        "{}",
        unexplained.text()
    );
    ops_patch(
        pending_path,
        json!({ "status": "refunded", "refund_reason": "Never collected." }),
    )
    .await
    .assert_ok();

    // Suppliers: a single-column panel, a `Date` toggle and Markdown notes.
    let suppliers = resource(&schema, "suppliers");
    let vetting = suppliers["layout"]["panels"]
        .as_array()
        .expect("panels")
        .iter()
        .find(|panel| panel["name"] == "Vetting")
        .cloned()
        .expect("the Vetting panel");
    assert_eq!(vetting["columns"], 1);
    assert_eq!(field_of(suppliers, "verified_on")["x-admin"]["toggle"], true);
    assert_eq!(field_of(suppliers, "notes")["x-admin"]["display"]["type"], "markdown");

    // Actions: Reply takes Markdown ([trim-3]: the form's Write / Preview).
    let reply = articles["actions"]
        .as_array()
        .expect("actions")
        .iter()
        .find(|action| action["name"] == "reply")
        .cloned()
        .expect("the Reply action");
    assert_eq!(
        reply["input_schema"]["properties"]["body"]["x-admin"]["kind"],
        "markdown"
    );
    let replied = app
        .post(format!("{API}/resources/articles/actions/reply"))
        .token(&admin)
        .json(json!({ "target_ids": [release.id.to_string()], "input": { "body": "**Thanks!**" } }))
        .await;
    replied.assert_ok();
    assert_eq!(
        replied.json()["message"],
        "Replied about \u{201c}Release notes 0.1\u{201d} (11 characters)."
    );
}
