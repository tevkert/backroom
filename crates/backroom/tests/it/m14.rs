//! Widgets read through the kernel (declared reads, the scoped reader), one item universe
//! on every surface, the layout, governance tiles, side maps, the metric helpers, and boot checks.

use crate::common;

use std::cell::Cell;
use std::time::Instant;

use crate::common::token;
use backroom::prelude::*;
use backroom::{Sort, widget::Read};
use laravel::model::model;
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan, civil};
use serde_json::Value;

/// A sale's stage.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema, laravel::Enum,
)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Open,
    Won,
    Lost,
}

#[model]
#[derive(Admin)]
pub struct Sale {
    pub id: i64,
    pub tenant: String,
    pub stage: Stage,
    pub vip: Option<bool>,
    pub amount: i64,
    pub price: Decimal,
    pub hidden_stage: Option<Stage>,
    pub sold_on: civil::Date,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Sale {
    fn fields(f: &mut Fields<Self>) {
        f.field(Sale::id);
        f.field(Sale::tenant);
        f.field(Sale::stage).labels([(Stage::Won, "Closed won")]);
        f.field(Sale::vip);
        f.field(Sale::amount).currency_minor_units("EUR");
        f.field(Sale::price);
        f.human_only(Sale::hidden_stage);
        // Ties on the day sort by amount (the metric's `sort_by`): a column the `misuse` widget doesn't declare.
        f.field(Sale::sold_on).sort_by((Sale::sold_on, Sale::amount));
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .scope(["north"], Ops::READ, field(Sale::tenant).eq("north"))
            .scope(["south"], Ops::READ, field(Sale::tenant).eq("south"))
    }

    fn metrics() -> Metrics<Self> {
        metrics![
            Metric::count("Sales").on_dashboard(),
            Metric::trend("By stage", Sale::sold_on)
                .split_by(Sale::stage)
                .ranges([Range::Days(7)]),
            Metric::trend("Vip value", Sale::sold_on)
                .sum_of(Sale::price)
                .split_by(Sale::vip)
                .ranges([Range::Days(7)]),
            Metric::partition("Stage mix", Sale::stage)
                .over(Sale::sold_on)
                .ranges([Range::Days(30)]),
            Metric::partition("Top stages", Sale::stage).sum_of(Sale::amount).top(2),
            Metric::partition("Signed", Sale::stage).sum_of(Sale::price),
            Metric::trend("Compared", Sale::sold_on)
                .sum_of(Sale::amount)
                .compare_previous()
                .ranges([Range::Mtd]),
            Metric::count("Sparked")
                .over(Sale::sold_on)
                .ranges([Range::Days(7)])
                .spark(),
            Metric::avg("Goal", Sale::amount)
                .over(Sale::created_at)
                .ranges([Range::Today])
                .target(100),
            Metric::count("Count goal")
                .over(Sale::created_at)
                .ranges([Range::Today])
                .target(5),
            Metric::sum("Sum goal", Sale::amount)
                .over(Sale::created_at)
                .ranges([Range::Today])
                .target(500),
            Metric::count("Bad goal").target(5).format(Format::currency("eur")),
            Metric::sum("Total amount", Sale::amount),
            Metric::trend("Secret split", Sale::sold_on)
                .split_by(Sale::hidden_stage)
                .ranges([Range::Days(7)]),
        ]
    }
}

/// A tag, linked from table cells.
#[model]
#[derive(Admin)]
pub struct Tag {
    pub id: i64,
    pub name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Tag {
    fn options(o: &mut Options<Self>) {
        o.title(Tag::name);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Tag::id).read_roles(["admin", "north", "lister"]).human_only();
        f.field(Tag::name);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .scope(["north"], Ops::READ, field(Tag::name).ne("hidden"))
            .allow(["lister"], Ops::LIST)
            .allow(["blind"], Ops::READ)
    }
}

/// Sales in the reader's scope (the key isn't declared).
#[backroom::widget(
    roles("admin", "north", "south"),
    reads(Sale::tenant, Sale::amount, Sale::sold_on),
    size(2, 3)
)]
async fn sales_rows(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<TableData> {
    let rows = q
        .data::<Sale>(ctx)
        .rows(&["tenant", "amount"], None, Sort::desc("sold_on"), 50)
        .await?;
    Ok(TableData::new()
        .text("Tenant")
        .number("Amount", Format::currency("EUR").minor_units())
        .text("Key")
        .rows(rows.iter().map(|row| {
            cells![
                row.get(Sale::tenant),
                row.get(Sale::amount).map(Num::from),
                row.key().map(|key| key.to_string())
            ]
        })))
}

/// Declares a column agents can't read.
#[backroom::widget(roles("admin", "north"), reads(Sale::tenant, Sale::hidden_stage))]
async fn hidden_rows(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(q.data::<Sale>(ctx).count(None).await?))
}

thread_local! {
    /// How `misuse` misuses the reader. Each test runs on its own current-thread runtime.
    static MODE: Cell<u8> = const { Cell::new(0) };
}

