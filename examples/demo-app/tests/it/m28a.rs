//! The demo's resource ergonomics: displays and hints on products and orders, the orders form's
//! collapsible "Shipping" panel and "Summary" aside, "Assigned to me", the generic `archive` on
//! orders and suppliers, the price-band select filter, the menu order, and the gift widget that
//! writes the viewer's language.

use app::models::{Order, Supplier, User};
use backroom::Token;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

fn seeded() -> Application {
    crate::common::configure().seed(app::seeders::database).create()
}

async fn admin_user(app: &Application) -> User {
    app.scope(async || User::query().filter(User::email.eq("admin@example.com")).first().await)
        .await
        .expect("query")
        .expect("the seeded admin")
}

async fn admin_token(app: &Application) -> String {
    let id = admin_user(app).await.id;
    app.scope(async move || backroom::panel().await?.mint(Token::human(id).role("admin")).await)
        .await
        .expect("token minted")
        .secret
        .expose()
        .to_owned()
}

async fn get(app: &Application, raw: &str, path: &str) -> Value {
    let response = app.get(format!("{API}{path}")).token(raw).await;
    response.assert_ok();
    response.json()
}

fn resource<'a>(schema: &'a Value, slug: &str) -> &'a Value {
    schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == slug)
        .unwrap_or_else(|| panic!("no resource {slug}"))
}

fn admin_of<'a>(resource: &'a Value, name: &str) -> &'a Value {
    &resource["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["x-admin"]["name"] == name)
        .unwrap_or_else(|| panic!("no field {name}"))["x-admin"]
}

#[laravel::test(app = seeded)]
async fn products_and_orders_publish_their_displays_hints_and_panels(app: Application) {
    let admin = admin_token(&app).await;
    let schema = get(&app, &admin, "/schema").await;

    let products = resource(&schema, "products");
    let display = |name: &str| admin_of(products, name)["display"].clone();
    assert_eq!(display("photo_url"), json!({ "type": "image_url" }));
    assert_eq!(display("manual_bytes"), json!({ "type": "bytes" }));
    assert_eq!(display("views"), json!({ "type": "compact" }));
    assert_eq!(display("updated_at"), json!({ "type": "relative" }));
    assert_eq!(display("stock"), json!({ "type": "progress", "max": 500.0 }));
    assert_eq!(admin_of(products, "flags")["kind"], "key_value");

    let orders = resource(&schema, "orders");
    let hints = |name: &str| admin_of(orders, name)["hints"].clone();
    assert_eq!(hints("number"), json!({ "copyable": true }));
    assert_eq!(admin_of(orders, "number")["writable_on_update"], false);
    assert_eq!(hints("note"), json!({ "truncate": 60 }));
    assert_eq!(hints("payload"), json!({ "code_lang": "json" }));
    assert_eq!(admin_of(orders, "customer_domain")["link"], true);
    assert_eq!(admin_of(orders, "product_photo")["display"]["type"], "image_url");
    let shipping = orders["layout"]["panels"]
        .as_array()
        .expect("panels")
        .iter()
        .find(|panel| panel["name"] == "Shipping")
        .expect("a Shipping panel");
    assert_eq!(shipping["collapsible"], true);
    assert_eq!(admin_of(orders, "summary_total")["panel"], "Summary");
    // The shipment reads beside the record's top, not under its empty fields.
    assert_eq!(admin_of(orders, "shipment_progress")["panel"], "Summary");

    let refunds = resource(&schema, "refund-requests");
    assert_eq!(admin_of(refunds, "order_status")["display"]["type"], "badge");

    assert_eq!(
        schema["panel"]["menu_order"],
        json!(["Shop", "Content", "People", "Help"])
    );
}

