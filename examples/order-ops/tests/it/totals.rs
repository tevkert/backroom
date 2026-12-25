//! An order's total comes from stored prices: the product's (its sale price while the sale
//! holds) times the quantity, plus each line's. No client sends it, and lines change only through
//! their order, so the total can't drift from them.

use laravel::testing::prelude::*;
use order_ops::models::{OrderLine, Product};
use serde_json::{Value, json};

use crate::common::{self, API, Person};

#[laravel::test(app = common::create)]
async fn pure_evaluation_includes_lines_without_saving(app: Application) {
    let ben = Person::sign_in(&app, "ben@example.com").await;
    let jack = common::product(&app, "OPS-001").await;
    let gloves = common::product(&app, "OPS-007").await;
    let data = json!({"product_id":jack.id,"quantity":1,"lines":{"rows":[{"product_id":gloves.id,"quantity":3}]}});
    let tables = &["products", "orders", "order_lines"];
    let reply = backroom_test_support::read_only_draft(
        &app,
        ben.post(&app, "/resources/orders/evaluate", json!({"data":data})),
        &[],
        tables,
    )
    .await;
    assert_eq!(reply.status(), 200, "{}", reply.text());
    assert_eq!(reply.json()["derived"][0]["value"], "€421.00");
    let mut body = data;
    body["warehouse"] = json!("rtm");
    body["customer"] = json!("Quay 4");
    let saved = create(&app, &ben, body).await;
    assert_eq!(saved["total_cents"], 42100);
    let id = saved["id"].as_i64().unwrap();
    let path = format!("/resources/orders/records/{id}/evaluate");
    let reply = backroom_test_support::read_only_draft(
        &app,
        ben.post(&app, &path, json!({"data":{"quantity":2}})),
        &[("orders", "get"), ("order_lines", "get_many")],
        tables,
    )
    .await;
    assert_eq!(reply.status(), 200, "{}", reply.text());
    assert_eq!(reply.json()["derived"][0]["value"], "€770.00");
    let reply = ben.post(&app, &path, json!({"data":{"product_id":999999999}})).await;
    assert_eq!(reply.json()["derived"][0]["value"], Value::Null);
}

async fn create(app: &Application, ben: &Person, body: Value) -> Value {
    let created = ben.post(app, "/resources/orders", body).await;
    assert_eq!(created.status(), 201, "{}", created.text());
    created.json()["data"].clone()
}

#[laravel::test(app = common::create)]
async fn a_new_orders_total_counts_its_product_and_its_lines(app: Application) {
    let ben = Person::sign_in(&app, "ben@example.com").await;
    let jack = common::product(&app, "OPS-001").await;
    let gloves = common::product(&app, "OPS-007").await;
    let tape = common::product(&app, "OPS-006").await;
    let alone = create(
        &app,
        &ben,
        json!({ "product_id": jack.id, "quantity": 2, "warehouse": "rtm", "customer": "Quay 4" }),
    )
    .await;
    assert_eq!(alone["total_cents"], 2 * 34_900);
    let with_lines = create(
        &app,
        &ben,
        json!({
            "product_id": jack.id, "quantity": 1, "warehouse": "rtm", "customer": "Quay 4",
            "lines": { "rows": [{ "product_id": gloves.id, "quantity": 3 }, { "product_id": tape.id, "quantity": 5 }] },
        }),
    )
    .await;
    assert_eq!(with_lines["total_cents"], 34_900 + 3 * 2_400 + 5 * 1_490);
}

#[laravel::test(app = common::create)]
async fn the_sale_price_holds_until_its_last_day(app: Application) {
    // A fixed day, noon in UTC, as the seed's dates are fixed: the test and the server both take
    // the order's day from it, so the run can't straddle midnight.
    app.travel_to(
        "2026-12-10T12:00:00Z"
            .parse::<laravel::time::Timestamp>()
            .expect("a time"),
    );
    let today: laravel::time::civil::Date = "2026-12-10".parse::<laravel::time::civil::Date>().expect("a date");
    let ben = Person::sign_in(&app, "ben@example.com").await;
    let printer = common::product(&app, "OPS-003").await;
    let body = json!({ "product_id": printer.id, "quantity": 1, "warehouse": "ams", "customer": "Sale" });
    assert_eq!(create(&app, &ben, body.clone()).await["total_cents"], 19_900, "on sale");

    // The sale ended yesterday.
    let id = printer.id;
    app.scope(async move || {
        let yesterday = today.yesterday().expect("a day before");
        Product::query()
            .filter(Product::id.eq(id))
            .update()
            .sale_ends_on(Some(yesterday))
            .await
    })
    .await
    .expect("the sale ends");
    assert_eq!(
        create(&app, &ben, body.clone()).await["total_cents"],
        22_900,
        "after the sale"
    );

    // It ends today: today is still a sale day.
    app.scope(async move || {
        Product::query()
            .filter(Product::id.eq(id))
            .update()
            .sale_ends_on(Some(today))
            .await
    })
    .await
    .expect("the sale ends today");
    assert_eq!(create(&app, &ben, body).await["total_cents"], 19_900, "on its last day");
}