/// Misuses the scoped reader as `MODE` says.
#[backroom::widget(roles("admin"), reads(Sale::tenant, Sale::sold_on), ranges(Days(7), Days(30)))]
async fn misuse(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ValueCard> {
    let sales = q.data::<Sale>(ctx);
    let by = |field: &str| Sort::asc(field);
    let today = laravel::now().date();
    match MODE.get() {
        1 => {
            sales.count(Some(field(Sale::amount).gt(0_i64))).await?;
        }
        2 => {
            sales.rows(&["tenant"], None, by("amount"), 5).await?;
        }
        3 => {
            sales.rows(&["amount"], None, by("tenant"), 5).await?;
        }
        4 => {
            sales.rows(&["tenant"], None, by("tenant"), 0).await?;
        }
        5 => {
            sales.rows(&["tenant"], None, by("tenant"), 51).await?;
        }
        6 => {
            // Over the 730-day cap.
            let start = today.checked_sub(800.days()).expect("date");
            sales
                .count_buckets(Sale::sold_on, Bucketing::Daily, (start, today), None)
                .await?;
        }
        7 => {
            q.data::<Tag>(ctx).count(None).await?;
        }
        8 => {
            // An opaque clause, even over a declared column: refused in every metric path.
            sales
                .count(Some(Clause::sql((Sale::tenant,), Sale::tenant.eq("north".to_owned()))))
                .await?;
        }
        9 => {
            // `sold_on` is declared, but it sorts by `amount` too, which isn't.
            sales.rows(&["tenant"], None, by("sold_on"), 5).await?;
        }
        _ => {}
    }
    Ok(ValueCard::count(sales.count(None).await?))
}

thread_local! {
    static SLOW: Cell<bool> = const { Cell::new(false) };
}

/// Slow when `SLOW` is set.
#[backroom::widget(roles("admin"))]
async fn slow_one(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    if SLOW.get() {
        laravel::task::sleep(300.milliseconds()).await;
    }
    Ok(ValueCard::count(1))
}

/// Slow when `SLOW` is set, too.
#[backroom::widget(roles("admin"))]
async fn slow_two(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    if SLOW.get() {
        laravel::task::sleep(300.milliseconds()).await;
    }
    Ok(ValueCard::count(2))
}

/// Every tag as a record cell, and two actors.
#[backroom::widget(roles("admin", "north", "lister", "blind"))]
async fn tag_links(_: &AdminContext, _: WidgetQuery) -> backroom::Result<TableData> {
    let tags = Tag::query().get().await?;
    // The newest person (ids keep counting between tests on a server).
    let person = laravel::db::table("users").max::<i64>("id").await?.unwrap_or(1);
    let person = format!("user:{person}");
    Ok(TableData::new()
        .record("Tag", "tags")
        .actor("Who")
        .rows(tags.iter().enumerate().map(|(index, tag)| {
            let who = if index == 0 {
                ActorRef::new(ActorKind::Agent, "agent:robot")
            } else {
                ActorRef::new(ActorKind::Human, person.as_str())
            };
            cells![tag.id, who]
        })))
}

/// A table that declares its size, which happens to be a table's default.
#[backroom::widget(roles("admin"), size(2, 3))]
async fn declared_table(_: &AdminContext, _: WidgetQuery) -> backroom::Result<TableData> {
    Ok(TableData::new())
}

/// A table at its default size.
#[backroom::widget(roles("admin"))]
async fn default_table(_: &AdminContext, _: WidgetQuery) -> backroom::Result<TableData> {
    Ok(TableData::new())
}

/// Returns data that doesn't fit its shape.
#[backroom::widget(roles("admin"))]
async fn broken(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ChartData> {
    Ok(ChartData::line().categories(["a", "b"]).series("A", [Num::Int(1)]))
}

fn panel() -> BackroomPanel {
    BackroomPanel::new("m14")
        .admin_roles(["admin"])
        .roles_from(common::User::role)
        .names_from(common::User::name)
        .discover(module_path!())
        .dashboard(|d| {
            d.governance()
                .widget(sales_rows)
                .metric::<Sale>("sales")
                .widget(slow_one)
                .widget(slow_two)
                .widget(misuse)
                .widget(tag_links)
                .widget(hidden_rows)
                .widget(broken)
                .widget(plain_filtered)
                .widget(plain_rows)
                .widget(plain_links)
                .widget(flaky_links)
                .widget(flaky_empty)
                .widget(tags_a)
                .widget(tags_b)
                .widget(tags_c)
                .rest()
        })
        .resource(Odd {
            store: OddStore { filters: false },
            slug: "plain",
        })
        .resource(Odd {
            store: OddStore { filters: true },
            slug: "flaky",
        })
        .resource(Summed {
            store: SumOnly {
                sum: Some(42),
                rows: None,
            },
            slug: "summed",
        })
        .resource(Summed {
            store: SumOnly { sum: None, rows: None },
            slug: "unsummed",
        })
        // A store that aggregates with its row count but can't count.
        .resource(Summed {
            store: SumOnly {
                sum: Some(0),
                rows: Some(1),
            },
            slug: "zeroed",
        })
        .resource(Summed {
            store: SumOnly {
                sum: Some(0),
                rows: Some(0),
            },
            slug: "emptied",
        })
}

/// A store over `Thing` that either can't filter (`plain`) or fails every list (`flaky`).
struct OddStore {
    filters: bool,
}

impl ResourceStore for OddStore {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default().read_only(true).count(true).paginate(true)
    }
    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        _: ListQuery,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, backroom::Result<ListPage<Value>>> {
        Box::pin(async { Err(BackroomError::Busy) })
    }
    fn get<'a>(
        &'a self,
        _: &'a AdminContext,
        _: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, backroom::Result<Option<Value>>> {
        Box::pin(async { Ok(None) })
    }
    fn count<'a>(&'a self, _: &'a AdminContext, _: Option<FilterExpr>) -> BoxFuture<'a, backroom::Result<u64>> {
        Box::pin(async { Ok(7) })
    }
    fn supports_filter_expr(&self) -> bool {
        self.filters
    }
    fn model_type(&self) -> Option<std::any::TypeId> {
        (!self.filters).then(std::any::TypeId::of::<Thing>)
    }
}

struct Odd {
    store: OddStore,
    slug: &'static str,
}

impl Resource for Odd {
    type Store = OddStore;

    fn slug(&self) -> &'static str {
        self.slug
    }
    fn label(&self) -> &'static str {
        "Odd"
    }
    fn plural_label(&self) -> &'static str {
        "Odds"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::new("id", FieldType::Integer),
            FieldDef::new("name", FieldType::String),
        ]
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn access<'a>(&'a self, _: &'a AdminContext, _: Op) -> BoxFuture<'a, backroom::Result<Access>> {
        Box::pin(async { Ok(Access::Allow) })
    }
}

/// Filters a store that can't filter: refused, never every row.
#[backroom::widget(roles("admin"), reads(col("name")))]
async fn plain_filtered(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(
        q.data::<Thing>(ctx).count(Some(field(col("name")).eq(1_i64))).await?,
    ))
}

/// Tags `skip..skip + 50` as record cells.
async fn tag_page(skip: usize) -> backroom::Result<TableData> {
    let tags = Tag::query().get().await?;
    Ok(TableData::new()
        .record("Tag", "tags")
        .rows(tags.iter().skip(skip).take(50).map(|tag| cells![tag.id])))
}

/// The first 50 tags.
#[backroom::widget(roles("admin"))]
async fn tags_a(_: &AdminContext, _: WidgetQuery) -> backroom::Result<TableData> {
    tag_page(0).await
}

/// The next 50.
#[backroom::widget(roles("admin"))]
async fn tags_b(_: &AdminContext, _: WidgetQuery) -> backroom::Result<TableData> {
    tag_page(50).await
}

/// The rest.
#[backroom::widget(roles("admin"))]
async fn tags_c(_: &AdminContext, _: WidgetQuery) -> backroom::Result<TableData> {
    tag_page(100).await
}

/// Sorts rows of a store that can't sort: refused, never silently unsorted.
#[backroom::widget(roles("admin"), reads(col("name")))]
async fn plain_rows(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<TableData> {
    let rows = q.data::<Thing>(ctx).rows(&["name"], None, Sort::asc("name"), 5).await?;
    Ok(TableData::new().text("Name").rows(rows.iter().map(|_| cells!["x"])))
}

/// Record cells of a store that can't filter by key.
#[backroom::widget(roles("admin"))]
async fn plain_links(_: &AdminContext, _: WidgetQuery) -> backroom::Result<TableData> {
    Ok(TableData::new().record("Plain", "plain").rows([cells![1]]))
}

/// A `flaky` record column with no keys in it.
#[backroom::widget(roles("admin"))]
async fn flaky_empty(_: &AdminContext, _: WidgetQuery) -> backroom::Result<TableData> {
    Ok(TableData::new()
        .record("Flaky", "flaky")
        .text("Note")
        .rows([cells![Value::Null, "nothing linked"]]))
}

/// Record cells of a store whose lists fail.
#[backroom::widget(roles("admin"))]
async fn flaky_links(_: &AdminContext, _: WidgetQuery) -> backroom::Result<TableData> {
    Ok(TableData::new().record("Flaky", "flaky").rows([cells![2]]))
}

fn app() -> Application {
    common::configure_with(panel()).create()
}

const API: &str = "/api/admin/v2";
const WEB: &str = "/admin/api/v2";

async fn admin(app: &Application) -> String {
    token(app, "user:9001", ActorKind::Human, &["admin"]).await
}

async fn sale(app: &Application, admin: &str, tenant: &str, stage: &str, amount: i64, sold_on: &str, extra: Value) {
    let mut body = json!({ "tenant": tenant, "stage": stage, "amount": amount, "price": "1.10", "sold_on": sold_on });
    for (key, value) in extra.as_object().expect("extra") {
        body[key.as_str()] = value.clone();
    }
    app.post(format!("{API}/resources/sales"))
        .token(admin)
        .json(body)
        .await
        .assert_status(201);
}

/// Whether `value` conforms to `schema` (the JSON Schema subset `schemars` emits: `$ref` into
/// `$defs`, `type` (or a list of types), `properties` / `required` / `additionalProperties`,
/// `items` and `prefixItems`, `enum`, `const`, `oneOf`, `anyOf`, `allOf`, and `pattern`).
fn conforms(root: &Value, schema: &Value, value: &Value, at: &str) -> Result<(), String> {
    let fail = |why: String| Err(format!("{at}: {why}"));
    if schema == &json!(true) || schema.as_object().is_some_and(serde_json::Map::is_empty) {
        return Ok(());
    }
    if let Some(reference) = schema["$ref"].as_str() {
        let name = reference.rsplit('/').next().unwrap_or_default();
        let target = root["$defs"].get(name).or_else(|| root["definitions"].get(name));
        return match target {
            Some(target) => conforms(root, target, value, at),
            None => fail(format!("unresolved {reference}")),
        };
    }
    if let Some(types) = schema.get("type") {
        let types: Vec<&str> = match types {
            Value::String(one) => vec![one.as_str()],
            Value::Array(many) => many.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        let fits = |kind: &str| match kind {
            "null" => value.is_null(),
            "boolean" => value.is_boolean(),
            "integer" => value.is_i64() || value.is_u64(),
            "number" => value.is_number(),
            "string" => value.is_string(),
            "array" => value.is_array(),
            "object" => value.is_object(),
            _ => false,
        };
        if !types.iter().any(|kind| fits(kind)) {
            return fail(format!("{value} isn't {types:?}"));
        }
    }
    if let Some(options) = schema["enum"].as_array()
        && !options.contains(value)
    {
        return fail(format!("{value} isn't one of {options:?}"));
    }
    if let Some(constant) = schema.get("const")
        && constant != value
    {
        return fail(format!("{value} isn't {constant}"));
    }
    if let (Some(pattern), Some(text)) = (schema["pattern"].as_str(), value.as_str())
        && pattern == "^-?[0-9]+(\\.[0-9]+)?$"
        && !text
            .trim_start_matches('-')
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return fail(format!("{text} doesn't match {pattern}"));
    }
    if let Some(all) = schema["allOf"].as_array() {
        for part in all {
            conforms(root, part, value, at)?;
        }
    }
    if let Some(any) = schema["anyOf"].as_array()
        && !any.iter().any(|part| conforms(root, part, value, at).is_ok())
    {
        return fail(format!("{value} matches no anyOf branch"));
    }
    if let Some(one) = schema["oneOf"].as_array() {
        let matches = one
            .iter()
            .filter(|part| conforms(root, part, value, at).is_ok())
            .count();
        if matches != 1 {
            return fail(format!("{value} matches {matches} oneOf branches"));
        }
    }
    if let Some(object) = value.as_object() {
        for key in schema["required"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if !object.contains_key(key) {
                return fail(format!("missing `{key}`"));
            }
        }
        let properties = schema["properties"].as_object();
        for (key, field) in object {
            match properties.and_then(|properties| properties.get(key)) {
                Some(property) => conforms(root, property, field, &format!("{at}.{key}"))?,
                None if schema["additionalProperties"] == json!(false) => {
                    return fail(format!("`{key}` isn't allowed"));
                }
                None => {}
            }
        }
    }
    if let Some(array) = value.as_array() {
        let prefix = schema["prefixItems"].as_array();
        for (index, element) in array.iter().enumerate() {
            let element_schema = prefix.and_then(|prefix| prefix.get(index)).or_else(|| {
                schema
                    .get("items")
                    .filter(|items| items.is_object() || items.is_boolean())
            });
            if let Some(element_schema) = element_schema {
                conforms(root, element_schema, element, &format!("{at}[{index}]"))?;
            }
        }
    }
    Ok(())
}

fn ids(items: &Value) -> Vec<String> {
    items
        .as_array()
        .expect("items")
        .iter()
        .filter_map(|item| item["id"].as_str().map(str::to_owned))
        .collect()
}

fn find<'a>(items: &'a Value, id: &str) -> &'a Value {
    items
        .as_array()
        .and_then(|items| items.iter().find(|item| item["id"] == id))
        .unwrap_or(&Value::Null)
}

