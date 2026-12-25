//! Relation filters: the kernel-built
//! constructors (`related_eq`, `related_in`, `has_any`, `has_none`, `has_all`), via fields as
//! filters, relation predicates in `Filter::new` (one shape, checked on the whole tree), and
//! selects gated option by option, and their run-time refusals (the boot errors are
//! in `m28b_boot`).

use crate::common;

use backroom::prelude::*;
use laravel::model::{BelongsTo, BelongsToMany, create, model};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

#[model(table = "m28b_suppliers")]
#[derive(Admin)]
pub struct Supplier {
    pub id: i64,
    pub name: String,
    pub country: String,
    pub city: String,
    pub active: bool,
    pub secret: Option<String>,
}

#[model(table = "m28b_tags")]
#[derive(Admin)]
pub struct Tag {
    pub id: i64,
    pub slug: String,
}

#[model(table = "m28b_products")]
#[derive(Admin)]
pub struct Product {
    pub id: i64,
    pub name: String,
    pub supplier_id: Option<i64>,
    #[belongs_to]
    pub supplier: BelongsTo<Option<Supplier>>,
    #[belongs_to_many(table = "m28b_product_tag")]
    pub tags: BelongsToMany<Tag>,
}

#[model(table = "m28b_orders")]
#[derive(Admin)]
pub struct Order {
    pub id: i64,
    pub r#ref: String,
    pub product_id: Option<i64>,
    #[belongs_to]
    pub product: BelongsTo<Option<Product>>,
}

#[backroom::resource]
impl ModelResource for Supplier {
    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[backroom::resource]
impl ModelResource for Tag {
    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[backroom::resource]
impl ModelResource for Product {
    fn fields(f: &mut Fields<Self>) {
        f.many(Product::tags).read_only();
        f.via("country", Product::supplier_id, Supplier::country)
            .filterable(true);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk"], Ops::READ)
    }

    fn filters() -> Filters<Self> {
        filters![
            Filter::related_eq("supplier_country", Product::supplier_id, Supplier::country),
            Filter::related_in("supplier_countries", Product::supplier_id, Supplier::country),
            Filter::has_any("tagged", Product::tags, Tag::slug),
            Filter::has_none("untagged", Product::tags, Tag::slug),
            Filter::has_all("tagged_all", Product::tags, Tag::slug).agent(),
            Filter::new("eu_supplier", |country: String| {
                Clause::related(
                    Product::supplier_id,
                    field(Supplier::country).eq(country) & field(Supplier::active).eq(true),
                )
            }),
            Filter::new("from_countries", |countries: Vec<String>| {
                Clause::related(Product::supplier_id, field(Supplier::country).is_in(countries))
            }),
            // One value regroups the clause (the samples never see it).
            Filter::new("tricky", |mode: String| {
                let inner = if mode == "or" {
                    field(Supplier::country).eq("FR") | field(Supplier::city).eq("Paris")
                } else {
                    field(Supplier::country).eq("FR") & field(Supplier::city).eq("Paris")
                };
                Clause::related(Product::supplier_id, inner)
            }),
            // Text compared with the integer key.
            Filter::new("supplier_key", |key: String| {
                Clause::related(
                    Product::supplier_id,
                    Clause::<Supplier>::from_expr(FilterExpr::Eq {
                        col: "id".to_owned(),
                        val: FilterValue::Str(key),
                    }),
                )
            }),
            Filter::select(
                "supply",
                [
                    (
                        "french",
                        "French suppliers",
                        Clause::related(Product::supplier_id, field(Supplier::country).eq("FR")),
                    ),
                    ("named", "Named", field(Product::name).ne("")),
                ],
            )
            .default("french"),
        ]
    }
}

#[backroom::resource]
impl ModelResource for Order {
    fn policy() -> Policy<Self> {
        Policy::admins()
    }

