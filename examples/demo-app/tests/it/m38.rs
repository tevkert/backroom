//! Belongs-to titles, null placement, `before_save` and per-target outcomes in the demo: drafts
//! sort last by `published_at` on every database, products sort and search by their supplier's
//! name, an order without lines totals its quantity (`before_save`), "Mark shipped" ships the paid
//! orders and reports the rest, refund requests' "Decide" starts from a suggestion and needs an
//! agent's versions, and "Switch supplier" offers the suppliers the shop still buys from.

use app::models::{Note, Order, OrderLine, OrderStatus, Product, RefundRequest, RefundStatus, Supplier, User};
use backroom::Token;
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

fn seeded() -> Application {
    crate::common::configure().seed(app::seeders::database).create()
}

async fn mint(app: &Application, token: Token) -> String {
    app.scope(async move || backroom::panel().await?.mint(token).await)
        .await
        .expect("token minted")
        .secret
        .expose()
        .to_owned()
}

async fn admin(app: &Application) -> String {
    let id = app
        .scope(async || User::query().filter(User::email.eq("admin@example.com")).first().await)
        .await
        .expect("query")
        .expect("the seeded admin")
        .id;
    mint(app, Token::human(id).role("admin")).await
}

async fn get(app: &Application, raw: &str, path: &str) -> Value {
    let response = app.get(format!("{API}{path}")).token(raw).await;
    response.assert_ok();
    response.json()
}

fn rows(page: &Value) -> &Vec<Value> {
    page["data"].as_array().expect("rows")
}

/// The first orders in `status`, by number.
async fn orders(app: &Application, status: OrderStatus, limit: u64) -> Vec<Order> {
    app.scope(async move || {
        Order::query()
            .filter(Order::status.eq(status) & Order::deleted_at.is_null())
            .order_by(Order::number)
            .limit(limit)
            .get()
            .await
    })
    .await
    .expect("orders")
}

#[laravel::test(app = seeded)]
async fn drafts_sort_last_by_published_at_both_ways(app: Application) {
    let admin = admin(&app).await;
    let published = get(&app, &admin, "/resources/articles?filter[status]=published&per_page=1").await["total"]
        .as_u64()
        .expect("a count");
    assert!(published > 0);
    // One row a page: the last published article is row `published`, the first draft the next one.
    for sort in ["published_at", "-published_at"] {
        let row = async |page: u64| {
            let path = format!("/resources/articles?sort={sort}&per_page=1&page={page}&fields=published_at");
            get(&app, &admin, &path).await["data"][0]["published_at"].clone()
        };
        assert!(
            !row(published).await.is_null(),
            "{sort}: the published articles come first"
        );
        assert!(row(published + 1).await.is_null(), "{sort}: then the drafts");
    }
}

#[laravel::test(app = seeded)]
async fn products_sort_and_search_by_their_suppliers_name(app: Application) {
    let admin = admin(&app).await;
    // The panel lists the suppliers the shop still buys from: an archived one's products sort as
    // having none, so only the others' names are compared.
    let suppliers: std::collections::HashMap<i64, String> = app
        .scope(async || Supplier::query().get().await)
        .await
        .expect("suppliers")
        .into_iter()
        .filter(|supplier| supplier.archived_at.is_none())
        .map(|supplier| (supplier.id, supplier.name.to_lowercase()))
        .collect();
    let page = get(&app, &admin, "/resources/products?sort=supplier_id&per_page=100").await;
    let names: Vec<&String> = rows(&page)
        .iter()
        .filter_map(|row| row["supplier_id"].as_i64())
        .filter_map(|id| suppliers.get(&id))
        .collect();
    assert!(names.len() > 10, "{page}");
    assert!(
        names.windows(2).all(|pair| pair[0] <= pair[1]),
        "by the supplier's name: {names:?}"
    );

    let (supplier, name) = suppliers
        .iter()
        .next()
        .map(|(id, name)| (*id, name.clone()))
        .expect("a supplier");
    let word = name.split_whitespace().next().expect("a word").to_owned();
    let found = get(&app, &admin, &format!("/resources/products?q={word}&per_page=100")).await;
    assert!(
        rows(&found).iter().any(|row| row["supplier_id"] == supplier),
        "a search for `{word}` finds the products of `{name}`: {found}"
    );
}