fn tenants(item: &Value) -> Vec<String> {
    item["data"]["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .filter_map(|row| row[0].as_str().map(str::to_owned))
        .collect()
}

#[laravel::test(app = app)]
async fn widget_reads_follow_each_actors_scope_on_every_surface(app: Application) {
    let admin = admin(&app).await;
    app.travel_to("2026-03-31T12:00:00Z".parse::<Timestamp>().expect("time"));
    sale(&app, &admin, "north", "open", 100, "2026-03-30", json!({})).await;
    sale(&app, &admin, "north", "won", 200, "2026-03-31", json!({})).await;
    sale(&app, &admin, "south", "lost", 300, "2026-03-29", json!({})).await;

    // Two people in disjoint scopes, over the Bearer mount, the session mount, and MCP.
    let north = token(&app, "user:9011", ActorKind::Human, &["north"]).await;
    let south = token(&app, "user:9012", ActorKind::Human, &["south"]).await;
    let bearer = app.get(format!("{API}/widgets/sales-rows")).token(&north).await;
    bearer.assert_ok();
    assert_eq!(tenants(&bearer.json()["data"]), ["north", "north"]);
    let bearer = app.get(format!("{API}/widgets/sales-rows")).token(&south).await.json();
    assert_eq!(tenants(&bearer["data"]), ["south"]);
    // Both actors on the session mount and over MCP too.
    for (email, role, raw, expected) in [
        ("north@example.com", "north", &north, &["north", "north"][..]),
        ("south@example.com", "south", &south, &["south"][..]),
    ] {
        let person = common::user(&app, email, role).await;
        let session = app
            .get(format!("{WEB}/widgets?ids=sales-rows"))
            .acting_as(&person)
            .header("accept", "application/json")
            .await;
        session.assert_ok();
        assert_eq!(tenants(&session.json()["data"][0]), expected, "{role} on the session");
        let theirs = common::agent_of(&app, raw).await;
        let mcp = common::mcp_call(&app, &theirs, "widgets", json!({ "ids": ["sales-rows"] })).await;
        assert_eq!(tenants(&mcp["items"][0]), expected, "{role} over MCP: {mcp}");
    }

    // The key isn't declared, so no row carries it.
    let rows = bearer["data"]["data"]["rows"].as_array().expect("rows").clone();
    assert!(rows.iter().all(|row| row[2].is_null()), "{rows:?}");

    // An agent in the north scope reads the same rows; it can't read `hidden_stage`, so it never
    // sees `hidden_rows` (a person in the north scope does).
    let robot = token(&app, "agent:n", ActorKind::Agent, &["north"]).await;
    let seen = app.get(format!("{API}/widgets")).token(&robot).await.json();
    assert_eq!(ids(&seen["data"]), ["sales-rows", "metric:sales:sales"], "{seen}");
    assert_eq!(tenants(&seen["data"][0]), ["north", "north"]);
    app.get(format!("{API}/widgets/hidden-rows"))
        .token(&robot)
        .await
        .assert_not_found();
    let hidden = app.get(format!("{API}/widgets/hidden-rows")).token(&north).await;
    hidden.assert_ok();
    assert_eq!(hidden.json()["data"]["data"]["value"], 2, "the north scope counts 2");
}

#[laravel::test(app = app)]
async fn the_scoped_reader_refuses_undeclared_columns_and_bad_bounds(app: Application) {
    let admin = admin(&app).await;
    MODE.set(0);
    let fine = app.get(format!("{API}/widgets/misuse")).token(&admin).await;
    fine.assert_ok();
    // Modes 4 and 5 (a `rows` limit of 0 or over the cap) are the caller's `Invalid`, below.
    for mode in [1, 2, 3, 6, 7, 8, 9] {
        MODE.set(mode);
        let refused = app.get(format!("{API}/widgets/misuse")).token(&admin).await;
        refused.assert_status(500);
        let envelope = refused.json()["data"].clone();
        assert_eq!(envelope["id"], "misuse", "mode {mode}: the item's own envelope");
        assert!(envelope["error"]["trace_id"].is_string(), "mode {mode}");
        let listed = app.get(format!("{API}/widgets?ids=misuse")).token(&admin).await;
        listed.assert_ok();
        assert_eq!(
            listed.json()["data"][0]["error"]["code"],
            "internal_error",
            "mode {mode}: an item error in a list"
        );
    }
    for mode in [4, 5] {
        MODE.set(mode);
        let refused = app.get(format!("{API}/widgets/misuse")).token(&admin).await;
        refused.assert_status(422);
        let listed = app.get(format!("{API}/widgets?ids=misuse")).token(&admin).await;
        listed.assert_ok();
        let error = &listed.json()["data"][0]["error"];
        assert!(
            error.is_object() && error["code"] != "internal_error",
            "mode {mode}: {error}"
        );
    }
    MODE.set(0);
    // Data that doesn't fit its shape is an item error too, never shown.
    let invalid = app.get(format!("{API}/widgets?ids=broken")).token(&admin).await.json();
    assert!(invalid["data"][0].get("data").is_none() && invalid["data"][0]["error"].is_object());
}

#[laravel::test(app = app)]
async fn items_resolve_in_layout_order_without_waiting_for_each_other(app: Application) {
    let admin = admin(&app).await;
    let listed = app.get(format!("{API}/widgets")).token(&admin).await.json();
    let expected = [
        "sales-rows",
        "metric:sales:sales",
        "slow-one",
        "slow-two",
        "misuse",
        "tag-links",
        "hidden-rows",
        "broken",
    ];
    assert_eq!(ids(&listed["data"])[..expected.len()], expected);
    SLOW.set(true);
    let started = Instant::now();
    app.get(format!("{API}/widgets?ids=slow-one,slow-two"))
        .token(&admin)
        .await
        .assert_ok();
    SLOW.set(false);
    assert!(
        started.elapsed().as_millis() < 550,
        "two 300 ms widgets resolve concurrently: {:?}",
        started.elapsed()
    );
}

#[laravel::test(app = app)]
async fn one_item_universe_with_the_endpoint_contract(app: Application) {
    let admin = admin(&app).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    // A dashboard metric by its item id answers like the list's entry for it.
    let mut one = app
        .get(format!("{API}/widgets/metric%3Asales%3Asales"))
        .token(&admin)
        .await
        .json()["data"]
        .clone();
    let listed = app.get(format!("{API}/widgets")).token(&admin).await.json();
    let mut entry = find(&listed["data"], "metric:sales:sales").clone();
    for item in [&mut one, &mut entry] {
        item.as_object_mut().expect("item").remove("computed_at");
    }
    assert_eq!(one, entry);
    // A metric that isn't on the dashboard isn't an item.
    app.get(format!("{API}/widgets/metric:sales:stage_mix"))
        .token(&admin)
        .await
        .assert_not_found();
    // `GET /widgets/{id}`: 404 unknown or hidden (before the range), 422 for the range.
    let north = token(&app, "user:9011", ActorKind::Human, &["north"]).await;
    let north_agent = common::agent_of(&app, &north).await;
    for (url, token, status) in [
        ("/widgets/nope", &admin, 404),
        ("/widgets/misuse?range=bogus", &north, 404),
        ("/widgets/misuse?range=bogus", &admin, 422),
        ("/widgets/slow-one?range=7d", &admin, 422),
        ("/widgets/misuse?range=90d", &admin, 422),
        ("/widgets/misuse?range=30d", &admin, 200),
    ] {
        app.get(format!("{API}{url}")).token(token).await.assert_status(status);
    }
    // `GET /widgets?ids=`.
    for (query, status) in [
        ("ids=", 422),
        ("ids=nope,misuse", 404),
        ("ids=misuse&range=bogus", 422),
        ("ids=slow-one&range=7d", 422),
        ("ids=misuse,slow-one&range=30d", 200),
    ] {
        let response = app.get(format!("{API}/widgets?{query}")).token(&admin).await;
        assert_eq!(response.status(), status, "{query}: {}", response.text());
    }
    let twice = app
        .get(format!("{API}/widgets?ids=slow-one,misuse,slow-one&range=30d"))
        .token(&admin)
        .await
        .json();
    assert_eq!(
        ids(&twice["data"]),
        ["slow-one", "misuse"],
        "duplicates dropped, layout order"
    );
    assert_eq!(find(&twice["data"], "misuse")["range"], "30d");
    assert_eq!(
        find(&twice["data"], "slow-one")["range"],
        Value::Null,
        "the others keep their default"
    );
    // `GET /metrics/{slug}`: 404 for a resource the actor can't list, then 422.
    let nobody = token(&app, "user:9013", ActorKind::Human, &["nobody"]).await;
    app.get(format!("{API}/metrics/sales"))
        .token(&nobody)
        .await
        .assert_not_found();
    app.get(format!("{API}/metrics/sales?range=bogus"))
        .token(&admin)
        .await
        .assert_status(422);
    app.get(format!("{API}/metrics/sales/nope?range=bogus"))
        .token(&admin)
        .await
        .assert_not_found();

    // MCP: `widgets` and `metrics` publish `ItemsOutput` (without `actors`) as their output schema.
    let tools = common::mcp_tools(&app, &admin_agent).await;
    for name in ["widgets", "metrics"] {
        let tool = tools.iter().find(|tool| tool["name"] == name).expect(name);
        let schema = tool["outputSchema"].to_string();
        assert!(
            schema.contains("\"items\"") && !schema.contains("\"actors\""),
            "{name}: {schema}"
        );
    }
    let one = common::mcp_call(
        &app,
        &admin_agent,
        "metrics",
        json!({ "resource": "sales", "name": "sales" }),
    )
    .await;
    let all = common::mcp_call(&app, &admin_agent, "metrics", json!({ "resource": "sales" })).await;
    assert_eq!(one["items"].as_array().map(Vec::len), Some(1), "{one}");
    assert!(all["items"].as_array().is_some_and(|items| items.len() > 1), "{all}");
    // Listed (`sales` has metrics), a resource without one answers no items, not a refusal.
    let none = common::mcp_call(&app, &admin_agent, "metrics", json!({ "resource": "tags" })).await;
    assert_eq!(none, json!({ "items": [] }), "{none}");
    // Every response validates against the tool's own published output schema: both `metrics`
    // forms (all of `sales`' cards: values, charts, partitions, progress, an error item) and
    // `widgets` (tables, values, errors).
    let schema_of = |name: &str| tools.iter().find(|tool| tool["name"] == name).expect(name)["outputSchema"].clone();
    let widgets = common::mcp_call(&app, &admin_agent, "widgets", json!({})).await;
    for (tool, response) in [("metrics", &one), ("metrics", &all), ("widgets", &widgets)] {
        let schema = schema_of(tool);
        if let Err(problem) = conforms(&schema, &schema, response, "$") {
            panic!("{tool}: {problem}\n{response}");
        }
    }
    // The checker itself refuses a response that breaks the schema.
    let mut mangled = one.clone();
    mangled["items"][0]["kind"] = json!("gadget");
    assert!(conforms(&schema_of("metrics"), &schema_of("metrics"), &mangled, "$").is_err());
    // Nothing visible: no `widgets` tool; a role removed mid-session: `not_found`.
    let nothing = token(&app, "user:9014", ActorKind::Human, &["nobody"]).await;
    let nothing_agent = common::agent_of(&app, &nothing).await;
    let names: Vec<Value> = common::mcp_tools(&app, &nothing_agent)
        .await
        .into_iter()
        .map(|tool| tool["name"].clone())
        .collect();
    assert!(!names.contains(&json!("widgets")), "{names:?}");
    let call = common::mcp_call(&app, &north_agent, "widgets", json!({ "ids": ["sales-rows"] })).await;
    assert_eq!(call["items"][0]["id"], "sales-rows", "{call}");
    app.scope(async || {
        laravel::db::default_connection()?
            .query("UPDATE backroom_tokens SET roles = '[\"nobody\"]' WHERE actor_id = 'agent:user:9011/mcp'")
            .update()
            .await
    })
    .await
    .expect("roles changed");
    let call = common::mcp_call(&app, &north_agent, "widgets", json!({ "ids": ["sales-rows"] })).await;
    assert_eq!(call["error"]["code"], "not_found", "{call}");
}

#[laravel::test(app = app)]
async fn stores_that_cant_filter_or_fail_stay_inside_their_own_item(app: Application) {
    let admin = admin(&app).await;
    // A widget filter on a store that would ignore it fails closed, never counting every row.
    let filtered = app.get(format!("{API}/widgets/plain-filtered")).token(&admin).await;
    filtered.assert_status(405);
    assert_eq!(filtered.json()["data"]["error"]["code"], "unsupported");
    let sorted = app.get(format!("{API}/widgets/plain-rows")).token(&admin).await;
    sorted.assert_status(405);
    assert_eq!(
        sorted.json()["data"]["error"]["code"],
        "unsupported",
        "a store that can't sort"
    );
    // Record cells of a store that can't filter by key: every key masked (it fails closed).
    let plain = app.get(format!("{API}/widgets/plain-links")).token(&admin).await;
    plain.assert_ok();
    let plain = plain.json()["data"].clone();
    assert_eq!(plain["data"]["rows"], json!([[null]]));
    assert!(plain.get("records").is_none(), "{plain}");
    // A title lookup that fails fails only its own item.
    let listed = app
        .get(format!(
            "{API}/widgets?ids=flaky-links,flaky-empty,plain-links,slow-one"
        ))
        .token(&admin)
        .await;
    listed.assert_ok();
    let listed = listed.json()["data"].clone();
    assert_eq!(find(&listed, "flaky-links")["error"]["code"], "busy", "{listed}");
    assert!(find(&listed, "plain-links")["data"].is_object());
    assert!(
        find(&listed, "flaky-empty")["data"].is_object(),
        "an item with no key in the failed column keeps its data: {listed}"
    );
    assert!(find(&listed, "slow-one")["data"].is_object());
    // One item's failure is the same envelope on its own route, with the error's status.
    let one = app.get(format!("{API}/widgets/flaky-links")).token(&admin).await;
    one.assert_status(503);
    let mut one = one.json()["data"].clone();
    let mut entry = find(&listed, "flaky-links").clone();
    assert!(one["error"]["trace_id"].is_string(), "{one}");
    for item in [&mut one, &mut entry] {
        let item = item.as_object_mut().expect("item");
        item.remove("computed_at");
        item["error"].as_object_mut().expect("error").remove("trace_id");
    }
    assert_eq!(one, entry);
    let failing = app.get(format!("{API}/widgets/broken")).token(&admin).await;
    failing.assert_status(500);
    assert_eq!(failing.json()["data"]["title"], "Broken", "{}", failing.text());
}

#[laravel::test(app = app)]
async fn with_pending_never_turns_a_readable_record_into_a_refusal(app: Application) {
    let admin = admin(&app).await;
    let created = app
        .post(format!("{API}/resources/tags"))
        .token(&admin)
        .json(json!({ "name": "alpha" }))
        .await;
    created.assert_status(201);
    // The new tag's id (ids keep counting between tests on a server).
    let id = created.json()["data"]["id"].as_i64().expect("id");
    // An admin agent may get the tag but not read its key, so it can't filter approvals by it.
    let robot = token(&app, "agent:r", ActorKind::Agent, &["admin"]).await;
    let plain = app
        .get(format!("{API}/resources/tags/records/{id}"))
        .token(&robot)
        .await;
    plain.assert_ok();
    let with = app
        .get(format!("{API}/resources/tags/records/{id}?with=pending"))
        .token(&robot)
        .await;
    with.assert_ok();
    let with = with.json();
    assert_eq!(with["data"], plain.json()["data"], "the record itself is unchanged");
    assert!(with.get("pending").is_none(), "no hint whether requests exist: {with}");
    // People who may read the key get the (empty) list.
    let pending = app
        .get(format!("{API}/resources/tags/records/{id}?with=pending"))
        .token(&admin)
        .await
        .json();
    assert_eq!(pending["pending"]["data"], json!([]));
}

#[laravel::test(app = app)]
async fn a_sum_the_database_cant_hold_is_a_clean_item_error(app: Application) {
    let admin = admin(&app).await;
    app.travel_to("2026-03-31T12:00:00Z".parse::<Timestamp>().expect("time"));
    for _ in 0..2 {
        sale(&app, &admin, "north", "won", i64::MAX, "2026-03-31", json!({})).await;
    }
    // SQLite's own SUM overflows past i64: never a wrong number, never a panic.
    for name in ["total_amount", "compared"] {
        let sum = app
            .get(format!("{API}/metrics/sales/{name}?range="))
            .token(&admin)
            .await;
        assert_eq!(sum.status(), 422, "{name}: {}", sum.text());
        let error = sum.json()["error"].clone();
        assert!(
            error["message"]
                .as_str()
                .is_some_and(|text| text.contains("too large to show exactly")),
            "{name}: {error}"
        );
        assert!(error["trace_id"].is_string(), "{name}: {error}");
    }
    let listed = app.get(format!("{API}/metrics/sales")).token(&admin).await;
    listed.assert_ok();
    let listed = listed.json()["data"].clone();
    let item = listed
        .as_array()
        .and_then(|items| items.iter().find(|item| item["metric"] == "total_amount"))
        .expect("total_amount");
    assert_eq!(item["error"]["code"], "validation_failed", "{item}");
}

#[laravel::test(app = app)]
async fn record_titles_cover_more_keys_than_one_page(app: Application) {
    let admin = admin(&app).await;
    for index in 0..120 {
        app.post(format!("{API}/resources/tags"))
            .token(&admin)
            .json(json!({ "name": format!("tag {index}") }))
            .await
            .assert_status(201);
    }
    // Three tables of up to 50 keys share one title lookup of 120 keys.
    let items = app
        .get(format!("{API}/widgets?ids=tags-a,tags-b,tags-c"))
        .token(&admin)
        .await
        .json()["data"]
        .clone();
    let titled: usize = items
        .as_array()
        .expect("items")
        .iter()
        .map(|item| item["records"]["tags"].as_object().map_or(0, serde_json::Map::len))
        .sum();
    assert_eq!(titled, 120, "titles past the 100-row page cap: {items}");
}

#[laravel::test(app = app)]
async fn side_maps_name_actors_on_the_session_only_and_titles_follow_the_target(app: Application) {
    let admin = admin(&app).await;
    // The new tags' ids, as the side map's keys (ids keep counting between tests on a server).
    let mut ids = Vec::new();
    for name in ["alpha", "hidden"] {
        let created = app
            .post(format!("{API}/resources/tags"))
            .token(&admin)
            .json(json!({ "name": name }))
            .await;
        created.assert_status(201);
        ids.push(created.json()["data"]["id"].as_i64().expect("id").to_string());
    }
    let (alpha, hidden) = (ids[0].as_str(), ids[1].as_str());
    let item = |role: &'static str| {
        let app = &app;
        async move {
            // `roles_from` people have numeric ids.
            let id = match role {
                "admin" => 9101,
                "north" => 9102,
                "lister" => 9103,
                _ => 9104,
            };
            let raw = token(app, &format!("user:{id}"), ActorKind::Human, &[role]).await;
            app.get(format!("{API}/widgets/tag-links")).token(&raw).await.json()["data"].clone()
        }
    };
    let full = item("admin").await;
    assert!(full.get("actors").is_none(), "no names on the Bearer mount: {full}");
    assert_eq!(
        full["records"]["tags"][alpha],
        json!({ "title": "alpha", "link": true })
    );
    assert_eq!(
        full["records"]["tags"][hidden],
        json!({ "title": "hidden", "link": true })
    );
    let north = item("north").await;
    assert_eq!(
        north["records"]["tags"][alpha],
        json!({ "title": "alpha", "link": true })
    );
    assert!(
        north["records"]["tags"].get(hidden).is_none(),
        "outside the north scope: {north}"
    );
    let lister = item("lister").await;
    assert_eq!(
        lister["records"]["tags"][alpha]["link"], false,
        "list without get: {lister}"
    );
    let blind = item("blind").await;
    assert!(blind.get("records").is_none(), "{blind}");
    assert!(
        blind["data"]["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .all(|row| row[0].is_null()),
        "a key the reader can't read is never shown: {blind}"
    );

    let person = common::user(&app, "ada@example.com", "admin").await;
    let session = app
        .get(format!("{WEB}/widgets/tag-links"))
        .acting_as(&person)
        .header("accept", "application/json")
        .await
        .json()["data"]
        .clone();
    assert_eq!(
        session["actors"]["agent"],
        json!({ "agent:robot": "robot" }),
        "{session}"
    );
    assert_eq!(
        session["actors"]["human"][format!("user:{}", person.id)],
        "Test",
        "{session}"
    );
}

fn chart<'a>(items: &'a Value, name: &str) -> &'a Value {
    items
        .as_array()
        .and_then(|items| items.iter().find(|item| item["metric"] == name))
        .map_or(&Value::Null, |item| &item["data"])
}

