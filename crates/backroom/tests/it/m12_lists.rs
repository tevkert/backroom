//! The shared read contract, `Clause` and opaque operands, the base query (CRUD and
//! action targets), the sort gate, typed search, and the store contract (counts, peek, totals).

use crate::common;

use crate::common::token;
use backroom::prelude::*;
use backroom::security::enforce::{self, ListRequest};
use laravel::model::{BelongsTo, model};
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

/// A company parts come from; archived vendors are out of every path.
#[model]
#[derive(Admin)]
pub struct Vendor {
    pub id: i64,
    pub name: String,
    pub code: String,
    pub archived_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Vendor {
    fn base_query() -> Option<Clause<Self>> {
        Some(field(Vendor::archived_at).is_null())
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Vendor::id);
        f.field(Vendor::name);
        f.field(Vendor::code);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["approver"], Ops::READ)
    }

    fn actions() -> Actions<Self> {
        actions![shout_vendors, archive_then_load, shout_later, name_one]
    }
}

/// Adds `!` to the names of the vendors the kernel checked (through `Targets::models`).
#[backroom::action(mutating, roles("admin"))]
async fn shout_vendors(vendors: Targets<Vendor>) -> backroom::Result<ActionResponse> {
    let models = vendors.models().await?;
    for vendor in &models {
        laravel::db::table("vendors")
            .filter(laravel::db::col("id").eq(vendor.id))
            .update(laravel::db::Values::new().set("name", format!("{}!", vendor.name)))
            .await?;
    }
    Ok(ActionResponse::message(format!("{} shouted", models.len())))
}

/// Archives the first target, renames it, then loads the targets: the archived one has left the
/// base clause, so the load fails and everything rolls back.
#[backroom::action(mutating, roles("admin"))]
async fn archive_then_load(vendors: Targets<Vendor>) -> backroom::Result<ActionResponse> {
    let first = vendors.keys()[0];
    laravel::db::table("vendors")
        .filter(laravel::db::col("id").eq(first))
        .update(
            laravel::db::Values::new()
                .set(
                    "archived_at",
                    "2026-01-01T00:00:00Z".parse::<Timestamp>().expect("timestamp"),
                )
                .set("name", "Renamed".to_owned()),
        )
        .await?;
    let models = vendors.models().await?;
    Ok(ActionResponse::message(format!("{} loaded", models.len())))
}

/// Shouts after an approver agrees.
#[backroom::action(mutating, roles("admin"), approval(by("approver")))]
async fn shout_later(vendors: Targets<Vendor>) -> backroom::Result<ActionResponse> {
    let models = vendors.models().await?;
    Ok(ActionResponse::message(format!("{} loaded", models.len())))
}

/// Reads one vendor's name (through `One::model`).
#[backroom::action(read_only, roles("admin"))]
async fn name_one(vendor: One<Vendor>) -> backroom::Result<ActionResponse> {
    let model = vendor.model().await?;
    Ok(ActionResponse::message(model.name))
}

/// Where a part is.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema, laravel::Enum,
)]
#[serde(rename_all = "snake_case")]
pub enum PartStatus {
    #[schemars(title = "In stock")]
    Stocked,
    /// Waiting for the vendor.
    #[schemars(title = "On order")]
    Ordered,
    Retired,
}

#[model]
#[derive(Admin)]
pub struct Part {
    pub id: i64,
    pub name: String,
    pub sku: String,
    pub status: PartStatus,
    pub price: Decimal,
    pub stock: i64,
    pub active: bool,
    pub owner_email: String,
    pub secret: Option<String>,
    pub specs: Option<serde_json::Value>,
    pub tracking: Option<Uuid>,
    pub vendor_id: Option<i64>,
    pub vendor_code: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    #[belongs_to]
    pub vendor: BelongsTo<Option<Vendor>>,
}

