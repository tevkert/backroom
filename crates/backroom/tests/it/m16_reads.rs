//! Reads of relation-derived fields through the kernel and every surface: readability, sorting,
//! searching, aggregates, the field-mode value, the manifest, write replies, counts and exports.
//!
//! The plan-level semantics are pinned in `m16_plans.rs`; these tests pin the wiring: rows, records,
//! write replies, counts, exports, the manifest, MCP schemas, `inspect`, and the error bodies of an
//! absent field, for a person, an agent and a service. The CLI is a client of the Bearer API
//! (`/api/admin/v2`): its bodies are the ones asserted here with tokens, and `backroom-cli`'s own
//! tests pin how it forwards `--sort` and prints a refusal.

use crate::common;
use crate::m16_fixtures;

use crate::m16_fixtures::{Good, Label, READERS};
use backroom::prelude::*;
use backroom::relations::probe;
use laravel::db::Values;
use laravel::model::{BelongsTo, BelongsToMany, model};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

// --- fixtures ---------------------------------------------------------------------------------------

/// A shipment of a tenant (staff see tenant 1 only), pointing at a good, with parcels and labels:
/// one resource with via, aggregate and many fields.
#[model(table = "m16_shipments")]
#[derive(Admin)]
pub struct Shipment {
    pub id: i64,
    pub title: String,
    pub tenant_id: i64,
    pub good_id: Option<i64>,
    #[belongs_to]
    pub good: BelongsTo<Option<Good>>,
    #[belongs_to_many(table = "shipment_label")]
    pub labels: BelongsToMany<Label>,
}

#[backroom::resource]
impl ModelResource for Shipment {
    fn fields(f: &mut Fields<Self>) {
        f.field(Shipment::id);
        f.field(Shipment::title);
        f.field(Shipment::tenant_id);
        f.field(Shipment::good_id);
        f.via("good_name", Shipment::good_id, Good::name)
            .show_on_index()
            .sortable(true)
            .searchable(true);
        f.count("parcels", Parcel::shipment_id).show_on_index();
        f.sum("weight", Parcel::shipment_id, Parcel::weight);
        f.many(Shipment::labels).read_only().max_items(2);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().scope(
            READERS,
            Ops::LIST | Ops::GET | Ops::EXPORT,
            field(Shipment::tenant_id).eq(1),
        )
    }
}

#[model(table = "m16_parcels")]
#[derive(Admin)]
pub struct Parcel {
    pub id: i64,
    pub shipment_id: Option<i64>,
    pub weight: Decimal,
    #[belongs_to]
    pub shipment: BelongsTo<Option<Shipment>>,
}

#[backroom::resource]
impl ModelResource for Parcel {
    fn fields(f: &mut Fields<Self>) {
        f.field(Parcel::id);
        f.field(Parcel::shipment_id);
        f.field(Parcel::weight);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(READERS, Ops::LIST | Ops::GET)
    }
}

fn app() -> Application {
    common::configure_with(
        BackroomPanel::new("m16")
            .admin_roles(["admin"])
            .discover(module_path!())
            .discover(m16_fixtures::MODULE),
    )
    .create()
}

fn trashed() -> Timestamp {
    "2025-01-01T00:00:00Z".parse().expect("timestamp")
}

async fn insert(table: &str, rows: Vec<Values>) {
    crate::common::insert_rows(table, rows).await.expect("insert");
}

/// `m16_plans.rs`'s orders: suppliers ← goods ← orders.
///
/// | supplier | region | | good | stock | hidden | supplier | trashed |
/// | 1 Acme | north | | 1 Anvil | 5 | | 1 | |
/// | 2 Bolt | south | | 2 Bucket | 7 | | 1 | |
/// | 3 Hidden Co | secret | | 3 Cloak | 100 | yes | 1 | |
/// | 4 Empty Ltd | north | | 4 Drill | 3 | | 2 | |
/// | 5 Trashed Inc (trashed) | north | | 5 Engine | 11 | | 3 | |
/// | | | | 6 Fan | 2 | | 5 | |
/// | | | | 7 Gear | 4 | | 2 | yes |
/// | | | | 8 Hose | 1 | | — | |
///
/// Orders 1–8 (`O-1` … `O-8`) point at goods 1, 3, 4, 5, 6, 7, none, 8.
async fn seed_orders() {
    let supplier = |name: &str, region: &str, deleted: bool| {
        Values::new()
            .set("name", name.to_owned())
            .set("region", region.to_owned())
            .set("deleted_at", deleted.then(trashed))
    };
    insert(
        "m16_suppliers",
        vec![
            supplier("Acme", "north", false),
            supplier("Bolt", "south", false),
            supplier("Hidden Co", "secret", false),
            supplier("Empty Ltd", "north", false),
            supplier("Trashed Inc", "north", true),
        ],
    )
    .await;
    let good = |name: &str, stock: i64, hidden: bool, supplier: Option<i64>, deleted: bool| {
        Values::new()
            .set("name", name.to_owned())
            .set("code", name[..1].to_owned())
            .set("stock", stock)
            .set("hidden", hidden)
            .set("supplier_id", supplier)
            .set("deleted_at", deleted.then(trashed))
    };
    insert(
        "m16_goods",
        vec![
            good("Anvil", 5, false, Some(1), false),
            good("Bucket", 7, false, Some(1), false),
            good("Cloak", 100, true, Some(1), false),
            good("Drill", 3, false, Some(2), false),
            good("Engine", 11, false, Some(3), false),
            good("Fan", 2, false, Some(5), false),
            good("Gear", 4, false, Some(2), true),
            good("Hose", 1, false, None, false),
        ],
    )
    .await;
    let orders = [Some(1), Some(3), Some(4), Some(5), Some(6), Some(7), None, Some(8)]
        .into_iter()
        .enumerate()
        .map(|(index, good)| {
            Values::new()
                .set("number", format!("O-{}", index + 1))
                .set("good_id", good)
        })
        .collect();
    insert("m16_orders", orders).await;
}

