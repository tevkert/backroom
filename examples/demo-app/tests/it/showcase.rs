//! The full demo seed (`db:seed`): every page has data on first sign-in, and the shop shows what
//! the articles don't: field rules and write roles, a write-only password, a read-only service,
//! an ops-only action, a second approval flow, and a single-record action that opens its result.

use app::models::{Product, User};
use backroom::security::tokens::{self, MintRequest};
use backroom::{ActorKind, Approval, ApprovalStatus};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";
const SESSION: &str = "/admin/api/v2";

fn showcase() -> Application {
    crate::common::configure().seed(app::seeders::database).create()
}

async fn token(app: &Application, actor_id: &str, kind: ActorKind, roles: &[&str], read_only: bool) -> String {
    let request = MintRequest::new(actor_id, kind)
        .actor_id(actor_id)
        .roles(roles.iter().copied())
        .read_only(read_only);
    app.scope(async move || tokens::mint_trusted("console", request).await)
        .await
        .expect("token minted")
        .secret
        .expose()
        .to_owned()
}

async fn user(app: &Application, email: &'static str) -> User {
    app.scope(async move || User::query().filter(User::email.eq(email)).first().await)
        .await
        .expect("query")
        .expect("seeded user")
}

async fn product(app: &Application, sku: &'static str) -> Product {
    app.scope(async move || Product::query().filter(Product::sku.eq(sku)).first().await)
        .await
        .expect("query")
        .expect("seeded product")
}

async fn session_get(app: &Application, as_user: &User, path: &str) -> Value {
    let response = app
        .get(format!("{SESSION}{path}"))
        .acting_as(as_user)
        .header("accept", "application/json")
        .await;
    response.assert_ok();
    response.json()
}

