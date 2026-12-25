//! Structured fields in the kernel: inference and the probe
//! ladder, validation with structured paths on the bearer API and MCP, one constraint model on
//! every path, replace-whole writes with stable versions, legacy values, and agents.
//!
//! Integer-leaf fixtures are written as wire tokens (`wire`), so `1.0` reaches the kernel as the
//! float token it is.

use crate::common;

use std::collections::{BTreeMap, HashMap};

use backroom::__private::{AdminKind, Probe};
use backroom::__private::{KindViaAdminType as _, KindViaJsonColumn as _, KindViaJsonShape as _, KindViaSchema as _};
use backroom::prelude::*;
use laravel::db::{Json, Values};
use laravel::model::model;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

// --- fixtures -------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema, laravel::Enum)]
#[serde(rename_all = "snake_case")]
pub enum SalesChannel {
    #[schemars(title = "Web shop")]
    Web,
    Marketplace,
    Wholesale,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Color {
    Red,
    Blue,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Variant {
    /// The variant's stock-keeping unit.
    #[schemars(length(min = 1, max = 64))]
    pub sku: String,
    pub color: Color,
    pub price_cents: Option<u32>,
    #[serde(default)]
    pub in_stock: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema, laravel::db::Json)]
pub struct Seo {
    #[schemars(length(max = 70))]
    pub title: Option<String>,
    pub description: Option<backroom::LongText>,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub noindex: bool,
}

/// One column per shape, plus a raw JSON column and a scalar integer. (A direct `Vec<T>` isn't a
/// model column in laravel-rust 0.3.0: `#[model]` decodes columns with `Decode`, which `Vec<T>`
/// lacks; the probe test below still covers it.)
#[model(table = "m19a_products")]
#[derive(Admin)]
pub struct Product {
    pub id: i64,
    pub name: String,
    pub stock: i64,
    pub variants: Json<Vec<Variant>>,
    pub attributes: Json<BTreeMap<String, String>>,
    pub counts: Json<HashMap<String, i32>>,
    pub channels: Json<Vec<SalesChannel>>,
    pub routes: Json<Vec<SalesChannel>>,
    pub labels: Json<Vec<String>>,
    pub words: Json<Vec<String>>,
    pub specs: Option<serde_json::Value>,
    pub seo: Option<Seo>,
}

#[backroom::resource]
impl ModelResource for Product {
    fn fields(f: &mut Fields<Self>) {
        f.field(Product::name);
        f.field(Product::stock);
        f.field(Product::variants).max_items(3);
        f.field(Product::attributes).max_entries(3);
        f.field(Product::channels).min_items(1);
        f.field(Product::counts).human_only();
        f.field(Product::routes).write_roles(["admin"]);
        f.field(Product::labels).max_items(10);
        f.field(Product::words)
            .default_with(|ctx| (ctx.actor.id == "user:badwords").then(|| Json(vec![String::new()])));
        f.field(Product::specs);
        f.field(Product::seo);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["bot"], Ops::READ | Ops::WRITE)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(untagged)]
pub enum Untagged {
    Text(String),
    Number(i32),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Inner {
    pub a: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Nested {
    pub inner: Inner,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Patterned {
    #[schemars(regex(pattern = r"^[a-z]+$"))]
    pub code: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[schemars(extend("x-unknown" = true))]
pub struct Extended {
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Big {
    pub count: i64,
}

/// A type with no schema.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NoSchema {
    pub anything: String,
}

/// Columns that stay raw JSON, each with its reason.
#[model(table = "m19a_oddities")]
#[derive(Admin)]
pub struct Oddity {
    pub id: i64,
    pub flag: Option<Json<bool>>,
    pub mood: Option<Json<Color>>,
    pub either: Option<Json<Untagged>>,
    pub nested: Option<Json<Nested>>,
    pub coded: Option<Json<Patterned>>,
    pub extended: Option<Json<Extended>>,
    pub big: Option<Json<Vec<Big>>>,
    pub totals: Option<Json<HashMap<String, i64>>>,
    pub forced: Option<Json<Vec<String>>>,
    pub opaque: Option<Json<NoSchema>>,
}

#[backroom::resource]
impl ModelResource for Oddity {
    fn fields(f: &mut Fields<Self>) {
        f.field(Oddity::forced).raw_json();
    }
}

fn app() -> Application {
    common::configure_with(
        BackroomPanel::new("m19a-shapes")
            // Phase D: every session user is an admin (the session API leg).
            .actor_resolver(|user_id: Value| async move {
                Ok(Some(
                    common::token_user(user_id)
                        .await?
                        .unwrap_or_else(|| ResolvedHuman::new(["admin"])),
                ))
            })
            .admin_roles(["admin"])
            .discover(module_path!()),
    )
    .create()
}

async fn admin(app: &Application) -> String {
    common::token(app, "user:admin", ActorKind::Human, &["admin"]).await
}

async fn bot(app: &Application) -> String {
    common::token(app, "agent:bot", ActorKind::Agent, &["bot"]).await
}

/// Parses wire text, so a token reaches the request as sent (`1.0` stays a float token).
fn wire(text: &str) -> Value {
    serde_json::from_str(text).expect("wire JSON")
}

fn error(response: &TestResponse) -> Value {
    response.json()["error"].clone()
}

/// A valid create body.
fn product() -> Value {
    json!({
        "name": "Lamp",
        "stock": 0,
        "variants": [{ "sku": "L-1", "color": "red" }],
        "attributes": { "material": "brass" },
        "counts": { "boxes": 2 },
        "channels": ["web"],
        "routes": ["marketplace"],
        "labels": ["new"],
        "words": ["bright"],
    })
}

async fn create(app: &Application, token: &str, body: Value) -> TestResponse {
    app.post(format!("{API}/resources/products"))
        .token(token)
        .json(body)
        .await
}

async fn patch(app: &Application, token: &str, id: &Value, body: Value) -> TestResponse {
    app.patch(format!("{API}/resources/products/records/{id}"))
        .token(token)
        .json(body)
        .await
}

/// A created product's id.
async fn created(app: &Application, token: &str) -> Value {
    let response = create(app, token, product()).await;
    response.assert_status(201);
    response.json()["data"]["id"].clone()
}

async fn schema(app: &Application, token: &str, slug: &str) -> Value {
    let schema = app.get(format!("{API}/schema")).token(token).await.json();
    schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == slug)
        .cloned()
        .unwrap_or(Value::Null)
}

fn field<'a>(resource: &'a Value, name: &str) -> &'a Value {
    resource["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["x-admin"]["name"] == name)
        .unwrap_or(&Value::Null)
}

// --- Inference ------------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn the_five_shapes_infer_from_the_column_types(app: Application) {
    let admin = admin(&app).await;
    let products = schema(&app, &admin, "products").await;
    let kind = |name: &str| field(&products, name)["x-admin"]["kind"].clone();
    assert_eq!(kind("variants"), "repeater");
    assert_eq!(kind("attributes"), "key_value");
    assert_eq!(kind("counts"), "key_value");
    assert_eq!(kind("channels"), "multi_select");
    assert_eq!(kind("routes"), "multi_select");
    assert_eq!(kind("labels"), "tags");
    assert_eq!(kind("words"), "tags");
    assert_eq!(kind("seo"), "struct");
    assert_eq!(kind("specs"), "raw_json");
    assert_eq!(kind("stock"), "integer");
    assert_eq!(kind("name"), "string");

    // Each schema is generated from the constraints, with the field's caps.
    let variants = field(&products, "variants");
    assert_eq!(variants["type"], "array");
    assert_eq!(variants["maxItems"], 3);
    assert_eq!(variants["items"]["required"], json!(["sku", "color"]));
    assert_eq!(variants["items"]["additionalProperties"], false);
    assert_eq!(variants["items"]["properties"]["sku"]["maxLength"], 64);
    assert_eq!(
        variants["items"]["properties"]["sku"]["description"],
        "The variant's stock-keeping unit."
    );
    assert_eq!(
        variants["items"]["properties"]["price_cents"]["type"],
        json!(["integer", "null"])
    );
    assert_eq!(variants["description"], "Up to 3 items.");
    let channels = field(&products, "channels");
    assert_eq!(channels["uniqueItems"], true);
    assert_eq!(channels["minItems"], 1);
    assert_eq!(channels["maxItems"], 3);
    assert_eq!(
        channels["items"]["oneOf"][2],
        json!({ "const": "web", "title": "Web shop" })
    );
    let attributes = field(&products, "attributes");
    assert_eq!(attributes["additionalProperties"], json!({ "type": "string" }));
    assert_eq!(attributes["maxProperties"], 3);
    let labels = field(&products, "labels");
    assert_eq!(
        labels["items"],
        json!({ "type": "string", "minLength": 1, "maxLength": 255 })
    );
    assert_eq!(labels["maxItems"], 10);
    assert_eq!(field(&products, "words")["maxItems"], 100);
    let seo = field(&products, "seo");
    assert_eq!(seo["type"], json!(["object", "null"]));
    assert_eq!(seo["properties"]["description"]["x-admin"], json!({ "kind": "text" }));
    assert_eq!(seo["properties"]["keywords"]["maxItems"], 100);
    // Shaped fields are never in the default list columns, sortable, filterable or searchable.
    for name in ["variants", "attributes", "channels", "labels", "seo"] {
        let admin = &field(&products, name)["x-admin"];
        assert!(admin.get("sortable").is_none(), "{name}");
        assert!(admin.get("filterable").is_none(), "{name}");
        assert!(admin.get("searchable").is_none(), "{name}");
        assert!(admin.get("raw_json").is_none(), "{name}");
    }
    assert!(field(&products, "variants")["x-admin"].get("show_in_list").is_none());
    assert!(field(&products, "seo")["x-admin"].get("show_in_list").is_none());
    assert!(field(&products, "attributes")["x-admin"].get("show_in_list").is_none());
}

#[laravel::test(app = app)]
async fn columns_outside_the_profile_stay_raw_json_and_inspect_says_why(app: Application) {
    let admin = admin(&app).await;
    let oddities = schema(&app, &admin, "oddities").await;
    for name in [
        "flag", "mood", "either", "nested", "coded", "extended", "big", "totals", "forced", "opaque",
    ] {
        assert_eq!(field(&oddities, name)["x-admin"]["kind"], "raw_json", "{name}");
    }
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let report = backroom::inspect::inspect(
        &runtime,
        "oddities",
        backroom::inspect::parse_actor("human:admin").expect("actor"),
    )
    .await
    .expect("report");
    let text = backroom::inspect::render(&report);
    for line in [
        "`flag`: raw JSON (`flag` isn't a list, a map or a struct)",
        "`mood`: raw JSON (`mood` isn't a list, a map or a struct)",
        "`either`: raw JSON (`either` is an untagged union)",
        "`nested`: raw JSON (`nested.inner` is an object inside an object)",
        "`coded`: raw JSON (`coded.code` has a regex `pattern`)",
        "`extended`: raw JSON (`extended` uses `x-unknown`, which the shape profile doesn't know)",
        "`big`: raw JSON (`big[].count` is an integer that can go past ±2^53; use `i32` or bound it with `#[schemars(range(..))]`)",
        "`totals`: raw JSON (`totals[key]` is an integer that can go past ±2^53; use `i32` or bound it with `#[schemars(range(..))]`)",
    ] {
        assert!(text.contains(line), "expected `{line}` in:\n{text}");
    }
    // `.raw_json()` and a type without a schema carry no reason.
    for name in ["forced", "opaque"] {
        assert!(!text.contains(&format!("`{name}`: raw JSON")), "{name}:\n{text}");
    }
    let products = backroom::inspect::render(
        &backroom::inspect::inspect(
            &runtime,
            "products",
            backroom::inspect::parse_actor("human:admin").expect("actor"),
        )
        .await
        .expect("report"),
    );
    assert!(products.contains("`variants`: repeater. Up to 3 items."), "{products}");
}

/// The four probe levels, each reached by a type that satisfies only it and the
/// levels below.
#[test]
fn the_kind_probe_dispatches_through_four_levels() {
    #[derive(schemars::JsonSchema)]
    #[allow(dead_code)]
    struct Newtype(i32);

    #[derive(schemars::JsonSchema)]
    #[serde(rename_all = "snake_case")]
    #[allow(dead_code)]
    enum Stored {
        Draft,
        Published,
    }

    macro_rules! kind {
        ($ty:ty) => {
            (&&&&Probe::<$ty>::new()).__admin_kind()
        };
    }
    // Level 1: `Json<T: JsonSchema>`.
    assert!(matches!(kind!(Json<Vec<Variant>>), AdminKind::Repeater(_)));
    assert!(matches!(kind!(Json<Vec<String>>), AdminKind::Tags(_)));
    assert!(matches!(kind!(Json<BTreeMap<String, String>>), AdminKind::KeyValue(_)));
    assert!(matches!(kind!(Json<HashMap<String, i32>>), AdminKind::KeyValue(_)));
    assert!(matches!(kind!(Json<Vec<SalesChannel>>), AdminKind::MultiSelect(_)));
    assert!(matches!(kind!(Json<bool>), AdminKind::Json { reason: Some(_) }));
    // Level 2: `AdminType`.
    assert_eq!(kind!(Json<NoSchema>), AdminKind::Json { reason: None });
    assert_eq!(kind!(String), AdminKind::String);
    assert_eq!(kind!(Value), AdminKind::Json { reason: None });
    assert_eq!(
        kind!(serde_json::Map<String, Value>),
        AdminKind::Json { reason: None },
        "`Map` stops at level 2"
    );
    assert_eq!(
        kind!(u32),
        AdminKind::Integer {
            range: Some((0, i64::from(u32::MAX)))
        }
    );
    assert_eq!(
        kind!(i32),
        AdminKind::Integer {
            range: Some((i64::from(i32::MIN), i64::from(i32::MAX)))
        }
    );
    assert_eq!(
        kind!(u64),
        AdminKind::Integer {
            range: Some((0, i64::MAX))
        }
    );
    assert_eq!(kind!(Vec<u8>), AdminKind::Excluded);
    // Level 3: a direct JSON column (laravel's `__Json`).
    assert!(matches!(kind!(Vec<String>), AdminKind::Tags(_)));
    assert!(matches!(kind!(Vec<SalesChannel>), AdminKind::MultiSelect(_)));
    assert!(matches!(kind!(Seo), AdminKind::Struct(_)));
    // Level 4: `JsonSchema` alone, as before structured fields.
    assert!(matches!(kind!(Stored), AdminKind::Enum(_)));
    assert_eq!(
        kind!(Newtype),
        AdminKind::Integer { range: None },
        "V7: no trusted range"
    );
    assert_eq!(
        kind!(Variant),
        AdminKind::Json { reason: None },
        "level 4 never classifies"
    );
    // Each level's own impl agrees with the dispatch.
    assert_eq!((&&&Probe::<Json<Vec<String>>>::new()).__admin_kind(), {
        let via_admin_type: AdminKind = (&&Probe::<Json<Vec<String>>>::new()).__admin_kind();
        assert_eq!(via_admin_type, AdminKind::Json { reason: None });
        via_admin_type
    });
}

// --- Validation and paths -------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_repeater_body_reports_every_problem_by_path_on_the_api_and_mcp(app: Application) {
    let admin = admin(&app).await;
    let id = created(&app, &admin).await;
    let body = json!({
        "name": null,
        "variants": [
            { "sku": "a" },
            { "sku": "b", "color": "red", "extra": 1 },
            { "sku": "c", "color": "blue" },
        ],
    });
    let mut long = body.clone();
    long["variants"][2]["sku"] = json!("x".repeat(65));
    // Item 3 is past the cap of 3, so the long sku goes on item 2 here and the cap is its own
    // case below.
    let response = patch(&app, &admin, &id, long.clone()).await;
    response.assert_status(422);
    assert_eq!(
        common::english(&response.json()),
        json!({ "error": {
            "code": "validation_failed",
            "message": "The given data was invalid.",
            "fields": {
                "variants": ["3 problems in this field."],
                "name": ["This field is required."],
            },
            "paths": [
                { "field": "variants", "path": [0, "color"], "message": "This field is required." },
                { "field": "variants", "path": [1], "message": "Unknown field: extra." },
                { "field": "variants", "path": [2, "sku"], "message": "Too long: at most 64 characters." },
            ],
            "trace_id": error(&response)["trace_id"],
        } })
    );