#[laravel::test(app = common::create)]
async fn removing_every_line_leaves_the_products_total(app: Application) {
    let ben = Person::sign_in(&app, "ben@example.com").await;
    let order = common::order(&app, "OP-1008").await;
    assert_eq!(order.total_cents, 18_900 + 6 * 1_850 + 2 * 1_490);
    let record = ben.get(&app, &common::record(&order)).await.assert_ok().json();
    let version = record["inline"]["lines"]["version"].clone();
    let saved = ben
        .patch(
            &app,
            &common::record(&order),
            json!({ "lines": { "rows": [], "version": version } }),
        )
        .await;
    assert_eq!(saved.status(), 200, "{}", saved.text());
    assert_eq!(saved.json()["data"]["total_cents"], 18_900);
    assert_eq!(common::order(&app, "OP-1008").await.total_cents, 18_900);
}

#[laravel::test(app = common::create)]
async fn changing_the_quantity_recomputes_the_total_with_the_stored_lines(app: Application) {
    let ben = Person::sign_in(&app, "ben@example.com").await;
    let order = common::order(&app, "OP-1008").await;
    let saved = ben.patch(&app, &common::record(&order), json!({ "quantity": 2 })).await;
    assert_eq!(saved.status(), 200, "{}", saved.text());
    assert_eq!(saved.json()["data"]["total_cents"], 2 * 18_900 + 6 * 1_850 + 2 * 1_490);
}

#[laravel::test(app = common::create)]
async fn a_client_total_is_refused(app: Application) {
    let ben = Person::sign_in(&app, "ben@example.com").await;
    let order = common::order(&app, "OP-1001").await;
    let refused = ben
        .patch(&app, &common::record(&order), json!({ "total_cents": 1 }))
        .await;
    assert_eq!(refused.status(), 403, "{}", refused.text());
    assert_eq!(common::order(&app, "OP-1001").await.total_cents, order.total_cents);
}

#[laravel::test(app = common::create)]
async fn lines_change_only_through_their_order(app: Application) {
    let ben = Person::sign_in(&app, "ben@example.com").await;
    let token = common::person_token(&app, "ben@example.com", "sales").await;
    let order = common::order(&app, "OP-1008").await;
    let gloves = common::product(&app, "OPS-007").await;
    let line = app
        .scope(async || {
            OrderLine::query()
                .filter(OrderLine::order_id.eq(order.id))
                .first()
                .await
        })
        .await
        .expect("query")
        .expect("a seeded line");
    let body = json!({ "order_id": order.id, "product_id": gloves.id, "quantity": 1 });
    let created = ben.post(&app, "/resources/order-lines", body.clone()).await;
    assert_eq!(created.status(), 403, "{}", created.text());
    let patched = ben
        .patch(
            &app,
            &format!("/resources/order-lines/records/{}", line.id),
            json!({ "quantity": 9 }),
        )
        .await;
    assert_eq!(patched.status(), 403, "{}", patched.text());
    let bearer = app
        .post(format!("{API}/resources/order-lines"))
        .token(&token)
        .json(body)
        .await;
    assert_eq!(bearer.status(), 403, "{}", bearer.text());
    let after = common::order(&app, "OP-1008").await;
    assert_eq!(after.total_cents, order.total_cents);
    let count = app
        .scope(async || {
            OrderLine::query()
                .filter(OrderLine::order_id.eq(order.id))
                .count()
                .await
        })
        .await
        .expect("count");
    assert_eq!(count, 2);
}