#[backroom::resource]
impl ModelResource for Part {
    fn options(o: &mut Options<Self>) {
        o.search((
            Part::id,
            Part::name,
            Part::sku,
            Part::price,
            Part::tracking,
            Part::status,
            Part::vendor_id,
            Part::vendor_code,
        ));
        o.per_page([5, 10]);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Part::id);
        f.field(Part::name).sort_by((Part::name, Part::owner_email));
        f.field(Part::sku).search_mode(SearchMode::Prefix).sortable(true);
        f.field(Part::vendor_code).search_mode(SearchMode::Exact);
        f.field(Part::status).filterable(true).sortable(true);
        f.field(Part::stock).sortable(true).filterable(true);
        f.field(Part::owner_email).read_roles(["admin", "ops"]).sortable(true);
        f.field(Part::secret).redact();
        f.field(Part::active);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["ops", "pricing", "bot"], Ops::READ)
            .scope(["cheap"], Ops::LIST, field(Part::stock).lt(100_i64))
            .scope(["cheap"], Ops::EXPORT, field(Part::stock).lt(10_i64))
    }
}

/// A large table.
#[model]
#[derive(Admin)]
pub struct Hit {
    pub id: i64,
    pub path: String,
    pub status: i64,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Hit {
    fn options(o: &mut Options<Self>) {
        o.large_table();
        o.totals(Totals::UpTo(30));
        o.per_page([10, 25]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

fn app() -> Application {
    common::configure_with(
        BackroomPanel::new("m12-lists")
            .admin_roles(["admin"])
            .resource(DumbResource)
            .discover(module_path!()),
    )
    .create()
}

const API: &str = "/api/admin/v2";

async fn admin(app: &Application) -> String {
    token(app, "user:admin", ActorKind::Human, &["admin"]).await
}

async fn insert(app: &Application, table: &'static str, rows: Vec<Value>) {
    app.scope(async move || -> laravel::Result<()> {
        for row in rows {
            let mut values = laravel::db::Values::new();
            for (key, value) in row.as_object().expect("object") {
                // Typed binds, so every database takes them: `…_at` columns are
                // timestamps and `price` is a decimal.
                let at = key.ends_with("_at");
                values = match value {
                    Value::String(text) if at => {
                        values.set(key.as_str(), text.parse::<Timestamp>().expect("timestamp"))
                    }
                    Value::String(text) if key == "price" => {
                        values.set(key.as_str(), text.parse::<Decimal>().expect("decimal"))
                    }
                    Value::String(text) if key == "tracking" => {
                        values.set(key.as_str(), text.parse::<Uuid>().expect("uuid"))
                    }
                    Value::String(text) => values.set(key.as_str(), text.clone()),
                    Value::Bool(flag) => values.set(key.as_str(), *flag),
                    Value::Number(number) if number.is_i64() => values.set(key.as_str(), number.as_i64()),
                    Value::Null if at => values.set(key.as_str(), Option::<Timestamp>::None),
                    Value::Null => values.set(key.as_str(), Option::<String>::None),
                    other => values.set(key.as_str(), other.to_string()),
                };
            }
            let created: Timestamp = "2026-01-01T00:00:00Z".parse().expect("timestamp");
            values = values.set("created_at", created).set("updated_at", created);
            // Numbered like a fresh table on every database (ids keep counting on a server).
            common::insert_rows(table, vec![values]).await?;
        }
        Ok(())
    })
    .await
    .expect("rows inserted");
}

async fn vendors(app: &Application) {
    insert(
        app,
        "vendors",
        vec![
            json!({ "id": 1, "name": "Acme", "code": "ACME", "archived_at": null }),
            json!({ "id": 2, "name": "Gone", "code": "GONE", "archived_at": "2025-06-01T00:00:00Z" }),
            json!({ "id": 3, "name": "Bolt", "code": "BOLT", "archived_at": null }),
        ],
    )
    .await;
}

fn part(id: i64, name: &str, stock: i64) -> Value {
    json!({
        "id": id,
        "name": name,
        "sku": format!("A-{id}"),
        "status": if id % 2 == 0 { "stocked" } else { "ordered" },
        "price": format!("{id}.50"),
        "stock": stock,
        "active": true,
        "owner_email": format!("owner{id}@example.com"),
        "secret": "hush",
        "vendor_id": 1,
        "vendor_code": "42",
    })
}

async fn get(app: &Application, raw: &str, path: &str) -> laravel::testing::TestResponse {
    app.get(format!("{API}{path}")).token(raw).await
}

fn ids(body: &Value) -> Vec<i64> {
    body["data"]
        .as_array()
        .expect("rows")
        .iter()
        .filter_map(|row| row["id"].as_i64())
        .collect()
}

// --- Clause and opaque operands -------------------------------------------------------------

#[test]
fn opaque_conditions_never_deserialize() {
    let sql = Clause::<Part>::sql((Part::specs,), Part::specs.path("color").eq("red"))
        .into_expr()
        .expect("clause");
    let json = serde_json::to_value(&sql).expect("serializes");
    assert_eq!(json, json!({ "op": "sql", "reads": ["specs"] }));
    assert!(serde_json::from_value::<FilterExpr>(json).is_err());
    let mixed = (field(Part::stock).lt(5_i64) & Clause::sql((Part::specs,), Part::specs.path("x").eq(1)))
        .into_expr()
        .expect("clause");
    assert!(mixed.is_opaque());
    assert_eq!(mixed.columns(), ["stock", "specs"]);
}

// --- Base query ------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn the_base_query_hides_archived_rows_from_every_read(app: Application) {
    vendors(&app).await;
    insert(&app, "parts", vec![part(1, "Gear", 3)]).await;
    let admin = admin(&app).await;
    let list = get(&app, &admin, "/resources/vendors").await;
    list.assert_ok();
    assert_eq!(ids(&list.json()), [3, 1]);
    assert_eq!(list.json()["total"], 2);
    get(&app, &admin, "/resources/vendors/records/2")
        .await
        .assert_not_found();
    let count = get(&app, &admin, "/resources/vendors/count").await.json();
    assert_eq!(count, json!({ "total": 2, "exact": true }));
    let hits = get(&app, &admin, "/search?q=Gone").await.json();
    assert_eq!(hits["data"], json!([]), "{hits}");
    let options = get(&app, &admin, "/resources/parts/options?field=vendor_id")
        .await
        .json();
    let labels: Vec<&str> = options["data"]
        .as_array()
        .expect("options")
        .iter()
        .filter_map(|option| option["label"].as_str())
        .collect();
    assert!(!labels.contains(&"Gone"), "{labels:?}");
    app.patch(format!("{API}/resources/vendors/records/2"))
        .token(&admin)
        .json(json!({ "name": "Back" }))
        .await
        .assert_not_found();
    app.delete(format!("{API}/resources/vendors/records/2"))
        .token(&admin)
        .await
        .assert_not_found();
    let export = get(&app, &admin, "/resources/vendors/export?format=jsonl").await;
    export.assert_ok();
    assert_eq!(export.text().lines().count(), 2, "{}", export.text());
}

#[laravel::test(app = app)]
async fn a_write_that_leaves_the_base_query_rolls_back(app: Application) {
    vendors(&app).await;
    let admin = admin(&app).await;
    let rt = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let res = rt.resource("vendors").expect("vendors");
    assert_eq!(
        res.base_query(),
        Some(FilterExpr::IsNull {
            col: "archived_at".into(),
            is_null: true
        })
    );
    // A created row inside the clause commits; one outside it rolls back with 403.
    let created = app
        .post(format!("{API}/resources/vendors"))
        .token(&admin)
        .json(json!({ "name": "New", "code": "NEW" }))
        .await;
    created.assert_status(201);
    let outside = app
        .post(format!("{API}/resources/vendors"))
        .token(&admin)
        .json(json!({ "name": "Old", "code": "OLD", "archived_at": "2025-01-01T00:00:00Z" }))
        .await;
    outside.assert_forbidden();
    assert_eq!(
        outside.json()["error"]["message"],
        "The record would leave your permitted scope."
    );
    // An update that archives the row rolls back too: the row is unchanged and still visible.
    let moved = app
        .patch(format!("{API}/resources/vendors/records/1"))
        .token(&admin)
        .json(json!({ "name": "Moved", "archived_at": "2025-01-01T00:00:00Z" }))
        .await;
    moved.assert_forbidden();
    let kept = app
        .get(format!("{API}/resources/vendors/records/1"))
        .token(&admin)
        .await;
    kept.assert_ok();
    assert_eq!(kept.json()["data"]["name"], "Acme");
    let names = app
        .get(format!("{API}/resources/vendors?q=Old"))
        .token(&admin)
        .await
        .json();
    assert_eq!(names["data"], json!([]), "the refused create rolled back");
}

#[laravel::test(app = app)]
async fn action_targets_are_checked_inside_the_transaction(app: Application) {
    vendors(&app).await;
    let admin = admin(&app).await;
    let run = |action: &'static str, ids: Value| {
        let app = &app;
        let admin = admin.clone();
        async move {
            app.post(format!("{API}/resources/vendors/actions/{action}"))
                .token(&admin)
                .json(json!({ "target_ids": ids }))
                .await
        }
    };
    // An archived target is outside the base clause: nothing runs.
    run("shout_vendors", json!(["1", "2"])).await.assert_not_found();
    let names = get(&app, &admin, "/resources/vendors").await.json();
    assert!(!names.to_string().contains('!'), "{names}");

    // The typed loader returns exactly the checked set.
    let done = run("shout_vendors", json!(["1", "3"])).await;
    done.assert_ok();
    assert_eq!(done.json()["message"], "2 shouted", "{}", done.text());

    // A target that leaves the clause during the run fails the load and rolls everything back.
    run("archive_then_load", json!(["1", "3"])).await.assert_not_found();
    let acme = get(&app, &admin, "/resources/vendors/records/1").await;
    acme.assert_ok();
    assert_eq!(acme.json()["data"]["name"], "Acme!", "the rename rolled back");

    // `One::model` reads the checked row.
    let one = run("name_one", json!(["3"])).await;
    one.assert_ok();
    assert_eq!(one.json()["message"], "Bolt!");
}

#[laravel::test(app = app)]
async fn approved_actions_load_the_checked_targets(app: Application) {
    vendors(&app).await;
    let admin = admin(&app).await;
    let requested = app
        .post(format!("{API}/resources/vendors/actions/shout_later"))
        .token(&admin)
        .json(json!({ "target_ids": ["1", "3"] }))
        .await;
    requested.assert_status(202);
    let id = requested.json()["approval_id"]
        .as_str()
        .expect("approval id")
        .to_owned();
    let approver = token(&app, "user:approver", ActorKind::Human, &["approver"]).await;
    let approved = app
        .post(format!("{API}/approvals/{id}/approve"))
        .token(&approver)
        .json(json!({}))
        .await;
    approved.assert_ok();
    assert_eq!(approved.json()["data"]["status"], "executed", "{}", approved.text());
    // The approve reply carries no free-form result; the requester's view does.
    let shown = app.get(format!("{API}/approvals/{id}")).token(&admin).await;
    assert_eq!(
        shown.json()["data"]["result"]["message"],
        "2 loaded",
        "{}",
        shown.text()
    );
}

#[laravel::test(app = app)]
async fn targets_built_outside_a_run_refuse_to_load(app: Application) {
    vendors(&app).await;
    let outcome = app
        .scope(async || Targets::<Vendor>::parse(vec!["1".into()])?.models().await)
        .await;
    assert!(matches!(outcome, Err(BackroomError::Forbidden(_))), "{outcome:?}");
    let one = app
        .scope(async || One::<Vendor>::parse(vec!["1".into()])?.model().await)
        .await;
    assert!(matches!(one, Err(BackroomError::Forbidden(_))), "{one:?}");
}

// --- Sort gate -------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn sorts_that_read_unreadable_columns_are_refused(app: Application) {
    insert(&app, "parts", vec![part(1, "Gear", 3), part(2, "Axle", 5)]).await;
    for (kind, id) in [(ActorKind::Agent, "agent:bot"), (ActorKind::Service, "service:bot")] {
        let bot = token(&app, id, kind, &["bot"]).await;
        let refused = get(&app, &bot, "/resources/parts?sort=name").await;
        refused.assert_forbidden();
        assert_eq!(refused.json()["error"]["message"], "You can't sort by `name`.");
        get(&app, &bot, "/resources/parts?sort=-stock").await.assert_ok();
        let schema = get(&app, &bot, "/schema").await.json();
        let parts = schema["resources"]
            .as_array()
            .expect("resources")
            .iter()
            .find(|res| res["slug"] == "parts")
            .expect("parts")
            .clone();
        let name = parts["fields"]
            .as_array()
            .expect("fields")
            .iter()
            .find(|field| field["x-admin"]["name"] == "name")
            .expect("name")
            .clone();
        assert!(name["x-admin"].get("sortable").is_none(), "{name}");
        let tools = common::mcp_tools(&app, &bot).await;
        let list = tools
            .iter()
            .find(|tool| tool["name"] == "parts_list")
            .expect("parts_list");
        let sorts = list["inputSchema"]["properties"]["sort"]["enum"].clone();
        assert!(!sorts.as_array().expect("sorts").contains(&json!("name")), "{sorts}");
        assert!(sorts.as_array().expect("sorts").contains(&json!("-stock")), "{sorts}");
    }
    let admin = admin(&app).await;
    let sorted = get(&app, &admin, "/resources/parts?sort=name").await;
    sorted.assert_ok();
    assert_eq!(ids(&sorted.json()), [2, 1]);
}

#[laravel::test(app = app)]
async fn tied_sorts_page_by_the_key(app: Application) {
    let rows = (1..=12).map(|id| part(id, "Same", 7)).collect();
    insert(&app, "parts", rows).await;
    let admin = admin(&app).await;
    let mut seen = Vec::new();
    for page in 1..=3 {
        let body = get(
            &app,
            &admin,
            &format!("/resources/parts?sort=stock&per_page=5&page={page}"),
        )
        .await
        .json();
        seen.extend(ids(&body));
    }
    assert_eq!(
        seen,
        (1..=12).collect::<Vec<_>>(),
        "ascending key under a tied ascending sort"
    );
}

// --- Search ----------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn search_binds_each_kind_as_its_type(app: Application) {
    vendors(&app).await;
    let mut rows = vec![part(12, "Gear", 1), part(112, "Axle", 2), part(3, "Rotor", 3)];
    rows[2]["tracking"] = json!("67e55044-10b1-426f-9247-bb680e5fe0c8");
    insert(&app, "parts", rows).await;
    let admin = admin(&app).await;
    let found = |q: &'static str| {
        let app = &app;
        let admin = admin.clone();
        async move { ids(&get(app, &admin, &format!("/resources/parts?q={q}")).await.json()) }
    };
    assert_eq!(found("12").await, [12], "integers are exact");
    assert_eq!(found("A-1").await, [112, 12], "sku is a prefix search");
    assert_eq!(
        found("-1").await,
        Vec::<i64>::new(),
        "a prefix never matches mid-string"
    );
    assert_eq!(found("3.50").await, [3], "decimals are exact");
    assert_eq!(found("67e55044-10b1-426f-9247-bb680e5fe0c8").await, [3]);
    assert_eq!(found("on%20order").await, [3], "enums match their labels");
    assert_eq!(found("Stocked").await, [112, 12], "and their values, ignoring case");
    assert_eq!(found("zzz").await, Vec::<i64>::new());
    assert_eq!(
        found("4").await.len(),
        0,
        "an integer foreign key compares as an integer"
    );
    assert_eq!(found("42").await.len(), 3, "a string key stays text: exact match");
    let hits = get(&app, &admin, "/search?q=12").await.json();
    assert!(
        hits["data"]
            .as_array()
            .expect("hits")
            .iter()
            .any(|hit| hit["id"] == 12 && hit["resource"] == "parts"),
        "{hits}"
    );
}

