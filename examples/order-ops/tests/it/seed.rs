//! The seed, pinned: the people, products and orders every walkthrough step, browser flow and
//! exercise names, and the delivery notes `order-ops:documents` attaches.

use backroom::audit::AuditLog;
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use order_ops::console::{Documents, SAMPLES, documents};
use order_ops::models::{Order, OrderLine, Product, User};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use crate::common::{self, Browser, Person};
use crate::golden;

fn cents(amount: &Decimal) -> i64 {
    (amount.clone() * Decimal::from(100)).round(0).to_i64().expect("cents")
}

/// The seeded rows, by email, SKU and number, with the stored delivery notes' SHA-256.
async fn table(app: &Application) -> Value {
    app.scope(async || {
        let users = User::query().order_by(User::email.asc()).get().await?;
        let products = Product::query().order_by(Product::sku.asc()).get().await?;
        let orders = Order::query().order_by(Order::number.asc()).get().await?;
        let lines = OrderLine::query().get().await?;
        let disk = laravel::storage::disk("local")?;
        let sku = |id: i64| products.iter().find(|product| product.id == id).map(|product| product.sku.clone());
        let mut rows = Vec::new();
        for order in &orders {
            let note = match &order.delivery_note {
                Some(key) => Some(hex::encode(Sha256::digest(disk.get(key).await?))),
                None => None,
            };
            rows.push(json!({
                "number": order.number,
                "status": order.status,
                "product": sku(order.product_id),
                "quantity": order.quantity,
                "warehouse": order.warehouse,
                "placed_on": order.placed_on.to_string(),
                "total_cents": order.total_cents,
                "lines": lines.iter().filter(|line| line.order_id == order.id).count(),
                "delivery_note_sha256": note,
            }));
        }
        Ok::<_, laravel::Error>(json!({
            "users": users.iter().map(|user| json!({ "email": user.email, "name": user.name, "role": user.role })).collect::<Vec<_>>(),
            "products": products.iter().map(|product| json!({
                "sku": product.sku,
                "name": product.name,
                "price_cents": cents(&product.price),
                "sale_price_cents": product.sale_price.as_ref().map(cents),
                "sale_ends_on": product.sale_ends_on.map(|day| day.to_string()),
                "stock": product.stock,
            })).collect::<Vec<_>>(),
            "orders": rows,
        }))
    })
    .await
    .expect("the seed reads")
}

async fn run_documents(app: &Application) -> Documents {
    app.scope(async || documents().await)
        .await
        .expect("order-ops:documents")
}

async fn uploads(app: &Application) -> usize {
    app.scope(async || {
        AuditLog::query()
            .filter(AuditLog::event.eq("file.uploaded"))
            .count()
            .await
    })
    .await
    .expect("audit") as usize
}

#[laravel::test(app = common::create)]
async fn the_seed_matches_its_golden(app: Application) {
    let _disk = app
        .scope(async || laravel::storage::fake("local"))
        .await
        .expect("a fake disk");
    run_documents(&app).await;
    golden::check("seed.json", &golden::mask("seed", table(&app).await));
}

#[laravel::test(app = common::create)]
async fn orders_open_on_every_status_with_no_default_grouping_or_view(app: Application) {
    for email in [
        "ada@example.com",
        "ben@example.com",
        "sam@example.com",
        "dina@example.com",
    ] {
        let person = Person::sign_in(&app, email).await;
        let manifest = person.get(&app, "/schema").await.assert_ok().json();
        let orders = manifest["resources"]
            .as_array()
            .expect("resources")
            .iter()
            .find(|resource| resource["slug"] == "orders")
            .expect("orders")
            .clone();
        // A default view, grouping or filter would show in the link the panel opens Orders with.
        assert_eq!(orders["home"], "", "{email}: Orders opens on the whole list");
        let page = person.get(&app, "/resources/orders").await.assert_ok().json();
        assert!(
            page.get("groups").is_none_or(Value::is_null),
            "{email}: the list opens ungrouped"
        );
        let mut statuses: Vec<String> = page["data"]
            .as_array()
            .expect("rows")
            .iter()
            .filter_map(|row| row["status"].as_str().map(str::to_owned))
            .collect();
        statuses.sort();
        statuses.dedup();
        assert_eq!(statuses, ["cancelled", "confirmed", "dispatched", "pending"], "{email}");
    }
}

