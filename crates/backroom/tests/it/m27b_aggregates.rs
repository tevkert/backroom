//! Per-actor relation aggregate filters (`AggregatePatch::filter_with`), and relation
//! predicates inside a static count or sum filter.
//!
//! Products count and sum their orders. Each per-actor field's closure keys off the caller:
//! - `my_open_orders`: the caller's open orders (an owner key; a service has none);
//! - `my_qty`: the caller's quantities, built in the wrong shape or with a wrong operand for some
//!   callers (by actor id), which must fail closed;
//! - `region_orders`: orders of customers in the caller's `region` claim (a relation predicate;
//!   the claim `typo` builds a nested operand of the wrong type);
//! - `noted`: orders with a note, a column only admins read.
//!
//! Static: `north_orders` (a relation predicate) and `repeat_orders` (nested two deep).
//!
//! Boot refusals switch one declaration on per test (a thread-local the resource files read; each
//! test runs on its own current-thread runtime).

use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::common;

use backroom::prelude::*;
use laravel::db::Values;
use laravel::foundation::ApplicationBuilder;
use laravel::model::{BelongsTo, model};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Case {
    Valid,
    Both,
    ShapeAll,
    Opaque,
    OutsideReads,
    UnknownPath,
    DepthThree,
    UnknownRead,
    RedactedRead,
}

thread_local! {
    static CASE: Cell<Case> = const { Cell::new(Case::Valid) };
    /// Every closure call on this thread (boot never makes one).
    static BUILT: Cell<usize> = const { Cell::new(0) };
}

fn case() -> Case {
    CASE.get()
}

/// The builds of `my_open_orders` for `user:counter`.
static COUNTED: AtomicUsize = AtomicUsize::new(0);

#[model(table = "m27b_agg_customers")]
#[derive(Admin)]
pub struct AggCustomer {
    pub id: i64,
    pub name: String,
    pub region: String,
}

#[backroom::resource]
impl ModelResource for AggCustomer {
    fn fields(f: &mut Fields<Self>) {
        f.field(AggCustomer::id);
        f.field(AggCustomer::name);
        // Clerks list customers but don't read their region.
        f.field(AggCustomer::region).read_roles(["admin", "staff"]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["staff", "clerk"], Ops::LIST | Ops::GET)
    }
}

#[model(table = "m27b_agg_orders")]
#[derive(Admin)]
pub struct AggOrder {
    pub id: i64,
    pub product_id: Option<i64>,
    #[belongs_to]
    pub product: BelongsTo<Option<AggProduct>>,
    pub customer_id: Option<i64>,
    #[belongs_to]
    pub customer: BelongsTo<Option<AggCustomer>>,
    pub created_by: String,
    pub status: String,
    pub qty: i64,
    pub note: String,
}

#[backroom::resource]
impl ModelResource for AggOrder {
    fn fields(f: &mut Fields<Self>) {
        f.field(AggOrder::id);
        f.field(AggOrder::product_id);
        f.field(AggOrder::customer_id);
        f.field(AggOrder::created_by);
        f.field(AggOrder::status);
        f.field(AggOrder::qty);
        match case() {
            Case::UnknownRead => f.remove((AggOrder::note,)),
            Case::RedactedRead => {
                f.field(AggOrder::note).read_roles(["admin"]).redact();
            }
            _ => {
                f.field(AggOrder::note).read_roles(["admin"]);
            }
        }
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["staff", "clerk"], Ops::LIST | Ops::GET)
    }
}

/// A model with no resource.
#[model(table = "m27b_agg_orphans")]
pub struct AggOrphan {
    pub id: i64,
    pub order_id: i64,
}

#[model(table = "m27b_agg_products")]
#[derive(Admin)]
pub struct AggProduct {
    pub id: i64,
    pub name: String,
}

fn mine(me: &str) -> Clause<AggOrder> {
    field(AggOrder::created_by).eq(me.to_owned()) & field(AggOrder::status).ne("shipped")
}

