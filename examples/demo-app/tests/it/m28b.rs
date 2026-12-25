//! The demo's relation filters and pickers: relation filters on products, articles and orders; the order
//! warehouse provider and priority choices; notes and "Open refund requests" tabs; the courier
//! note and tracking number conditions; the shipping city scoped by its country and staff-only
//! assignees; the customer account created inline; and Hold and Export with their inputs.

use app::models::{City, Country, Order, OrderStatus, User};
use backroom::Token;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

fn seeded() -> Application {
    crate::common::configure().seed(app::seeders::database).create()
}

async fn token(app: &Application, email: &'static str, role: &'static str) -> String {
    let id = app
        .scope(async || User::query().filter(User::email.eq(email)).first().await)
        .await
        .expect("query")
        .expect("a seeded user")
        .id;
    app.scope(async move || backroom::panel().await?.mint(Token::human(id).role(role)).await)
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

fn rows(page: &Value) -> &Vec<Value> {
    page["data"].as_array().expect("rows")
}

fn values(options: &Value) -> Vec<Value> {
    rows(options).iter().map(|option| option["value"].clone()).collect()
}

/// An order in `status`, by the seeder's numbering.
async fn order(app: &Application, status: OrderStatus) -> Order {
    app.scope(async move || {
        Order::query()
            .filter(Order::status.eq(status) & Order::deleted_at.is_null())
            .order_by(Order::number)
            .first()
            .await
    })
    .await
    .expect("query")
    .expect("a seeded order")
}

#[laravel::test(app = seeded)]
async fn the_shop_filters_by_supplier_country_tags_and_two_hops(app: Application) {
    let admin = token(&app, "admin@example.com", "admin").await;
    let dutch = get(
        &app,
        &admin,
        "/resources/products?filter[ships_from]=NL&fields=id,supplier_country&per_page=50",
    )
    .await;
    assert!(!rows(&dutch).is_empty());
    assert!(
        rows(&dutch).iter().all(|row| row["supplier_country"] == "NL"),
        "{dutch}"
    );
    // The via field filters like a column, with equality only.
    let via = get(
        &app,
        &admin,
        "/resources/products?filter[supplier_country][eq]=NL&per_page=50",
    )
    .await;
    assert_eq!(via["total"], dutch["total"]);
    let both = get(
        &app,
        &admin,
        "/resources/products?filter[ships_from_any]=NL,BE&per_page=50",
    )
    .await;
    assert!(both["total"].as_u64() > dutch["total"].as_u64(), "{both}");

    let shipped_from_nl = get(&app, &admin, "/resources/orders?filter[ships_from]=NL&per_page=10").await;
    let shipped_from_xx = get(&app, &admin, "/resources/orders?filter[ships_from]=XX&per_page=10").await;
    assert!(shipped_from_nl["total"].as_u64() > Some(0), "{shipped_from_nl}");
    assert_eq!(shipped_from_xx["total"], 0);

    let tags = get(&app, &admin, "/resources/tags?per_page=2&sort=id").await;
    let names: Vec<&str> = rows(&tags).iter().filter_map(|tag| tag["name"].as_str()).collect();
    let [first, second] = names[..] else {
        panic!("two tags: {tags}")
    };
    let any = get(
        &app,
        &admin,
        &format!("/resources/articles?filter[tagged]={first},{second}"),
    )
    .await;
    let all = get(
        &app,
        &admin,
        &format!("/resources/articles?filter[tagged_all]={first},{second}"),
    )
    .await;
    let none = get(
        &app,
        &admin,
        &format!("/resources/articles?filter[not_tagged]={first},{second}"),
    )
    .await;
    let total = get(&app, &admin, "/resources/articles").await;
    assert!(all["total"].as_u64() <= any["total"].as_u64());
    assert_eq!(
        any["total"].as_u64().zip(none["total"].as_u64()).map(|(a, b)| a + b),
        total["total"].as_u64(),
        "any + none = every article"
    );
}

#[laravel::test(app = seeded)]
async fn orders_offer_a_warehouse_provider_priorities_and_tabs(app: Application) {
    let admin = token(&app, "admin@example.com", "admin").await;
    let warehouses = get(&app, &admin, "/resources/orders/options?field=warehouse").await;
    assert_eq!(values(&warehouses), [json!("ams"), json!("rtm"), json!("utr")]);
    assert_eq!(rows(&warehouses)[0]["label"], "Amsterdam hub");

    let schema = get(&app, &admin, "/schema").await;
    let orders = schema["resources"]
        .as_array()
        .and_then(|resources| resources.iter().find(|resource| resource["slug"] == "orders"))
        .expect("orders");
    let priority = orders["fields"]
        .as_array()
        .and_then(|fields| fields.iter().find(|field| field["x-admin"]["name"] == "priority"))
        .expect("priority");
    assert_eq!(priority["enum"], json!([0, 1, 2]), "{priority}");

    // The newest orders carry the seeded notes; their UUID is the note's text key.
    let newest = app
        .scope(async || {
            Order::query()
                .order_by(Order::placed_on.desc())
                .order_by(Order::number.desc())
                .first()
                .await
        })
        .await
        .expect("query")
        .expect("an order");
    let notes = get(
        &app,
        &admin,
        &format!("/resources/orders/records/{}/tabs/notes", newest.id),
    )
    .await;
    assert_eq!(notes["total"], 1, "{notes}");
    let shipped = order(&app, OrderStatus::Shipped).await;
    let open = get(
        &app,
        &admin,
        &format!("/resources/orders/records/{}/tabs/open-refunds", shipped.id),
    )
    .await;
    assert!(
        rows(&open).iter().all(|row| row["status"] == "pending"),
        "only pending requests: {open}"
    );
}

#[laravel::test(app = seeded)]
async fn a_shipped_order_keeps_its_courier_note_and_needs_its_tracking_number(app: Application) {
    let admin = token(&app, "admin@example.com", "admin").await;
    let shipped = order(&app, OrderStatus::Shipped).await;
    let url = format!("{API}/resources/orders/records/{}", shipped.id);
    let refused = app
        .patch(&url)
        .token(&admin)
        .json(json!({ "shipping_note": "Leave at the door" }))
        .await;
    refused.assert_status(422);
    assert!(
        refused.json()["error"]["fields"]["shipping_note"].is_array(),
        "{}",
        refused.text()
    );
    let cleared = app
        .patch(&url)
        .token(&admin)
        .json(json!({ "tracking_number": null }))
        .await;
    cleared.assert_status(422);
    assert!(
        cleared.json()["error"]["fields"]["tracking_number"].is_array(),
        "{}",
        cleared.text()
    );

    // A paid order takes a note; shipping it needs the tracking number.
    let paid = order(&app, OrderStatus::Paid).await;
    let url = format!("{API}/resources/orders/records/{}", paid.id);
    app.patch(&url)
        .token(&admin)
        .json(json!({ "shipping_note": "Leave at the door" }))
        .await
        .assert_ok();
    app.patch(&url)
        .token(&admin)
        .json(json!({ "status": "shipped" }))
        .await
        .assert_status(422);
    app.patch(&url)
        .token(&admin)
        .json(json!({ "status": "shipped", "tracking_number": "TRK-NEW" }))
        .await
        .assert_ok();
}

#[laravel::test(app = seeded)]
async fn the_shipping_city_follows_its_country_and_only_staff_take_orders(app: Application) {
    let admin = token(&app, "admin@example.com", "admin").await;
    let (nl, be, utrecht, antwerp) = app
        .scope(async || {
            let country = |code: &'static str| async move {
                Country::query()
                    .filter(Country::code.eq(code))
                    .first()
                    .await
                    .map(|c| c.expect(code).id)
            };
            let city = |name: &'static str| async move {
                City::query()
                    .filter(City::name.eq(name))
                    .first()
                    .await
                    .map(|c| c.expect(name).id)
            };
            Ok::<_, laravel::Error>((
                country("NL").await?,
                country("BE").await?,
                city("Utrecht").await?,
                city("Antwerp").await?,
            ))
        })
        .await
        .expect("places");
    let cities = get(
        &app,
        &admin,
        &format!("/resources/orders/options?field=ship_city_id&purpose=create&with%5Bship_country_id%5D={nl}"),
    )
    .await;
    assert_eq!(rows(&cities).len(), 3, "{cities}");
    assert!(values(&cities).contains(&json!(utrecht)));
    assert!(!values(&cities).contains(&json!(antwerp)));

    let paid = order(&app, OrderStatus::Paid).await;
    let url = format!("{API}/resources/orders/records/{}", paid.id);
    let wrong = app
        .patch(&url)
        .token(&admin)
        .json(json!({ "ship_country_id": be, "ship_city_id": utrecht }))
        .await;
    wrong.assert_status(422);
    assert!(
        wrong.json()["error"]["fields"]["ship_city_id"].is_array(),
        "{}",
        wrong.text()
    );
    app.patch(&url)
        .token(&admin)
        .json(json!({ "ship_country_id": be, "ship_city_id": antwerp }))
        .await
        .assert_ok();

    // "Assigned to" lists admins and ops people only.
    let staff = get(
        &app,
        &admin,
        "/resources/orders/options?field=assigned_to&purpose=create",
    )
    .await;
    let roles: Vec<String> = app
        .scope(async || {
            let ids: Vec<i64> = values(&staff).iter().filter_map(Value::as_i64).collect();
            User::query().filter(User::id.is_in(ids)).get().await
        })
        .await
        .expect("users")
        .into_iter()
        .map(|user| user.role)
        .collect();
    assert!(!roles.is_empty());
    assert!(roles.iter().all(|role| role == "admin" || role == "ops"), "{roles:?}");
}

