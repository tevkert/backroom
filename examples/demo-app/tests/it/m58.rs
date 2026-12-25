//! The demo's React sheet: `catalog-product-sheet` draws a product's record from one prebuilt
//! module (`extensions/catalog/product-sheet.js`, built by `examples/react-extension`), which the
//! demo embeds and serves without Node; and the committed declarations its plain-JS modules are
//! typed by stay current.

use app::models::User;
use backroom::Token;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";
const SHEET: &str = "catalog-product-sheet";

fn seeded() -> Application {
    crate::common::configure().seed(app::seeders::database).create()
}

/// A token for the seeded person `email`, with `role`.
async fn token(app: &Application, email: &'static str, role: &'static str) -> String {
    let id = app
        .scope(async move || User::query().filter(User::email.eq(email)).first().await)
        .await
        .expect("query")
        .expect("the seeded person")
        .id;
    app.scope(async move || backroom::panel().await?.mint(Token::human(id).role(role)).await)
        .await
        .expect("token minted")
        .secret
        .expose()
        .to_owned()
}

/// A seeded person of `main`, by email.
async fn user(app: &Application, email: &'static str) -> User {
    app.scope(async move || User::query().filter(User::email.eq(email)).first().await)
        .await
        .expect("query")
        .unwrap_or_else(|| panic!("the seeded {email}"))
}

/// The page's bootstrap.
fn bootstrap(html: &str) -> Value {
    let marker = r#"id="backroom-bootstrap">"#;
    let start = html.find(marker).expect("the bootstrap") + marker.len();
    serde_json::from_str(&html[start..start + html[start..].find("</script>").expect("its end")]).expect("JSON")
}

fn header(response: &laravel::testing::TestResponse, name: &str) -> String {
    response
        .header(name)
        .unwrap_or_else(|| panic!("a {name} header"))
        .to_owned()
}

#[laravel::test(app = crate::common::create)]
async fn the_catalog_extension_is_lazy_only_and_serves_its_one_module(app: Application) {
    let admin = user(&app, "admin@example.com").await;
    let html = app.get("/admin").acting_as(&admin).await.assert_ok().text();
    let extensions = bootstrap(&html)["extensions"].clone();
    let catalog = extensions
        .as_array()
        .expect("extensions")
        .iter()
        .find(|extension| extension["id"] == "catalog")
        .expect("the catalog extension")
        .clone();
    assert_eq!(catalog["lazy_only"], json!(true), "{catalog}");
    assert_eq!(catalog["elements"], json!([SHEET]));
    assert_eq!(catalog["stylesheets"], json!([]), "nothing to preload");
    let lazy = catalog["lazy"].as_array().expect("lazy modules");
    assert_eq!(lazy.len(), 1, "{catalog}");
    assert_eq!(lazy[0]["elements"], json!([SHEET]));
    let url = lazy[0]["url"].as_str().expect("its URL");
    assert!(url.contains("/catalog/product-sheet.js?id="), "{url}");
    assert!(
        !html.contains(&format!(r#"src="{url}""#)),
        "the shell leaves it to the SPA"
    );

    let module = app.get(url).await;
    module.assert_ok();
    assert_eq!(header(&module, "content-type"), "text/javascript; charset=utf-8");
    assert_eq!(header(&module, "x-content-type-options"), "nosniff");
    assert_eq!(header(&module, "cache-control"), "public, max-age=31536000, immutable");
    assert!(
        module.text() == include_str!("../../extensions/catalog/product-sheet.js"),
        "the committed bytes, as they are"
    );
}

#[laravel::test(app = crate::common::create)]
async fn the_catalog_directory_embeds_the_bundle_only(app: Application) {
    // What `embed!` takes: every file under the directory but dot files.
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("extensions/catalog");
    let mut files: Vec<String> = std::fs::read_dir(&dir)
        .expect("the catalog directory")
        .map(|entry| entry.expect("an entry").file_name().to_string_lossy().into_owned())
        .filter(|name| !name.starts_with('.'))
        .collect();
    files.sort();
    assert_eq!(files, ["product-sheet.js"]);

    let admin = user(&app, "admin@example.com").await;
    let html = app.get("/admin").acting_as(&admin).await.assert_ok().text();
    let url = bootstrap(&html)["extensions"]
        .as_array()
        .expect("extensions")
        .iter()
        .find(|extension| extension["id"] == "catalog")
        .and_then(|catalog| catalog["lazy"][0]["url"].as_str().map(str::to_owned))
        .expect("the module's URL");
    let base = &url[..url.rfind('/').expect("a directory")];
    app.get(format!("{base}/product-sheet.js")).await.assert_ok();
    for missing in [
        "product-sheet.js.map",
        "_types/main/products.d.ts",
        "_kit/kit.js",
        "package.json",
        "README.md",
    ] {
        let response = app.get(format!("{base}/{missing}")).await;
        assert_eq!(response.status().as_u16(), 404, "{missing}");
    }
}

#[laravel::test(app = crate::common::create)]
async fn the_committed_declarations_are_current(app: Application) {
    for slug in ["products", "articles", "suppliers"] {
        let run = app
            .command(&format!(
                "backroom:extension --types {slug} --panel main --check --dir extensions"
            ))
            .await;
        assert_eq!(
            run.exit_code(),
            0,
            "extensions/_types/main/{slug}.d.ts is stale; run `cargo run -- backroom:extension --types {slug} --panel main --dir extensions`:\n{}",
            run.output()
        );
    }
}

#[laravel::test(app = seeded)]
async fn the_unit_cost_reaches_the_sheet_for_an_admin_only(app: Application) {
    let admin = token(&app, "admin@example.com", "admin").await;
    let ops = token(&app, "ops@example.com", "ops").await;
    let listed: Value = app
        .get(format!("{API}/resources/products?per_page=1"))
        .token(&admin)
        .await
        .assert_ok()
        .json();
    let id = listed["data"][0]["id"]
        .as_i64()
        .unwrap_or_else(|| panic!("a seeded product: {listed}"));

    let read = |raw: String| {
        let path = format!("{API}/resources/products/records/{id}");
        let app = &app;
        async move { app.get(path).token(&raw).await.assert_ok().json() }
    };
    let as_admin = read(admin.clone()).await;
    let as_ops = read(ops.clone()).await;
    assert!(as_admin["data"].get("cost_cents").is_some(), "{as_admin}");
    assert!(as_ops["data"].get("cost_cents").is_none(), "{as_ops}");
    assert!(as_ops["data"].get("name").is_some(), "{as_ops}");

    for (who, raw) in [("admin", &admin), ("ops", &ops)] {
        let schema: Value = app.get(format!("{API}/schema")).token(raw).await.assert_ok().json();
        let products = schema["resources"]
            .as_array()
            .expect("resources")
            .iter()
            .find(|resource| resource["slug"] == "products")
            .expect("products")
            .clone();
        assert_eq!(
            products["screens"]["detail"]["tag"], SHEET,
            "{who}: {}",
            products["screens"]
        );
        assert_eq!(products["screens"]["detail"]["label"], "Sheet", "{who}");
        assert!(
            products["screens"].get("index").is_none(),
            "{who}: the list keeps its table"
        );
    }
}