/// `my_qty`'s closure: the caller's orders, or (by caller) a clause of another shape or with an
/// operand that doesn't fit its column.
fn quantities(ctx: &AdminContext) -> Option<Clause<AggOrder>> {
    BUILT.set(BUILT.get() + 1);
    let me = ctx.actor.owner_id()?.to_owned();
    let mine = field(AggOrder::created_by).eq(me.clone());
    let positive = field(AggOrder::qty).ge(0);
    Some(match me.as_str() {
        // An extra `And` arm.
        "user:extra" => mine & positive & field(AggOrder::status).ne("shipped"),
        // `Or` for `And`.
        "user:either" => mine | positive,
        // Another column.
        "user:column" => field(AggOrder::status).eq("open") & positive,
        // Another leaf on the same column (`IS NULL` for `>=`).
        "user:leaf" => mine & field(AggOrder::qty).is_null(),
        // An operand of the wrong type.
        "user:typo" => Clause::from_expr(FilterExpr::eq("created_by", me).and(FilterExpr::Gte {
            col: "qty".into(),
            val: "lots".into(),
        })),
        _ => mine & positive,
    })
}

#[backroom::resource]
impl ModelResource for AggProduct {
    fn fields(f: &mut Fields<Self>) {
        f.field(AggProduct::id);
        f.field(AggProduct::name);
        let open = f.count("my_open_orders", AggOrder::product_id);
        let open = if case() == Case::Both {
            open.filter(field(AggOrder::status).eq("open"))
        } else {
            open
        };
        open.filter_with((AggOrder::created_by, AggOrder::status), mine(""), |ctx| {
            BUILT.set(BUILT.get() + 1);
            if ctx.actor.id == "user:counter" {
                COUNTED.fetch_add(1, Ordering::SeqCst);
            }
            Some(mine(ctx.actor.owner_id()?))
        });
        f.sum("my_qty", AggOrder::product_id, AggOrder::qty).filter_with(
            (AggOrder::created_by, AggOrder::qty),
            field(AggOrder::created_by).eq("") & field(AggOrder::qty).ge(0),
            quantities,
        );
        f.count("region_orders", AggOrder::product_id).filter_with(
            (AggOrder::customer_id,),
            Clause::related(AggOrder::customer_id, field(AggCustomer::region).eq("")),
            |ctx| {
                BUILT.set(BUILT.get() + 1);
                let region: String = ctx.actor.claim_as("region")?;
                if region == "typo" {
                    // A nested operand of the wrong type (a bool for a text column).
                    return Some(Clause::related(
                        AggOrder::customer_id,
                        Clause::<AggCustomer>::from_expr(FilterExpr::eq("region", true)),
                    ));
                }
                Some(Clause::related(
                    AggOrder::customer_id,
                    field(AggCustomer::region).eq(region),
                ))
            },
        );
        f.count("noted", AggOrder::product_id)
            .filter_with((AggOrder::note,), field(AggOrder::note).eq(""), |_| {
                Some(field(AggOrder::note).eq("x"))
            });
        f.count("north_orders", AggOrder::product_id).filter(Clause::related(
            AggOrder::customer_id,
            field(AggCustomer::region).eq("north"),
        ));
        // Two deep: orders of customers with a shipped order.
        f.count("repeat_orders", AggOrder::product_id).filter(Clause::related(
            AggOrder::customer_id,
            Clause::<AggCustomer>::has(AggOrder::customer_id, field(AggOrder::status).eq("shipped")),
        ));
        let probe = f.count("probe", AggOrder::product_id);
        let reads = (AggOrder::created_by,);
        let mine = || field(AggOrder::created_by).eq("");
        let never = |_: &AdminContext| None;
        match case() {
            Case::Valid | Case::Both | Case::UnknownRead | Case::RedactedRead => {}
            Case::ShapeAll => {
                probe.filter_with(reads, Clause::all(), never);
            }
            Case::Opaque => {
                let condition = laravel::db::Condition::from(laravel::db::raw!("1 = 1"));
                probe.filter_with(reads, Clause::sql(reads, condition), never);
            }
            Case::OutsideReads => {
                probe.filter_with(reads, mine() & field(AggOrder::status).eq(""), never);
            }
            Case::UnknownPath => {
                probe.filter_with(reads, mine() & Clause::has(AggOrphan::order_id, Clause::all()), never);
            }
            Case::DepthThree => {
                let deep = Clause::related(
                    AggOrder::customer_id,
                    Clause::<AggCustomer>::has(
                        AggOrder::customer_id,
                        Clause::related(AggOrder::customer_id, Clause::<AggCustomer>::all()),
                    ),
                );
                probe.filter_with(reads, mine() & deep, never);
            }
        }
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["staff", "clerk"], Ops::LIST | Ops::GET)
    }
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