#[laravel::test(app = app)]
async fn metric_helpers_split_partition_compare_spark_and_target(app: Application) {
    let admin = admin(&app).await;
    app.travel_to("2026-03-31T12:00:00Z".parse::<Timestamp>().expect("time"));
    let goal = app.get(format!("{API}/metrics/sales/goal")).token(&admin).await.json();
    assert_eq!(
        (&goal["data"]["data"]["kind"], &goal["data"]["data"]["value"]),
        (&json!("progress"), &Value::Null),
        "an average over no rows has no value: {goal}"
    );
    for name in ["count_goal", "sum_goal"] {
        let goal = app
            .get(format!("{API}/metrics/sales/{name}"))
            .token(&admin)
            .await
            .json();
        assert_eq!(
            goal["data"]["data"]["value"],
            Value::Null,
            "{name}: progress over no rows has no value: {goal}"
        );
    }
    // Progress goes through the same validation as every card.
    let bad = app.get(format!("{API}/metrics/sales/bad_goal")).token(&admin).await;
    assert_eq!(bad.status(), 500, "{}", bad.text());
    sale(
        &app,
        &admin,
        "north",
        "open",
        100,
        "2026-03-30",
        json!({ "vip": true, "price": "0.10" }),
    )
    .await;
    sale(
        &app,
        &admin,
        "north",
        "won",
        200,
        "2026-03-31",
        json!({ "vip": false, "price": "0.20" }),
    )
    .await;
    sale(
        &app,
        &admin,
        "south",
        "won",
        -500,
        "2026-03-31",
        json!({ "price": "-3.00" }),
    )
    .await;
    sale(&app, &admin, "south", "lost", 50, "2026-02-28", json!({})).await;
    let all = app.get(format!("{API}/metrics/sales")).token(&admin).await.json()["data"].clone();

    let by_stage = chart(&all, "by_stage");
    assert_eq!(
        (&by_stage["chart"], &by_stage["stacked"]),
        (&json!("bar"), &json!(true))
    );
    let labels: Vec<&str> = by_stage["series"]
        .as_array()
        .expect("series")
        .iter()
        .filter_map(|series| series["label"].as_str())
        .collect();
    assert_eq!(
        labels,
        ["Open", "Closed won", "Lost"],
        "option order, with the field's labels"
    );
    assert_eq!(by_stage["total"], 3);
    let vip = chart(&all, "vip_value");
    let labels: Vec<&str> = vip["series"]
        .as_array()
        .expect("series")
        .iter()
        .filter_map(|series| series["label"].as_str())
        .collect();
    assert_eq!(labels, ["Yes", "No", "Empty"], "a nullable bool splits three ways");
    // SQLite keeps no scale; PostgreSQL and MySQL store the decimal exactly.
    let total = if common::driver() == laravel::db::Driver::Sqlite {
        "-2.7"
    } else {
        "-2.70"
    };
    assert_eq!(
        vip["total"], total,
        "decimal sums stay exact (0.10 + 0.20 - 3.00): {vip}"
    );

    let mix = chart(&all, "stage_mix");
    assert_eq!(
        (&mix["chart"], &mix["categories"]),
        (&json!("donut"), &json!(["Open", "Closed won", "Lost"]))
    );
    let top = chart(&all, "top_stages");
    assert_eq!(top["categories"], json!(["Open", "Lost", "Other"]), "{top}");
    assert_eq!(
        top["series"][0]["values"],
        json!([100, 50, -300]),
        "Other is the exact rest: {top}"
    );
    let signed = chart(&all, "signed");
    assert_eq!(
        (&signed["chart"], &signed["horizontal"]),
        (&json!("bar"), &json!(true)),
        "{signed}"
    );

    let compared = chart(&all, "compared");
    assert_eq!(compared["chart"], "line");
    assert_eq!(compared["categories"].as_array().map(Vec::len), Some(31));
    let previous = compared["compare"]["values"].as_array().expect("previous");
    assert_eq!(previous.len(), 31, "aligned with March's 31 days");
    assert_eq!(previous[27], 50, "February 28 aligns with March 28");
    assert_eq!(
        (&previous[28], &previous[30]),
        (&Value::Null, &Value::Null),
        "past February's end"
    );
    assert_eq!(compared["compare"]["value"], 50);

    let sparked = chart(&all, "sparked");
    assert_eq!(sparked["kind"], "value");
    assert_eq!(sparked["spark"]["chart"], "line");
    assert_eq!(sparked["spark"]["categories"].as_array().map(Vec::len), Some(7));

    // An agent can't read `hidden_stage`, so the split over it is hidden from it.
    let robot = token(&app, "agent:a", ActorKind::Agent, &["admin"]).await;
    let theirs = app.get(format!("{API}/metrics/sales")).token(&robot).await.json()["data"].clone();
    assert!(chart(&theirs, "secret_split").is_null());
    assert!(!chart(&theirs, "by_stage").is_null());
    assert!(!chart(&all, "secret_split").is_null());
}