#[laravel::test(app = app)]
async fn search_matches_nothing_when_no_field_takes_the_term(app: Application) {
    insert(&app, "hits", vec![json!({ "path": "/", "status": 200 })]).await;
    let rt = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let hits = rt.resource("hits").expect("hits");
    let searchable: Vec<&str> = hits
        .fields()
        .iter()
        .filter(|field| field.searchable)
        .map(|field| field.name.as_str())
        .collect();
    assert!(searchable.is_empty(), "large tables infer no search: {searchable:?}");
    let parts = rt.resource("parts").expect("parts");
    assert!(parts.field("id").expect("id").searchable);
}

// --- Totals, counts, and paging --------------------------------------------------------------

#[laravel::test(app = app)]
async fn capped_totals_and_exact_has_more(app: Application) {
    let rows = (1..=35)
        .map(|n| json!({ "path": format!("/p/{n}"), "status": 200 }))
        .collect();
    insert(&app, "hits", rows).await;
    let admin = admin(&app).await;
    let first = get(&app, &admin, "/resources/hits").await;
    first.assert_ok();
    assert_eq!(first.header("cache-control"), Some("private, no-store"));
    let first = first.json();
    assert_eq!(first["total"], 30);
    assert_eq!(first["total_exact"], false);
    assert_eq!(first["has_more"], true);
    assert_eq!(first["has_more_exact"], true);
    let last = get(&app, &admin, "/resources/hits?page=4").await.json();
    assert_eq!(ids(&last), [5, 4, 3, 2, 1]);
    assert_eq!(last["has_more"], false);
    let full = get(&app, &admin, "/resources/hits?page=7&per_page=5").await.json();
    assert_eq!(ids(&full), [5, 4, 3, 2, 1]);
    assert_eq!(
        full["has_more"], false,
        "an exactly full last page has nothing after it"
    );
    let skipped = get(&app, &admin, "/resources/hits?count=false").await.json();
    assert_eq!(skipped["total"], Value::Null);
    assert_eq!(skipped["has_more"], true);
    let counted = get(&app, &admin, "/resources/hits/count").await;
    assert_eq!(counted.header("cache-control"), Some("private, no-store"));
    assert_eq!(counted.json(), json!({ "total": 30, "exact": false }));
    let narrowed = get(&app, &admin, "/resources/hits/count?filter[id][lt]=4").await.json();
    assert_eq!(narrowed, json!({ "total": 3, "exact": true }));
    let schema = get(&app, &admin, "/schema").await.json();
    let hits = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == "hits")
        .expect("hits")
        .clone();
    assert_eq!(hits["totals"], json!({ "mode": "up_to", "cap": 30 }));
    assert_eq!(hits["global_search"], false);
    assert_eq!(hits["default_sort"], "-id");
}