#[laravel::test(app = common::create)]
async fn documents_attach_each_note_once_and_remove_only_orphans(app: Application) {
    let disk = app
        .scope(async || laravel::storage::fake("local"))
        .await
        .expect("a fake disk");
    let orphan = "backroom/delivery-notes/left-behind.png";
    app.scope(async || disk.put(orphan, b"an orphan".to_vec()).await)
        .await
        .expect("the orphan");

    let first = run_documents(&app).await;
    assert_eq!(
        first,
        Documents {
            removed: 1,
            attached: 2,
            kept: 0
        }
    );
    assert_eq!(uploads(&app).await, 2, "one upload each");
    let mut keys = Vec::new();
    for (number, _, bytes) in SAMPLES {
        let order = common::order(&app, number).await;
        let key = order.delivery_note.expect("attached");
        let stored = app.scope(async || disk.get(&key).await).await.expect("the stored note");
        assert_eq!(stored.as_ref(), bytes, "{number}");
        keys.push(key);
    }
    assert!(
        !app.scope(async || disk.exists(orphan).await).await.expect("exists"),
        "the orphan is gone"
    );

    let second = run_documents(&app).await;
    assert_eq!(
        second,
        Documents {
            removed: 0,
            attached: 0,
            kept: 2
        }
    );
    assert_eq!(uploads(&app).await, 2, "no second upload");
    let stored: Vec<String> = app
        .scope(async || {
            use laravel::stream::TryStreamExt as _;
            disk.all_files("backroom/delivery-notes")
                .try_collect::<Vec<String>>()
                .await
        })
        .await
        .expect("listing");
    let mut sorted = stored.clone();
    sorted.sort();
    keys.sort();
    assert_eq!(sorted, keys, "one file per order, the referenced ones kept");
}

/// The reset's state belongs to the process, so the tests that turn it on take turns.
static RESET: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn reset_idle() -> Application {
    common::configure().with_env("DEMO_RESET_IDLE_MINUTES", "30").create()
}

#[laravel::test(app = common::create)]
async fn order_ops_reset_requires_force(app: Application) {
    app.command("order-ops:reset").await.assert_failed();
}

#[laravel::test(app = common::create)]
async fn guest_hitting_admin_redirects_to_login(app: Application) {
    let response = app.get("/admin").await;
    response.assert_redirect();
    let location = response.header("location").expect("location header");
    assert!(location.ends_with("/login"), "unexpected redirect: {location}");
}

#[laravel::test(app = common::create)]
async fn home_sends_a_guest_to_the_login_page_and_anyone_else_to_the_panel(app: Application) {
    app.get("/").await.assert_redirect_to("/login");
    let ada = Browser::sign_in(&app, "ada@example.com").await;
    ada.send(app.get("/")).await.assert_redirect_to("/admin");
}