#[laravel::test(app = seeded)]
async fn every_seeded_photo_is_one_the_demo_serves(app: Application) {
    let admin = admin_token(&app).await;
    let page = get(&app, &admin, "/resources/products?fields=photo_url&per_page=100").await;
    let photos: Vec<&str> = page["data"]
        .as_array()
        .expect("rows")
        .iter()
        .filter_map(|row| row["photo_url"].as_str())
        .collect();
    assert!(!photos.is_empty(), "{page}");
    // No third-party URL that fails offline, and not the panel's logo standing in for a photo.
    assert!(photos.iter().all(|url| *url == "/brand/product.svg"), "{photos:?}");
    let photo = app.get("/brand/product.svg").await;
    photo.assert_ok();
    assert_eq!(photo.header("content-type"), Some("image/svg+xml"));
    assert!(
        photo.text().contains(r#"width="160" height="160""#),
        "a bounded size: {}",
        photo.text()
    );
}

#[laravel::test(app = seeded)]
async fn the_order_summary_shows_the_total_with_its_item_count(app: Application) {
    let admin = admin_token(&app).await;
    let page = get(
        &app,
        &admin,
        "/resources/orders?fields=summary_total,quantity,total_cents&per_page=100",
    )
    .await;
    let rows = page["data"].as_array().expect("rows");
    assert!(!rows.is_empty(), "{page}");
    for row in rows {
        let total = row["summary_total"].as_str().expect("a total");
        let quantity = row["quantity"].as_i64().expect("a quantity");
        let items = if quantity == 1 { "item" } else { "items" };
        assert!(
            total.starts_with('€') && total.ends_with(&format!(" ({quantity} {items})")),
            "{total}"
        );
        assert!(!total.contains('×'), "the total is never written as a product: {total}");
    }
}

#[laravel::test(app = seeded)]
async fn assigned_to_me_lists_the_admins_own_orders(app: Application) {
    let admin = admin_token(&app).await;
    let id = admin_user(&app).await.id;
    let assigned = app
        .scope(async move || {
            Order::query()
                .filter(Order::assigned_to.eq(Some(id)) & Order::deleted_at.is_null())
                .count()
                .await
        })
        .await
        .expect("count");
    assert!(assigned > 0, "the seeder assigns some orders to the admin");
    let page = get(&app, &admin, "/resources/orders?view=mine&per_page=100").await;
    assert_eq!(page["total"], json!(assigned));
}

#[laravel::test(app = seeded)]
async fn the_price_band_filter_narrows_the_products(app: Application) {
    let admin = admin_token(&app).await;
    let all = get(&app, &admin, "/resources/products").await["total"].clone();
    let mut bands = Vec::new();
    for band in ["budget", "mid", "premium"] {
        let page = get(&app, &admin, &format!("/resources/products?filter[price_band]={band}")).await;
        bands.push(page["total"].as_u64().expect("a total"));
    }
    assert_eq!(bands.iter().sum::<u64>(), all.as_u64().expect("a total"), "{bands:?}");
    assert!(bands.iter().all(|count| *count > 0), "{bands:?}");
}

#[laravel::test(app = seeded)]
async fn one_archive_runs_on_orders_and_suppliers(app: Application) {
    let admin = admin_token(&app).await;
    let supplier = app
        .scope(async || {
            Supplier::query()
                .filter(Supplier::archived_at.is_null())
                .order_by(Supplier::id)
                .first()
                .await
        })
        .await
        .expect("query")
        .expect("a supplier");
    let run = |slug: &'static str, id: String| {
        let (app, admin) = (&app, &admin);
        async move {
            let response = app
                .post(format!("{API}/resources/{slug}/actions/archive"))
                .token(admin)
                .json(json!({ "target_ids": [id] }))
                .await;
            response.assert_status(202);
            let run_id = response.json()["run_id"].as_str().expect("a run id").to_owned();
            get(app, admin, &format!("/runs/{run_id}")).await["data"].clone()
        }
    };
    let archived = run("suppliers", supplier.id.to_string()).await;
    assert_eq!(archived["status"], "succeeded", "{archived}");
    assert_eq!(archived["progress"]["done"], 1, "{archived}");
    // An archived supplier leaves the panel, so the requester no longer reads its target and the
    // message is withheld.
    assert_eq!(archived["result_withheld"], true, "{archived}");
    app.get(format!("{API}/resources/suppliers/records/{}", supplier.id))
        .token(&admin)
        .await
        .assert_not_found();

    let shipped = app
        .scope(async || {
            Order::query()
                .filter(
                    Order::status.eq(app::models::OrderStatus::Shipped)
                        & Order::archived_at.is_null()
                        & Order::deleted_at.is_null(),
                )
                .first()
                .await
        })
        .await
        .expect("query")
        .expect("a shipped order");
    let archived = run("orders", shipped.id.to_string()).await;
    assert_eq!(archived["status"], "succeeded", "{archived}");
    assert_eq!(archived["result"]["message"], "Archived 1 order.");
}

#[laravel::test(app = seeded)]
async fn the_gift_widget_writes_the_viewers_language(app: Application) {
    let admin = admin_user(&app).await;
    let ask = |language: &'static str| {
        let (app, admin) = (&app, &admin);
        async move {
            let response = app
                .get("/admin/api/v2/widgets/gift-orders?range=30d")
                .acting_as(admin)
                .header("accept", "application/json")
                .header("accept-language", language)
                .await;
            response.assert_ok();
            response.json()["data"].clone()
        }
    };
    let russian = ask("ru").await;
    assert_eq!(russian["localized"], true, "{russian}");
    assert_eq!(russian["data"]["label"], "Заказы в подарочной упаковке", "{russian}");
    assert_eq!(russian["data"]["compare"]["label"], "к предыдущим 30 дням", "{russian}");

    let english = ask("en").await;
    assert_eq!(english["localized"], true, "{english}");
    assert_eq!(english["data"]["label"], "Gift-wrapped orders");
    assert_eq!(english["data"]["compare"]["label"], "vs previous 30 days");
}