#[laravel::test(app = showcase)]
async fn every_page_has_data_on_first_sign_in(app: Application) {
    // Approvals in every state the inbox shows.
    let approvals = app
        .scope(async || Approval::query().get().await)
        .await
        .expect("approvals");
    let count = |status: ApprovalStatus| approvals.iter().filter(|approval| approval.status == status).count();
    assert_eq!(
        count(ApprovalStatus::Pending),
        5,
        "three publications, a permanent delete, and a relation detach"
    );
    // Otto's agent asked to take the tote out of a category; the pivot holds data, so the detach
    // waits for him.
    let detach = approvals
        .iter()
        .find(|approval| approval.action_name == "@detach.categories")
        .expect("a pending relation detach");
    assert_eq!(detach.status, ApprovalStatus::Pending);
    let otto = user(&app, "ops@example.com").await;
    assert_eq!(detach.requested_by_id, format!("agent:user:{}/catalog", otto.id));
    assert_eq!(count(ApprovalStatus::Executed), 2);
    assert_eq!(count(ApprovalStatus::Rejected), 1);
    assert_eq!(count(ApprovalStatus::Expired), 1);
    assert_eq!(count(ApprovalStatus::Stale), 1);

    let ada = user(&app, "admin@example.com").await;
    let governance = session_get(&app, &ada, "/governance").await["data"].clone();
    assert_eq!(governance["waiting"]["count"], 4, "{governance}");
    assert_eq!(governance["refused"], 3, "{governance}");
    assert_eq!(governance["active_tokens"], 7, "one of eight is revoked: {governance}");
    assert_eq!(
        governance["tripped_tokens"], 0,
        "the seeded agents stay within their guardrails: {governance}"
    );

    // Two orders wait in trash (one with a pending permanent delete), one was restored.
    let trashed = session_get(&app, &ada, "/resources/orders?trashed=only").await;
    assert_eq!(trashed["data"].as_array().map(Vec::len), Some(2), "{trashed}");
    let force = approvals
        .iter()
        .find(|approval| approval.action_name == "@force_delete")
        .expect("a pending permanent delete");
    assert_eq!(force.status, ApprovalStatus::Pending);
    assert_eq!(force.requested_by_id, format!("agent:user:{}/tidy", ada.id));
    let restored = session_get(&app, &ada, "/audit?event=resource.restored").await;
    assert_eq!(restored["data"].as_array().map(Vec::len), Some(1));
    let denied = session_get(&app, &ada, "/audit?outcome=denied").await;
    assert!(denied["data"].as_array().map_or(0, Vec::len) >= 3, "{denied}");
    assert!(governance["agent_actions"].as_u64() >= Some(5), "{governance}");

    // Every widget and dashboard metric resolves, with data behind it.
    let widgets = session_get(&app, &ada, "/widgets").await["data"].clone();
    for widget in widgets.as_array().expect("widgets") {
        assert!(widget.get("error").is_none(), "{widget}");
    }
    let revenue = widgets
        .as_array()
        .and_then(|widgets| widgets.iter().find(|widget| widget["id"] == "order-revenue"))
        .expect("the revenue widget");
    assert_eq!(revenue["data"]["kind"], "chart");
    assert_ne!(revenue["data"]["total"], 0, "{revenue}");
    let audit = widgets
        .as_array()
        .and_then(|widgets| widgets.iter().find(|widget| widget["id"] == "recent-audit-events"))
        .expect("the audit widget");
    let actor = &audit["data"]["rows"][0][1];
    let kind = actor["kind"].as_str().expect("an actor reference");
    let id = actor["id"].as_str().expect("an actor id");
    assert!(
        audit["actors"][kind][id].is_string(),
        "the audit widget's names come in the side map: {audit}"
    );
    assert!(
        audit["actors"]["human"]
            .as_object()
            .is_none_or(|names| names.values().all(|name| name != "")),
        "{audit}"
    );

    // The audit log reads across more than one day.
    let audit = session_get(&app, &ada, "/audit?per_page=100").await;
    let rows = audit["data"].as_array().expect("rows");
    assert!(rows.len() >= 20, "{}", rows.len());
    let mut days: Vec<&str> = rows
        .iter()
        .filter_map(|row| row["created_at"].as_str().map(|at| &at[..10]))
        .collect();
    days.dedup();
    assert!(days.len() >= 3, "{days:?}");

    // Lists page, and the metrics have something to count (two of 25 suppliers are archived, and
    // two of 150 products trashed).
    for (slug, at_least) in [
        ("articles", 300),
        ("products", 148),
        ("orders", 3000),
        ("suppliers", 23),
        ("users", 30),
    ] {
        let list = session_get(&app, &ada, &format!("/resources/{slug}")).await;
        assert!(list["total"].as_u64() >= Some(at_least), "{slug}: {}", list["total"]);
    }
    let published = session_get(&app, &ada, "/metrics/articles/published?range=90d").await;
    assert!(published["data"]["data"]["total"].as_u64() >= Some(20), "{published}");
}

#[laravel::test(app = showcase)]
async fn suppliers_stay_off_the_sidebar_and_orders_out_of_search(app: Application) {
    let ada = user(&app, "admin@example.com").await;
    let schema = session_get(&app, &ada, "/schema").await;
    let resource = |slug: &str| {
        schema["resources"]
            .as_array()
            .and_then(|resources| resources.iter().find(|resource| resource["slug"] == slug))
            .cloned()
            .expect("resource")
    };
    assert_eq!(
        resource("suppliers")["in_navigation"],
        false,
        "{}",
        resource("suppliers")
    );
    assert_eq!(resource("products")["per_page_options"], json!([10, 25, 50]));
    assert_eq!(resource("suppliers")["related"][0]["resource"], "products");

    let found = session_get(&app, &ada, "/search?q=A-10").await;
    assert_eq!(found["data"], json!([]), "orders aren't searched globally");
    let found = session_get(&app, &ada, "/search?q=Northwind").await;
    assert!(
        found["data"]
            .as_array()
            .is_some_and(|hits| hits.iter().any(|hit| hit["resource"] == "suppliers")),
        "⌘K still finds suppliers: {found}"
    );
}