async fn spare(sku: &'static str) -> Product {
    laravel::model::create!(Product {
        sku,
        name: "Spare",
        price: "1.00".parse::<laravel::numeric::Decimal>().unwrap(),
        stock: 0,
    })
    .await
    .unwrap()
}

#[laravel::test(app = common::create)]
async fn a_product_an_order_uses_cant_be_deleted(app: Application) {
    // A total counts the prices of the order's product and of its lines, so the store keeps
    // every product an order or a line refers to.
    let ada = Person::sign_in(&app, "ada@example.com").await;
    let ben = Person::sign_in(&app, "ben@example.com").await;
    let (ordered, lined, unused) = (spare("OPS-097").await, spare("OPS-098").await, spare("OPS-099").await);
    create(
        &app,
        &ben,
        json!({
            "product_id": ordered.id, "quantity": 1, "warehouse": "ams", "customer": "Spares",
            "lines": { "rows": [{ "product_id": lined.id, "quantity": 2 }] },
        }),
    )
    .await;
    let path = |product: &Product| format!("{}/resources/products/records/{}", common::SESSION, product.id);
    for (product, as_what) in [(&ordered, "an order's product"), (&lined, "a line's product")] {
        let refused = ada.send(app.delete(path(product))).await;
        assert_eq!(refused.status(), 409, "{as_what}: {}", refused.text());
        assert_eq!(refused.json()["error"]["code"], "conflict", "{}", refused.text());
        assert_eq!(
            refused.json()["error"]["message"],
            "Other records still refer to this one, so it can't be deleted.",
            "{}",
            refused.text()
        );
        assert!(
            Product::query()
                .filter(Product::id.eq(product.id))
                .exists()
                .await
                .unwrap(),
            "{as_what}"
        );
    }

    // A product nothing refers to goes.
    let deleted = ada.send(app.delete(path(&unused))).await;
    assert_eq!(deleted.status(), 204, "{}", deleted.text());
}

#[laravel::test(app = common::create)]
async fn deleting_an_order_deletes_its_lines_and_frees_their_products(app: Application) {
    // An order's lines go with it, so a product only that order used can then be deleted: no
    // orphan line, which nobody could remove, keeps it.
    let ada = Person::sign_in(&app, "ada@example.com").await;
    let ben = Person::sign_in(&app, "ben@example.com").await;
    let (ordered, lined) = (spare("OPS-095").await, spare("OPS-096").await);
    let order = create(
        &app,
        &ben,
        json!({
            "product_id": ordered.id, "quantity": 1, "warehouse": "ams", "customer": "Gone soon",
            "lines": { "rows": [{ "product_id": lined.id, "quantity": 2 }] },
        }),
    )
    .await;
    let id = order["id"]
        .as_i64()
        .or_else(|| order["id"].as_str().and_then(|id| id.parse().ok()))
        .expect("an id");
    assert_eq!(
        OrderLine::query()
            .filter(OrderLine::order_id.eq(id))
            .count()
            .await
            .unwrap(),
        1
    );

    let deleted = ada
        .send(app.delete(format!("{}/resources/orders/records/{id}", common::SESSION)))
        .await;
    assert_eq!(deleted.status(), 204, "{}", deleted.text());
    assert_eq!(
        OrderLine::query()
            .filter(OrderLine::order_id.eq(id))
            .count()
            .await
            .unwrap(),
        0,
        "its lines went with it"
    );
    for product in [&ordered, &lined] {
        let path = format!("{}/resources/products/records/{}", common::SESSION, product.id);
        let freed = ada.send(app.delete(path)).await;
        assert_eq!(freed.status(), 204, "{}: {}", product.sku, freed.text());
    }
}