/// Notes 1–5 (3 hidden); links 1→2, 1→3, 1→4, 1→5, 2→1, 4→1, 4→2. `max_items` is 2.
async fn seed_notes() {
    insert(
        "m16_notes",
        (1..=5)
            .map(|id| Values::new().set("title", format!("Note {id}")).set("hidden", id == 3))
            .collect(),
    )
    .await;
    let links = [(1, 2), (1, 3), (1, 4), (1, 5), (2, 1), (4, 1), (4, 2)];
    insert(
        "note_links",
        links
            .iter()
            .map(|(note, linked)| Values::new().set("note_id", *note).set("linked_id", *linked))
            .collect(),
    )
    .await;
}

/// Labels 1 red (tenant 1), 2 blue (tenant 1), 3 green (tenant 2). Shipments (with the goods of
/// [`seed_orders`]):
///
/// | shipment | tenant | good | parcels | labels |
/// | 1 First | 1 | 1 Anvil | 1.50, 2.25 | red, blue, green |
/// | 2 Second | 1 | 3 Cloak (hidden) | 0.00, 0.00 | red |
/// | 3 Third | 1 | none | — | — |
/// | 4 Other | 2 | 1 Anvil | 9.00 | red |
async fn seed_shipments() {
    let label = |name: &str, tenant: i64| {
        Values::new()
            .set("name", name.to_owned())
            .set("tenant_id", tenant)
            .set("featured", false)
            .set("weight", 1_i64)
    };
    insert("m16_labels", vec![label("red", 1), label("blue", 1), label("green", 2)]).await;
    let shipment = |title: &str, tenant: i64, good: Option<i64>| {
        Values::new()
            .set("title", title.to_owned())
            .set("tenant_id", tenant)
            .set("good_id", good)
    };
    insert(
        "m16_shipments",
        vec![
            shipment("First", 1, Some(1)),
            shipment("Second", 1, Some(3)),
            shipment("Third", 1, None),
            shipment("Other", 2, Some(1)),
        ],
    )
    .await;
    let parcel = |shipment: i64, weight: &str| {
        Values::new()
            .set("shipment_id", shipment)
            .set("weight", weight.parse::<Decimal>().expect("decimal"))
    };
    insert(
        "m16_parcels",
        vec![
            parcel(1, "1.50"),
            parcel(1, "2.25"),
            parcel(2, "0.00"),
            parcel(2, "0.00"),
            parcel(4, "9.00"),
        ],
    )
    .await;
    insert(
        "shipment_label",
        [(1, 1), (1, 2), (1, 3), (2, 1), (4, 1)]
            .iter()
            .map(|(shipment, label)| Values::new().set("shipment_id", *shipment).set("label_id", *label))
            .collect(),
    )
    .await;
}

async fn seed(app: &Application) {
    app.scope(async || {
        seed_orders().await;
        seed_notes().await;
        seed_shipments().await;
    })
    .await;
}

struct Tokens {
    admin: String,
    staff: String,
    keeper: String,
    nolist: String,
    bot: String,
    service: String,
}

async fn tokens(app: &Application) -> Tokens {
    Tokens {
        admin: common::token(app, "user:admin", ActorKind::Human, &["admin"]).await,
        staff: common::token(app, "user:staff", ActorKind::Human, &["staff"]).await,
        keeper: common::token(app, "user:keeper", ActorKind::Human, &["keeper"]).await,
        nolist: common::token(app, "user:nolist", ActorKind::Human, &["nolist"]).await,
        bot: common::token(app, "agent:bot", ActorKind::Agent, &["staff"]).await,
        service: common::token(app, "service:sync", ActorKind::Service, &["staff"]).await,
    }
}

async fn get(app: &Application, token: &str, path: &str) -> Value {
    let response = app.get(format!("{API}{path}")).token(token).await;
    response.assert_ok();
    response.json()
}

