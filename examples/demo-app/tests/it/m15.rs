//! The demo's queued and approved actions: each is in the manifest with the shape that shows its feature, the
//! moderator agent gets the `notify` tool, and `rescrape` runs to `succeeded` on the `sync`
//! queue from the body the SPA's CLS script sends (`{target_ids, input: {}}`).

use app::models::{Product, User};
use backroom::security::tokens::{self, MintRequest};
use backroom::{ActorKind, Token};
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

async fn admin_token(app: &Application) -> String {
    let request = MintRequest::new("ada", ActorKind::Human)
        .actor_id("user:1")
        .roles(["admin"]);
    app.scope(async move || tokens::mint_trusted("console", request).await)
        .await
        .expect("token minted")
        .secret
        .expose()
        .to_owned()
}

async fn ada(app: &Application) -> User {
    app.scope(async || User::query().filter(User::email.eq("admin@example.com")).first().await)
        .await
        .expect("query")
        .expect("seeded admin")
}

/// The action `name` of resource `slug` in `manifest`.
fn action<'a>(manifest: &'a Value, slug: &str, name: &str) -> &'a Value {
    manifest["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == slug)
        .unwrap_or_else(|| panic!("no resource {slug}"))["actions"]
        .as_array()
        .expect("actions")
        .iter()
        .find(|action| action["name"] == name)
        .unwrap_or_else(|| panic!("no action {slug}.{name}"))
}

#[laravel::test(app = crate::common::create)]
async fn every_new_action_is_in_the_manifest(app: Application) {
    let ada = ada(&app).await;
    let response = app
        .get("/admin/api/v2/schema")
        .acting_as(&ada)
        .header("accept", "application/json")
        .await;
    response.assert_ok();
    let manifest = response.json();

    // Products: a queued rescrape, a reparse with computed options, the gated reprice that
    // previews, and a standalone stock check.
    let rescrape = action(&manifest, "products", "rescrape");
    assert_eq!(rescrape["queued"], json!({ "timeout_seconds": 900 }), "{rescrape}");
    assert_eq!(rescrape["side_effect"], "mutating");
    assert_eq!(
        rescrape["input_schema"]["required"].as_array().map_or(0, Vec::len),
        0,
        "rescrape takes `{{}}`: {rescrape}"
    );
    let reparse = action(&manifest, "products", "reparse");
    assert_eq!(
        reparse["input_schema"]["properties"]["parser"]["x-admin"]["options"], "computed",
        "{reparse}"
    );
    let reprice = action(&manifest, "products", "reprice");
    assert_eq!(reprice["approval"]["by"], json!(["admin", "ops"]), "{reprice}");
    assert_eq!(reprice["preview"], true, "{reprice}");
    let stock_check = action(&manifest, "products", "stock_check");
    assert_eq!(stock_check["target"], "standalone", "{stock_check}");
    assert_eq!(stock_check["side_effect"], "read_only");

    // Orders: archive on all matching (bulk only), and a slow read-only export.
    let archive = action(&manifest, "orders", "archive");
    assert_eq!(archive["max_targets"], 1000, "{archive}");
    assert_eq!(archive["queued"], json!({ "timeout_seconds": 600 }), "{archive}");
    assert_eq!(archive["placement"], json!(["bulk"]), "{archive}");
    let export = action(&manifest, "orders", "export_slow");
    assert!(export["queued"].is_object(), "{export}");
    assert_eq!(export["side_effect"], "read_only");

    // Suppliers: a key rotation that reveals a secret at once, and a reindex an admin approves
    // before it runs in the background.
    let rotate = action(&manifest, "suppliers", "rotate_key");
    assert_eq!(rotate["reveals"], true, "{rotate}");
    assert!(rotate["queued"].is_null() && rotate["approval"].is_null(), "{rotate}");
    let reindex = action(&manifest, "suppliers", "reindex");
    assert!(reindex["queued"].is_object(), "{reindex}");
    assert_eq!(reindex["approval"]["by"], json!(["admin"]), "{reindex}");

    // The moderator agent may notify admins.
    let moderator = app
        .scope(async || {
            backroom::panel()
                .await?
                .mint(Token::agent("moderator-agent").role("moderator"))
                .await
        })
        .await
        .expect("token minted")
        .secret
        .expose()
        .to_owned();
    let listed = app
        .post("/api/admin/mcp")
        .token(&moderator)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }))
        .header("accept", "application/json, text/event-stream")
        .await;
    let tools: Vec<String> = listed.json()["result"]["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
        .collect();
    assert!(tools.iter().any(|tool| tool == "notify"), "{tools:?}");
}

#[laravel::test(app = crate::common::create)]
async fn rescrape_runs_to_succeeded_on_the_sync_queue(app: Application) {
    let product = app
        .scope(async || {
            create!(Product {
                name: "Stoneware mug",
                sku: "CER-0201",
                price: "18.00".parse::<Decimal>()?,
                cost_cents: 610_i64,
                active: true,
            })
            .await
        })
        .await
        .expect("product");
    let token = admin_token(&app).await;

    let started = app
        .post(format!("{API}/resources/products/actions/rescrape"))
        .token(&token)
        .json(json!({ "target_ids": [product.id.to_string()], "input": {} }))
        .header("accept", "application/json")
        .await;
    assert_eq!(started.status(), 202, "{}", started.text());
    let receipt = started.json();
    assert_eq!(receipt["status"], "queued", "{receipt}");
    let run_id = receipt["run_id"].as_str().expect("run_id").to_owned();

    // On `sync` the run already ran, right after the request committed.
    let run = app
        .get(format!("{API}/runs/{run_id}"))
        .token(&token)
        .header("accept", "application/json")
        .await;
    run.assert_ok();
    let run = run.json()["data"].clone();
    assert_eq!(run["status"], "succeeded", "{run}");
    assert_eq!(run["progress"]["done"], 1, "{run}");
    assert_eq!(run["progress"]["failed"], 0, "{run}");
    assert_eq!(run["result"]["message"], "Rescraped 1 of 1 products.", "{run}");

    let scraped = app
        .scope(async move || Product::query().filter(Product::id.eq(product.id)).first().await)
        .await
        .expect("query")
        .expect("product");
    assert!(
        scraped
            .specs
            .as_ref()
            .and_then(|specs| specs.get("scraped_on"))
            .is_some(),
        "{:?}",
        scraped.specs
    );
}
