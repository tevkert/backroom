//! The demo's files and pages: the Shop settings page (admins edit, ops read), the Operations
//! page whose moderator view keeps only the block the moderator may see, product images, record
//! widgets and record links, and the supplier's private contract.

use backroom::Token;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

async fn mint(app: &Application, token: Token) -> String {
    app.scope(async move || backroom::panel().await?.mint(token).await)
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

fn page<'a>(schema: &'a Value, title: &str) -> Option<&'a Value> {
    schema["pages"].as_array()?.iter().find(|page| page["title"] == title)
}

fn resource<'a>(schema: &'a Value, slug: &str) -> &'a Value {
    schema["resources"]
        .as_array()
        .and_then(|resources| resources.iter().find(|resource| resource["slug"] == slug))
        .unwrap_or_else(|| panic!("no resource {slug}"))
}

#[laravel::test(app = crate::common::create)]
async fn the_settings_page_edits_the_one_row_and_ops_see_it_read_only(app: Application) {
    let admin = mint(&app, Token::human(1).role("admin")).await;
    let ops = mint(&app, Token::human(2).role("ops")).await;
    let schema = get(&app, &admin, "/schema").await;
    let settings = page(&schema, "Shop settings").expect("the settings page");
    assert_eq!(settings["group"], "Settings");
    let id = settings["id"].as_str().expect("an id").to_owned();
    // The CLS check and the spec open `/pages/shop-settings` (the default plural slug would be
    // `shop-settingses`).
    assert_eq!(id, "shop-settings");
    let section = settings["sections"]
        .as_array()
        .and_then(|sections| sections.iter().find(|section| section["kind"] == "record"))
        .expect("the record section");
    assert_eq!(section["abilities"]["update"], true);
    let fields: Vec<&str> = section["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .filter_map(|field| field["x-admin"]["name"].as_str())
        .collect();
    assert!(!fields.contains(&"id"), "the key never leaves the server: {fields:?}");
    assert!(fields.contains(&"logo"), "{fields:?}");
    assert_eq!(settings["actions"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        (&settings["actions"][0]["resource"], &settings["actions"][0]["action"]),
        (&json!("products"), &json!("stock_check"))
    );
    assert_eq!(settings["actions"][0]["schema"]["label"], "Stock check");

    let name = section["section"].as_str().expect("a section id").to_owned();
    let read = get(&app, &admin, &format!("/pages/{id}/sections/{name}")).await;
    assert_eq!(read["data"]["shop_name"], "Backroom demo shop");
    let saved = app
        .patch(format!("{API}/pages/{id}/sections/{name}"))
        .token(&admin)
        .header(
            "if-match",
            format!("\"{}\"", read["version"].as_str().unwrap_or_default()),
        )
        .json(json!({ "checkout_note": "Closed on Sundays." }))
        .await;
    saved.assert_ok();
    assert_eq!(saved.json()["data"]["checkout_note"], "Closed on Sundays.");

    let ops_schema = get(&app, &ops, "/schema").await;
    let ops_page = page(&ops_schema, "Shop settings").expect("ops see the page");
    let ops_section = ops_page["sections"]
        .as_array()
        .and_then(|sections| sections.iter().find(|section| section["kind"] == "record"))
        .expect("the record section");
    assert_eq!(ops_section["abilities"]["update"], false, "read-only for ops");
}

#[laravel::test(app = crate::common::create)]
async fn the_operations_page_keeps_each_blocks_gate(app: Application) {
    let admin = mint(&app, Token::human(1).role("admin")).await;
    let moderator = mint(&app, Token::agent("moderator-agent").role("moderator")).await;
    let schema = get(&app, &admin, "/schema").await;
    let operations = page(&schema, "Operations").expect("the operations page");
    assert_eq!(operations["group"], "Shop");
    let items: Vec<&str> = operations["sections"][0]["items"]
        .as_array()
        .expect("a board")
        .iter()
        .filter_map(|item| item["id"].as_str())
        .collect();
    // The cached stats card and the chart with header figures are here too.
    assert_eq!(
        items,
        [
            "shop-pulse",
            "order-status-strip",
            "operations-notes",
            "runtime-health",
            "metric:orders:revenue",
            "article-activity",
            "latest-orders"
        ]
    );

    let theirs = get(&app, &moderator, "/schema").await;
    let seen = page(&theirs, "Operations").expect("the moderator sees the page");
    let items: Vec<&str> = seen["sections"][0]["items"]
        .as_array()
        .expect("a board")
        .iter()
        .filter_map(|item| item["id"].as_str())
        .collect();
    assert_eq!(items, ["operations-notes"], "only the block the moderator may see");
    assert_eq!(seen["actions"], json!([]), "no header action it may run");
}

#[laravel::test(app = crate::common::create)]
async fn products_carry_an_image_record_widgets_and_record_links(app: Application) {
    let admin = mint(&app, Token::human(1).role("admin")).await;
    let schema = get(&app, &admin, "/schema").await;
    let products = resource(&schema, "products");
    let image = products["fields"]
        .as_array()
        .and_then(|fields| fields.iter().find(|field| field["x-admin"]["name"] == "image"))
        .expect("the image field");
    assert_eq!(image["x-admin"]["kind"], "file");
    assert_eq!(image["x-admin"]["file"]["image"], true);
    assert_eq!(image["x-admin"]["file"]["public"], true);
    let widgets: Vec<&str> = products["record_widgets"]
        .as_array()
        .expect("record widgets")
        .iter()
        .filter_map(|widget| widget["id"].as_str())
        .collect();
    assert_eq!(widgets, ["orders", "revenue", "stock"]);
    assert_eq!(
        products["record_links"],
        json!([
            { "name": "view_in_shop", "label": "View in shop", "placement": ["row", "detail"], "primary": true },
            { "name": "supplier_s_products", "label": "Supplier's products", "placement": ["detail"], "primary": false },
        ])
    );
    let orders = resource(&schema, "orders");
    assert_eq!(orders["record_links"][0]["placement"], json!(["row"]));

    let suppliers = resource(&schema, "suppliers");
    let contract = suppliers["fields"]
        .as_array()
        .and_then(|fields| fields.iter().find(|field| field["x-admin"]["name"] == "contract"))
        .expect("the contract field");
    assert_eq!(contract["x-admin"]["file"]["image"], false);
    assert_eq!(contract["x-admin"]["file"]["public"], false);
}

/// A 1 × 1 PNG.
const SAMPLE_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00,
    0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49,
    0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00,
    0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

fn seeded() -> Application {
    crate::common::configure().seed(app::seeders::database).create()
}

/// `Acting::upload` and `WriteBuilder::file` on a seeded product. Not in the seeder itself:
/// `db:seed` runs in one transaction, and an upload refuses to (its reservation must commit).
#[laravel::test(app = seeded)]
async fn an_acting_upload_attaches_an_image_and_no_reply_carries_its_key(app: Application) {
    let admin = mint(&app, Token::human(1).role("admin")).await;
    let tote = app
        .scope(async move || {
            use app::models::{Product, User};
            let panel = backroom::panel().await?;
            let user = User::query()
                .filter(User::email.eq("admin@example.com"))
                .first()
                .await?;
            let acting = panel.user(user.map(|user| user.id).unwrap_or_default()).await?;
            let tote = Product::query().filter(Product::sku.eq("BAG-0001")).first().await?;
            let tote = tote.ok_or_else(|| laravel::Error::msg("no tote"))?;
            let receipt = acting.upload("products", "image", "tote.png", SAMPLE_PNG).await?;
            acting.update(&tote).file(Product::image, &receipt).send().await?;
            Product::query().filter(Product::sku.eq("BAG-0001")).first().await
        })
        .await
        .expect("uploaded and attached")
        .expect("the tote");
    let response = app
        .get(format!("{API}/resources/products/records/{}", tote.id))
        .token(&admin)
        .await;
    response.assert_ok();
    let body = response.json();
    let image = &body["data"]["image"];
    assert_eq!(image["name"], "tote.png");
    assert_eq!(image["type"], "image/png");
    assert!(
        image["url"].as_str().is_some_and(|url| url.contains("/storage/")),
        "a public image: {image}"
    );
    let key = tote.image.expect("the stored key");
    assert!(
        !body["data"].to_string().contains(&format!("\"{key}\"")),
        "the reply never carries the key as a value"
    );
}

/// The CLS fixture: `demo:images` attaches an image to the record the
/// CLS run opens (the first product by name), outside the seeder, through `Acting::upload`.
#[laravel::test(app = seeded)]
async fn demo_images_attaches_an_image_to_the_cls_record(app: Application) {
    let admin = mint(&app, Token::human(1).role("admin")).await;
    app.command("demo:images").await.assert_successful();
    let first = get(&app, &admin, "/resources/products?per_page=1&count=false").await;
    let id = first["data"][0]["id"].clone();
    let record = get(&app, &admin, &format!("/resources/products/records/{id}")).await;
    assert_eq!(record["data"]["image"]["name"], "product.png", "{record}");
    assert_eq!(record["data"]["image"]["type"], "image/png");
    app.command("demo:images").await.assert_successful();
    let again = get(&app, &admin, &format!("/resources/products/records/{id}")).await;
    assert_eq!(
        again["data"]["image"], record["data"]["image"],
        "a second run changes nothing"
    );
}

/// The CLS fixture is a well-formed PNG (each chunk complete, its CRC right,
/// IHDR first and IEND last), so the browser decodes it and the CLS run measures a real image.
#[test]
fn the_cls_image_is_a_well_formed_png() {
    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = 0xffff_ffff_u32;
        for byte in bytes {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xedb8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }
    let png = app::console::SAMPLE_PNG;
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "the signature");
    let (mut at, mut kinds) = (8, Vec::new());
    while at < png.len() {
        assert!(at + 12 <= png.len(), "a chunk header past the end at {at}");
        let len = u32::from_be_bytes(png[at..at + 4].try_into().expect("4 bytes")) as usize;
        let end = at + 8 + len;
        assert!(end + 4 <= png.len(), "an incomplete chunk at {at}");
        let crc = u32::from_be_bytes(png[end..end + 4].try_into().expect("4 bytes"));
        assert_eq!(crc32(&png[at + 4..end]), crc, "the CRC of the chunk at {at}");
        kinds.push(String::from_utf8_lossy(&png[at + 4..at + 8]).into_owned());
        at = end + 4;
    }
    assert_eq!(kinds.first().map(String::as_str), Some("IHDR"));
    assert_eq!(kinds.last().map(String::as_str), Some("IEND"));
    assert!(kinds.iter().any(|kind| kind == "IDAT"), "{kinds:?}");
}
