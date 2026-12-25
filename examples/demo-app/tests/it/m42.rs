//! The demo's list shape: the orders open grouped by status with their totals, a pending order
//! waiting over a week is toned, and the products' "Discounted" view compares two columns.

use app::models::{Order, OrderStatus, Product, User};
use backroom::Token;
use laravel::testing::prelude::*;
use serde_json::Value;

const API: &str = "/api/admin/v2";

fn seeded() -> Application {
    crate::common::configure().seed(app::seeders::database).create()
}

async fn admin(app: &Application) -> String {
    let id = app
        .scope(async || User::query().filter(User::email.eq("admin@example.com")).first().await)
        .await
        .expect("query")
        .expect("the seeded admin")
        .id;
    app.scope(async move || backroom::panel().await?.mint(Token::human(id).role("admin")).await)
        .await
        .expect("token minted")
        .secret
        .expose()
        .to_owned()
}

async fn get(app: &Application, token: &str, path: &str) -> Value {
    let response = app.get(format!("{API}{path}")).token(token).await;
    response.assert_ok();
    response.json()
}

#[laravel::test(app = seeded)]
async fn the_orders_group_by_status_and_total_their_columns(app: Application) {
    let admin = admin(&app).await;
    let page = get(&app, &admin, "/resources/orders?group_by=status&per_page=100").await;
    let groups = page["groups"]["items"].as_array().expect("groups");
    assert!(!groups.is_empty(), "{page}");
    for group in groups {
        let status: OrderStatus = serde_json::from_value(group["key"].clone()).expect("a status");
        let live = app
            .scope(async move || {
                Order::query()
                    .filter(Order::deleted_at.is_null() & Order::status.eq(status))
                    .count()
                    .await
            })
            .await
            .expect("count");
        assert_eq!(group["count"], live, "{status:?}");
    }
    let counted = get(&app, &admin, "/resources/orders/count?with=summaries").await;
    let quantity = app
        .scope(async || {
            let orders = Order::query().filter(Order::deleted_at.is_null()).get().await?;
            Ok::<i64, laravel::Error>(orders.iter().map(|order| i64::from(order.quantity)).sum())
        })
        .await
        .expect("sum");
    assert_eq!(counted["summaries"]["quantity"]["value"], quantity, "{counted}");
    assert_eq!(counted["summaries"]["total_cents"]["op"], "sum");
    // Each toned order is one of the declared tones.
    let tones = page["tones"].as_object().cloned().unwrap_or_default();
    for tone in tones.values() {
        assert!(
            ["Waiting over a week", "Refunded"].contains(&tone["label"].as_str().expect("label")),
            "{tone}"
        );
    }
    get(&app, &admin, "/resources/orders?view=placed_today").await;
}

#[laravel::test(app = seeded)]
async fn on_sale_lists_the_products_whose_sale_price_is_below_the_price(app: Application) {
    let admin = admin(&app).await;
    // Two active products on sale: one below its price, one (by mistake) above it.
    let ids: Vec<i64> = app
        .scope(async || {
            Product::query()
                .filter(Product::active.eq(true))
                .order_by(Product::id)
                .get()
                .await
        })
        .await
        .expect("products")
        .into_iter()
        .take(2)
        .map(|product| product.id)
        .collect();
    for (id, sale) in [(ids[0], "0.50"), (ids[1], "100000.00")] {
        app.scope(async move || {
            laravel::db::table("products")
                .filter(laravel::db::col("id").eq(id))
                .update(laravel::db::Values::new().set("sale_price", sale))
                .await
        })
        .await
        .expect("priced");
    }
    let page = get(
        &app,
        &admin,
        "/resources/products?view=on_sale&per_page=50&filter[active][eq]=true",
    )
    .await;
    let listed: Vec<i64> = page["data"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["id"].as_i64().expect("id"))
        .collect();
    // The list leaves the trashed products out.
    let expected: Vec<i64> = app
        .scope(async || {
            Product::query()
                .filter(Product::active.eq(true) & Product::deleted_at.is_null())
                .order_by(Product::id)
                .get()
                .await
        })
        .await
        .expect("products")
        .into_iter()
        .filter(|product| product.sale_price.as_ref().is_some_and(|sale| *sale < product.price))
        .map(|product| product.id)
        .collect();
    let mut listed = listed;
    listed.sort_unstable();
    assert_eq!(listed, expected);
    assert!(listed.contains(&ids[0]) && !listed.contains(&ids[1]), "{listed:?}");
    // The one above its price is toned as a mistake.
    let mut tones = serde_json::Map::new();
    for number in 1.. {
        let page = get(
            &app,
            &admin,
            &format!("/resources/products?per_page=50&filter[active][eq]=true&page={number}"),
        )
        .await;
        tones.extend(page["tones"].as_object().cloned().unwrap_or_default());
        if page["has_more"] != true {
            break;
        }
    }
    assert_eq!(tones[&ids[1].to_string()]["tone"], "critical", "{tones:?}");
    assert!(
        tones
            .get(&ids[0].to_string())
            .is_none_or(|tone| tone["tone"] != "critical"),
        "{tones:?}"
    );
}

