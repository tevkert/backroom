//! The demo's screens: the articles' board, the supplier's review and the supplier's identity
//! card, each projected for the person reading the manifest, from a lazy entry module.

use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// A seeded person of `main`, by email.
async fn user(app: &Application, email: &'static str) -> app::models::User {
    app.scope(async move || {
        app::models::User::query()
            .filter(app::models::User::email.eq(email))
            .first()
            .await
    })
    .await
    .expect("query")
    .unwrap_or_else(|| panic!("the seeded {email}"))
}

/// `slug`'s `screens` in the manifest `email` reads (`null` without any).
async fn screens_for(app: &Application, email: &'static str, slug: &str) -> Value {
    let person = user(app, email).await;
    let schema: Value = app
        .get("/admin/api/v2/schema")
        .acting_as(&person)
        .header("accept", "application/json")
        .await
        .assert_ok()
        .json();
    schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == slug)
        .unwrap_or_else(|| panic!("{slug} in {email}'s manifest"))
        .get("screens")
        .cloned()
        .unwrap_or(Value::Null)
}

#[laravel::test(app = crate::common::create)]
async fn the_articles_board_draws_what_each_reader_reads(app: Application) {
    let admin = screens_for(&app, "admin@example.com", "articles").await;
    assert_eq!(
        admin,
        json!({ "index": { "tag": "demo-articles-board", "label": "Board", "fields": ["title", "status", "published_at", "author_id", "author_email"] } }),
    );
    // A writer reads their own articles but not their authors' emails: the optional field is left out.
    let writer = screens_for(&app, "wren@example.com", "articles").await;
    assert_eq!(
        writer["index"]["fields"],
        json!(["title", "status", "published_at", "author_id"])
    );
}

#[laravel::test(app = crate::common::create)]
async fn suppliers_have_a_review_and_an_identity_card(app: Application) {
    let identity = json!({ "tag": "demo-supplier-form", "label": "Identity", "fields": ["name", "website", "contact_email", "country"] });
    let admin = screens_for(&app, "admin@example.com", "suppliers").await;
    assert_eq!(
        admin,
        json!({ "detail": { "tag": "demo-supplier-review", "label": "Review" }, "create": identity, "edit": identity }),
    );
    // Ops reads suppliers and runs their actions, and writes none: the review only.
    let ops = screens_for(&app, "ops@example.com", "suppliers").await;
    assert_eq!(
        ops,
        json!({ "detail": { "tag": "demo-supplier-review", "label": "Review" } })
    );
}