#[laravel::test(app = seeded)]
async fn admins_create_customer_accounts_inline_and_ops_people_dont(app: Application) {
    let field = |schema: &Value, slug: &str, name: &str| {
        schema["resources"]
            .as_array()
            .and_then(|resources| resources.iter().find(|resource| resource["slug"] == slug))
            .and_then(|resource| resource["fields"].as_array())
            .and_then(|fields| fields.iter().find(|field| field["x-admin"]["name"] == name))
            .map(|field| field["x-admin"].clone())
            .unwrap_or_default()
    };
    let admin = token(&app, "admin@example.com", "admin").await;
    let schema = get(&app, &admin, "/schema").await;
    assert_eq!(field(&schema, "orders", "customer_id")["create_inline"], true);
    assert_eq!(field(&schema, "articles", "tags")["create_inline"], true);
    let ops = token(&app, "ops@example.com", "ops").await;
    let schema = get(&app, &ops, "/schema").await;
    assert!(
        field(&schema, "orders", "customer_id").get("create_inline").is_none(),
        "ops people can't create users"
    );
    // The inline form's probe: the new key, under the field's write check.
    let probe = get(
        &app,
        &admin,
        "/resources/orders/options?field=customer_id&purpose=create&key=1",
    )
    .await;
    assert_eq!(values(&probe), [json!(1)]);
}

