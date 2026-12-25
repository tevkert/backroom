//! The file field contracts: the builder (`.image()`, `.file(..)` and
//! its settings) makes a `FieldType::File`, which publishes the read schema, the `{ upload }` write
//! schema (with `null` only when nullable) and `x-admin.file`; file fields are never sortable,
//! filterable or searchable; and every write value other than a consumable token is `422` with the
//! spec's message.

use crate::common;

use backroom::prelude::*;
use laravel::model::{create, model};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

#[model(table = "m17_products")]
#[derive(Admin)]
pub struct Product {
    pub id: i64,
    pub name: String,
    pub status: String,
    pub image: Option<String>,
    pub manual: Option<String>,
    pub sheet: String,
}

#[backroom::resource]
impl ModelResource for Product {
    fn fields(f: &mut Fields<Self>) {
        f.field(Product::id);
        f.field(Product::name);
        f.field(Product::image)
            .image()
            .disk("public")
            .public()
            .directory("products")
            .max_size(5 * MiB);
        f.field(Product::manual)
            .file([Accept::PDF, Accept::text(["csv", "TXT"])])
            .directory("manuals")
            .keep_files();
        f.field(Product::sheet).file(Accept::PDF);
    }
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

fn field(manifest: &Value, slug: &str, name: &str) -> Value {
    manifest["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == slug)
        .and_then(|resource| resource["fields"].as_array())
        .and_then(|fields| fields.iter().find(|field| field["x-admin"]["name"] == name))
        .cloned()
        .unwrap_or(Value::Null)
}

#[laravel::test(app = app)]
async fn the_builder_makes_a_file_kind(app: Application) {
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let products = runtime.resource("products").expect("products");
    let image = products.field("image").expect("image");
    let FieldType::File(def) = &image.kind else {
        panic!("image is {:?}", image.kind);
    };
    assert!(def.image);
    assert_eq!(def.accept, [Accept::IMAGES]);
    assert_eq!(def.disk.as_deref(), Some("public"));
    assert_eq!(def.directory, "products");
    assert_eq!(def.max_size, 5 * 1024 * 1024);
    assert!(def.public && !def.keep);
    let manual = products.field("manual").expect("manual");
    let FieldType::File(def) = &manual.kind else {
        panic!("manual is {:?}", manual.kind);
    };
    assert!(!def.image && def.keep && !def.public);
    assert_eq!(def.max_size, 10 * MiB, "the default");
    assert_eq!(def.disk, None, "the panel's upload disk");
    for name in ["image", "manual", "sheet"] {
        let field = products.field(name).expect(name);
        assert!(
            !field.sortable && !field.filterable && !field.searchable,
            "{name}: inferred list abilities are cleared"
        );
    }
}

#[laravel::test(app = app)]
async fn file_fields_publish_their_read_and_write_schemas(app: Application) {
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let manifest: Value = app.get(format!("{API}/schema")).token(&admin).await.json();

    let image = field(&manifest, "products", "image");
    assert_eq!(image["type"], json!(["object", "null"]), "{image}");
    assert_eq!(image["required"], json!(["name", "type", "version"]), "{image}");
    assert_eq!(
        image["properties"]
            .as_object()
            .map(|p| p.keys().cloned().collect::<Vec<_>>()),
        Some(vec![
            "name".into(),
            "type".into(),
            "size".into(),
            "version".into(),
            "url".into()
        ])
    );
    assert_eq!(image["x-admin"]["kind"], "file");
    assert_eq!(
        image["x-admin"]["file"],
        json!({
            "image": true,
            "accept": ["image/png", "image/jpeg", "image/gif", "image/webp"],
            "extensions": ["png", "jpg", "gif", "webp"],
            "max_size": 5 * MiB,
            "public": true,
        })
    );
    let write = json!({
        "type": ["object", "null"],
        "properties": { "upload": { "type": "string", "pattern": "^upl_[A-Za-z0-9_-]{43}$" } },
        "required": ["upload"],
        "additionalProperties": false,
    });
    let update = &image["x-admin"]["update_schema"];
    assert_eq!(update["type"], write["type"], "{update}");
    assert_eq!(update["properties"], write["properties"], "{update}");
    assert_eq!(update["required"], write["required"]);
    assert_eq!(update["additionalProperties"], false);

    let manual = field(&manifest, "products", "manual");
    assert_eq!(
        manual["x-admin"]["file"],
        json!({
            "image": false,
            "accept": ["application/pdf", "text/plain"],
            "extensions": ["pdf", "csv", "txt"],
            "max_size": 10 * MiB,
            "public": false,
        })
    );

    // A non-nullable column's write value is `{ upload }` only; its read value may still be null.
    let sheet = field(&manifest, "products", "sheet");
    assert_eq!(sheet["type"], json!(["object", "null"]), "{sheet}");
    assert_eq!(sheet["x-admin"]["update_schema"]["type"], "object", "{sheet}");
}

#[laravel::test(app = app)]
async fn every_other_write_value_is_the_shape_422(app: Application) {
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let product = app
        .scope(async || {
            create!(Product {
                name: "Mug",
                status: "active",
                image: None::<String>,
                manual: None::<String>,
                sheet: "",
            })
            .await
        })
        .await
        .expect("a product");
    let shape = "Upload the file first (POST /uploads) and send { \"upload\": token }, or null.";
    let token = format!("upl_{}", "A".repeat(43));
    for value in [
        json!("backroom/products/a.png"),
        json!({ "upload": "nope" }),
        json!({ "upload": token, "extra": 1 }),
        json!({ "name": "a.png", "type": "image/png", "size": 1, "version": "0123456789abcdef" }),
        json!(42),
        json!([]),
    ] {
        let reply = app
            .patch(format!("{API}/resources/products/records/{}", product.id))
            .token(&admin)
            .json(json!({ "image": value }))
            .await;
        assert_eq!(reply.status().as_u16(), 422, "{value}: {}", reply.text());
        let body: Value = reply.json();
        assert_eq!(body["error"]["fields"]["image"], json!([shape]), "{value}: {body}");
        assert!(
            !body.to_string().contains("backroom/products"),
            "no key in the body: {body}"
        );
    }
    // Until token consumption exists, nothing consumes a token: a well-shaped token is its one `422`.
    let reply = app
        .patch(format!("{API}/resources/products/records/{}", product.id))
        .token(&admin)
        .json(json!({ "image": { "upload": token } }))
        .await;
    assert_eq!(reply.status().as_u16(), 422, "{}", reply.text());
    let body: Value = reply.json();
    assert_eq!(
        body["error"]["fields"]["image"],
        json!(["This upload has expired or was already used. Upload the file again."]),
        "{body}"
    );
    let stored = app
        .scope(async move || Product::find_or_fail(product.id).await)
        .await
        .expect("the product");
    assert_eq!(stored.image, None, "nothing was written");
}