/// The refusal message of a `GET`, with its status.
async fn refused(app: &Application, token: &str, path: &str, status: u16) -> String {
    let response = app.get(format!("{API}{path}")).token(token).await;
    response.assert_status(status);
    response.json()["error"]["message"]
        .as_str()
        .expect("an error message")
        .to_owned()
}

/// `field` of each row, by `number` (orders) or `title`.
fn column(page: &Value, key: &str, field: &str) -> Vec<(String, Value)> {
    page["data"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| {
            (
                row[key].as_str().expect("row key").to_owned(),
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

fn resource<'a>(schema: &'a Value, slug: &str) -> &'a Value {
    schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == slug)
        .unwrap_or_else(|| panic!("no resource {slug}"))
}

fn manifest_field<'a>(schema: &'a Value, slug: &str, name: &str) -> Option<&'a Value> {
    resource(schema, slug)["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["x-admin"]["name"] == name)
}

fn tool<'a>(tools: &'a [Value], name: &str) -> &'a Value {
    tools
        .iter()
        .find(|tool| tool["name"] == name)
        .unwrap_or_else(|| panic!("no tool {name}"))
}

// --- Target sets on every surface -------------------------------------------------------------------

#[laravel::test(app = app)]
async fn rows_and_records_carry_the_values_of_each_actors_target_sets(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let list = "/resources/orders?fields=number,good_name,supplier_name&sort=id&per_page=20";

    let staff = get(&app, &t.staff, list).await;
    assert_eq!(
        column(&staff, "number", "good_name"),
        pairs(&[
            ("O-1", json!("Anvil")),
            ("O-2", Value::Null),
            ("O-3", json!("Drill")),
            ("O-4", json!("Engine")),
            ("O-5", json!("Fan")),
            ("O-6", Value::Null),
            ("O-7", Value::Null),
            ("O-8", json!("Hose")),
        ]),
        "a hidden good (O-2), a trashed good (O-6) and no good (O-7) are all null"
    );
    assert_eq!(
        column(&staff, "number", "supplier_name"),
        pairs(&[
            ("O-1", json!("Acme")),
            ("O-2", Value::Null),
            ("O-3", json!("Bolt")),
            ("O-4", Value::Null),
            ("O-5", Value::Null),
            ("O-6", Value::Null),
            ("O-7", Value::Null),
            ("O-8", Value::Null),
        ])
    );
    let keeper = get(&app, &t.keeper, list).await;
    assert_eq!(
        column(&keeper, "number", "good_name")[5],
        ("O-6".to_owned(), json!("Gear")),
        "via values show a trashed target to an actor with trash access on it"
    );
    assert_eq!(
        column(&keeper, "number", "supplier_name")[4..6],
        pairs(&[("O-5", json!("Trashed Inc")), ("O-6", json!("Bolt"))])
    );

    // One record: the same values, read under `Get`.
    let record = get(&app, &t.staff, "/resources/orders/records/6").await;
    assert_eq!(record["data"]["good_name"], Value::Null);
    let record = get(&app, &t.keeper, "/resources/orders/records/6").await;
    assert_eq!(record["data"]["good_name"], "Gear");
    assert_eq!(record["data"]["supplier_name"], "Bolt");

    // Agents and services (MCP, and the Bearer API the CLI uses) read no `human_only` column.
    let agent = common::mcp_call(
        &app,
        &t.bot,
        "orders_list",
        json!({ "fields": ["number", "supplier_name"], "sort": "id" }),
    )
    .await;
    assert_eq!(
        column(&agent, "number", "supplier_name")[..3],
        pairs(&[("O-1", json!("Acme")), ("O-2", Value::Null), ("O-3", json!("Bolt"))])
    );
    let service = get(&app, &t.service, "/resources/orders?sort=id").await;
    assert_eq!(service["data"][0]["supplier_name"], "Acme");
    assert!(
        service["data"][0].get("good_name").is_none(),
        "`goods.name` is human-only: {}",
        service["data"][0]
    );

    // Export: the same values, per chunk.
    let csv = app
        .get(format!("{API}/resources/orders/export?fields=number,good_name&sort=id"))
        .token(&t.staff)
        .await;
    csv.assert_ok();
    assert_eq!(
        csv.text(),
        "number,good_name\nO-1,Anvil\nO-2,\nO-3,Drill\nO-4,Engine\nO-5,Fan\nO-6,\nO-7,\nO-8,Hose\n"
    );
}