#[laravel::test(app = reset_idle)]
async fn idle_reset_marks_dirty_only_on_writes(app: Application) {
    let _turn = RESET.lock().await;
    order_ops::reset::clear_memory().await;
    let disk = app
        .scope(async || laravel::storage::fake("local"))
        .await
        .expect("fake disk");
    let ada = Person::sign_in(&app, "ada@example.com").await;

    // A read never dirties the showcase, but counts as somebody being there.
    order_ops::reset::clear_memory().await;
    app.get("/up").await;
    assert_eq!(order_ops::reset::last_activity(), 0, "a health probe is nobody");
    ada.send(app.get("/admin/api/v2/resources/products")).await.assert_ok();
    assert!(order_ops::reset::last_activity() > 0);
    // Neither do the checks a form and an action dialog send, although they are `POST`s.
    let draft = json!({ "sku": "TMP-999", "name": "Temp widget", "price": "12.00", "stock": 5 });
    let ben = Person::sign_in(&app, "ben@example.com").await;
    ben.post(&app, "/resources/orders/evaluate", json!({ "data": { "quantity": 2 } }))
        .await
        .assert_ok();
    ada.send(app.post("/admin/api/v2/resources/products/dry-run").json(draft))
        .await
        .assert_ok();
    assert!(
        !app.scope(async || disk.exists(order_ops::reset::MARKER_KEY).await)
            .await
            .unwrap()
    );

    // A successful write persists the dirty marker.
    ada.send(app.post("/admin/api/v2/resources/products").json(json!({
        "sku": "TMP-999",
        "name": "Temp widget",
        "price": "12.00",
        "stock": 5
    })))
    .await
    .assert_status(201);
    assert!(
        app.scope(async || disk.exists(order_ops::reset::MARKER_KEY).await)
            .await
            .unwrap()
    );

    // Running a detached reset preserves the Laravel context, clears the marker, and releases
    // `in_flight` promptly instead of panicking and wedging requests on the 15s wait cap.
    let started = std::time::Instant::now();
    app.scope(async || {
        let rx = order_ops::reset::trigger_reset_detached_with(|| Ok(()));
        order_ops::reset::wait_if_resetting(rx).await;
    })
    .await;
    assert!(
        started.elapsed() < std::time::Duration::from_secs(2),
        "detached reset stalled for {:?}",
        started.elapsed()
    );
    assert!(!order_ops::reset::is_in_flight());
    assert!(
        !app.scope(async || disk.exists(order_ops::reset::MARKER_KEY).await)
            .await
            .unwrap()
    );

    // Even if the reset closure panics, `in_flight` clears immediately.
    let started = std::time::Instant::now();
    app.scope(async || {
        let rx = order_ops::reset::trigger_reset_detached_with(|| panic!("boom"));
        order_ops::reset::wait_if_resetting(rx).await;
    })
    .await;
    assert!(
        started.elapsed() < std::time::Duration::from_secs(2),
        "panicking reset left in_flight wedged for {:?}",
        started.elapsed()
    );
    assert!(!order_ops::reset::is_in_flight());
}

/// While a reset runs, the pages a visitor starts on answer at once and the API waits for it.
#[laravel::test(app = reset_idle)]
async fn a_running_reset_holds_the_api_but_not_the_login_page(app: Application) {
    let _turn = RESET.lock().await;
    order_ops::reset::clear_memory().await;
    let _disk = app
        .scope(async || laravel::storage::fake("local"))
        .await
        .expect("fake disk");
    let ada = Person::sign_in(&app, "ada@example.com").await;

    let (finish, finished) = std::sync::mpsc::channel::<()>();
    let done = app
        .scope(async || {
            order_ops::reset::trigger_reset_detached_with(move || {
                let _ = finished.recv_timeout(std::time::Duration::from_secs(20));
                Ok(())
            })
        })
        .await;
    let started = std::time::Instant::now();
    app.get("/").await.assert_redirect_to("/login");
    app.get("/login").await.assert_ok();
    app.get("/vendor/backroom/app/app.css").await;
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "a public page waited for the reset: {:?}",
        started.elapsed()
    );
    assert!(order_ops::reset::is_in_flight());

    let held = async { ada.send(app.get("/admin/api/v2/resources/products")).await };
    tokio::pin!(held);
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(300), &mut held)
            .await
            .is_err(),
        "the API answered in the middle of the reset"
    );
    finish.send(()).expect("the reset is still waiting");
    held.await.assert_ok();
    order_ops::reset::wait_if_resetting(done).await;
    assert!(!order_ops::reset::is_in_flight());
}