async fn seed(app: &Application) {
    app.scope(async || {
        let customer = |id: i64, name: &str, region: &str| {
            Values::new()
                .set("id", id)
                .set("name", name.to_owned())
                .set("region", region.to_owned())
        };
        common::insert_rows(
            "m27b_agg_customers",
            vec![customer(1, "Ann", "north"), customer(2, "Bob", "south")],
        )
        .await
        .expect("customers");
        let product = |id: i64, name: &str| Values::new().set("id", id).set("name", name.to_owned());
        common::insert_rows(
            "m27b_agg_products",
            vec![product(1, "Anvil"), product(2, "Bolt"), product(3, "Crate")],
        )
        .await
        .expect("products");
        let order = |id: i64, product: i64, customer: Option<i64>, by: &str, status: &str, qty: i64, note: &str| {
            Values::new()
                .set("id", id)
                .set("product_id", Some(product))
                .set("customer_id", customer)
                .set("created_by", by.to_owned())
                .set("status", status.to_owned())
                .set("qty", qty)
                .set("note", note.to_owned())
        };
        common::insert_rows(
            "m27b_agg_orders",
            vec![
                order(1, 1, Some(1), "user:alice", "open", 2, "x"),
                order(2, 1, Some(2), "user:alice", "shipped", 3, ""),
                order(3, 1, Some(1), "user:bob", "open", 5, ""),
                order(4, 2, Some(1), "user:alice", "open", 7, ""),
                order(5, 2, Some(2), "user:alice", "open", 11, ""),
                order(6, 3, None, "user:bob", "shipped", 13, ""),
            ],
        )
        .await
        .expect("orders");
    })
    .await;
}

async fn person(app: &Application, id: &str, role: &str) -> String {
    common::token(app, id, ActorKind::Human, &[role]).await
}