#[laravel::test(app = crate::common::create)]
async fn the_screens_module_is_lazy(app: Application) {
    let admin = user(&app, "admin@example.com").await;
    let html = app.get("/admin").acting_as(&admin).await.assert_ok().text();
    let start = html.find(r#"id="backroom-bootstrap">"#).expect("the bootstrap") + r#"id="backroom-bootstrap">"#.len();
    let bootstrap: Value =
        serde_json::from_str(&html[start..start + html[start..].find("</script>").expect("its end")]).expect("JSON");
    let demo = bootstrap["extensions"]
        .as_array()
        .expect("extensions")
        .iter()
        .find(|extension| extension["id"] == "demo")
        .expect("the demo extension")
        .clone();
    let screens = demo["lazy"]
        .as_array()
        .expect("lazy modules")
        .iter()
        .find(|entry| entry["elements"] == json!(["demo-articles-board", "demo-supplier-review", "demo-supplier-form"]))
        .expect("the screens module")
        .clone();
    let url = screens["url"].as_str().expect("its URL");
    assert!(url.contains("/demo/screens.js?id="), "{url}");
    assert!(
        !html.contains(&format!(r#"src="{url}""#)),
        "no script for the lazy entry"
    );
    let asset = app.get(url).await;
    asset.assert_ok();
    let text = asset.text();
    assert!(text.contains("defineScreen") && text.contains("defineFormElement"));
}

/// A token for the seeded person `email`, with `role`.
async fn token_for(app: &Application, email: &'static str, role: &str) -> String {
    let person = user(app, email).await;
    let token = backroom::Token::human(person.id).role(role);
    app.scope(async move || backroom::panel().await?.mint(token).await)
        .await
        .expect("token minted")
        .secret
        .expose()
        .to_owned()
}

/// A card's Publish sends the version the board drew it with: a draft that changed since answers
/// `409 stale_context` to the dry run and to the run, and nothing is published or asked for.
#[laravel::test(app = crate::common::create)]
async fn a_stale_publish_from_the_board_is_refused(app: Application) {
    let admin = token_for(&app, "admin@example.com", "admin").await;
    let list: Value = app
        .get("/api/admin/v2/resources/articles?fields=title,status&versions=1&with=row_actions&per_page=100")
        .token(&admin)
        .await
        .assert_ok()
        .json();
    let id = list["data"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["id"].to_string())
        .find(|id| list["row_actions"][id]["publish"].is_null() && list["row_actions"][id].get("publish").is_some())
        .expect("a draft the admin may publish");
    let version = list["versions"][&id].as_str().expect("its version").to_owned();
    let drawn = json!({ "target_ids": [id.clone()], "input": {}, "expected_versions": { id.clone(): version } });
    let dry = app
        .post("/api/admin/v2/resources/articles/actions/publish/dry-run")
        .token(&admin)
        .json(drawn.clone())
        .await;
    assert_eq!(dry.json()["status"], "dry_run", "{}", dry.json());

    let stale =
        json!({ "target_ids": [id.clone()], "input": {}, "expected_versions": { id.clone(): "an older version" } });
    for path in ["publish/dry-run", "publish"] {
        let refused = app
            .post(format!("/api/admin/v2/resources/articles/actions/{path}"))
            .token(&admin)
            .json(stale.clone())
            .await;
        refused.assert_status(409);
        assert_eq!(refused.json()["error"]["code"], "stale_context", "{path}");
    }
    let after: Value = app
        .get(format!("/api/admin/v2/resources/articles/records/{id}"))
        .token(&admin)
        .await
        .assert_ok()
        .json();
    assert_ne!(after["data"]["status"], "published", "nothing ran");
}

/// The supplier review links its contract through the snapshot's `fileUrl`, which points at the
/// record's file route: the admin, who may read the contract, gets the file; ops, who reads the
/// supplier but not the contract, gets no file, and no `contract` in the record either.
/// The demo with its whole seed: suppliers too.
fn seeded() -> Application {
    crate::common::configure().seed(app::seeders::database).create()
}

#[laravel::test(app = seeded)]
async fn the_contract_file_answers_per_actor(app: Application) {
    let admin = token_for(&app, "admin@example.com", "admin").await;
    let ops = token_for(&app, "ops@example.com", "ops").await;
    let receipt = crate::m29::upload(&app, &admin, "suppliers", "contract", "terms.pdf", b"%PDF-1.4 terms").await;
    let list: Value = app
        .get("/api/admin/v2/resources/suppliers?fields=id,name&per_page=1")
        .token(&admin)
        .await
        .assert_ok()
        .json();
    let key = &list["data"][0]["id"];
    let id = key.as_str().map_or_else(|| key.to_string(), str::to_owned);
    let saved = app
        .patch(format!("/api/admin/v2/resources/suppliers/records/{id}"))
        .token(&admin)
        .json(json!({ "contract": { "upload": receipt } }))
        .await;
    saved.assert_ok();

    let file = format!("/api/admin/v2/resources/suppliers/records/{id}/files/contract");
    let fetched = app.get(&file).token(&admin).await;
    fetched.assert_ok();
    assert_eq!(fetched.text(), "%PDF-1.4 terms");
    let record: Value = app
        .get(format!("/api/admin/v2/resources/suppliers/records/{id}"))
        .token(&ops)
        .await
        .assert_ok()
        .json();
    assert!(record["data"].get("contract").is_none(), "{record}");
    let refused = app.get(&file).token(&ops).await;
    assert!(
        matches!(refused.status().as_u16(), 403 | 404),
        "ops gets no contract: {}",
        refused.status()
    );
}