    // MCP's update tool answers the same envelope.
    let bot = bot(&app).await;
    let mut arguments = long;
    arguments["id"] = id.clone();
    let result = common::mcp_call(&app, &bot, "products_update", arguments).await;
    assert_eq!(result["error"]["code"], "validation_failed", "{result}");
    assert_eq!(result["error"]["message"], "The given data was invalid.");
    assert_eq!(
        result["error"]["fields"],
        json!({ "variants": ["3 problems in this field."], "name": ["This field is required."] })
    );
    assert_eq!(
        common::english(&result["error"]["paths"]),
        json!([
            { "field": "variants", "path": [0, "color"], "message": "This field is required." },
            { "field": "variants", "path": [1], "message": "Unknown field: extra." },
            { "field": "variants", "path": [2, "sku"], "message": "Too long: at most 64 characters." },
        ])
    );
    // MCP's envelope carries the keys beside the English.
    assert_eq!(result["error"]["key"], "error.validation_failed");
    assert_eq!(result["error"]["paths"][2]["key"], "rule.shape.too_long");
    assert_eq!(result["error"]["paths"][2]["params"], json!({ "count": 64 }));
    assert_eq!(
        result["error"]["field_keys"]["variants"],
        json!([{ "key": "rule.problems", "params": { "count": 3 } }])
    );
}

#[laravel::test(app = app)]
async fn a_422_without_a_nested_path_has_no_paths_key(app: Application) {
    let admin = admin(&app).await;
    let id = created(&app, &admin).await;
    let response = patch(&app, &admin, &id, json!({ "name": null, "words": "not a list" })).await;
    response.assert_status(422);
    let error = error(&response);
    assert!(error.get("paths").is_none(), "{error}");
    assert_eq!(
        error["fields"],
        json!({ "name": ["This field is required."], "words": ["Must be a list."] })
    );
    let keys: Vec<&String> = error.as_object().expect("error").keys().collect();
    assert_eq!(
        keys,
        ["code", "message", "key", "params", "fields", "field_keys", "trace_id"]
    );
}

#[laravel::test(app = app)]
async fn tag_counts_and_uniqueness_are_counted_as_sent(app: Application) {
    let admin = admin(&app).await;
    let id = created(&app, &admin).await;
    let response = patch(&app, &admin, &id, json!({ "words": vec!["same"; 101] })).await;
    response.assert_status(422);
    assert_eq!(
        error(&response)["fields"],
        json!({ "words": ["Too many items: at most 100.", "Each item must be unique."] })
    );
    let response = patch(&app, &admin, &id, json!({ "words": ["one", "", "one"] })).await;
    response.assert_status(422);
    assert_eq!(
        error(&response)["fields"]["words"],
        json!(["Each item must be unique.", "1 problem in this field."])
    );
    assert_eq!(
        common::english(&error(&response)["paths"]),
        json!([{ "field": "words", "path": [1], "message": "This field can't be empty." }])
    );
}

#[laravel::test(app = app)]
async fn key_value_keys_report_on_the_key(app: Application) {
    let admin = admin(&app).await;
    let id = created(&app, &admin).await;
    let response = patch(&app, &admin, &id, json!({ "attributes": { " size": "L", "a.b": 3 } })).await;
    response.assert_status(422);
    let error = error(&response);
    assert_eq!(error["fields"], json!({ "attributes": ["2 problems in this field."] }));
    assert_eq!(
        common::english(&error["paths"]),
        json!([
            { "field": "attributes", "path": [" size"], "message": "Keys can't start or end with spaces." },
            { "field": "attributes", "path": ["a.b"], "message": "Must be text." },
        ])
    );
    // The nested key `a.b` is a path under `attributes`, never a top-level field named `a.b`.
    assert!(error["fields"].get("a.b").is_none());
    let response = patch(
        &app,
        &admin,
        &id,
        json!({ "attributes": { "a": "1", "b": "2", "c": "3", "d": "4" } }),
    )
    .await;
    response.assert_status(422);
    assert_eq!(
        crate::m19a_shapes::error(&response)["fields"],
        json!({ "attributes": ["Too many entries: at most 3."] })
    );
}

// --- One constraint model -------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn integer_leaves_refuse_every_float_token(app: Application) {
    let admin = admin(&app).await;
    let id = created(&app, &admin).await;
    let counts = |token: &str| wire(&format!(r#"{{"counts": {{"boxes": {token}}}}}"#));
    for token in ["1.0", "3e0", "1.0000000000000001", "3.5"] {
        let response = patch(&app, &admin, &id, counts(token)).await;
        response.assert_status(422);
        assert_eq!(
            common::english(&error(&response)["paths"]),
            json!([{
                "field": "counts",
                "path": ["boxes"],
                "message": "Must be a whole number, written without a decimal point.",
            }]),
            "{token}"
        );
    }
    patch(&app, &admin, &id, counts("3")).await.assert_ok();
    // The 32-bit limits compare exactly.
    patch(&app, &admin, &id, counts("2147483647")).await.assert_ok();
    patch(&app, &admin, &id, counts("-2147483648")).await.assert_ok();
    for (token, message) in [
        ("2147483648", "Too large: at most 2147483647."),
        ("-2147483649", "Too small: at least -2147483648."),
        ("9007199254740993", "Too large: at most 2147483647."),
    ] {
        let response = patch(&app, &admin, &id, counts(token)).await;
        response.assert_status(422);
        assert_eq!(error(&response)["paths"][0]["message"], message, "{token}");
    }
    // A scalar integer column keeps main's behaviour: `1.0` is the whole number 1.
    let response = patch(&app, &admin, &id, wire(r#"{"stock": 1.0}"#)).await;
    response.assert_ok();
    assert_eq!(response.json()["data"]["stock"], 1);
}

#[laravel::test(app = app)]
async fn every_published_cap_is_enforced_at_its_boundary(app: Application) {
    let admin = admin(&app).await;
    let id = created(&app, &admin).await;
    let item = |sku: &str| json!({ "sku": sku, "color": "red" });
    let cases = [
        (
            json!({ "variants": [item("1"), item("2"), item("3")] }),
            json!({ "variants": [item("1"), item("2"), item("3"), item("4")] }),
        ),
        (
            json!({ "labels": (0..10).map(|n| n.to_string()).collect::<Vec<_>>() }),
            json!({ "labels": (0..11).map(|n| n.to_string()).collect::<Vec<_>>() }),
        ),
        (json!({ "channels": ["web"] }), json!({ "channels": [] })),
        (
            json!({ "channels": ["web", "marketplace", "wholesale"] }),
            json!({ "channels": ["web", "Web"] }),
        ),
        (
            json!({ "attributes": { "a": "1", "b": "2", "c": "3" } }),
            json!({ "attributes": { "a": "1", "b": "2", "c": "3", "d": "4" } }),
        ),
        (
            json!({ "words": (0..100).map(|n| n.to_string()).collect::<Vec<_>>() }),
            json!({ "words": (0..101).map(|n| n.to_string()).collect::<Vec<_>>() }),
        ),
        (
            json!({ "seo": { "title": "t".repeat(70) } }),
            json!({ "seo": { "title": "t".repeat(71) } }),
        ),
        (
            json!({ "seo": { "keywords": ["k"] } }),
            json!({ "seo": { "keywords": ["k", "k"] } }),
        ),
        (
            json!({ "variants": [{ "sku": "x".repeat(64), "color": "blue" }] }),
            json!({ "variants": [{ "sku": "", "color": "blue" }] }),
        ),
        (
            json!({ "variants": [{ "sku": "p", "color": "blue", "price_cents": 4_294_967_295_u64 }] }),
            json!({ "variants": [{ "sku": "p", "color": "blue", "price_cents": 4_294_967_296_u64 }] }),
        ),
    ];
    for (at, past) in cases {
        patch(&app, &admin, &id, at.clone()).await.assert_ok();
        let response = patch(&app, &admin, &id, past.clone()).await;
        response.assert_status(422);
        assert_eq!(error(&response)["code"], "validation_failed", "{past}");
    }
}

#[laravel::test(app = app)]
async fn a_shaped_server_value_that_breaks_its_constraints_is_a_server_error(app: Application) {
    let bad = common::token(&app, "user:badwords", ActorKind::Human, &["admin"]).await;
    let mut body = product();
    body.as_object_mut().expect("body").remove("words");
    let response = create(&app, &bad, body).await;
    response.assert_status(500);
    assert_eq!(error(&response)["message"], "Server error.");
    assert!(error(&response).get("fields").is_none());
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM m19a_products").await, 0);
}

// --- Replace whole, versions stable ---------------------------------------------------------------

#[laravel::test(app = app)]
async fn writes_replace_the_whole_value_and_versions_are_stable(app: Application) {
    let admin = admin(&app).await;
    let id = created(&app, &admin).await;
    patch(
        &app,
        &admin,
        &id,
        json!({ "seo": { "title": "Lamp", "keywords": ["brass"], "noindex": true } }),
    )
    .await
    .assert_ok();
    let response = patch(&app, &admin, &id, json!({ "seo": { "title": "Brass lamp" } })).await;
    response.assert_ok();
    assert_eq!(
        response.json()["data"]["seo"],
        json!({ "title": "Brass lamp", "description": null, "keywords": [], "noindex": false })
    );

    // A `HashMap` column reads with the same version every time.
    patch(
        &app,
        &admin,
        &id,
        json!({ "counts": { "z": 1, "a": 2, "m": 3, "b": 4, "y": 5 } }),
    )
    .await
    .assert_ok();
    let read = |app: &Application| {
        let admin = admin.clone();
        let id = id.clone();
        let app = app.clone();
        async move {
            let response = app
                .get(format!("{API}/resources/products/records/{id}"))
                .token(&admin)
                .await;
            response.assert_ok();
            response.json()
        }
    };
    let first = read(&app).await;
    let second = read(&app).await;
    assert_eq!(first["version"], second["version"]);
    let version = first["version"].as_str().expect("a version").to_owned();

    // A versioned write after a concurrent change of the column is a `409`.
    patch(&app, &admin, &id, json!({ "counts": { "z": 9 } }))
        .await
        .assert_ok();
    let stale = app
        .patch(format!("{API}/resources/products/records/{id}"))
        .token(&admin)
        .header("if-match", format!("\"{version}\""))
        .json(json!({ "counts": { "z": 10 } }))
        .await;
    stale.assert_status(409);
}

// --- Legacy values --------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_legacy_value_reads_as_stored_and_writing_it_back_is_a_clear_422(app: Application) {
    let admin = admin(&app).await;
    let id = created(&app, &admin).await;
    let legacy: Vec<String> = (0..120).map(|n| format!("w{n}")).collect();
    let stored = json!(legacy);
    app.scope(async || {
        laravel::db::table("m19a_products")
            .filter(laravel::db::col("id").eq(id.as_i64().expect("id")))
            .update(Values::new().set("words", stored.clone()))
            .await
            .expect("legacy write");
    })
    .await;
    let read = app
        .get(format!("{API}/resources/products/records/{id}"))
        .token(&admin)
        .await;
    read.assert_ok();
    assert_eq!(read.json()["data"]["words"], json!(legacy));
    let response = patch(&app, &admin, &id, json!({ "words": legacy })).await;
    response.assert_status(422);
    assert_eq!(
        error(&response)["fields"],
        json!({ "words": ["Too many items: at most 100."] })
    );
    // An unrelated edit never trips over it.
    patch(&app, &admin, &id, json!({ "name": "Still a lamp" }))
        .await
        .assert_ok();
}

// --- Agents ---------------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn agents_see_and_write_shaped_fields_but_the_human_only_ones(app: Application) {
    let admin = admin(&app).await;
    let id = created(&app, &admin).await;
    let bot = bot(&app).await;
    // `counts` is `human_only`: absent from the agent manifest and from MCP.
    let products = schema(&app, &bot, "products").await;
    assert!(field(&products, "counts").is_null());
    assert_eq!(field(&products, "routes")["x-admin"]["kind"], "multi_select");
    let tools = common::mcp_tools(&app, &bot).await;
    let update = tools
        .iter()
        .find(|tool| tool["name"] == "products_update")
        .expect("products_update");
    let properties = &update["inputSchema"]["properties"];
    assert!(properties.get("counts").is_none(), "{properties}");
    assert!(properties.get("variants").is_some(), "{properties}");
    let read = common::mcp_call(&app, &bot, "products_get", json!({ "id": id })).await;
    assert!(read["data"].get("counts").is_none(), "{read}");
    assert_eq!(read["data"]["routes"], json!(["marketplace"]), "{read}");
    // `routes` takes admins' writes only: sending it is the existing `403`.
    let result = common::mcp_call(&app, &bot, "products_update", json!({ "id": id, "routes": ["web"] })).await;
    assert_eq!(result["error"]["code"], "forbidden", "{result}");
    assert_eq!(
        result["error"]["fields"],
        json!({ "routes": ["You can't change this field."] })
    );
}

/// `BackroomError::ValidationPaths` is built in one place, `security/enforce/values.rs`'s
/// `invalid_with_paths`; every other mention is the variant itself or a pattern.
#[test]
fn validation_paths_has_one_producer() {
    fn sources(dir: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("src") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                sources(&path, found);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                found.push(path);
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    sources(&root, &mut files);
    let mut producers = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).expect("source");
        let name = file.strip_prefix(&root).expect("under src").display().to_string();
        for (number, line) in text.lines().enumerate() {
            for (at, _) in line.match_indices("ValidationPaths(") {
                let rest = &line[at + "ValidationPaths(".len()..];
                let binding = rest.split_once(')').is_some_and(|(inside, after)| {
                    let after = after.trim_start();
                    (inside == "_" && !after.starts_with('.'))
                        || (inside.chars().all(|c| c.is_ascii_lowercase() || c == '_')
                            && (after.starts_with("=>") || after.starts_with("= ") || after.starts_with('|')))
                });
                let declaration = rest.starts_with("Box<");
                if !binding && !declaration {
                    producers.push(format!("{name}:{}: {}", number + 1, line.trim()));
                }
            }
        }
    }
    assert_eq!(producers.len(), 1, "{producers:#?}");
    assert!(
        producers[0].starts_with("security/enforce/values.rs:")
            && producers[0].contains("BackroomError::ValidationPaths(Box::new(crate::fields::PathReport"),
        "{producers:#?}"
    );
}

/// Structured paths on the session API: the SPA's mount answers the same paths as the bearer API.
#[laravel::test(app = app)]
async fn the_session_api_reports_nested_problems_by_path(app: Application) {
    let admin = admin(&app).await;
    let id = created(&app, &admin).await;
    let person = common::user(&app, "shapes@example.com", "admin").await;
    let login = app.post(format!("/test-login/{}", person.id)).await;
    login.assert_ok();
    let schema = app.get("/admin/api/v2/schema").with_cookies_from(&login).await;
    schema.assert_ok();
    let csrf = schema.cookie("XSRF-TOKEN").expect("the XSRF-TOKEN cookie");
    let response = app
        .patch(format!("/admin/api/v2/resources/products/records/{id}"))
        .with_cookies_from(&login)
        .header("x-csrf-token", &csrf)
        .json(json!({ "variants": [
            { "sku": "a" },
            { "sku": "b", "color": "red", "extra": 1 },
            { "sku": "x".repeat(65), "color": "blue" },
        ] }))
        .await;
    response.assert_status(422);
    let error = error(&response);
    assert_eq!(error["fields"], json!({ "variants": ["3 problems in this field."] }));
    assert_eq!(
        common::english(&error["paths"]),
        json!([
            { "field": "variants", "path": [0, "color"], "message": "This field is required." },
            { "field": "variants", "path": [1], "message": "Unknown field: extra." },
            { "field": "variants", "path": [2, "sku"], "message": "Too long: at most 64 characters." },
        ])
    );
}