#[laravel::test(app = app)]
async fn count_and_list_follow_the_same_validated_predicate(app: Application) {
    insert(&app, "parts", (1..=8).map(|id| part(id, "Gear", id)).collect()).await;
    let cheap = token(&app, "user:cheap", ActorKind::Human, &["cheap"]).await;
    let admin = admin(&app).await;
    get(&app, &cheap, "/resources/parts/count?filter[secret][eq]=x")
        .await
        .assert_forbidden();
    let page = get(&app, &admin, "/resources/parts?filter[stock][lt]=3").await.json();
    assert_eq!(page["total"], 2);
    let counted = get(&app, &admin, "/resources/parts/count?filter[stock][lt]=3&q=Gear")
        .await
        .json();
    assert_eq!(
        counted,
        json!({ "total": 2, "exact": true }),
        "the count applies the search too"
    );
    let none = get(&app, &admin, "/resources/parts/count?filter[stock][lt]=3&q=zzz")
        .await
        .json();
    assert_eq!(none["total"], 0);
}

#[laravel::test(app = app)]
async fn mcp_lists_take_count_and_report_has_more(app: Application) {
    insert(&app, "parts", (1..=7).map(|id| part(id, "Gear", id)).collect()).await;
    let bot = token(&app, "agent:bot", ActorKind::Agent, &["bot"]).await;
    let result = common::mcp_call(&app, &bot, "parts_list", json!({ "per_page": 5, "count": false })).await;
    assert_eq!(result["has_more"], true, "{result}");
    assert_eq!(result["total"], Value::Null);
    let tools = common::mcp_tools(&app, &bot).await;
    let list = tools
        .iter()
        .find(|tool| tool["name"] == "parts_list")
        .expect("parts_list");
    let q = list["inputSchema"]["properties"]["q"]["description"]
        .as_str()
        .expect("q");
    assert!(q.contains("sku (prefix)") && q.contains("id (exact)"), "{q}");
}