/// The products' view of the ones below their price is called "Discounted": "On sale" is the
/// shop's word for a product it sells (the count above the list), and the seeded shop has a few
/// discounted products for the view to list.
#[laravel::test(app = seeded)]
async fn the_discounted_view_lists_the_seeded_discounts_under_its_own_name(app: Application) {
    let admin = admin(&app).await;
    let schema = get(&app, &admin, "/schema").await;
    let products = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == "products")
        .expect("products");
    let labels: Vec<&str> = products["views"]
        .as_array()
        .expect("views")
        .iter()
        .map(|view| view["label"].as_str().expect("label"))
        .collect();
    assert!(
        labels.contains(&"Discounted") && !labels.contains(&"On sale"),
        "{labels:?}"
    );

    let page = get(&app, &admin, "/resources/products?view=on_sale&per_page=100").await;
    let rows = page["data"].as_array().expect("rows");
    assert!(
        rows.len() >= 5,
        "the seeded shop discounts a handful of products: {}",
        rows.len()
    );
    let amount = |value: &Value| value.as_str().expect("a decimal").parse::<f64>().expect("a number");
    for row in rows {
        assert!(amount(&row["sale_price"]) < amount(&row["price"]), "{row}");
        assert_eq!(row["active"], true, "only products on sale are discounted: {row}");
    }
}

/// The sidebar opens the products on sale (`filter[active][eq]=true`). Its tabs count under that
/// chip: "Off sale" counts none, as its list shows none, and clearing the chip or searching counts
/// again.
#[laravel::test(app = seeded)]
async fn the_products_tabs_count_under_the_sidebars_on_sale_chip(app: Application) {
    let admin = admin(&app).await;
    let counts = async |query: &str| -> Vec<(String, Value)> {
        get(&app, &admin, &format!("/resources/products/views?{query}")).await["data"]
            .as_array()
            .expect("counts")
            .iter()
            .map(|entry| {
                (
                    entry["name"].as_str().expect("a view").to_owned(),
                    entry["count"].clone(),
                )
            })
            .collect()
    };
    let total =
        async |query: &str| get(&app, &admin, &format!("/resources/products/count?{query}")).await["total"].clone();

    let on_sale = counts("filter[active][eq]=true").await;
    let off_sale = on_sale
        .iter()
        .find(|(name, _)| name == "off_sale")
        .expect("the off-sale tab");
    assert_eq!(off_sale.1, 0, "{on_sale:?}");
    let everything = counts("").await;
    let off_sale_all = everything
        .iter()
        .find(|(name, _)| name == "off_sale")
        .expect("the off-sale tab");
    assert!(
        off_sale_all.1.as_u64().expect("a count") > 0,
        "the seeded shop has products off sale: {everything:?}"
    );

    for query in [
        "filter[active][eq]=true",
        "",
        "q=Amber",
        "filter[active][eq]=true&q=Amber",
    ] {
        for (view, count) in counts(query).await {
            let joined = if query.is_empty() {
                format!("view={view}")
            } else {
                format!("{query}&view={view}")
            };
            assert_eq!(count, total(&joined).await, "{query} on {view}");
        }
    }
}