#[laravel::test(app = app)]
async fn counts_sums_and_many_keys_are_live_only(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let suppliers = "/resources/suppliers?fields=name,goods,units&sort=name";
    let staff = get(&app, &t.staff, suppliers).await;
    assert_eq!(
        column(&staff, "name", "goods"),
        pairs(&[("Acme", json!(2)), ("Bolt", json!(1)), ("Empty Ltd", json!(0))]),
        "hidden (Cloak) and trashed (Gear) goods aren't counted; Hidden Co isn't listable"
    );
    assert_eq!(
        column(&staff, "name", "units"),
        pairs(&[("Acme", json!(12)), ("Bolt", json!(3)), ("Empty Ltd", json!(0))]),
        "integer sums are JSON integers; an empty sum is 0"
    );
    let keeper = get(&app, &t.keeper, suppliers).await;
    assert_eq!(
        column(&keeper, "name", "goods")[1],
        ("Bolt".to_owned(), json!(1)),
        "counts are live only, even for an actor with trash access"
    );
    let admin = get(&app, &t.admin, suppliers).await;
    assert_eq!(column(&admin, "name", "units")[0], ("Acme".to_owned(), json!(112)));

    // Many keys: live, visible targets, ordered by key.
    let docs = get(&app, &t.staff, "/resources/shipments/records/1?fields=labels").await;
    assert_eq!(docs["data"]["labels"], json!([1, 2]), "green is another tenant's");
    assert_eq!(docs["labels"]["labels"], json!({ "1": "red", "2": "blue" }));
}

#[laravel::test(app = app)]
async fn decimal_sums_are_exact_strings_and_an_empty_sum_is_zero(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let page = get(
        &app,
        &t.staff,
        "/resources/shipments?fields=title,parcels,weight&sort=title",
    )
    .await;
    // Decimal sums decode as `ModelStore::aggregate` does: an exact string. laravel-rust 0.3.0
    // keeps a zero decimal's scale, so a database that stores `DECIMAL(10,2)` exactly (PostgreSQL)
    // reads a sum of zeros as "0.00". SQLite's numeric affinity stores `0.00` as the integer 0, so
    // here the sum of Second's two zero parcels reads "0" — the same text as the sum over no rows
    // (Third), which is backroom's own empty sum, "0", on every database. MySQL stores decimals
    // exactly too.
    let zeros = if common::driver() == laravel::db::Driver::Sqlite {
        "0"
    } else {
        "0.00"
    };
    assert_eq!(
        column(&page, "title", "weight"),
        pairs(&[
            ("First", json!("3.75")),
            ("Second", json!(zeros)),
            ("Third", json!("0"))
        ]),
    );
    let m14 = app
        .scope(async || {
            laravel::db::table("m16_parcels")
                .filter(laravel::db::col("shipment_id").eq(2_i64))
                .sum::<Decimal>("weight")
                .await
        })
        .await
        .expect("sum");
    assert_eq!(
        m14.map(|sum| sum.to_string()),
        Some(zeros.to_owned()),
        "the same text the aggregate's decimal sum reads"
    );
    assert_eq!(
        column(&page, "title", "parcels"),
        pairs(&[("First", json!(2)), ("Second", json!(2)), ("Third", json!(0))])
    );
    // A sum sort orders an empty group as 0 (tied with Second's 0.00, then by key).
    let sorted = get(&app, &t.staff, "/resources/shipments?fields=title&sort=weight").await;
    assert_eq!(
        column(&sorted, "title", "title")
            .into_iter()
            .map(|(title, _)| title)
            .collect::<Vec<_>>(),
        ["Second", "Third", "First"]
    );
    let sorted = get(&app, &t.staff, "/resources/shipments?fields=title&sort=-parcels").await;
    assert_eq!(sorted["data"][2]["title"], "Third");
}

// --- The source scope on all three store methods ----------------------------------------------------

#[laravel::test(app = app)]
async fn the_source_scope_holds_on_every_relation_store_method(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    // Shipment 4 (tenant 2, outside staff's `List` scope) also points at Anvil.
    let page = get(&app, &t.staff, "/resources/shipments?q=anvil&fields=title").await;
    assert_eq!(column(&page, "title", "title").len(), 1, "{page}");
    assert_eq!(page["data"][0]["title"], "First");
    assert_eq!(page["total"], 1, "the inline total");
    let counted = get(&app, &t.staff, "/resources/shipments/count?q=anvil").await;
    assert_eq!(counted["total"], 1, "the deferred count");
    let sorted = get(&app, &t.staff, "/resources/shipments?sort=good_name&fields=title").await;
    assert_eq!(sorted["total"], 3);
    assert!(
        !column(&sorted, "title", "title")
            .iter()
            .any(|(title, _)| title == "Other"),
        "{sorted}"
    );
    let admin = get(&app, &t.admin, "/resources/shipments?q=anvil&fields=title").await;
    assert_eq!(admin["total"], 2);

    let rt = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    app.scope(async move || {
        let staff = rt.context(Actor::human("user:staff").roles(["staff"]), Surface::Api, "t");
        let request = {
            let mut list_request = backroom::security::enforce::ListRequest::default();
            list_request.search = Some("anvil".into());
            list_request
        };
        let keys = probe::keys_related(&rt, &staff, "shipments", request, 10)
            .await
            .expect("keys");
        assert_eq!(keys, ["1"], "`list_keys_related` never selects shipment 4");
        // The single-field checks agree with the lists.
        assert!(
            probe::available(&rt, &staff, "orders", "good_name")
                .await
                .expect("available")
        );
        assert!(
            !probe::available(&rt, &staff, "orders", "good_code")
                .await
                .expect("available")
        );
        assert!(probe::can_sort(&rt, &staff, "orders", "good_name").await.expect("sort"));
        assert!(
            !probe::can_sort(&rt, &staff, "notes", "links").await.expect("sort"),
            "many keys don't sort"
        );
    })
    .await;
}