#[laravel::test(app = app)]
async fn governance_tiles_match_the_summary_for_every_actor(app: Application) {
    for (id, kind, roles, read_only) in [
        ("user:9021", ActorKind::Human, &["admin"][..], false),
        ("user:9022", ActorKind::Human, &["admin"][..], true),
        ("agent:a", ActorKind::Agent, &["admin"][..], false),
        ("service:s", ActorKind::Service, &["north"][..], false),
        ("user:9011", ActorKind::Human, &["north"][..], false),
    ] {
        let raw = common::token_with(&app, id, kind, roles, read_only).await;
        let schema = app.get(format!("{API}/schema")).token(&raw).await.json();
        let mut tiles: Vec<String> = schema["dashboard"]["items"]
            .as_array()
            .expect("items")
            .iter()
            .filter(|item| item["kind"] == "governance")
            .filter_map(|item| item["tile"].as_str().map(str::to_owned))
            .collect();
        let summary = app.get(format!("{API}/governance")).token(&raw).await.json()["data"].clone();
        let mut shown: Vec<String> = ["waiting", "agent_actions", "refused", "active_tokens"]
            .into_iter()
            .filter(|key| !summary[*key].is_null())
            .map(str::to_owned)
            .collect();
        tiles.sort();
        shown.sort();
        assert_eq!(tiles, shown, "{id} read_only={read_only}");
        if kind != ActorKind::Human {
            // An agent holding `admin` gets only widgets whose reads it may make.
            let ids = ids(&schema["dashboard"]["items"]);
            assert!(!ids.contains(&"hidden-rows".to_owned()), "{ids:?}");
            assert!(ids.contains(&"sales-rows".to_owned()), "{ids:?}");
        }
    }
}