/// An agent with `claims`.
async fn agent(app: &Application, id: &str, role: &str, claims: Value) -> String {
    let request = backroom::security::tokens::MintRequest::new(format!("{id} token"), ActorKind::Agent)
        .actor_id(id)
        .roles([role])
        .claims(backroom::claims::Claims::from_json(&claims).expect("claims"));
    app.scope(async move || backroom::security::tokens::mint_trusted("test", request).await)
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

async fn refused(app: &Application, token: &str, path: &str) -> String {
    let response = app.get(format!("{API}{path}")).token(token).await;
    response.assert_status(403);
    response.json()["error"]["message"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

const PRODUCTS: &str = "/resources/agg-products";

/// `field` of each product, by name, in the page's order (`<absent>` when not projected).
fn column(page: &Value, field: &str) -> Vec<(String, Value)> {
    page["data"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| {
            (
                row["name"].as_str().expect("name").to_owned(),
                row.get(field).cloned().unwrap_or(Value::String("<absent>".into())),
            )
        })
        .collect()
}

fn pairs(items: &[(&str, Value)]) -> Vec<(String, Value)> {
    items
        .iter()
        .map(|(key, value)| ((*key).to_owned(), value.clone()))
        .collect()
}

/// Every product's `field` for `token`, by id.
async fn values(app: &Application, token: &str, field: &str) -> Vec<(String, Value)> {
    column(
        &get(app, token, &format!("{PRODUCTS}?fields=name,{field}&sort=id")).await,
        field,
    )
}

/// The relation-derived fields a caller's unprojected list rows carry.
async fn listed(app: &Application, token: &str) -> Vec<String> {
    let page = get(app, token, &format!("{PRODUCTS}?sort=id")).await;
    let mut names: Vec<String> = page["data"][0]
        .as_object()
        .expect("row")
        .keys()
        .filter(|key| !["id", "name"].contains(&key.as_str()))
        .cloned()
        .collect();
    names.sort();
    names
}

#[laravel::test(app = app)]
async fn per_actor_values_on_lists_sorts_and_records(app: Application) {
    seed(&app).await;
    let alice = person(&app, "user:alice", "staff").await;
    let bob = person(&app, "user:bob", "staff").await;

    assert_eq!(
        values(&app, &alice, "my_open_orders").await,
        pairs(&[("Anvil", json!(1)), ("Bolt", json!(2)), ("Crate", json!(0))]),
    );
    assert_eq!(
        values(&app, &bob, "my_open_orders").await,
        pairs(&[("Anvil", json!(1)), ("Bolt", json!(0)), ("Crate", json!(0))]),
    );
    assert_eq!(
        values(&app, &alice, "my_qty").await,
        pairs(&[("Anvil", json!(5)), ("Bolt", json!(18)), ("Crate", json!(0))]),
    );
    assert_eq!(
        values(&app, &bob, "my_qty").await,
        pairs(&[("Anvil", json!(5)), ("Bolt", json!(0)), ("Crate", json!(13))]),
    );

    // Sorted by each caller's own values.
    let sorted = get(&app, &alice, &format!("{PRODUCTS}?fields=name,my_qty&sort=-my_qty")).await;
    assert_eq!(
        column(&sorted, "my_qty"),
        pairs(&[("Bolt", json!(18)), ("Anvil", json!(5)), ("Crate", json!(0))])
    );
    let sorted = get(&app, &bob, &format!("{PRODUCTS}?fields=name,my_qty&sort=-my_qty")).await;
    assert_eq!(
        column(&sorted, "my_qty"),
        pairs(&[("Crate", json!(13)), ("Anvil", json!(5)), ("Bolt", json!(0))])
    );

    // The record.
    let record = get(
        &app,
        &alice,
        &format!("{PRODUCTS}/records/2?fields=name,my_open_orders,my_qty"),
    )
    .await;
    assert_eq!(record["data"]["my_open_orders"], 2, "{record}");
    assert_eq!(record["data"]["my_qty"], 18, "{record}");
    let record = get(&app, &bob, &format!("{PRODUCTS}/records/3?fields=name,my_qty")).await;
    assert_eq!(record["data"]["my_qty"], 13, "{record}");
}

#[laravel::test(app = app)]
async fn a_closure_without_a_clause_hides_projection_and_sort(app: Application) {
    seed(&app).await;
    let alice = person(&app, "user:alice", "staff").await;
    // A service has no owner key and no claims: both closures return `None`.
    let service = common::token(&app, "service:sync", ActorKind::Service, &["staff"]).await;
    let listed_by_service = listed(&app, &service).await;
    assert!(
        !listed_by_service.contains(&"my_open_orders".to_owned()),
        "{listed_by_service:?}"
    );
    assert!(!listed_by_service.contains(&"region_orders".to_owned()));
    assert!(
        listed_by_service.contains(&"north_orders".to_owned()),
        "{listed_by_service:?}"
    );
    for name in ["my_open_orders", "my_qty", "region_orders"] {
        refused(&app, &service, &format!("{PRODUCTS}?fields=name,{name}")).await;
        refused(&app, &service, &format!("{PRODUCTS}/records/1?fields={name}")).await;
        let message = refused(&app, &service, &format!("{PRODUCTS}?sort={name}")).await;
        assert!(message.contains(&format!("sort by `{name}`")), "{message}");
    }
    // The manifest drops it too, for that caller only.
    let schema = |body: Value| {
        body["resources"]
            .as_array()
            .expect("resources")
            .iter()
            .find(|res| res["slug"] == "agg-products")
            .map(|res| res["fields"].to_string())
            .unwrap_or_default()
    };
    let theirs = schema(get(&app, &service, "/schema").await);
    assert!(!theirs.contains("my_open_orders"), "{theirs}");
    let hers = schema(get(&app, &alice, "/schema").await);
    assert!(hers.contains("my_open_orders"), "{hers}");

    // A claim builds the clause; no claim hides the field.
    let south = agent(&app, "agent:south", "staff", json!({ "region": "south" })).await;
    assert_eq!(
        values(&app, &south, "region_orders").await,
        pairs(&[("Anvil", json!(1)), ("Bolt", json!(1)), ("Crate", json!(0))]),
    );
    let north = agent(&app, "agent:north", "staff", json!({ "region": "north" })).await;
    assert_eq!(
        values(&app, &north, "region_orders").await,
        pairs(&[("Anvil", json!(2)), ("Bolt", json!(1)), ("Crate", json!(0))]),
    );
    let sorted = get(
        &app,
        &north,
        &format!("{PRODUCTS}?fields=name,region_orders&sort=-region_orders"),
    )
    .await;
    assert_eq!(column(&sorted, "region_orders")[0], ("Anvil".to_owned(), json!(2)));
    let unclaimed = agent(&app, "agent:nowhere", "staff", json!({})).await;
    refused(&app, &unclaimed, &format!("{PRODUCTS}?fields=name,region_orders")).await;
    assert_eq!(
        values(&app, &unclaimed, "north_orders").await,
        pairs(&[("Anvil", json!(2)), ("Bolt", json!(1)), ("Crate", json!(0))]),
    );

    // The inspection's verdict names no refusal: the service reads every column and lists the
    // target, and the field is absent only because its closure builds no clause.
    let rt = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    app.scope(async move || {
        let verdict = async |kind: ActorKind, id: &str| {
            let report = backroom::inspect::inspect(&rt, "agg-products", Actor::new(id, kind).roles(["staff"]))
                .await
                .expect("inspect");
            report["relations"]
                .as_array()
                .expect("relation lines")
                .iter()
                .find(|line| line["field"] == "my_open_orders")
                .map(|line| line["verdict"].clone())
                .unwrap_or_else(|| panic!("no my_open_orders line: {report}"))
        };
        assert_eq!(
            verdict(ActorKind::Service, "service:sync").await,
            "absent (no display plan for this actor)"
        );
        assert_eq!(verdict(ActorKind::Human, "user:alice").await, "planned");
    })
    .await;
}

#[laravel::test(app = app)]
async fn a_clause_of_another_shape_or_operand_type_fails_closed(app: Application) {
    seed(&app).await;
    // Built right: the caller's own orders (none).
    let fine = person(&app, "user:fine", "staff").await;
    assert_eq!(
        values(&app, &fine, "my_qty").await,
        pairs(&[("Anvil", json!(0)), ("Bolt", json!(0)), ("Crate", json!(0))]),
    );
    for id in ["user:extra", "user:either", "user:column", "user:leaf", "user:typo"] {
        let token = person(&app, id, "staff").await;
        // Only that field is unavailable: never the unfiltered sum, and the others still work.
        let fields = listed(&app, &token).await;
        assert!(!fields.contains(&"my_qty".to_owned()), "{id}: {fields:?}");
        assert!(fields.contains(&"my_open_orders".to_owned()), "{id}: {fields:?}");
        refused(&app, &token, &format!("{PRODUCTS}?fields=name,my_qty")).await;
        refused(&app, &token, &format!("{PRODUCTS}/records/2?fields=my_qty")).await;
        refused(&app, &token, &format!("{PRODUCTS}?sort=my_qty")).await;
        assert_eq!(
            values(&app, &token, "my_open_orders").await,
            pairs(&[("Anvil", json!(0)), ("Bolt", json!(0)), ("Crate", json!(0))]),
            "{id}"
        );
    }
}

/// A nested predicate's operand compiles on its own target before the field is offered;
/// one that doesn't hides that field only, never failing the whole list.
#[laravel::test(app = app)]
async fn a_nested_operand_of_the_wrong_type_hides_only_its_field(app: Application) {
    seed(&app).await;
    let typo = agent(&app, "agent:typo", "staff", json!({ "region": "typo" })).await;
    let fields = listed(&app, &typo).await;
    assert!(!fields.contains(&"region_orders".to_owned()), "{fields:?}");
    assert!(fields.contains(&"north_orders".to_owned()), "{fields:?}");
    refused(&app, &typo, &format!("{PRODUCTS}?fields=name,region_orders")).await;
    refused(&app, &typo, &format!("{PRODUCTS}?sort=region_orders")).await;
    assert_eq!(
        values(&app, &typo, "north_orders").await,
        pairs(&[("Anvil", json!(2)), ("Bolt", json!(1)), ("Crate", json!(0))]),
    );
    let north = agent(&app, "agent:north", "staff", json!({ "region": "north" })).await;
    assert_eq!(
        values(&app, &north, "region_orders").await,
        pairs(&[("Anvil", json!(2)), ("Bolt", json!(1)), ("Crate", json!(0))]),
    );
}

#[laravel::test(app = app)]
async fn a_column_the_caller_cant_read_hides_the_field(app: Application) {
    seed(&app).await;
    let admin = person(&app, "user:root", "admin").await;
    let staff = person(&app, "user:alice", "staff").await;
    assert_eq!(
        values(&app, &admin, "noted").await,
        pairs(&[("Anvil", json!(1)), ("Bolt", json!(0)), ("Crate", json!(0))]),
    );
    // Staff can't read `note`.
    assert!(!listed(&app, &staff).await.contains(&"noted".to_owned()));
    refused(&app, &staff, &format!("{PRODUCTS}?fields=name,noted")).await;
    refused(&app, &staff, &format!("{PRODUCTS}?sort=noted")).await;

    // A nested target's column: clerks can't read a customer's region, so neither the per-actor
    // nor the static relation predicate on it is theirs.
    let clerk = agent(&app, "agent:clerk", "clerk", json!({ "region": "north" })).await;
    let fields = listed(&app, &clerk).await;
    assert!(!fields.contains(&"region_orders".to_owned()), "{fields:?}");
    assert!(!fields.contains(&"north_orders".to_owned()), "{fields:?}");
    refused(&app, &clerk, &format!("{PRODUCTS}?fields=name,region_orders")).await;
    refused(&app, &clerk, &format!("{PRODUCTS}?fields=name,north_orders")).await;
    let staff_agent = agent(&app, "agent:staff", "staff", json!({ "region": "north" })).await;
    assert!(listed(&app, &staff_agent).await.contains(&"region_orders".to_owned()));
}

#[laravel::test(app = app)]
async fn relation_predicates_inside_a_static_count_filter(app: Application) {
    seed(&app).await;
    let admin = person(&app, "user:root", "admin").await;
    assert_eq!(
        values(&app, &admin, "north_orders").await,
        pairs(&[("Anvil", json!(2)), ("Bolt", json!(1)), ("Crate", json!(0))]),
    );
    // Two deep: customer 2 has a shipped order, so its orders (2 and 5) count.
    assert_eq!(
        values(&app, &admin, "repeat_orders").await,
        pairs(&[("Anvil", json!(1)), ("Bolt", json!(1)), ("Crate", json!(0))]),
    );
    let sorted = get(
        &app,
        &admin,
        &format!("{PRODUCTS}?fields=name,north_orders&sort=-north_orders"),
    )
    .await;
    assert_eq!(
        column(&sorted, "north_orders"),
        pairs(&[("Anvil", json!(2)), ("Bolt", json!(1)), ("Crate", json!(0))])
    );
    let record = get(
        &app,
        &admin,
        &format!("{PRODUCTS}/records/1?fields=north_orders,repeat_orders"),
    )
    .await;
    assert_eq!(record["data"]["north_orders"], 2, "{record}");
    assert_eq!(record["data"]["repeat_orders"], 1, "{record}");
}

#[laravel::test(app = app)]
async fn the_closure_runs_once_per_request(app: Application) {
    seed(&app).await;
    let counter = person(&app, "user:counter", "staff").await;
    let before = COUNTED.load(Ordering::SeqCst);
    // Availability, the sort and the projection all read one build.
    get(
        &app,
        &counter,
        &format!("{PRODUCTS}?fields=name,my_open_orders&sort=-my_open_orders"),
    )
    .await;
    assert_eq!(COUNTED.load(Ordering::SeqCst) - before, 1);
    get(
        &app,
        &counter,
        &format!("{PRODUCTS}/records/1?fields=name,my_open_orders"),
    )
    .await;
    assert_eq!(
        COUNTED.load(Ordering::SeqCst) - before,
        2,
        "one more for the next request"
    );
}

// --- boot ---------------------------------------------------------------------------------------

fn application() -> ApplicationBuilder {
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(
                BackroomPanel::new("m27b")
                    .admin_roles(["admin"])
                    .discover(module_path!()),
            );
        })
}

async fn boot_error(case: Case) -> String {
    CASE.set(case);
    let error = application()
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string();
    CASE.set(Case::Valid);
    error
}

fn assert_message(error: &str, expected: &str) {
    assert!(error.contains(expected), "expected `{expected}` in: {error}");
}

#[laravel::test]
async fn boot_checks_declarations_and_never_calls_the_closures() {
    CASE.set(Case::Valid);
    BUILT.set(0);
    application().create().boot().await.expect("boots");
    assert_eq!(BUILT.get(), 0, "boot never builds a per-actor clause");
}

#[laravel::test]
async fn boot_refuses_bad_filter_with_declarations() {
    let field = "`agg-products.probe`";
    assert_message(
        &boot_error(Case::Both).await,
        "`agg-products.my_open_orders`: it has both `.filter(..)` and `.filter_with(..)`; keep one",
    );
    assert_message(
        &boot_error(Case::ShapeAll).await,
        &format!("{field}: the `filter_with` shape is `Clause::all()`, which leaves nothing to compare"),
    );
    assert_message(
        &boot_error(Case::Opaque).await,
        &format!("{field}: the `filter_with` shape is opaque (`Clause::sql`)"),
    );
    assert_message(
        &boot_error(Case::OutsideReads).await,
        &format!("{field}: the `filter_with` shape reads `status`, which isn't in its `reads`"),
    );
    assert_message(&boot_error(Case::UnknownPath).await, &format!("{field}: its filter: "));
    assert_message(
        &boot_error(Case::UnknownPath).await,
        "`AggOrphan` has no registered resource",
    );
    assert_message(
        &boot_error(Case::DepthThree).await,
        &format!("{field}: its `filter_with` shape: relation predicates nest at most two deep"),
    );
    assert_message(
        &boot_error(Case::UnknownRead).await,
        "`agg-products.noted`: `filter_with` reads `note`, which isn't a field of `agg-orders`",
    );
    assert_message(
        &boot_error(Case::RedactedRead).await,
        "`agg-products.noted`: `filter_with` reads `agg-orders.note`, which is redacted or write-only there",
    );
}