#[laravel::test(app = showcase)]
async fn ops_decides_prices_but_not_publications(app: Application) {
    let otto = user(&app, "ops@example.com").await;
    let inbox = session_get(&app, &otto, "/approvals?status=pending").await;
    let actions: Vec<&str> = inbox["data"]
        .as_array()
        .expect("approvals")
        .iter()
        .filter_map(|approval| approval["action_name"].as_str())
        .collect();
    assert_eq!(
        actions,
        ["@detach.categories", "reprice"],
        "his own agent asks him too: {inbox}"
    );
}

#[laravel::test(app = showcase)]
async fn the_shop_enforces_its_field_rules_and_roles(app: Application) {
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"], false).await;
    let ops = token(&app, "user:2", ActorKind::Human, &["ops"], false).await;
    let feed = token(&app, "service:catalog-feed", ActorKind::Service, &["catalog"], true).await;
    let pricing = token(&app, "agent:pricing-bot", ActorKind::Agent, &["pricing"], false).await;
    let tote = product(&app, "BAG-0001").await;
    let tote_url = format!("{API}/resources/products/records/{}", tote.id);

    // `create_rules` on the SKU; `hide_on_create` keeps new products off sale.
    let draft = |sku: &str| json!({ "name": "Felt coaster", "sku": sku, "price": "6.50", "cost_cents": 150 });
    app.post(format!("{API}/resources/products"))
        .token(&admin)
        .json(draft("AB"))
        .await
        .assert_status(422);
    let created = app
        .post(format!("{API}/resources/products"))
        .token(&admin)
        .json(draft("HOME-0103"))
        .await;
    created.assert_status(201);
    assert_eq!(created.json()["data"]["active"], false, "{}", created.text());
    app.post(format!("{API}/resources/products"))
        .token(&admin)
        .json(json!({ "name": "On sale at once", "sku": "HOME-0104", "price": "1", "cost_cents": 1, "active": true }))
        .await
        .assert_forbidden();

    // Write roles: ops restocks but can't reprice; the SKU never changes after create.
    app.patch(&tote_url)
        .token(&ops)
        .json(json!({ "price": "1.00" }))
        .await
        .assert_forbidden();
    app.patch(&tote_url)
        .token(&ops)
        .json(json!({ "stock": 50 }))
        .await
        .assert_ok();
    app.patch(&tote_url)
        .token(&ops)
        .json(json!({ "stock": -1 }))
        .await
        .assert_status(422);
    app.patch(&tote_url)
        .token(&admin)
        .json(json!({ "sku": "BAG-9999" }))
        .await
        .assert_forbidden();

    // The read-only catalog service reads the catalog, never its costs, and writes nothing.
    let read = app.get(&tote_url).token(&feed).await;
    read.assert_ok();
    assert!(read.json()["data"].get("price").is_some());
    assert!(read.json()["data"].get("cost_cents").is_none(), "{}", read.text());
    app.patch(&tote_url)
        .token(&feed)
        .json(json!({ "name": "Renamed" }))
        .await
        .assert_forbidden();

    // The pricing agent can't edit a price; it asks, and an admin or ops person decides.
    app.patch(&tote_url)
        .token(&pricing)
        .json(json!({ "price": "1.00" }))
        .await
        .assert_forbidden();
    let asked = app
        .post(format!("{API}/resources/products/actions/reprice"))
        .token(&pricing)
        .json(json!({ "target_ids": [tote.id.to_string()], "input": { "price": "23.90" } }))
        .await;
    asked.assert_status(202);

    // Restock is for ops only; Duplicate prefills a copy without the SKU or the stock.
    let restock = json!({ "target_ids": [tote.id.to_string()], "input": { "quantity": 5 } });
    app.post(format!("{API}/resources/products/actions/restock"))
        .token(&admin)
        .json(restock.clone())
        .await
        .assert_forbidden();
    app.post(format!("{API}/resources/products/actions/restock"))
        .token(&ops)
        .json(restock)
        .await
        .assert_ok();
    assert_eq!(product(&app, "BAG-0001").await.stock, 55);
    let draft = app
        .get(format!("{API}/resources/products/records/{}/duplicate", tote.id))
        .token(&admin)
        .await;
    draft.assert_ok();
    assert_eq!(draft.json()["title"], tote.name, "{}", draft.text());
    let data = &draft.json()["data"];
    assert!(data.get("sku").is_none() && data.get("stock").is_none(), "{data}");
    assert_eq!(data["name"], tote.name);
}