#[laravel::test(app = seeded)]
async fn an_orders_total_follows_its_quantity(app: Application) {
    let admin = admin(&app).await;
    let order = orders(&app, OrderStatus::Paid, 1).await.remove(0);
    // Without lines, the total follows the quantity and the product's price.
    app.scope(async move || {
        OrderLine::query()
            .filter(OrderLine::order_id.eq(order.id))
            .delete()
            .await
    })
    .await
    .expect("lines removed");
    let price = app
        .scope(async move || Product::find(order.product_id).await)
        .await
        .expect("query")
        .expect("the product")
        .price;
    let quantity = if order.quantity == 3 { 4 } else { 3 };
    app.patch(format!("{API}/resources/orders/records/{}", order.id))
        .token(&admin)
        .json(json!({ "quantity": quantity, "total_cents": 1 }))
        .await
        .assert_ok();
    let stored = app
        .scope(async move || Order::find(order.id).await)
        .await
        .expect("query")
        .expect("the order");
    let expected = (price * Decimal::from(quantity) * Decimal::from(100)).round(0).to_i64();
    assert_eq!(
        Some(stored.total_cents),
        expected,
        "the derived total, not the one sent"
    );

    // A write that leaves the quantity and the product alone keeps the total it was sent.
    app.patch(format!("{API}/resources/orders/records/{}", order.id))
        .token(&admin)
        .json(json!({ "total_cents": 4200 }))
        .await
        .assert_ok();
    let kept = app
        .scope(async move || Order::find(order.id).await)
        .await
        .expect("query")
        .expect("the order");
    assert_eq!(kept.total_cents, 4200);
}

#[laravel::test(app = seeded)]
async fn mark_shipped_ships_the_paid_orders_and_reports_the_rest(app: Application) {
    let admin = admin(&app).await;
    let paid = orders(&app, OrderStatus::Paid, 2).await;
    let pending = orders(&app, OrderStatus::Pending, 1).await.remove(0);
    let ids = [paid[0].id.to_string(), paid[1].id.to_string(), pending.id.to_string()];
    let ran = app
        .post(format!("{API}/resources/orders/actions/mark_shipped"))
        .token(&admin)
        .json(json!({ "target_ids": ids, "input": {} }))
        .await;
    ran.assert_ok();
    let reply = ran.json();
    assert_eq!(reply["result"], json!({ "updated": 2, "total": 2 }), "{reply}");
    assert_eq!(reply["outcomes"]["completed"], 2, "{reply}");
    assert_eq!(
        reply["outcomes"]["rejected"],
        json!([{ "id": pending.id.to_string(), "reason_code": "refused", "reason": "Not paid yet." }]),
        "{reply}"
    );
    for order in &paid {
        let id = order.id;
        let shipped = app
            .scope(async move || Order::find(id).await)
            .await
            .expect("query")
            .expect("the order");
        assert_eq!(shipped.status, OrderStatus::Shipped);
        assert_eq!(shipped.tracking_number, Some(format!("TRK-{}", order.number)));
    }
    let id = pending.id;
    let left = app
        .scope(async move || Order::find(id).await)
        .await
        .expect("query")
        .expect("the order");
    assert_eq!(left.status, OrderStatus::Pending, "the skipped order is untouched");
}