// --- Store contract: unsupported predicates are refused before any query ---------------------

/// A store that pages and counts but can't filter, sort, or search, and has no peek.
struct DumbStore;

const DUMB_ROWS: u64 = 5;

impl ResourceStore for DumbStore {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default().read_only(true).paginate(true).count(true)
    }

    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        q: ListQuery,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
        Box::pin(async move {
            let start = (q.page - 1) * q.per_page;
            let data = (start..DUMB_ROWS.min(start + q.per_page))
                .map(|id| json!({ "id": id + 1, "name": format!("row {}", id + 1) }))
                .collect();
            Ok(ListPage::new(data, q.page, q.per_page, Some(DUMB_ROWS)))
        })
    }

    fn get<'a>(
        &'a self,
        _: &'a AdminContext,
        _: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        Box::pin(async { Ok(None) })
    }

    fn count<'a>(&'a self, _: &'a AdminContext, _: Option<FilterExpr>) -> BoxFuture<'a, Result<u64, BackroomError>> {
        Box::pin(async { Ok(DUMB_ROWS) })
    }
}

struct DumbResource;

impl Resource for DumbResource {
    type Store = DumbStore;

    fn slug(&self) -> &'static str {
        "dumb"
    }
    fn label(&self) -> &'static str {
        "Dumb"
    }
    fn plural_label(&self) -> &'static str {
        "Dumb"
    }
    fn per_page_options(&self) -> &'static [u64] {
        &[2, 3]
    }
    fn totals(&self) -> Totals {
        Totals::UpTo(3)
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::new("id", FieldType::Integer).sortable().filterable(),
            FieldDef::new("name", FieldType::String)
                .sortable()
                .filterable()
                .searchable(),
        ]
    }
    fn store(&self) -> &Self::Store {
        &DumbStore
    }
    fn access<'a>(&'a self, _: &'a AdminContext, _: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async { Ok(Access::Allow) })
    }
}