#[laravel::test(app = common::create)]
async fn inline_estimate_matches_the_ordered_replacement_and_checks_its_version(app: Application) {
    let ben = Person::sign_in(&app, "ben@example.com").await;
    let order = common::order(&app, "OP-1008").await;
    let gloves = common::product(&app, "OPS-007").await;
    let path = common::record(&order);
    let read = ben.get(&app, &path).await.assert_ok().json();
    let lines = &read["inline"]["lines"];
    let rows = lines["rows"].as_array().unwrap();
    let endpoint = format!("{path}/evaluate");
    let id = &rows[0]["id"];
    let version = &lines["version"];
    for (body, status) in [
        (json!({"rows":[]}), 409),
        (json!({"version":"stale","rows":[]}), 409),
        (json!({"rows":[{"id":99999999}],"version":"stale"}), 422),
        (json!({"rows":[{"id":id},{"id":id}],"version":version}), 422),
        (json!({"rows":vec![json!({"quantity":1});21],"version":version}), 422),
        (json!({"rows":[{"id":id,"quantity":"wrong"}],"version":version}), 422),
    ] {
        let r = ben.post(&app, &endpoint, json!({"data":{"lines":body}})).await;
        assert_eq!(r.status(), status, "{}", r.text());
    }
    for line in [json!({"quantity":1}), json!({"product_id":99999999,"quantity":1})] {
        let r = ben
            .post(
                &app,
                &endpoint,
                json!({"data":{"lines":{"rows":[line],"version":version}}}),
            )
            .await;
        assert_eq!(r.status(), 200, "{}", r.text());
        assert_eq!(r.json()["derived"][0]["value"], Value::Null);
    }
    let body =
        json!({"lines":{"version":version,"rows":[{"product_id":gloves.id,"quantity":3},{"id":id,"quantity":2}]}});
    let r = ben.post(&app, &endpoint, json!({"data":body})).await;
    assert_eq!(r.status(), 200, "{}", r.text());
    assert_eq!(r.json()["derived"][0]["value"], "€298.00");
    let saved = ben.patch(&app, &path, body).await;
    assert_eq!(saved.status(), 200, "{}", saved.text());
    assert_eq!(saved.json()["data"]["total_cents"], 29800);
}

#[laravel::test(app = common::create)]
async fn inline_estimate_uses_the_order_date_on_edit(app: Application) {
    app.travel_to("2026-12-10T12:00:00Z".parse::<laravel::time::Timestamp>().unwrap());
    let ben = Person::sign_in(&app, "ben@example.com").await;
    let printer = common::product(&app, "OPS-003").await;
    let saved = create(
        &app,
        &ben,
        json!({"product_id":printer.id,"quantity":1,"warehouse":"ams","customer":"Sale"}),
    )
    .await;
    let day = "2026-12-10".parse::<laravel::time::civil::Date>().unwrap();
    Product::query()
        .filter(Product::id.eq(printer.id))
        .update()
        .sale_ends_on(Some(day))
        .await
        .unwrap();
    app.travel_to("2026-12-11T12:00:00Z".parse::<laravel::time::Timestamp>().unwrap());
    let ben = Person::sign_in(&app, "ben@example.com").await;
    let path = format!("/resources/orders/records/{}/evaluate", saved["id"]);
    let r = ben.post(&app, &path, json!({"data":{"quantity":2}})).await;
    assert_eq!(r.status(), 200, "{}", r.text());
    assert_eq!(r.json()["derived"][0]["value"], "€398.00");
    let r = ben
        .post(
            &app,
            "/resources/orders/evaluate",
            json!({"data":{"product_id":printer.id,"quantity":2}}),
        )
        .await;
    assert_eq!(r.status(), 200, "{}", r.text());
    assert_eq!(r.json()["derived"][0]["value"], "€458.00");
}

#[laravel::test(app = common::create)]
async fn estimate_and_save_share_the_panel_day_at_the_end_of_a_sale(app: Application) {
    use laravel::time::Timestamp;
    app.travel_to("2026-12-11T00:15:00Z".parse::<Timestamp>().unwrap());
    let ben = Person::sign_in(&app, "ben@example.com").await;
    let printer = common::product(&app, "OPS-003").await;
    Product::query()
        .filter(Product::id.eq(printer.id))
        .update()
        .sale_ends_on(Some("2026-12-10".parse::<laravel::time::civil::Date>().unwrap()))
        .await
        .unwrap();
    // The panel is still on the sale day while the application clock has crossed midnight.
    backroom::testing::travel_to("2026-12-10T23:15:00Z".parse::<Timestamp>().unwrap(), async {
        let r = ben
            .post(
                &app,
                "/resources/orders/evaluate",
                json!({"data":{"product_id":printer.id,"quantity":1}}),
            )
            .await;
        assert_eq!(r.json()["derived"][0]["value"], "€199.00");
        let saved = create(
            &app,
            &ben,
            json!({"product_id":printer.id,"quantity":1,"warehouse":"ams","customer":"Last sale"}),
        )
        .await;
        assert_eq!(saved["placed_on"], "2026-12-10");
        assert_eq!(saved["total_cents"], 19900);
    })
    .await;
}