/// The resource and widgets a boot test gives the panel.
async fn boot_error(panel: BackroomPanel) -> String {
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(move |providers| {
            providers.add(panel);
        })
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

/// A hand-written widget with whatever a boot test gives it.
#[derive(Clone)]
struct Custom {
    id: &'static str,
    roles: &'static [&'static str],
    human_only: bool,
    unscoped: bool,
    reads: fn() -> Vec<Read>,
    ranges: &'static [Range],
    default: Option<Range>,
    poll: Option<std::time::Duration>,
    size: Size,
}

impl Widget for Custom {
    fn id(&self) -> &'static str {
        self.id
    }
    fn title(&self) -> &'static str {
        "Custom"
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        self.roles
    }
    fn human_only(&self) -> bool {
        self.human_only
    }
    fn unscoped(&self) -> bool {
        self.unscoped
    }
    fn reads(&self) -> Vec<Read> {
        (self.reads)()
    }
    fn shape(&self) -> Shape {
        Shape::Value
    }
    fn size(&self) -> Size {
        self.size
    }
    fn ranges(&self) -> &'static [Range] {
        self.ranges
    }
    fn default_range(&self) -> Option<Range> {
        self.default
    }
    fn poll(&self) -> Option<std::time::Duration> {
        self.poll
    }
    fn resolve<'a>(&'a self, _: &'a AdminContext, _: &'a WidgetQuery) -> BoxFuture<'a, backroom::Result<WidgetData>> {
        Box::pin(async { Ok(WidgetData::Value(ValueCard::count(0))) })
    }
}

fn custom(id: &'static str) -> Custom {
    Custom {
        id,
        roles: &["admin"],
        human_only: false,
        unscoped: false,
        reads: Vec::new,
        ranges: &[],
        default: None,
        poll: None,
        size: Size::new(1, 1),
    }
}

fn base() -> BackroomPanel {
    BackroomPanel::new("bad")
        .admin_roles(["admin"])
        .discover(module_path!())
}

/// A second resource over `Sale`, so `Sale` is ambiguous.
struct SalesArchive {
    store: ModelStore<Sale>,
}

impl Resource for SalesArchive {
    type Store = ModelStore<Sale>;

    fn slug(&self) -> &'static str {
        "sales-archive"
    }
    fn label(&self) -> &'static str {
        "Archived sale"
    }
    fn plural_label(&self) -> &'static str {
        "Archived sales"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::new("id", FieldType::Integer),
            FieldDef::new("tenant", FieldType::String),
        ]
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
}