#[laravel::test(app = app)]
async fn stores_that_cannot_apply_a_request_refuse_it_before_any_query(app: Application) {
    let admin = admin(&app).await;
    for (path, what) in [
        ("/resources/dumb?q=row", "search"),
        ("/resources/dumb?sort=name", "sort"),
        ("/resources/dumb?filter[name]=x", "filter"),
        ("/resources/dumb/count?filter[name]=x", "filter"),
        ("/resources/dumb/export?q=row", "search"),
    ] {
        let response = get(&app, &admin, path).await;
        assert_eq!(response.status(), 403, "{path}: {}", response.text());
        assert_eq!(
            response.json()["error"]["message"],
            format!("This resource can't apply that {what}."),
            "{path}"
        );
    }
    // No peek: `has_more` is guessed from a full page, and the store's own total is clamped.
    let page = get(&app, &admin, "/resources/dumb").await.json();
    assert_eq!(ids(&page), [1, 2]);
    assert_eq!(page["total"], 3, "{page}");
    assert_eq!(page["total_exact"], false);
    assert_eq!(page["has_more"], true);
    assert_eq!(page["has_more_exact"], false);
    let count = get(&app, &admin, "/resources/dumb/count").await.json();
    assert_eq!(count, json!({ "total": 3, "exact": false }));
}

#[laravel::test(app = app)]
async fn list_requests_validate_through_the_kernel(app: Application) {
    insert(&app, "parts", vec![part(1, "Gear", 3)]).await;
    let rt = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let ctx = rt.context(Actor::agent("agent:bot").roles(["bot"]), Surface::Mcp, "t");
    let res = rt.resource("parts").expect("parts");
    let request = {
        let mut list_request = ListRequest::default();
        list_request.sort = Some("-name".into());
        list_request
    };
    assert!(matches!(
        enforce::validate_list(res.as_ref(), &ctx, request),
        Err(BackroomError::Forbidden(_))
    ));
    assert!(enforce::can_sort(res.as_ref(), &ctx.actor, "stock"));
    assert!(!enforce::can_sort(res.as_ref(), &ctx.actor, "name"));
}