// --- An absent field's error bodies -----------------------------------------------------------------

#[laravel::test(app = app)]
async fn absent_fields_answer_with_the_unknown_name_bodies(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    // `good_code` isn't readable by staff (`goods.code` is admin-only); `good_name` isn't readable by agents
    // and services (`goods.name` isn't `agent_read`).
    for (token, name) in [
        (&t.staff, "good_code"),
        (&t.bot, "good_name"),
        (&t.service, "good_name"),
    ] {
        assert_eq!(
            refused(&app, token, &format!("/resources/orders?fields={name}"), 403).await,
            format!("You can't read `{name}`.")
        );
        assert_eq!(
            refused(&app, token, &format!("/resources/orders/records/1?fields={name}"), 403).await,
            format!("You can't read `{name}`.")
        );
        assert_eq!(
            refused(&app, token, &format!("/resources/orders?sort={name}"), 403).await,
            format!("You can't sort by `{name}`.")
        );
        assert_eq!(
            refused(&app, token, &format!("/resources/orders?filter[{name}][eq]=A"), 403).await,
            format!("You can't filter by `{name}`.")
        );
        assert_eq!(
            refused(&app, token, &format!("/resources/orders/export?fields={name}"), 403).await,
            format!("You can't read `{name}`.")
        );
        let row = get(&app, token, "/resources/orders/records/1").await;
        assert!(row["data"].get(name).is_none(), "{row}");
        let schema = get(&app, token, "/schema").await;
        assert!(manifest_field(&schema, "orders", name).is_none(), "{name} is published");
        let csv = app
            .get(format!("{API}/resources/orders/export"))
            .token(token)
            .await
            .text();
        assert!(!csv.lines().next().unwrap_or_default().contains(name), "{csv}");
    }
    // An unlistable target leaves the field absent too.
    assert_eq!(
        refused(&app, &t.nolist, "/resources/orders?sort=good_name", 403).await,
        "You can't sort by `good_name`."
    );

    // MCP, for an agent and a service.
    for token in [&t.bot, &t.service] {
        for (arguments, message) in [
            (json!({ "fields": ["good_name"] }), "You can't read `good_name`."),
            (json!({ "sort": "good_name" }), "You can't sort by `good_name`."),
            (
                json!({ "filters": { "good_name": { "eq": "A" } } }),
                "You can't filter by `good_name`.",
            ),
        ] {
            let result = common::mcp_call(&app, token, "orders_list", arguments).await;
            assert_eq!(result["error"]["message"], message, "{result}");
        }
        let result = common::mcp_call(&app, token, "orders_get", json!({ "id": 1, "fields": ["good_name"] })).await;
        assert_eq!(result["error"]["message"], "You can't read `good_name`.");
        let tools = common::mcp_tools(&app, token).await;
        let list = &tool(&tools, "orders_list")["inputSchema"]["properties"];
        let fields = list["fields"]["items"]["enum"].to_string();
        assert!(
            !fields.contains("\"good_name\"") && fields.contains("\"supplier_name\""),
            "{fields}"
        );
        let sorts = list["sort"]["enum"].to_string();
        assert!(
            !sorts.contains("good_name") && sorts.contains("\"supplier_name\""),
            "{sorts}"
        );
        let output = &tool(&tools, "orders_get")["outputSchema"]["properties"]["data"]["properties"];
        assert!(output.get("good_name").is_none(), "{output}");
        assert_eq!(output["supplier_name"]["readOnly"], true, "{output}");
    }
}

// --- Sorts and searches run inside the plan ----------------------------------------------------------

#[laravel::test(app = app)]
async fn sorts_and_searches_by_derived_fields_run_inside_the_plan(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let numbers = |page: &Value| -> Vec<String> {
        column(page, "number", "number")
            .into_iter()
            .map(|(number, _)| number)
            .collect()
    };
    let sorted = get(&app, &t.staff, "/resources/orders?sort=-good_name&fields=number").await;
    // Descending, PostgreSQL puts the absent ones (null) first.
    let first = if common::driver() == laravel::db::Driver::Postgres {
        ["O-7", "O-6", "O-2", "O-8"]
    } else {
        ["O-8", "O-5", "O-4", "O-3"]
    };
    assert_eq!(
        numbers(&sorted)[..4],
        first,
        "Hose, Fan, Engine, Drill, then Anvil, then the absent ones (null) by key"
    );
    let found = get(&app, &t.staff, "/resources/orders?q=fan&fields=number").await;
    assert_eq!(numbers(&found), ["O-5"]);
    assert_eq!(found["total"], 1);
    let hidden = get(&app, &t.staff, "/resources/orders?q=cloak&fields=number").await;
    assert_eq!(numbers(&hidden), Vec::<String>::new(), "a hidden name never matches");
    let two_hops = get(&app, &t.staff, "/resources/orders?q=acme&fields=number").await;
    assert_eq!(numbers(&two_hops), ["O-1"], "O-2's good is hidden");
    let counted = get(&app, &t.staff, "/resources/orders/count?q=acme").await;
    assert_eq!(counted["total"], 1);
    let admin = get(&app, &t.admin, "/resources/orders?q=acme&fields=number&sort=id").await;
    assert_eq!(numbers(&admin), ["O-1", "O-2"]);

    // Agents sort and search with what they may read.
    let agent = common::mcp_call(
        &app,
        &t.bot,
        "orders_list",
        json!({ "sort": "supplier_name", "q": "bolt" }),
    )
    .await;
    assert_eq!(numbers(&agent), ["O-3"], "{agent}");
    let tools = common::mcp_tools(&app, &t.bot).await;
    let q = tool(&tools, "orders_list")["inputSchema"]["properties"]["q"]["description"].to_string();
    assert!(q.contains("supplier name"), "{q}");
    assert!(!q.contains("good name"), "{q}");
}