#[laravel::test(app = showcase)]
async fn ops_tokens_refund_orders_as_ops_people_do(app: Application) {
    let ops = token(&app, "service:ops-dashboard", ActorKind::Service, &["ops"], false).await;
    let paid = session_get(
        &app,
        &user(&app, "admin@example.com").await,
        "/resources/orders?filter[status][eq]=paid",
    )
    .await["data"][0]["id"]
        .as_str()
        .expect("a paid order")
        .to_owned();
    app.get(format!("{API}/resources/orders/records/{paid}"))
        .token(&ops)
        .await
        .assert_ok();
    let refunded = app
        .post(format!("{API}/resources/orders/actions/refund"))
        .token(&ops)
        .json(json!({ "target_ids": [paid] }))
        .await;
    refunded.assert_ok();
    assert_eq!(refunded.json()["tone"], "critical", "{}", refunded.text());
    // Nobody is written to here, so it doesn't say so.
    assert_eq!(refunded.json()["message"], "Refunded.", "{}", refunded.text());
}

#[laravel::test(app = showcase)]
async fn a_price_is_never_below_zero(app: Application) {
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"], false).await;
    let path = format!(
        "{API}/resources/products/records/{}",
        product(&app, "BAG-0001").await.id
    );
    let below = app.patch(&path).token(&admin).json(json!({ "price": "-9.00" })).await;
    below.assert_status(422);
    assert!(below.json()["error"]["fields"]["price"].is_array(), "{}", below.text());
    let free = app.patch(&path).token(&admin).json(json!({ "price": "0.00" })).await;
    free.assert_ok();
}

#[laravel::test(app = showcase)]
async fn the_stock_check_leaves_out_products_in_the_trash(app: Application) {
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"], false).await;
    let bag = product(&app, "BAG-0001").await.id;
    let low = async || {
        let checked = app
            .post(format!("{API}/resources/products/actions/stock_check"))
            .token(&admin)
            .json(json!({}))
            .await;
        checked.assert_ok();
        checked.json()["message"].as_str().expect("a message").to_owned()
    };
    let set = async |trashed: Option<laravel::time::Timestamp>| {
        app.scope(async move || {
            Product::query()
                .filter(Product::id.eq(bag))
                .update()
                .stock(0)
                .active(true)
                .deleted_at(trashed)
                .await
        })
        .await
        .expect("changed");
    };
    set(None).await;
    let before = low().await;
    set(Some(laravel::time::Timestamp::now())).await;
    let after = low().await;
    assert_ne!(before, after, "one fewer is running low");
}