#[laravel::test(app = seeded)]
async fn hold_and_export_take_their_inputs(app: Application) {
    let admin = token(&app, "admin@example.com", "admin").await;
    let paid = order(&app, OrderStatus::Paid).await;
    let held = app
        .post(format!("{API}/resources/orders/actions/hold"))
        .token(&admin)
        .json(json!({ "target_ids": [paid.id.to_string()], "input": { "reason": "stock check", "notify": true } }))
        .await;
    held.assert_ok();
    assert_eq!(held.json()["message"], "1 on hold; the customers are notified.");
    let note = app
        .scope(async move || Order::query().filter(Order::id.eq(paid.id)).first().await)
        .await
        .expect("query")
        .expect("the order")
        .note;
    assert_eq!(note.as_deref(), Some("On hold: stock check"));

    let schema = get(&app, &admin, "/schema").await;
    let export = schema["resources"]
        .as_array()
        .and_then(|resources| resources.iter().find(|resource| resource["slug"] == "orders"))
        .and_then(|orders| orders["actions"].as_array())
        .and_then(|actions| actions.iter().find(|action| action["name"] == "export_orders"))
        .expect("export_orders")["input_schema"]
        .clone();
    assert_eq!(
        export["properties"]["detail"]["x-admin"]["visible_when"],
        json!({ "op": "eq", "col": "mode", "val": "full" }),
        "{export}"
    );
    assert_eq!(export["properties"]["regions"]["x-admin"]["default_all"], true);
    let ran = app
        .post(format!("{API}/resources/orders/actions/export_orders"))
        .token(&admin)
        .json(json!({ "target_ids": [paid.id.to_string()], "input": { "mode": "full", "detail": "sku", "regions": ["eu"] } }))
        .await;
    ran.assert_ok();
    assert_eq!(
        ran.json()["message"],
        "Exported 1 orders (every order, with sku; regions: eu)."
    );
}