// --- Many fields, labels and truncation -------------------------------------------------------------

#[laravel::test(app = app)]
async fn many_fields_fill_with_labels_and_truncation(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let one = get(&app, &t.admin, "/resources/notes/records/1").await;
    assert_eq!(one["data"]["links"], json!([2, 3]), "ordered by key, at most max_items");
    assert_eq!(one["truncated"], json!(["links"]));
    assert_eq!(one["labels"]["links"], json!({ "2": "Note 2", "3": "Note 3" }));
    let staff = get(&app, &t.staff, "/resources/notes/records/1").await;
    assert_eq!(staff["data"]["links"], json!([2, 4]), "note 3 is hidden");
    let exact = get(&app, &t.admin, "/resources/notes/records/4").await;
    assert_eq!(exact["data"]["links"], json!([1, 2]));
    assert!(
        exact.get("truncated").is_none_or(|value| value == &json!([])),
        "exactly max_items isn't truncated: {exact}"
    );

    let page = get(&app, &t.admin, "/resources/notes?fields=title,links&sort=id").await;
    assert_eq!(page["data"][0]["links"], json!([2, 3]));
    assert_eq!(page["data"][3]["links"], json!([1, 2]));
    assert_eq!(page["data"][4]["links"], json!([]));
    assert_eq!(page["truncated"], json!({ "1": ["links"] }));
    assert_eq!(page["labels"]["links"]["3"], "Note 3");
    let unnamed = get(&app, &t.admin, "/resources/notes?sort=id").await;
    assert!(
        unnamed["data"][0].get("links").is_none(),
        "a list fills a many field only when it's shown or named: {unnamed}"
    );

    // The write reply: the same value, labels and truncation, outside the version.
    let written = app
        .patch(format!("{API}/resources/notes/records/1"))
        .token(&t.admin)
        .json(json!({ "title": "Note one" }))
        .await;
    written.assert_ok();
    let written = written.json();
    assert_eq!(written["data"]["links"], json!([2, 3]), "{written}");
    assert_eq!(written["truncated"], json!(["links"]));
    assert_eq!(written["labels"]["links"]["2"], "Note 2");
}

// --- Versions ----------------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn versions_never_see_relation_values(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let record = get(&app, &t.admin, "/resources/shipments/records/1").await;
    assert_eq!(record["data"]["good_name"], "Anvil");
    assert_eq!(record["data"]["parcels"], 2);
    assert_eq!(record["data"]["labels"], json!([1, 2]));
    assert_eq!(record["truncated"], json!(["labels"]));
    let version = record["version"].as_str().expect("version").to_owned();

    // A related write changes the values, not the version.
    app.scope(async || {
        insert(
            "m16_parcels",
            vec![
                Values::new()
                    .set("shipment_id", 1_i64)
                    .set("weight", "1.00".parse::<Decimal>().expect("decimal")),
            ],
        )
        .await;
    })
    .await;
    let again = get(&app, &t.admin, "/resources/shipments/records/1").await;
    assert_eq!(again["data"]["parcels"], 3);
    assert_eq!(again["version"], version);

    let written = app
        .patch(format!("{API}/resources/shipments/records/1"))
        .token(&t.admin)
        .header("if-match", format!("\"{version}\""))
        .json(json!({ "title": "First!" }))
        .await;
    written.assert_ok();
    let written = written.json();
    assert_eq!(written["data"]["good_name"], "Anvil", "{written}");
    let after = get(&app, &t.admin, "/resources/shipments/records/1").await;
    assert_eq!(
        written["version"], after["version"],
        "the write reply's version is `get`'s"
    );
    let second = app
        .patch(format!("{API}/resources/shipments/records/1"))
        .token(&t.admin)
        .header(
            "if-match",
            format!("\"{}\"", written["version"].as_str().expect("version")),
        )
        .json(json!({ "title": "First again" }))
        .await;
    second.assert_ok();
    let current = get(&app, &t.admin, "/resources/shipments/records/1").await;
    app.delete(format!("{API}/resources/shipments/records/1"))
        .token(&t.admin)
        .header(
            "if-match",
            format!("\"{}\"", current["version"].as_str().expect("version")),
        )
        .await
        .assert_status(204);
}