#[laravel::test]
async fn boot_names_each_bad_widget_and_layout() {
    let tenant = || Read::group([backroom::widget::ReadColumn::of(Sale::tenant)]);
    let cases: Vec<(BackroomPanel, &str)> = vec![
        (
            base().widget(Custom {
                roles: &[],
                ..custom("w")
            }),
            "widget `w`: it has no roles",
        ),
        (base().widget(custom("metric:x")), "starts with `metric:`"),
        (base().widget(custom("a/b")), "contains `/`"),
        (
            base().widget(Custom {
                ranges: &[Range::All],
                default: Some(Range::All),
                ..custom("w")
            }),
            "can't contain `All`",
        ),
        (
            base().widget(Custom {
                ranges: &[Range::Days(7), Range::Days(7)],
                default: Some(Range::Days(7)),
                ..custom("w")
            }),
            "listed twice",
        ),
        (
            base().widget(Custom {
                ranges: &[Range::Days(7)],
                default: Some(Range::Mtd),
                ..custom("w")
            }),
            "isn't one of its ranges",
        ),
        (
            base().widget(Custom {
                poll: Some(std::time::Duration::from_secs(2)),
                ..custom("w")
            }),
            "at least 5 seconds",
        ),
        (
            base().widget(Custom {
                human_only: true,
                unscoped: true,
                ..custom("w")
            }),
            "`human_only` and `unscoped` contradict each other",
        ),
        (
            base()
                .widget(Custom {
                    reads: tenant,
                    ..custom("w")
                })
                .resource(SalesArchive {
                    store: ModelStore::read_only(vec![
                        FieldDef::new("id", FieldType::Integer),
                        FieldDef::new("tenant", FieldType::String),
                    ]),
                }),
            "a widget's reads need exactly one resource",
        ),
        (
            base().widget(Custom {
                size: Size::new(5, 1),
                ..custom("w")
            }),
            "wider than the dashboard's 4 columns",
        ),
        (
            base().widget(Custom {
                size: Size::new(1, 13),
                ..custom("w")
            }),
            "rows must be 1 to 12",
        ),
        (base().dashboard(|d| d.columns(7)), "`columns` takes 1 to 6"),
        (base().dashboard(|d| d.span(2)), "needs an item before it"),
        (base().dashboard(|d| d.metric::<Sale>("nope")), "has no metric `nope`"),
        (
            base().dashboard(|d| d.metric::<Custom>("sales")),
            "no resource is backed by `Custom`",
        ),
        (
            base()
                .resource(SalesArchive {
                    store: ModelStore::read_only(vec![
                        FieldDef::new("id", FieldType::Integer),
                        FieldDef::new("tenant", FieldType::String),
                    ]),
                })
                .dashboard(|d| d.metric::<Sale>("sales")),
            "place the metric with `d.resource_metric(",
        ),
        (
            base().dashboard(|d| d.metric::<Sale>("sales").metric::<Sale>("sales")),
            "placed twice",
        ),
        (
            base().dashboard(|d| d.governance()),
            "metric `sales` of `sales` isn't placed",
        ),
        (
            base().widget(slow_one).dashboard(|d| d.widget(slow_one).rest()),
            "is already registered",
        ),
        (
            base().dashboard(|d| d.metric::<Sale>("sales").span(9).rest()),
            "span 9 is wider",
        ),
        (
            base().dashboard(|d| d.columns(1).widget(declared_table).rest()),
            "widget `declared-table`: span 2 is wider than the dashboard's 1 columns",
        ),
    ];
    // A default size clamps silently, even to one column.
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(base().dashboard(|d| d.columns(1).widget(default_table).rest()));
        })
        .create()
        .boot()
        .await
        .expect("a default size never fails a boot");
    for (panel, expected) in cases {
        let error = boot_error(panel).await;
        assert!(error.contains(expected), "{expected}: {error}");
    }
}

/// A store that can count, aggregate and filter, with no rows.
struct Capable;

impl ResourceStore for Capable {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default()
            .read_only(true)
            .filterable(true)
            .paginate(true)
            .count(true)
            .aggregate(true)
    }
    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        _: ListQuery,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, backroom::Result<ListPage<Value>>> {
        Box::pin(async { Ok(ListPage::new(Vec::new(), 1, 10, Some(0))) })
    }
    fn get<'a>(
        &'a self,
        _: &'a AdminContext,
        _: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, backroom::Result<Option<Value>>> {
        Box::pin(async { Ok(None) })
    }
    fn supports_filter_expr(&self) -> bool {
        true
    }
}

/// The metrics a boot test gives `Things`.
type MetricCase = fn() -> Vec<MetricDef>;

struct Things {
    metrics: MetricCase,
}

impl Resource for Things {
    type Store = Capable;

    fn slug(&self) -> &'static str {
        "things"
    }
    fn label(&self) -> &'static str {
        "Thing"
    }
    fn plural_label(&self) -> &'static str {
        "Things"
    }
    fn fields(&self) -> Vec<FieldDef> {
        let many: Vec<String> = (0..13).map(|index| format!("v{index}")).collect();
        let lots: Vec<String> = (0..25).map(|index| format!("v{index}")).collect();
        vec![
            FieldDef::new("id", FieldType::Integer),
            FieldDef::new("made_at", FieldType::Timestamp),
            FieldDef::new("made_on", FieldType::Date),
            FieldDef::new("price", FieldType::Integer),
            FieldDef::new("cost", FieldType::Integer).redact_in_audit(),
            FieldDef::new("password", FieldType::Password),
            FieldDef::new("name", FieldType::String),
            FieldDef::new("kind", FieldType::Enum(vec!["a".into(), "b".into()])).nullable(),
            FieldDef::new("flag", FieldType::Bool),
            FieldDef::new("many", FieldType::Enum(many)),
            FieldDef::new("lots", FieldType::Enum(lots)),
        ]
    }
    fn store(&self) -> &Self::Store {
        &Capable
    }
    fn metrics(&self) -> Vec<MetricDef> {
        (self.metrics)()
    }
}

/// `Things` columns for typed metric builders.
struct Thing {
    value: i64,
}

fn col(name: &'static str) -> laravel::model::Column<Thing, i64> {
    laravel::model::Column::__new("things", name, |thing| &thing.value, |thing| &mut thing.value)
}

