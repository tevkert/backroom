//! The demo's customer portal. Sam (a customer) asks for a refund in the portal;
//! an admin on `main` approves or declines it, and each side is told in its own panel. An admin may
//! view the portal as Sam, read-only, and Stop returns them to `main`.

use laravel::testing::prelude::*;
use serde_json::{Value, json};

use app::models::{Order, OrderStatus, RefundRequest, RefundStatus, User};

const MAIN: &str = "/admin/api/v2";
const PORTAL: &str = "/portal/api/v2";
const HEADER: &str = "x-backroom-identity";

fn form_token(html: &str) -> String {
    let start = html.find(r#"name="_token" value=""#).expect("token field") + r#"name="_token" value=""#.len();
    html[start..start + html[start..].find('"').expect("closing quote")].to_owned()
}

async fn user(app: &Application, email: &'static str) -> User {
    app.scope(async move || User::query().filter(User::email.eq(email)).first().await)
        .await
        .expect("query")
        .expect("seeded user")
}

/// An order for `email` in `status`: its id.
async fn order(app: &Application, number: &'static str, email: &'static str, status: OrderStatus) -> String {
    let created = app
        .scope(async move || {
            let now = laravel::time::Timestamp::now();
            Order::insert([laravel::model::row!(Order {
                id: laravel::str::uuid(),
                number,
                product_id: 1_i64,
                customer_email: email,
                quantity: 1,
                total_cents: 2_490_i64,
                status,
                placed_on: laravel::time::civil::date(2026, 12, 1),
                created_at: now,
                updated_at: now,
            })])
            .await?;
            Order::query().filter(Order::number.eq(number)).first().await
        })
        .await
        .expect("order")
        .expect("inserted");
    created.id.to_string()
}

async fn order_status(app: &Application, id: &str) -> OrderStatus {
    let id = id.to_owned();
    app.scope(async move || {
        Order::query()
            .filter(Order::id.eq(id.parse::<laravel::str::Uuid>().expect("uuid")))
            .first()
            .await
    })
    .await
    .expect("query")
    .expect("order")
    .status
}

async fn request_row(app: &Application, id: i64) -> RefundRequest {
    app.scope(async move || RefundRequest::query().filter(RefundRequest::id.eq(id)).first().await)
        .await
        .expect("query")
        .expect("request")
}

/// A browser signed in through the login form, on one panel's API (and the identity its screen
/// was built for there).
struct Browser {
    session: laravel::testing::TestResponse,
    api: &'static str,
    identity: String,
}

impl Browser {
    async fn sign_in(app: &Application, email: &str, landing: &str) -> Self {
        let form = app.get("/login").await;
        let session = app
            .post("/login")
            .with_cookies_from(&form)
            .form(json!({ "_token": form_token(&form.text()), "email": email, "password": "password" }))
            .await;
        session.assert_redirect_to(landing);
        let api = if landing == "/portal" { PORTAL } else { MAIN };
        let mut browser = Self {
            session,
            api,
            identity: String::new(),
        };
        browser.schema(app).await;
        browser
    }

    /// `/schema` now, which also says the identity it was built for.
    async fn schema(&mut self, app: &Application) -> Value {
        let schema = app
            .get(format!("{}/schema", self.api))
            .with_cookies_from(&self.session)
            .await;
        schema.assert_ok();
        let body = schema.json();
        self.identity = body["identity"].as_str().unwrap_or_default().to_owned();
        body
    }

    fn send(&self, request: laravel::testing::TestRequest) -> laravel::testing::TestRequest {
        let request = request
            .with_cookies_from(&self.session)
            .header("sec-fetch-site", "same-origin")
            .header("accept", "application/json");
        if self.identity.is_empty() {
            request
        } else {
            request.header(HEADER, &self.identity)
        }
    }

    fn get(&self, app: &Application, path: &str) -> laravel::testing::TestRequest {
        self.send(app.get(format!("{}{path}", self.api)))
    }

    fn post(&self, app: &Application, path: &str, body: Value) -> laravel::testing::TestRequest {
        self.send(app.post(format!("{}{path}", self.api))).json(body)
    }

    /// The titles of the person's notifications on this panel.
    async fn notices(&self, app: &Application) -> Vec<String> {
        let list = self.get(app, "/notifications").await;
        list.assert_ok();
        list.json()["data"]
            .as_array()
            .expect("notifications")
            .iter()
            .filter_map(|notice| notice["title"].as_str().map(str::to_owned))
            .collect()
    }
}

/// Files a refund request as Sam: the reply.
async fn file(app: &Application, sam: &Browser, order_id: &str) -> laravel::testing::TestResponse {
    sam.post(
        app,
        "/resources/refund-requests",
        json!({ "order_id": order_id, "reason": "The mug arrived cracked." }),
    )
    .await
}

#[laravel::test(app = crate::common::create)]
async fn sam_asks_for_a_refund_and_an_admin_approves_it(app: Application) {
    let shipped = order(&app, "P-2001", "sam@example.net", OrderStatus::Shipped).await;
    let theirs = order(&app, "P-2002", "jordan@example.net", OrderStatus::Shipped).await;
    let sam = Browser::sign_in(&app, "sam@example.net", "/portal").await;

    // The portal shows Sam's orders only, and offers a refund on a shipped one.
    let orders = sam.get(&app, "/resources/orders").await;
    orders.assert_ok();
    let rows = orders.json()["data"].clone();
    let numbers: Vec<&str> = rows
        .as_array()
        .expect("orders")
        .iter()
        .filter_map(|row| row["number"].as_str())
        .collect();
    assert_eq!(numbers, ["P-2001"]);
    sam.get(&app, &format!("/resources/orders/records/{theirs}"))
        .await
        .assert_status(404);
    let page = sam.get(&app, &format!("/resources/orders/records/{shipped}")).await;
    page.assert_ok();
    let links = page.json()["links"].to_string();
    assert!(
        links.contains(&format!(
            "/portal/resources/refund-requests/new?fill[order_id]={shipped}"
        )),
        "{links}"
    );

    let filed = file(&app, &sam, &shipped).await;
    filed.assert_status(201);
    let request = filed.json()["data"]["id"].as_i64().expect("request id");
    assert_eq!(filed.json()["data"]["status"], "pending");
    let row = request_row(&app, request).await;
    assert_eq!(row.user_id, user(&app, "sam@example.net").await.id);
    assert_eq!(row.open_order_id.map(|id| id.to_string()), Some(shipped.clone()));

    // `main`'s admins are told on `main`; the portal tells Sam nothing yet.
    let admin = Browser::sign_in(&app, "admin@example.com", "/admin").await;
    assert!(
        admin
            .notices(&app)
            .await
            .contains(&"Refund requested for order P-2001".to_owned())
    );
    assert!(sam.notices(&app).await.is_empty());

    let approved = admin
        .post(
            &app,
            "/resources/refund-requests/actions/approve",
            json!({ "target_ids": [request.to_string()] }),
        )
        .await;
    approved.assert_ok();
    assert_eq!(order_status(&app, &shipped).await, OrderStatus::Refunded);
    let row = request_row(&app, request).await;
    assert_eq!(row.status, RefundStatus::Approved);
    assert_eq!(row.open_order_id, None);
    assert!(row.decided_at.is_some());
    assert_eq!(sam.notices(&app).await, ["Your refund for order P-2001 was approved"]);
    assert!(
        !admin
            .notices(&app)
            .await
            .iter()
            .any(|title| title.contains("was approved"))
    );

    // A decided request is final.
    let again = admin
        .post(
            &app,
            "/resources/refund-requests/actions/approve",
            json!({ "target_ids": [request.to_string()] }),
        )
        .await;
    again.assert_status(403);
}

#[laravel::test(app = crate::common::create)]
async fn the_portal_refuses_orders_it_cant_refund(app: Application) {
    let theirs = order(&app, "P-2101", "jordan@example.net", OrderStatus::Shipped).await;
    let unpaid = order(&app, "P-2102", "sam@example.net", OrderStatus::Pending).await;
    let refunded = order(&app, "P-2103", "sam@example.net", OrderStatus::Refunded).await;
    let trashed = order(&app, "P-2104", "sam@example.net", OrderStatus::Paid).await;
    let paid = order(&app, "P-2105", "sam@example.net", OrderStatus::Paid).await;
    let id = trashed.clone();
    app.scope(async move || {
        Order::query()
            .filter(Order::id.eq(id.parse::<laravel::str::Uuid>().expect("uuid")))
            .update()
            .deleted_at(Some(laravel::time::Timestamp::now()))
            .await
    })
    .await
    .expect("trashed");
    let sam = Browser::sign_in(&app, "sam@example.net", "/portal").await;
    for (order_id, message) in [
        // The relation select offers only Sam's orders: another's is no choice at all.
        (&theirs, "The selected record is invalid."),
        (&unpaid, "Only paid or shipped orders can be refunded."),
        (&refunded, "Only paid or shipped orders can be refunded."),
        // A trashed order isn't offered either (`validate` still checks it under the lock).
        (&trashed, "The selected record is invalid."),
    ] {
        let refused = file(&app, &sam, order_id).await;
        refused.assert_status(422);
        assert!(refused.text().contains(message), "{order_id}: {}", refused.text());
    }
    file(&app, &sam, &paid).await.assert_status(201);
    let second = file(&app, &sam, &paid).await;
    second.assert_status(422);
    assert!(
        second.text().contains("already has a refund request waiting"),
        "{}",
        second.text()
    );

    // The unique hold closes the race `validate` can't see: a pending hold left by a request
    // `validate` doesn't count (as a concurrent create's would be) refuses the create.
    let held = order(&app, "P-2106", "sam@example.net", OrderStatus::Paid).await;
    let sam_id = user(&app, "sam@example.net").await.id;
    let hold = held.clone();
    app.scope(async move || {
        let now = laravel::time::Timestamp::now();
        let order_id = hold.parse::<laravel::str::Uuid>().expect("uuid");
        RefundRequest::insert([laravel::model::row!(RefundRequest {
            order_id,
            user_id: sam_id,
            reason: "In flight.",
            status: RefundStatus::Declined,
            open_order_id: Some(order_id),
            created_at: now,
            updated_at: now,
        })])
        .await
    })
    .await
    .expect("hold");
    let raced = file(&app, &sam, &held).await;
    raced.assert_status(422);
    assert!(
        raced.text().contains("already has a refund request waiting"),
        "{}",
        raced.text()
    );
}

#[laravel::test(app = crate::common::create)]
async fn approve_refunds_only_an_order_that_is_still_eligible(app: Application) {
    let sam = Browser::sign_in(&app, "sam@example.net", "/portal").await;
    let admin = Browser::sign_in(&app, "admin@example.com", "/admin").await;
    let refunded = order(&app, "P-2201", "sam@example.net", OrderStatus::Shipped).await;
    let trashed = order(&app, "P-2202", "sam@example.net", OrderStatus::Shipped).await;
    let moved = order(&app, "P-2203", "sam@example.net", OrderStatus::Shipped).await;
    let mut requests = Vec::new();
    for order_id in [&refunded, &trashed, &moved] {
        let filed = file(&app, &sam, order_id).await;
        filed.assert_status(201);
        requests.push(filed.json()["data"]["id"].as_i64().expect("id"));
    }
    // A direct Refund, a trash and a reassignment since filing.
    admin
        .post(
            &app,
            "/resources/orders/actions/refund",
            json!({ "target_ids": [refunded] }),
        )
        .await
        .assert_ok();
    for (id, change) in [(&trashed, "trash"), (&moved, "move")] {
        let id = id.parse::<laravel::str::Uuid>().expect("uuid");
        app.scope(async move || {
            let query = Order::query().filter(Order::id.eq(id)).update();
            if change == "trash" {
                query.deleted_at(Some(laravel::time::Timestamp::now())).await
            } else {
                query.customer_email("jordan@example.net".to_owned()).await
            }
        })
        .await
        .expect("changed");
    }
    for request in &requests {
        let refused = admin
            .post(
                &app,
                "/resources/refund-requests/actions/approve",
                json!({ "target_ids": [request.to_string()] }),
            )
            .await;
        refused.assert_status(422);
        assert!(
            refused.text().contains("can't be refunded any more"),
            "{}",
            refused.text()
        );
        // The decision rolled back with it.
        assert_eq!(request_row(&app, *request).await.status, RefundStatus::Pending);
    }
    assert_eq!(
        order_status(&app, &moved).await,
        OrderStatus::Shipped,
        "never refunded for someone else"
    );
    assert!(sam.notices(&app).await.is_empty());
}

#[laravel::test(app = crate::common::create)]
async fn decline_needs_a_note_and_tells_sam_why(app: Application) {
    let paid = order(&app, "P-2301", "sam@example.net", OrderStatus::Paid).await;
    let sam = Browser::sign_in(&app, "sam@example.net", "/portal").await;
    let filed = file(&app, &sam, &paid).await;
    filed.assert_status(201);
    let request = filed.json()["data"]["id"].as_i64().expect("id");
    let admin = Browser::sign_in(&app, "admin@example.com", "/admin").await;
    let path = "/resources/refund-requests/actions/decline";
    let target = json!([request.to_string()]);
    admin
        .post(&app, path, json!({ "target_ids": target, "input": { "note": "  " } }))
        .await
        .assert_status(422);
    admin
        .post(
            &app,
            path,
            json!({ "target_ids": target, "input": { "note": "Past the return window." } }),
        )
        .await
        .assert_ok();
    let row = request_row(&app, request).await;
    assert_eq!(row.status, RefundStatus::Declined);
    assert_eq!(row.decision_note.as_deref(), Some("Past the return window."));
    assert_eq!(row.open_order_id, None);
    assert_eq!(order_status(&app, &paid).await, OrderStatus::Paid);
    assert_eq!(sam.notices(&app).await, ["Your refund for order P-2301 was declined"]);
    // Sam reads the answer on the request, and may ask again.
    let page = sam
        .get(&app, &format!("/resources/refund-requests/records/{request}"))
        .await;
    page.assert_ok();
    assert_eq!(page.json()["data"]["decision_note"], "Past the return window.");
    file(&app, &sam, &paid).await.assert_status(201);
    admin
        .post(
            &app,
            path,
            json!({ "target_ids": target, "input": { "note": "Again." } }),
        )
        .await
        .assert_status(403);
}

#[laravel::test(app = crate::common::create)]
async fn an_admin_views_the_portal_as_sam_and_stop_returns_to_main(app: Application) {
    let shipped = order(&app, "P-2401", "sam@example.net", OrderStatus::Shipped).await;
    let mut sam = Browser::sign_in(&app, "sam@example.net", "/portal").await;
    file(&app, &sam, &shipped).await.assert_status(201);
    let sam_id = user(&app, "sam@example.net").await.id;
    let mut admin = Browser::sign_in(&app, "admin@example.com", "/admin").await;
    let own = admin.identity.clone();

    let record = admin.get(&app, &format!("/resources/users/records/{sam_id}")).await;
    record.assert_ok();
    assert_eq!(
        record.json()["view_as_in"],
        json!([{ "panel": "portal", "name": "Customer portal", "url": "/portal", "minutes": 60 }])
    );
    let started = admin
        .post(
            &app,
            "/impersonation",
            json!({ "record_id": sam_id.to_string(), "panel": "portal" }),
        )
        .await;
    started.assert_ok();
    let reply = started.json();
    assert_eq!(reply["url"], "/portal");
    assert_eq!(reply["api_base"], PORTAL);
    // `main` is still the admin's own.
    admin.schema(&app).await;
    assert_eq!(admin.identity, own);

    // On the portal, the admin sees what Sam sees, read-only.
    admin.api = PORTAL;
    let schema = admin.schema(&app).await;
    assert_eq!(admin.identity, reply["identity"].as_str().expect("identity"));
    assert_eq!(schema["actor"]["display_name"], "Sam Customer");
    assert_eq!(schema["actor"]["impersonated_by"]["name"], "Ada Admin");
    assert_eq!(schema["actor"]["impersonation"]["read_only"], true);
    assert_eq!(schema["actor"]["impersonation"]["from"]["url"], "/admin");
    let requests = admin.get(&app, "/resources/refund-requests").await;
    requests.assert_ok();
    assert_eq!(requests.json()["data"].as_array().map(Vec::len), Some(1));
    let refused = file(&app, &admin, &shipped).await;
    refused.assert_status(403);
    assert_eq!(refused.json()["error"]["key"], "impersonation.read_only");
    let shell = admin.send(app.get("/portal")).await;
    shell.assert_ok();

    // Stop goes back to `main`; the portal no longer serves the view.
    let stopped = admin.send(app.delete(format!("{PORTAL}/impersonation"))).await;
    stopped.assert_ok();
    assert_eq!(stopped.json()["return"], "/admin");
    admin.send(app.get("/portal")).await.assert_redirect_to("/admin");
    admin.api = MAIN;
    admin.schema(&app).await;
    assert_eq!(admin.identity, own);

    // Sam's own portal session never noticed.
    sam.schema(&app).await;
    sam.get(&app, "/resources/refund-requests").await.assert_ok();
}

#[laravel::test(app = crate::common::create)]
async fn customers_land_in_the_portal_and_everyone_else_in_the_panel(app: Application) {
    let sam = Browser::sign_in(&app, "sam@example.net", "/portal").await;
    sam.send(app.get("/")).await.assert_redirect_to("/portal");
    let admin = Browser::sign_in(&app, "admin@example.com", "/admin").await;
    admin.send(app.get("/")).await.assert_redirect_to("/admin");
    // A guest goes straight to the login page.
    app.get("/").await.assert_redirect_to("/login");
    // The login page names the portal's demo person.
    assert!(app.get("/login").await.text().contains("sam@example.net"));
}

/// An admin who signed out from a view of the portal reloads `/portal`, which then
/// remembers it for after the next sign-in; the admin still lands in the panel, never on a portal
/// that would refuse them.
#[laravel::test(app = crate::common::create)]
async fn an_admin_signing_in_from_a_portal_page_lands_in_the_panel(app: Application) {
    let guest = app.get("/portal").await;
    assert!(guest.status().is_redirection(), "{}", guest.status());
    let form = app.get("/login").with_cookies_from(&guest).await;
    let session = app
        .post("/login")
        .with_cookies_from(&form)
        .form(json!({ "_token": form_token(&form.text()), "email": "admin@example.com", "password": "password" }))
        .await;
    session.assert_redirect_to("/admin");
}

#[laravel::test(app = crate::common::create)]
async fn the_portals_russian_catalog_is_complete(app: Application) {
    let report = app.command("backroom:lang:check ru --panel portal --strict").await;
    report.assert_exit_code(0);
}

/// The portal's home leads with Sam's latest orders, each named by its number (a link to its
/// page), and never another customer's.
#[laravel::test(app = crate::common::create)]
async fn the_portal_home_lists_sams_latest_orders_by_number(app: Application) {
    let mine = order(&app, "P-3001", "sam@example.net", OrderStatus::Paid).await;
    order(&app, "P-3002", "jordan@example.net", OrderStatus::Paid).await;
    let sam = Browser::sign_in(&app, "sam@example.net", "/portal").await;

    let schema = sam.get(&app, "/schema").await.json();
    let items: Vec<&str> = schema["dashboard"]["items"]
        .as_array()
        .expect("dashboard items")
        .iter()
        .filter_map(|item| item["id"].as_str())
        .collect();
    assert_eq!(
        items.last(),
        Some(&"recent-orders"),
        "the orders across the page, last: {items:?}"
    );

    let widget = sam.get(&app, "/widgets/recent-orders").await;
    widget.assert_ok();
    let body = widget.json();
    let rows = body["data"]["data"]["rows"].as_array().expect("rows").clone();
    assert_eq!(rows.len(), 1, "Sam's own order only: {body}");
    assert_eq!(rows[0][0], json!(mine));
    assert_eq!(
        body["data"]["records"]["orders"][&mine]["title"],
        json!("P-3001"),
        "named by its number: {body}"
    );
}