// --- Exports refuse derived sorts -----------------------------------------------------------------

#[laravel::test(app = app)]
async fn exports_refuse_derived_sorts_in_both_modes(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    // People stream; agents and services with a limit get a bounded export.
    assert_eq!(
        refused(&app, &t.staff, "/resources/orders/export?sort=good_name", 422).await,
        "Export can't sort by Good name; sort by an own column."
    );
    assert_eq!(
        refused(
            &app,
            &t.service,
            "/resources/orders/export?sort=-supplier_name&format=jsonl",
            422
        )
        .await,
        "Export can't sort by Supplier name; sort by an own column."
    );
    assert_eq!(
        refused(&app, &t.staff, "/resources/shipments/export?sort=parcels", 422).await,
        "Export can't sort by Parcels; sort by an own column."
    );
    // A many field exports as its joined labels, `…` past `max_items`.
    let notes = app
        .get(format!("{API}/resources/notes/export?fields=title,links&sort=id"))
        .token(&t.admin)
        .await;
    notes.assert_ok();
    assert_eq!(
        notes.text(),
        "title,links\nNote 1,Note 2; Note 3; …\nNote 2,Note 1\nNote 3,\nNote 4,Note 1; Note 2\nNote 5,\n"
    );
    // A derived search still applies.
    let csv = app
        .get(format!("{API}/resources/orders/export?fields=number&q=fan"))
        .token(&t.staff)
        .await;
    csv.assert_ok();
    assert_eq!(csv.text(), "number\nO-5\n");
    let jsonl = app
        .get(format!(
            "{API}/resources/shipments/export?fields=title,parcels,weight&format=jsonl&sort=id"
        ))
        .token(&t.staff)
        .await;
    jsonl.assert_ok();
    let first: Value = serde_json::from_str(jsonl.text().lines().next().expect("a line")).expect("json");
    assert_eq!(first, json!({ "title": "First", "parcels": 2, "weight": "3.75" }));
}

// --- Manifest keys -------------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn the_manifest_publishes_relation_keys_per_actor(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let admin_agent = common::agent_of(&app, &t.admin).await;
    let schema = get(&app, &t.staff, "/schema").await;
    let good_name = manifest_field(&schema, "orders", "good_name").expect("good_name");
    assert_eq!(
        good_name["x-admin"]["via"],
        json!({ "resource": "goods", "field": "good_id", "hops": 1 })
    );
    assert_eq!(good_name["x-admin"]["sortable"], true);
    assert_eq!(good_name["x-admin"]["searchable"], true);
    assert_eq!(good_name["x-admin"]["read_only"], true);
    let supplier = manifest_field(&schema, "orders", "supplier_name").expect("supplier_name");
    assert_eq!(
        supplier["x-admin"]["via"],
        json!({ "resource": "goods", "field": "good_id", "hops": 2 })
    );
    assert!(manifest_field(&schema, "orders", "good_code").is_none());

    let goods = manifest_field(&schema, "suppliers", "goods").expect("goods");
    assert_eq!(
        goods["x-admin"]["aggregate"],
        json!({ "op": "count", "resource": "goods" })
    );
    assert_eq!(goods["x-admin"]["sortable"], true);
    let units = manifest_field(&schema, "suppliers", "units").expect("units");
    assert_eq!(
        units["x-admin"]["aggregate"],
        json!({ "op": "sum", "resource": "goods" })
    );

    let links = manifest_field(&schema, "notes", "links").expect("links");
    assert_eq!(links["x-admin"]["relation_kind"], "many");
    assert_eq!(
        links["x-admin"]["many"],
        json!({ "mode": "field", "max_items": 2, "target": "notes", "pivot": [], "detach_needs_approval_for_bots": false })
    );
    assert!(links["x-admin"].get("sortable").is_none(), "many keys don't sort");
    let supplier_id = manifest_field(&schema, "goods", "supplier_id").expect("supplier_id");
    assert_eq!(supplier_id["x-admin"]["relation_kind"], "belongs_to");

    let admin = get(&app, &t.admin, "/schema").await;
    let categories = manifest_field(&admin, "products", "categories").expect("categories");
    assert_eq!(categories["x-admin"]["many"]["mode"], "tab");
    assert_eq!(categories["x-admin"]["many"]["pivot"][0]["name"], "position");
    assert_eq!(categories["x-admin"]["many"]["pivot"][0]["schema"]["type"], "integer");

    // No relation field is ever in a write schema (the admin may update shipments).
    let tools = common::mcp_tools(&app, &admin_agent).await;
    let update = tool(&tools, "shipments_update")["inputSchema"]["properties"].clone();
    for name in ["good_name", "parcels", "weight", "labels"] {
        assert!(update.get(name).is_none(), "{name}: {update}");
    }
    let tools = common::mcp_tools(&app, &t.bot).await;
    let output = &tool(&tools, "shipments_get")["outputSchema"]["properties"]["data"]["properties"];
    for name in ["parcels", "weight", "labels"] {
        assert_eq!(output[name]["readOnly"], true, "{name}: {output}");
    }
}