#[laravel::test]
async fn boot_names_each_metric_the_matrix_refuses() {
    let cases: [(MetricCase, &str); 21] = [
        (
            || vec![Metric::sum("Cost", col("cost")).into_def()],
            "`cost` is write-only or redacted",
        ),
        (
            || {
                vec![
                    Metric::<Thing>::count("Secret")
                        .filter(field(col("password")).eq(1_i64))
                        .into_def(),
                ]
            },
            "`password` is write-only",
        ),
        (
            // A text column splits by its values, with `.top(n)`.
            || vec![Metric::trend("Split", col("made_at")).split_by(col("name")).into_def()],
            "is text, so give `.top(n)` (1 to 8)",
        ),
        (
            || {
                vec![
                    Metric::trend("Split", col("made_at"))
                        .split_by(col("made_at"))
                        .into_def(),
                ]
            },
            "isn't an enum, bool or text field",
        ),
        (
            || vec![Metric::trend("Split", col("made_at")).split_by(col("many")).into_def()],
            "a split takes at most 8",
        ),
        (|| vec![Metric::partition("Mix", col("many")).into_def()], "at most 12"),
        (
            || vec![Metric::partition("Mix", col("lots")).top(5).into_def()],
            "at most 24",
        ),
        (
            || vec![Metric::partition("Mix", col("kind")).avg_of(col("price")).into_def()],
            "a partition counts or sums",
        ),
        (
            || vec![Metric::<Thing>::count("Top").top(3).into_def()],
            "`.top(n)` applies to partitions",
        ),
        (
            || vec![Metric::partition("Mix", col("kind")).top(1).into_def()],
            "`.top(n)` takes 2 to 12",
        ),
        (
            || vec![Metric::<Thing>::count("Compare").compare_previous().into_def()],
            "applies to trends",
        ),
        (
            || {
                vec![
                    Metric::trend("Both", col("made_at"))
                        .split_by(col("flag"))
                        .compare_previous()
                        .into_def(),
                ]
            },
            "can't be combined with `split_by`",
        ),
        (
            || {
                vec![
                    Metric::min("Spark", col("price"))
                        .over(col("made_at"))
                        .spark()
                        .into_def(),
                ]
            },
            "buckets have no min or max",
        ),
        (
            || vec![Metric::<Thing>::count("Spark").spark().into_def()],
            "needs `.over(date)`",
        ),
        (
            || {
                vec![
                    Metric::<Thing>::count("Both")
                        .over(col("made_at"))
                        .spark()
                        .target(3)
                        .into_def(),
                ]
            },
            "can't be combined with `.target(n)`",
        ),
        (
            || vec![Metric::<Thing>::count("Goal").target(0).into_def()],
            "must be above zero",
        ),
        (
            || vec![Metric::trend("Lower", col("made_at")).lower_is_better().into_def()],
            "applies to value metrics",
        ),
        (
            || vec![Metric::trend("Stack", col("made_at")).stacked_bars().into_def()],
            "needs `split_by`",
        ),
        (
            || vec![Metric::<Thing>::count("Wide").horizontal().into_def()],
            "applies to partitions",
        ),
        // A value metric's table would be silently dropped.
        (
            || {
                vec![
                    Metric::<Thing>::count("Spark table")
                        .over(col("made_at"))
                        .spark()
                        .with_table()
                        .into_def(),
                ]
            },
            "`.with_table()` doesn't apply to a sparkline",
        ),
        (
            || vec![Metric::<Thing>::count("Plain table").with_table().into_def()],
            "`.with_table()` applies to trends and partitions",
        ),
    ];
    for (metrics, expected) in cases {
        let error = boot_error(BackroomPanel::new("bad").resource(Things { metrics })).await;
        assert!(error.contains(expected), "{expected}: {error}");
        assert!(
            error.contains("resource `things`: metric `"),
            "names the metric: {error}"
        );
    }
    let more: [(MetricCase, &str); 8] = [
        // Hourly trends.
        (
            || vec![Metric::trend("Hours", col("made_at")).hourly().into_def()],
            "an hourly trend declares its ranges",
        ),
        (
            || {
                vec![
                    Metric::trend("Hours", col("made_at"))
                        .hourly()
                        .ranges([Range::Today, Range::Days(32)])
                        .into_def(),
                ]
            },
            "range `32d` can exceed 31 days",
        ),
        (
            || {
                vec![
                    Metric::trend("Hours", col("made_on"))
                        .hourly()
                        .ranges([Range::Today])
                        .into_def(),
                ]
            },
            "an hourly trend needs a timestamp column",
        ),
        // 730 days at most.
        (
            || {
                vec![
                    Metric::trend("Wide", col("made_at"))
                        .ranges([Range::Days(731)])
                        .into_def(),
                ]
            },
            "`Days(n)` takes 1 to 730",
        ),
        (
            || {
                vec![
                    Metric::trend("Line", col("made_at"))
                        .poll(std::time::Duration::from_secs(1))
                        .into_def(),
                ]
            },
            "at least 5 seconds",
        ),
        (
            || vec![Metric::<Thing>::count("Rows").rows(13).into_def()],
            "`rows` takes 1 to 12",
        ),
        (
            || vec![Metric::<Thing>::count("Bars").bars().into_def()],
            "apply to trends",
        ),
        (
            || {
                vec![
                    Metric::trend("Compared bars", col("made_at"))
                        .compare_previous()
                        .bars()
                        .into_def(),
                ]
            },
            "`.compare_previous()` draws lines or areas",
        ),
    ];
    for (metrics, expected) in more {
        let error = boot_error(BackroomPanel::new("bad").resource(Things { metrics })).await;
        assert!(error.contains(expected), "{expected}: {error}");
    }
}

/// The panel clock needs an IANA name; a fixed offset is refused at boot.
#[laravel::test]
async fn a_fixed_offset_panel_clock_is_refused_at_boot() {
    let fixed = jiff::tz::TimeZone::fixed(jiff::tz::offset(2));
    let error = boot_error(BackroomPanel::new("bad").timezone(fixed)).await;
    assert!(error.contains("timezone: use a zone with an IANA name"), "{error}");
}

/// A store that sums but can't count (`aggregate` only, the default `aggregate_with_rows`).
struct SumOnly {
    sum: Option<i64>,
    /// The matching rows `aggregate_with_rows` reports (`None`: unknown, the default).
    rows: Option<u64>,
}

impl ResourceStore for SumOnly {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default()
            .read_only(true)
            .filterable(true)
            .paginate(true)
            .aggregate(true)
    }
    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        _: ListQuery,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, backroom::Result<ListPage<Value>>> {
        Box::pin(async { Ok(ListPage::new(Vec::new(), 1, 10, None)) })
    }
    fn get<'a>(
        &'a self,
        _: &'a AdminContext,
        _: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, backroom::Result<Option<Value>>> {
        Box::pin(async { Ok(None) })
    }
    fn aggregate<'a>(
        &'a self,
        _: &'a AdminContext,
        _: AggregateOp,
        _: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, backroom::Result<Option<Value>>> {
        let sum = self.sum;
        Box::pin(async move { Ok(Some(sum.map_or(Value::Null, Value::from))) })
    }
    fn aggregate_with_rows<'a>(
        &'a self,
        ctx: &'a AdminContext,
        op: AggregateOp,
        column: String,
        filter: Option<FilterExpr>,
    ) -> BoxFuture<'a, backroom::Result<(Option<Value>, Option<u64>)>> {
        Box::pin(async move { Ok((self.aggregate(ctx, op, column, filter).await?, self.rows)) })
    }
    fn supports_filter_expr(&self) -> bool {
        true
    }
}

struct Summed {
    store: SumOnly,
    slug: &'static str,
}

impl Resource for Summed {
    type Store = SumOnly;

    fn slug(&self) -> &'static str {
        self.slug
    }
    fn label(&self) -> &'static str {
        "Summed"
    }
    fn plural_label(&self) -> &'static str {
        "Summed"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::new("id", FieldType::Integer),
            FieldDef::new("price", FieldType::Integer),
        ]
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn access<'a>(&'a self, _: &'a AdminContext, _: Op) -> BoxFuture<'a, backroom::Result<Access>> {
        Box::pin(async { Ok(Access::Allow) })
    }
    fn metrics(&self) -> Vec<MetricDef> {
        vec![
            Metric::sum("Goal", col("price")).target(100).into_def(),
            Metric::count_distinct("Seen", col("price")).target(5).into_def(),
        ]
    }
}

/// Distinct progress takes its row count from the aggregate, never from `count`,
/// which this store doesn't have: 0 over matching rows is 0, over no rows no value.
#[laravel::test(app = app)]
async fn distinct_progress_on_a_store_that_aggregates_but_cant_count(app: Application) {
    let admin = admin(&app).await;
    let value = |slug: &'static str| {
        let request = app.get(format!("{API}/metrics/{slug}/seen")).token(&admin);
        async move {
            let response = request.await;
            response.assert_ok();
            response.json()["data"]["data"].clone()
        }
    };
    let zeroed = value("zeroed").await;
    assert_eq!(zeroed["kind"], "progress", "{zeroed}");
    assert_eq!(zeroed["value"], 0, "{zeroed}");
    assert!(value("emptied").await["value"].is_null());
    // The count is unknown: the store's value stands.
    assert_eq!(value("summed").await["value"], 42);
}

#[laravel::test(app = app)]
async fn sum_progress_on_a_store_that_sums_but_cant_count(app: Application) {
    let admin = admin(&app).await;
    // The count is unknown: a sum with a value has rows.
    let summed = app.get(format!("{API}/metrics/summed/goal")).token(&admin).await;
    summed.assert_ok();
    let summed = summed.json();
    assert_eq!(summed["data"]["data"]["kind"], "progress", "{summed}");
    assert_eq!(summed["data"]["data"]["value"], 42, "{summed}");
    // No value is empty.
    let unsummed = app.get(format!("{API}/metrics/unsummed/goal")).token(&admin).await;
    unsummed.assert_ok();
    let unsummed = unsummed.json();
    assert_eq!(unsummed["data"]["data"]["value"], Value::Null, "{unsummed}");
}