/// A browser asks for `/favicon.ico`, which isn't there, unless the page names its icon.
#[laravel::test(app = showcase)]
async fn the_login_page_names_an_icon_that_is_there(app: Application) {
    let page = app.get("/login").await.text();
    let icon = page
        .split_once(r#"<link rel="icon""#)
        .and_then(|(_, rest)| rest.split_once(r#"href=""#)?.1.split_once('"'))
        .expect("an icon")
        .0;
    let icon = app.get(icon).await;
    icon.assert_ok();
    assert!(icon.text().starts_with("<svg"), "{}", icon.text());
}

#[laravel::test(app = showcase)]
async fn passwords_are_write_only(app: Application) {
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"], false).await;
    let ops = token(&app, "user:2", ActorKind::Human, &["ops"], false).await;
    let created = app
        .post(format!("{API}/resources/users"))
        .token(&admin)
        .json(json!({ "name": "Ivy", "email": "ivy@example.com", "role": "ops", "password": "short" }))
        .await;
    created.assert_status(422);
    let created = app
        .post(format!("{API}/resources/users"))
        .token(&admin)
        .json(json!({ "name": "Ivy", "email": "ivy@example.com", "role": "ops", "password": "long enough" }))
        .await;
    created.assert_status(201);
    assert!(created.json()["data"].get("password").is_none(), "{}", created.text());
    let id = created.json()["data"]["id"].clone();
    // To ops the password field doesn't exist: it can't be read, and only admins write it.
    let takeover = app
        .patch(format!("{API}/resources/users/records/{id}"))
        .token(&ops)
        .json(json!({ "password": "taken over" }))
        .await;
    takeover.assert_status(422);
    assert_eq!(takeover.json()["error"]["fields"]["password"][0], "Unknown field.");
    app.patch(format!("{API}/resources/users/records/{id}"))
        .token(&ops)
        .json(json!({ "name": "Ivy Ito" }))
        .await
        .assert_ok();
    app.delete(format!("{API}/resources/users/records/{id}"))
        .token(&admin)
        .await
        .assert_forbidden();

    // The model hashed it: Ivy signs in with it.
    let ivy = user(&app, "ivy@example.com").await;
    let hashed = app
        .scope(async move || laravel::hash::check("long enough", &ivy.password).await)
        .await;
    assert!(hashed);
}

#[laravel::test(app = showcase)]
async fn the_runs_list_and_the_bell_have_data(app: Application) {
    // Otto's two rescrapes: one finished with a failed product, one failed outright.
    let otto = user(&app, "ops@example.com").await;
    let runs = session_get(&app, &otto, "/runs").await;
    let statuses: Vec<&str> = runs["data"]
        .as_array()
        .expect("runs")
        .iter()
        .filter_map(|run| run["status"].as_str())
        .collect();
    assert_eq!(statuses, ["failed", "succeeded"], "{runs}");
    let finished = &runs["data"][1];
    assert_eq!(finished["progress"]["done"], 2, "{finished}");
    assert_eq!(finished["progress"]["failed"], 1, "{finished}");
    let otto_bell = session_get(&app, &otto, "/notifications").await;
    let titles: Vec<&str> = otto_bell["data"]
        .as_array()
        .expect("notices")
        .iter()
        .filter_map(|notice| notice["title"].as_str())
        .collect();
    assert!(titles.contains(&"Nightly stock sync finished"), "{otto_bell}");
    assert!(titles.iter().any(|title| title.contains("failed")), "{otto_bell}");

    // Ada's bell has the app's notices, one from the moderator agent, and the requests
    // waiting for an admin or for her, one per requester, action and hour.
    let ada = user(&app, "admin@example.com").await;
    let bell = session_get(&app, &ada, "/notifications").await;
    let notices = bell["data"].as_array().expect("notices");
    let requests = notices
        .iter()
        .filter(|notice| {
            let key = &notice["title_i18n"][0]["key"];
            key == "notice.kernel.approval_requested" || key == "notice.kernel.confirmation_requested"
        })
        .count();
    assert!(requests >= 1, "{bell}");
    assert_eq!(notices.len() - requests, 3, "{bell}");
    let from_agent: Vec<&Value> = notices
        .iter()
        .filter(|notice| notice["sender"]["kind"] == "agent")
        .collect();
    assert_eq!(from_agent.len(), 1, "{bell}");
    assert_eq!(from_agent[0]["title"], "Articles are waiting for review");
}
