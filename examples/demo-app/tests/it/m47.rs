//! The demo on backroom's extension kit and its save previews: the kit's module is served, the
//! extensions' modules still load (now importing the kit), and a dry run of a line's quantity
//! answers the order's total as derived, with the line as an updated row.

use app::models::{Order, OrderStatus, User};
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

fn change<'a>(changes: &'a Value, field: &str) -> Option<&'a Value> {
    changes.as_array()?.iter().find(|change| change["field"] == field)
}

/// Fails unless backroom's `ui/` built the kit into the crate the demo embeds.
fn require_kit() {
    let built = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../crates/backroom/dist/kit/v1/kit.js")
        .exists();
    assert!(
        built,
        "the extension kit isn't built: run `npm run build` in backroom's ui/ before these tests"
    );
}

#[laravel::test(app = crate::common::create)]
async fn the_kit_module_is_served(app: Application) {
    require_kit();
    let kit = app.get("/vendor/backroom/kit/v1/kit.js").await;
    kit.assert_ok();
    assert!(kit.text().contains("defineElement"), "the kit's module");
}

#[laravel::test(app = seeded)]
async fn the_extension_modules_on_the_kit_still_load(app: Application) {
    let admin = admin_user(&app).await;
    let html = app.get("/admin").acting_as(&admin).await.assert_ok().text();
    for (marker, files) in [
        (
            "/demo/demo.js?id=",
            [
                ("fields.js", include_str!("../../extensions/demo/fields.js")),
                ("words.js", include_str!("../../extensions/demo/words.js")),
                ("workbench.js", include_str!("../../extensions/demo/workbench.js")),
            ]
            .as_slice(),
        ),
        (
            "/guide/guide.js?id=",
            [("tour.js", include_str!("../../extensions/guide/tour.js"))].as_slice(),
        ),
    ] {
        let at = html.find(marker).unwrap_or_else(|| panic!("{marker} in the shell"));
        let start = html[..at].rfind('"').expect("the src's start") + 1;
        let base = &html[start..at + marker.find('?').expect("a query")];
        let base = &base[..base.rfind('/').expect("a directory")];
        for (file, body) in files {
            let reply = app.get(format!("{base}/{file}")).await;
            reply.assert_ok();
            assert_eq!(reply.text(), *body, "{file}");
            if *file != "words.js" {
                assert!(
                    body.contains("from '/vendor/backroom/kit/v1/kit.js'"),
                    "{file} imports the kit"
                );
            }
        }
        for gone in ["util.js", "shell.js"] {
            app.get(format!("{base}/{gone}")).await.assert_not_found();
        }
    }
}

#[laravel::test(app = seeded)]
async fn a_line_quantity_preview_derives_the_orders_total(app: Application) {
    let token = admin_token(&app).await;
    let order = app
        .scope(async || {
            Order::query()
                .filter(Order::status.eq(OrderStatus::Paid) & Order::deleted_at.is_null())
                .order_by(Order::number)
                .first()
                .await
        })
        .await
        .expect("query")
        .expect("a paid order");
    let read = app
        .get(format!("{API}/resources/orders/records/{}", order.id))
        .token(&token)
        .await;
    read.assert_ok();
    let lines = read.json()["inline"]["lines"].clone();
    let line = lines["rows"][0].clone();
    let quantity = line["quantity"].as_i64().expect("a quantity");
    let preview = app
        .patch(format!("{API}/resources/orders/records/{}/dry-run", order.id))
        .token(&token)
        .json(json!({ "lines": { "rows": [{ "id": line["id"], "quantity": quantity + 1 }], "version": lines["version"] } }))
        .await;
    preview.assert_ok();
    let body = preview.json();
    let total = change(&body["changes"], "total_cents").unwrap_or_else(|| panic!("the total changes: {body}"));
    assert_eq!(total["origin"], "derived", "the order's hook wrote it: {body}");
    assert_eq!(total["before"], json!(order.total_cents), "{body}");
    let rows = change(&body["changes"], "lines").expect("lines")["rows"].clone();
    assert_eq!(rows[0]["change"], "update", "{body}");
    assert_eq!(rows[0]["id"], line["id"].to_string().trim_matches('"'), "{body}");
    assert_eq!(
        change(&rows[0]["changes"], "quantity").expect("quantity")["after"],
        json!(quantity + 1),
        "{body}"
    );
    // Nothing was written.
    let stored = app
        .scope(async move || Order::query().filter(Order::id.eq(order.id)).first().await)
        .await
        .expect("query")
        .expect("the order");
    assert_eq!(stored.total_cents, order.total_cents);
}