    fn filters() -> Filters<Self> {
        filters![Filter::new("ships_from", |city: String| {
            Clause::related(
                Order::product_id,
                Clause::related(Product::supplier_id, field(Supplier::city).eq(city)),
            )
        })]
    }
}

/// The same orders, whose product must carry a tag other than each of twelve names: twelve
/// relation predicates through the tag pivot in one eligibility scope, which MySQL must still plan
/// promptly for the picker and the write's check (`relations::sql::SEMIJOIN_MAX`).
#[model(table = "m28b_orders")]
#[derive(Admin)]
pub struct ScopedOrder {
    pub id: i64,
    pub r#ref: String,
    pub product_id: Option<i64>,
    #[belongs_to]
    pub product: BelongsTo<Option<Product>>,
}

#[backroom::resource]
impl ModelResource for ScopedOrder {
    fn options(o: &mut Options<Self>) {
        o.slug("scoped_orders");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(ScopedOrder::product_id).relatable_scope(Clause::all_of(
            (0..12).map(|n| Clause::has(Product::tags, field(Tag::slug).ne(format!("z{n}")))),
        ));
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

/// The ids the tests read: suppliers `fr` (Paris, active), `de` (Berlin), `lyon` (FR,
/// inactive); products `p1` (fr; a, b), `p2` (de; a), `p3` (lyon; b), `p4` (none); orders `o1`
/// (p1) and `o2` (p2).
struct Seeded {
    fr: i64,
    p1: i64,
    p2: i64,
    p3: i64,
    p4: i64,
    o1: i64,
}

async fn seed(app: &Application) -> Seeded {
    app.scope(async || {
        let supplier = async |name: &str, country: &str, city: &str, active: bool| {
            Ok::<_, laravel::Error>(
                create!(Supplier {
                    name: name,
                    country: country,
                    city: city,
                    active: active,
                    secret: None::<String>
                })
                .await?
                .id,
            )
        };
        let fr = supplier("Fr", "FR", "Paris", true).await?;
        let de = supplier("De", "DE", "Berlin", true).await?;
        let lyon = supplier("Lyon", "FR", "Lyon", false).await?;
        let a = create!(Tag { slug: "a" }).await?.id;
        let b = create!(Tag { slug: "b" }).await?.id;
        let product = async |name: &str, supplier: Option<i64>, tags: &[i64]| {
            let id = create!(Product {
                name: name,
                supplier_id: supplier
            })
            .await?
            .id;
            for tag in tags {
                laravel::db::table("m28b_product_tag")
                    .insert(laravel::db::Values::new().set("product_id", id).set("tag_id", *tag))
                    .await?;
            }
            Ok::<_, laravel::Error>(id)
        };
        let p1 = product("p1", Some(fr), &[a, b]).await?;
        let p2 = product("p2", Some(de), &[a]).await?;
        let p3 = product("p3", Some(lyon), &[b]).await?;
        let p4 = product("p4", None, &[]).await?;
        let o1 = create!(Order {
            r#ref: "o1",
            product_id: Some(p1)
        })
        .await?
        .id;
        create!(Order {
            r#ref: "o2",
            product_id: Some(p2)
        })
        .await?;
        Ok::<_, laravel::Error>(Seeded { fr, p1, p2, p3, p4, o1 })
    })
    .await
    .expect("seeded")
}

async fn admin(app: &Application) -> String {
    common::token(app, "user:1", ActorKind::Human, &["admin"]).await
}

async fn clerk(app: &Application) -> String {
    common::token(app, "user:2", ActorKind::Human, &["clerk"]).await
}

/// The sorted ids a list of `slug` with `query` returns.
async fn listed(app: &Application, token: &str, slug: &str, query: &str) -> Vec<i64> {
    let response = app
        .get(format!("{API}/resources/{slug}?per_page=100&{query}"))
        .token(token)
        .await;
    response.assert_ok();
    let mut ids: Vec<i64> = response.json()["data"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| {
            row["id"]
                .as_i64()
                .or_else(|| row["id"].as_str().and_then(|id| id.parse().ok()))
                .expect("an id")
        })
        .collect();
    ids.sort_unstable();
    ids
}

/// The error of a refused list request with `status`.
async fn refused(app: &Application, token: &str, slug: &str, query: &str, status: u16) -> Value {
    let response = app.get(format!("{API}/resources/{slug}?{query}")).token(token).await;
    response.assert_status(status);
    response.json()["error"].clone()
}

fn sorted(mut ids: Vec<i64>) -> Vec<i64> {
    ids.sort_unstable();
    ids
}

fn field_error(error: &Value, key: &str) -> bool {
    error["fields"][key].is_array()
}

#[laravel::test(app = app)]
async fn kernel_built_relation_filters_match_and_check_their_lists(app: Application) {
    let s = seed(&app).await;
    let token = admin(&app).await;
    let token_agent = common::agent_of(&app, &token).await;
    let list = async |query: &str| listed(&app, &token, "products", query).await;

    assert_eq!(list("filter[supplier_country]=FR").await, sorted(vec![s.p1, s.p3]));
    assert_eq!(
        list("filter[supplier_countries]=FR,DE").await,
        sorted(vec![s.p1, s.p2, s.p3])
    );
    // Duplicates collapse.
    assert_eq!(list("filter[supplier_countries]=FR,FR").await, sorted(vec![s.p1, s.p3]));
    assert_eq!(list("filter[tagged]=a").await, sorted(vec![s.p1, s.p2]));
    assert_eq!(list("filter[tagged]=a,b").await, sorted(vec![s.p1, s.p2, s.p3]));
    assert_eq!(list("filter[untagged]=a").await, sorted(vec![s.p3, s.p4]));
    // One matching related row per distinct value.
    assert_eq!(list("filter[tagged_all]=a,b").await, vec![s.p1]);
    assert_eq!(list("filter[tagged_all]=a,a").await, sorted(vec![s.p1, s.p2]));

    // An empty list or more than 10 values is a `422`, never everything or nothing.
    let eleven = (0..11).map(|n| format!("c{n}")).collect::<Vec<_>>().join(",");
    for name in ["supplier_countries", "tagged", "untagged", "tagged_all"] {
        let ten = (0..10).map(|n| format!("c{n}")).collect::<Vec<_>>().join(",");
        listed(&app, &token, "products", &format!("filter[{name}]={ten}")).await;
        for query in [format!("filter[{name}]="), format!("filter[{name}]={eleven}")] {
            let error = refused(&app, &token, "products", &query, 422).await;
            assert!(field_error(&error, &format!("filter.{name}")), "{query}: {error}");
        }
    }

    // MCP: typed lists; a `null` element and a `null` value are refused.
    let page = common::mcp_call(
        &app,
        &token_agent,
        "products_list",
        json!({ "filters": { "tagged_all": ["a", "b"] } }),
    )
    .await;
    assert_eq!(page["data"].as_array().map(Vec::len), Some(1), "{page}");
    for filters in [
        json!({ "tagged": ["a", null] }),
        json!({ "supplier_country": null }),
        json!({ "tagged": [] }),
    ] {
        let refused = common::mcp_call(
            &app,
            &token_agent,
            "products_list",
            json!({ "filters": filters.clone() }),
        )
        .await;
        assert!(refused.to_string().contains("filter"), "{filters}: {refused}");
        assert!(refused.get("data").is_none(), "{filters}: {refused}");
    }

    // The published schema: the target column's type, lists of 1 to 10, no `uniqueItems`.
    let schema = app.get(format!("{API}/schema")).token(&token).await.json();
    let products = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == "products")
        .cloned()
        .expect("products");
    let filter = |name: &str| {
        products["filters"]
            .as_array()
            .expect("filters")
            .iter()
            .find(|filter| filter["name"] == name)
            .cloned()
            .unwrap_or_else(|| panic!("no filter {name}"))
    };
    assert_eq!(filter("supplier_country")["input_schema"]["type"], "string");
    let tagged = filter("tagged")["input_schema"].clone();
    assert_eq!(
        (
            &tagged["type"],
            &tagged["minItems"],
            &tagged["maxItems"],
            &tagged["uniqueItems"]
        ),
        (&json!("array"), &json!(1), &json!(10), &Value::Null),
        "{tagged}"
    );
}

#[laravel::test(app = app)]
async fn filter_new_takes_relation_predicates_of_one_shape(app: Application) {
    let s = seed(&app).await;
    let token = admin(&app).await;
    let token_agent = common::agent_of(&app, &token).await;
    let list = async |query: &str| listed(&app, &token, "products", query).await;

    assert_eq!(
        list("filter[eu_supplier]=FR").await,
        vec![s.p1],
        "active suppliers only"
    );
    assert_eq!(list("filter[from_countries]=DE").await, vec![s.p2]);
    // Two hops.
    assert_eq!(
        listed(&app, &token, "orders", "filter[ships_from]=Paris").await,
        vec![s.o1]
    );
    // Operand changes pass.
    assert_eq!(list("filter[tricky]=anything").await, vec![s.p1]);
    assert_eq!(list(&format!("filter[supplier_key]={}", s.fr)).await, vec![s.p1]);

    // A whole-tree shape change (`and` → `or`) is refused.
    let error = refused(&app, &token, "products", "filter[tricky]=or", 403).await;
    assert_eq!(error["message"], "You can't filter by `tricky`.", "{error}");
    // An operand of the wrong type for the target column.
    let error = refused(&app, &token, "products", "filter[supplier_key]=abc", 422).await;
    assert!(field_error(&error, "filter.supplier_key"), "{error}");
    // A relation-bearing list takes 1 to 100 elements.
    let hundred = (0..100).map(|n| format!("c{n}")).collect::<Vec<_>>().join(",");
    list(&format!("filter[from_countries]={hundred}")).await;
    for query in [
        "filter[from_countries]=".to_owned(),
        format!("filter[from_countries]={hundred},x"),
    ] {
        let error = refused(&app, &token, "products", &query, 422).await;
        assert!(field_error(&error, "filter.from_countries"), "{query}: {error}");
    }
    let nulled = common::mcp_call(
        &app,
        &token_agent,
        "products_list",
        json!({ "filters": { "from_countries": ["FR", null] } }),
    )
    .await;
    assert!(nulled.get("data").is_none(), "{nulled}");
}

#[laravel::test(app = app)]
async fn via_fields_filter_by_eq_and_in(app: Application) {
    let s = seed(&app).await;
    let token = admin(&app).await;
    let token_agent = common::agent_of(&app, &token).await;
    let list = async |query: &str| listed(&app, &token, "products", query).await;

    assert_eq!(list("filter[country][eq]=FR").await, sorted(vec![s.p1, s.p3]));
    assert_eq!(list("filter[country][in]=DE,FR").await, sorted(vec![s.p1, s.p2, s.p3]));
    for query in [
        "filter[country][ne]=FR".to_owned(),
        "filter[country][contains]=F".to_owned(),
        format!(
            "filter[country][in]={}",
            (0..101).map(|n| format!("c{n}")).collect::<Vec<_>>().join(",")
        ),
    ] {
        let error = refused(&app, &token, "products", &query, 422).await;
        assert!(field_error(&error, "filter.country"), "{query}: {error}");
    }
    // MCP publishes `eq` and `in` only.
    let tools = common::mcp_tools(&app, &token_agent).await;
    let list_tool = tools
        .iter()
        .find(|tool| tool["name"] == "products_list")
        .expect("products_list");
    let operators = &list_tool["inputSchema"]["properties"]["filters"]["properties"]["country"]["properties"];
    let mut names: Vec<&str> = operators
        .as_object()
        .expect("operators")
        .keys()
        .map(String::as_str)
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["eq", "in"], "{operators}");
    let page = common::mcp_call(
        &app,
        &token_agent,
        "products_list",
        json!({ "filters": { "country": { "in": ["DE"] } } }),
    )
    .await;
    assert_eq!(page["data"].as_array().map(Vec::len), Some(1), "{page}");
}

#[laravel::test(app = app)]
async fn unavailable_relations_hide_filters_and_select_options(app: Application) {
    seed(&app).await;
    let token = clerk(&app).await;
    let schema = app.get(format!("{API}/schema")).token(&token).await.json();
    let products = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == "products")
        .cloned()
        .expect("products");
    let names: Vec<&str> = products["filters"]
        .as_array()
        .expect("filters")
        .iter()
        .map(|filter| filter["name"].as_str().expect("a name"))
        .collect();
    // The clerk can't list suppliers or tags: every relation filter is hidden.
    assert_eq!(names, ["supply"], "{products}");
    // The select offers its usable option only, and its unusable default is dropped.
    let supply = &products["filters"][0]["input_schema"];
    assert_eq!(supply["enum"], json!(["named"]), "{supply}");
    assert!(
        !products["home"].as_str().unwrap_or_default().contains("supply"),
        "{products}"
    );
    // Nor does MCP's list tool name it.
    let token_agent = common::agent_of(&app, &token).await;
    let tools = common::mcp_tools(&app, &token_agent).await;
    let list = tools
        .iter()
        .find(|tool| tool["name"] == "products_list")
        .expect("products_list");
    let note = list["inputSchema"]["properties"]["filters"]["properties"]["supply"]["description"]
        .as_str()
        .unwrap_or_default();
    assert!(!note.contains("french"), "{note}");
    // A via field the viewer can't filter by isn't filterable.
    let country = products["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["name"] == "country");
    assert!(
        country.is_none_or(|field| field["x-admin"].get("filterable").is_none()),
        "{country:?}"
    );

    for (query, name) in [
        ("filter[supplier_country]=FR", "supplier_country"),
        ("filter[tagged]=a", "tagged"),
        ("filter[untagged]=a", "untagged"),
        ("filter[eu_supplier]=FR", "eu_supplier"),
    ] {
        let error = refused(&app, &token, "products", query, 403).await;
        assert_eq!(error["message"], format!("You can't filter by `{name}`."), "{query}");
    }
    let error = refused(&app, &token, "products", "filter[supply]=french", 403).await;
    assert!(
        error["message"].as_str().unwrap_or_default().contains("french"),
        "{error}"
    );
    listed(&app, &token, "products", "filter[supply]=named").await;
    refused(&app, &token, "products", "filter[country][eq]=FR", 403).await;

    // An admin sees both options and the default.
    let admin = admin(&app).await;
    let schema = app.get(format!("{API}/schema")).token(&admin).await.json();
    let products = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == "products")
        .cloned()
        .expect("products");
    let supply = products["filters"]
        .as_array()
        .expect("filters")
        .iter()
        .find(|filter| filter["name"] == "supply")
        .expect("supply");
    assert_eq!(supply["input_schema"]["enum"], json!(["french", "named"]));
    assert!(
        products["home"]
            .as_str()
            .unwrap_or_default()
            .contains("filter[supply]=french"),
        "{products}"
    );
}

/// An eligibility scope of twelve relation predicates plans promptly on every database, for the
/// picker and for the write's check: the tagged products (`p4` has no tag).
#[laravel::test(app = app)]
async fn a_crowded_eligibility_scope_plans_promptly(app: Application) {
    let s = seed(&app).await;
    let token = admin(&app).await;
    let started = std::time::Instant::now();
    let reply = app
        .get(format!(
            "{API}/resources/scoped_orders/options?field=product_id&purpose=create"
        ))
        .token(&token)
        .await;
    reply.assert_ok();
    let mut keys: Vec<i64> = reply.json()["data"]
        .as_array()
        .expect("options")
        .iter()
        .filter_map(|option| option["value"].as_i64())
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, [s.p1, s.p2, s.p3]);
    let write = async |product: i64| {
        app.patch(format!("{API}/resources/scoped_orders/records/{}", s.o1))
            .token(&token)
            .json(json!({ "product_id": product }))
            .await
    };
    write(s.p4).await.assert_status(422);
    write(s.p2).await.assert_ok();
    assert!(
        started.elapsed() < std::time::Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
}

/// Twelve relation predicates in one list (`has_all` over ten values, `related_in`, `has_none`)
/// plan promptly on every database: MySQL flattens `EXISTS` into semijoins, and planning ten or
/// more of them takes seconds to minutes, past the request limit (a `503`), so a query with more
/// than a few opts its subqueries out (`relations::sql::exists`).
#[laravel::test(app = app)]
async fn many_relation_predicates_in_one_list_plan_promptly(app: Application) {
    let s = seed(&app).await;
    let token = admin(&app).await;
    let started = std::time::Instant::now();
    let ten = ["a", "b", "c0", "c1", "c2", "c3", "c4", "c5", "c6", "c7"].join(",");
    let query = format!("filter[tagged_all]={ten}&filter[supplier_countries]=FR&filter[untagged]=z");
    assert_eq!(listed(&app, &token, "products", &query).await, Vec::<i64>::new());
    // Six predicates, past the threshold: the same rows as each filter alone.
    let query = "filter[tagged_all]=a,b&filter[supplier_countries]=FR&filter[untagged]=z\
                 &filter[tagged]=a&filter[supplier_country]=FR";
    assert_eq!(listed(&app, &token, "products", query).await, vec![s.p1]);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
}