/// `depends_on` lists the slugs whose rows a resource's views display (via hop targets,
/// aggregate children, many targets, related and latest children, label targets), sorted, without
/// the resource itself, and only through fields and lists the actor sees.
#[laravel::test(app = app)]
async fn the_manifest_publishes_what_each_resource_depends_on(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let staff = get(&app, &t.staff, "/schema").await;
    // `good_id` labels and `good_name` read goods; the two-hop `supplier_name` reads suppliers.
    assert_eq!(resource(&staff, "orders")["depends_on"], json!(["goods", "suppliers"]));
    assert_eq!(resource(&staff, "suppliers")["depends_on"], json!(["goods"]));
    assert_eq!(resource(&staff, "goods")["depends_on"], json!(["suppliers"]));
    // Via, count, sum and a many field, each to its own target.
    assert_eq!(
        resource(&staff, "shipments")["depends_on"],
        json!(["goods", "labels", "parcels"])
    );
    // A self-relation depends on nothing else.
    assert_eq!(resource(&staff, "notes")["depends_on"], json!([]));
    let admin = get(&app, &t.admin, "/schema").await;
    assert_eq!(resource(&admin, "products")["depends_on"], json!(["categories"]));
    assert_eq!(resource(&admin, "categories")["depends_on"], json!(["products"]));
}

#[laravel::test(app = app)]
async fn inspect_prints_relation_lines_per_actor(app: Application) {
    let rt = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    app.scope(async move || {
        let actor = |kind: ActorKind, role: &str| Actor::new("inspect", kind).roles([role]);
        let staff = backroom::inspect::inspect(&rt, "orders", actor(ActorKind::Human, "staff"))
            .await
            .expect("inspect");
        let lines = staff["relations"].as_array().expect("relation lines");
        let line = |name: &str| {
            lines
                .iter()
                .find(|line| line["field"] == name)
                .unwrap_or_else(|| panic!("no line for {name}: {staff}"))
        };
        assert_eq!(line("good_name")["available"], true);
        assert_eq!(line("good_name")["sortable"], true);
        assert_eq!(
            line("good_code")["available"],
            false,
            "the via column isn't readable by staff"
        );
        assert_eq!(line("good_code")["verdict"], "absent (no display plan for this actor)");
        assert_eq!(line("good_name")["verdict"], "planned");
        assert!(
            staff["fields"]
                .as_array()
                .expect("fields")
                .iter()
                .all(|field| field["name"] != "good_code"),
            "an absent field isn't listed"
        );
        let docs = backroom::inspect::inspect(&rt, "docs", actor(ActorKind::Human, "staff"))
            .await
            .expect("inspect");
        let labels = docs["relations"]
            .as_array()
            .expect("lines")
            .iter()
            .find(|line| line["field"] == "labels")
            .expect("labels");
        assert_eq!(labels["opaque"], "opaque (isolated)", "{labels}");
        assert!(
            ["verified", "unverified", "missing"].contains(&labels["pivot"].as_str().unwrap_or_default()),
            "{labels}"
        );
        let text = backroom::inspect::render(&docs);
        assert!(text.contains("Relations"), "{text}");
        assert!(text.contains("opaque (isolated)"), "{text}");
    })
    .await;
}

#[path = "../../../backroom-contract/tests/support/openapi.rs"]
mod openapi;

#[laravel::test(app=app)]
async fn openapi_validates_masked_links_exact_decimals_and_relation_labels(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let run = app
        .command("backroom:openapi --surface api --kind human --role staff")
        .await;
    run.assert_successful();
    let doc = openapi::Document::new(serde_json::from_str(run.output()).unwrap());
    doc.structure();
    for path in [
        "orders?fields=number,good_name,supplier_name&sort=id&per_page=20",
        "shipments?fields=title,parcels,weight&sort=title",
        "shipments/records/1?fields=labels",
    ] {
        let uri = format!("{API}/resources/{path}");
        let op = doc.request("GET", &uri, &[], None, false);
        let reply = app.get(&uri).token(&t.staff).await;
        reply.assert_ok();
        doc.reply(op, 200, reply.header("content-type").unwrap(), reply.text().as_bytes());
        let data = &reply.json()["data"];
        if path.starts_with("orders") {
            assert_eq!(data[0]["good_name"], "Anvil");
            assert_eq!(data[1].get("good_name"), Some(&Value::Null));
            assert!(data[0].get("supplier_id").is_none());
        } else if path.contains("records") {
            assert_eq!(reply.json()["labels"]["labels"]["1"], "red");
        } else {
            assert_eq!(data[0]["weight"], "3.75");
        }
    }
}