#[laravel::test(app = seeded)]
async fn decide_starts_from_a_suggestion_and_needs_an_agents_versions(app: Application) {
    let admin = admin(&app).await;
    let request = app
        .scope(async || {
            RefundRequest::query()
                .filter(RefundRequest::status.eq(RefundStatus::Pending))
                .first()
                .await
        })
        .await
        .expect("query")
        .expect("a pending request");
    let prefill = get(
        &app,
        &admin,
        &format!(
            "/resources/refund-requests/actions/decide_request/prefill/{}",
            request.id
        ),
    )
    .await;
    assert_eq!(
        prefill["data"],
        json!({ "refund": true, "note": "Your money is on its way back." }),
        "a shipped order's request is suggested for approval"
    );

    let otto = app
        .scope(async || User::query().filter(User::email.eq("ops@example.com")).first().await)
        .await
        .expect("query")
        .expect("the seeded ops person");
    let agent = mint(&app, Token::delegated(otto.id, "refund-desk").role("ops")).await;
    let path = format!("{API}/resources/refund-requests/actions/decide_request");
    let decline = json!({ "refund": false, "note": "Please send a photo of the mug first." });
    let blind = app
        .post(&path)
        .token(&agent)
        .json(json!({ "target_ids": [request.id], "input": decline }))
        .await;
    blind.assert_status(422);
    assert!(
        blind.json()["error"]["fields"]["expected_versions"].is_array(),
        "{}",
        blind.text()
    );

    let listed = get(&app, &agent, "/resources/refund-requests").await;
    let version = listed["versions"][request.id.to_string()]
        .as_str()
        .expect("the request's version")
        .to_owned();
    let decided = app
        .post(&path)
        .token(&agent)
        .json(json!({ "target_ids": [request.id], "input": decline, "expected_versions": { request.id.to_string(): version } }))
        .await;
    // A person's agent asks them before a destructive action, and it runs as it was asked.
    decided.assert_status(202);
    let approval = decided.json()["approval_id"].as_str().expect("an approval").to_owned();
    app.post(format!("/admin/api/v2/approvals/{approval}/approve"))
        .acting_as(&otto)
        .json(json!({}))
        .await
        .assert_ok();
    let id = request.id;
    let stored = app
        .scope(async move || RefundRequest::find(id).await)
        .await
        .expect("query")
        .expect("the request");
    assert_eq!(stored.status, RefundStatus::Declined);
}

#[laravel::test(app = seeded)]
async fn switch_supplier_offers_the_suppliers_still_in_use(app: Application) {
    let admin = admin(&app).await;
    let schema = get(&app, &admin, "/schema").await;
    let input = schema["resources"]
        .as_array()
        .and_then(|resources| resources.iter().find(|res| res["slug"] == "products"))
        .and_then(|res| res["actions"].as_array())
        .and_then(|actions| actions.iter().find(|action| action["name"] == "switch_supplier"))
        .map(|action| action["input_schema"].clone())
        .expect("switch_supplier");
    assert_eq!(
        input["properties"]["supplier"]["x-admin"]["options"], "computed",
        "{input}"
    );
    assert_eq!(input["properties"]["reason"]["x-admin"]["kind"], "text", "{input}");

    let offered = get(
        &app,
        &admin,
        "/resources/products/actions/switch_supplier/options/supplier?limit=100",
    )
    .await;
    let offered: Vec<i64> = rows(&offered)
        .iter()
        .filter_map(|option| option["value"].as_i64())
        .collect();
    let (active, archived): (Vec<Supplier>, Vec<Supplier>) = app
        .scope(async || Supplier::query().get().await)
        .await
        .expect("suppliers")
        .into_iter()
        .partition(|supplier| supplier.archived_at.is_none());
    assert!(!archived.is_empty(), "the seed archives a supplier");
    assert!(
        archived.iter().all(|supplier| !offered.contains(&supplier.id)),
        "{offered:?}"
    );
    assert!(
        active.iter().all(|supplier| offered.contains(&supplier.id)),
        "{offered:?}"
    );

    let target = active[0].id;
    let product = app
        .scope(async || Product::query().order_by(Product::id).first().await)
        .await
        .expect("query")
        .expect("a product");
    let ran = app
        .post(format!("{API}/resources/products/actions/switch_supplier"))
        .token(&admin)
        .json(json!({ "target_ids": [product.id], "input": { "supplier": target, "reason": "Cheaper freight." } }))
        .await;
    ran.assert_ok();
    let id = product.id;
    let moved = app
        .scope(async move || Product::find(id).await)
        .await
        .expect("query")
        .expect("the product");
    assert_eq!(moved.supplier_id, Some(target));
    let note = app
        .scope(async move || {
            Note::query()
                .filter(Note::subject_type.eq("product") & Note::subject_id.eq(id.to_string()))
                .order_by(Note::id.desc())
                .first()
                .await
        })
        .await
        .expect("query")
        .expect("a note");
    assert_eq!(note.body, "Switched supplier: Cheaper freight.");
}
