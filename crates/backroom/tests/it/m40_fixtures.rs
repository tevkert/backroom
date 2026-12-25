//! Explore fixtures shared by the `m40_*` tests: orders with every kind of field the gate tells
//! apart, the same table under other declarations, a large table, and a hand-written resource
//! with the kinds a model can't easily declare.

use crate::common;

use backroom::explore::AggregatesDef;
use backroom::prelude::*;
use laravel::db::Values;
use laravel::model::{BelongsTo, model};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const MODULE: &str = module_path!();
pub const API: &str = "/api/admin/v2";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema, laravel::Enum)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Placed,
    Paid,
    Shipped,
    Refunded,
}

/// Fifteen values: more than a partition's twelve, within Explore's twenty-four.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema, laravel::Enum)]
#[serde(rename_all = "snake_case")]
pub enum Size {
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
    I,
    J,
    K,
    L,
    M,
    N,
    O,
}

/// Twenty-five values: more than Explore groups by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema, laravel::Enum)]
#[serde(rename_all = "snake_case")]
pub enum Grade {
    G01,
    G02,
    G03,
    G04,
    G05,
    G06,
    G07,
    G08,
    G09,
    G10,
    G11,
    G12,
    G13,
    G14,
    G15,
    G16,
    G17,
    G18,
    G19,
    G20,
    G21,
    G22,
    G23,
    G24,
    G25,
}

#[model(table = "m40_customers")]
#[derive(Admin)]
pub struct Customer {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Customer {
    fn options(o: &mut Options<Self>) {
        o.slug("customers").aggregates_off();
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["staff", "clerk"], Ops::READ)
    }
}

#[model(table = "m40_orders")]
#[derive(Admin)]
pub struct Order {
    pub id: i64,
    pub title: String,
    pub status: Option<Stage>,
    pub rush: bool,
    pub country: Option<String>,
    pub total: laravel::numeric::Decimal,
    pub qty: i64,
    pub email: String,
    pub placed_at: Timestamp,
    pub placed_on: laravel::time::civil::Date,
    pub owner: String,
    pub secret: i64,
    pub internal: i64,
    pub note: Option<String>,
    pub code: Option<String>,
    pub size: Option<Size>,
    pub grade: Option<Grade>,
    pub payload: Option<Value>,
    pub customer_id: Option<i64>,
    #[belongs_to]
    pub customer: BelongsTo<Option<Customer>>,
    pub deleted_at: Option<Timestamp>,
}

#[backroom::resource]
impl ModelResource for Order {
    fn options(o: &mut Options<Self>) {
        o.slug("orders").search((Order::title,)).aggregates(|a| a);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Order::id);
        f.field(Order::title);
        f.field(Order::status);
        f.field(Order::rush);
        f.field(Order::country).filterable(true);
        f.field(Order::total);
        f.field(Order::qty).filterable(true);
        f.field(Order::email);
        f.field(Order::placed_at);
        f.field(Order::placed_on).filterable(false);
        f.field(Order::owner).filterable(true);
        f.field(Order::secret).read_roles(["admin"]).filterable(true);
        f.field(Order::internal).filterable(true).human_only();
        f.field(Order::note).read_roles(["admin"]).filterable(true);
        f.field(Order::code).filterable(true).redact();
        f.field(Order::size);
        f.field(Order::grade);
        f.field(Order::payload);
        f.field(Order::customer_id).filterable(true);
        f.computed("double", (Order::qty,), |(qty,): (i64,)| qty * 2);
        f.via("customer_name", Order::customer_id, Customer::name)
            .filterable(true);
    }

    fn filters() -> Filters<Self> {
        filters![Filter::new("state", |status: Stage| field(Order::status).eq(status)).agent()]
    }

    fn views() -> Views<Self> {
        views![
            View::new("rushed", "Rushed")
                .filter(field(Order::rush).eq(true))
                .agent()
        ]
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["staff"], Ops::READ)
            .allow(["lister"], Ops::LIST)
            .owner(["clerk"], Ops::READ, Order::owner)
            .scope(["rusher"], Ops::READ, field(Order::rush).eq(true))
    }
}

/// The same orders with Explore off.
#[model(table = "m40_orders")]
#[derive(Admin)]
pub struct OffOrder {
    pub id: i64,
    pub title: String,
    pub status: Option<Stage>,
}

#[backroom::resource]
impl ModelResource for OffOrder {
    fn options(o: &mut Options<Self>) {
        o.slug("off-orders").aggregates_off();
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["staff"], Ops::READ)
    }
}

/// The same orders with Explore for people only.
#[model(table = "m40_orders")]
#[derive(Admin)]
pub struct PeopleOrder {
    pub id: i64,
    pub title: String,
    pub status: Option<Stage>,
    pub total: laravel::numeric::Decimal,
    pub placed_at: Timestamp,
    pub placed_on: laravel::time::civil::Date,
}

#[backroom::resource]
impl ModelResource for PeopleOrder {
    fn options(o: &mut Options<Self>) {
        o.slug("people-orders").aggregates(|a| a.human_only());
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(PeopleOrder::id);
        f.field(PeopleOrder::status);
        f.field(PeopleOrder::total);
        f.field(PeopleOrder::placed_at);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["staff", "bot"], Ops::READ)
    }
}

/// The same orders behind allow-lists, a role and a tighter hourly limit.
#[model(table = "m40_orders")]
#[derive(Admin)]
pub struct NarrowOrder {
    pub id: i64,
    pub title: String,
    pub status: Option<Stage>,
    pub rush: bool,
    pub total: laravel::numeric::Decimal,
    pub qty: i64,
    pub placed_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for NarrowOrder {
    fn options(o: &mut Options<Self>) {
        o.slug("narrow-orders").aggregates(|a| {
            a.dimensions((NarrowOrder::status, NarrowOrder::placed_at))
                .measures((NarrowOrder::total,))
                .roles(["admin"])
                .per_hour(1)
        });
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["staff"], Ops::READ)
    }
}

#[model(table = "m40_ledger")]
#[derive(Admin)]
pub struct Ledger {
    pub id: i64,
    pub kind: String,
    pub amount: i64,
    pub booked_at: Timestamp,
}

/// A large table without dimensions: no Explore.
#[backroom::resource]
impl ModelResource for Ledger {
    fn options(o: &mut Options<Self>) {
        o.slug("ledger").large_table();
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[model(table = "m40_ledger")]
#[derive(Admin)]
pub struct Journal {
    pub id: i64,
    pub kind: String,
    pub amount: i64,
    pub booked_at: Timestamp,
}

/// A large table with declared, filterable dimensions.
#[backroom::resource]
impl ModelResource for Journal {
    fn options(o: &mut Options<Self>) {
        o.slug("journal")
            .large_table()
            .aggregates(|a| a.dimensions((Journal::kind, Journal::booked_at)));
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Journal::kind).filterable(true);
        f.field(Journal::booked_at).filterable(true);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[model(table = "m40_probes")]
pub struct Probe {
    pub id: i64,
    pub label: String,
    pub amount: i64,
    pub seen_at: Timestamp,
    pub token: Option<String>,
    pub secret: Option<String>,
    pub opened: Option<String>,
    pub blob: Option<Value>,
    pub customer_id: Option<i64>,
}

/// A hand-written resource with the kinds Explore never groups by.
pub struct Probes {
    pub store: ModelStore<Probe>,
    pub fields: Vec<FieldDef>,
    pub aggregates: AggregatesDef,
}

pub fn probe_fields() -> Vec<FieldDef> {
    let filterable = FieldDef::filterable;
    vec![
        filterable(FieldDef::new("id", FieldType::Integer)),
        filterable(FieldDef::new("label", FieldType::String)),
        filterable(FieldDef::new("amount", FieldType::Integer)),
        filterable(FieldDef::new("seen_at", FieldType::Timestamp)),
        filterable(FieldDef::new("token", FieldType::Uuid)),
        FieldDef::new("secret", FieldType::Password),
        filterable(FieldDef::new("opened", FieldType::Time)),
        FieldDef::new("blob", FieldType::RawJson),
        filterable(FieldDef::new(
            "customer_id",
            FieldType::Relation(RelationDef::new("customers", "name")),
        )),
    ]
}

impl Resource for Probes {
    type Store = ModelStore<Probe>;

    fn slug(&self) -> &'static str {
        "probes"
    }
    fn label(&self) -> &'static str {
        "Probe"
    }
    fn plural_label(&self) -> &'static str {
        "Probes"
    }
    fn fields(&self) -> Vec<FieldDef> {
        self.fields.clone()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn aggregates(&self) -> AggregatesDef {
        self.aggregates.clone()
    }
    fn access<'a>(&'a self, ctx: &'a AdminContext, _op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        let allowed = ctx.actor.has_role("admin");
        Box::pin(async move { Ok(if allowed { Access::Allow } else { Access::Deny }) })
    }
}

pub fn probes(aggregates: AggregatesDef) -> Probes {
    probes_with(probe_fields(), aggregates)
}

/// The probes with other fields.
pub fn probes_with(fields: Vec<FieldDef>, aggregates: AggregatesDef) -> Probes {
    Probes {
        store: ModelStore::read_only(fields.clone()),
        fields,
        aggregates,
    }
}

/// The panel every m40 test starts from.
pub fn panel() -> BackroomPanel {
    common::panel().discover(MODULE).resource(probes(AggregatesDef::new()))
}

/// The admin's, a staff member's, an owner's, a row-scoped person's and an agent's tokens.
pub struct Tokens {
    pub admin: String,
    pub staff: String,
    pub clerk: String,
    pub rusher: String,
    pub agent: String,
}

pub async fn tokens(app: &Application) -> Tokens {
    Tokens {
        admin: common::token(app, "user:admin", ActorKind::Human, &["admin"]).await,
        staff: common::token(app, "user:staff", ActorKind::Human, &["staff"]).await,
        clerk: common::token(app, "user:carol", ActorKind::Human, &["clerk"]).await,
        rusher: common::token(app, "user:rita", ActorKind::Human, &["rusher"]).await,
        agent: common::token(app, "agent:bot", ActorKind::Agent, &["staff"]).await,
    }
}

/// One seeded order.
#[derive(Clone, Debug)]
pub struct Row {
    pub title: &'static str,
    pub status: Option<&'static str>,
    pub rush: bool,
    pub country: Option<&'static str>,
    pub total: &'static str,
    pub qty: i64,
    pub email: &'static str,
    /// Days before today, at noon UTC.
    pub days_ago: i64,
    pub owner: &'static str,
    pub size: Option<&'static str>,
    pub trashed: bool,
}

/// A small deterministic set: every status (and none), both rush values, repeated emails across
/// statuses, a refunded negative total, trashed rows and two owners.
pub fn rows() -> Vec<Row> {
    let row = |title, status, rush, country, total, qty, email, days_ago, owner, size, trashed| Row {
        title,
        status,
        rush,
        country,
        total,
        qty,
        email,
        days_ago,
        owner,
        size,
        trashed,
    };
    vec![
        row(
            "alpha one",
            Some("placed"),
            false,
            Some("NL"),
            "10.50",
            1,
            "a@x.test",
            1,
            "carol",
            Some("a"),
            false,
        ),
        row(
            "alpha two",
            Some("paid"),
            true,
            Some("NL"),
            "20.00",
            2,
            "b@x.test",
            1,
            "carol",
            Some("b"),
            false,
        ),
        row(
            "beta",
            Some("paid"),
            false,
            Some("DE"),
            "5.25",
            3,
            "a@x.test",
            2,
            "dave",
            Some("a"),
            false,
        ),
        row(
            "gamma",
            Some("shipped"),
            true,
            None,
            "100.00",
            4,
            "c@x.test",
            3,
            "dave",
            None,
            false,
        ),
        row(
            "delta",
            Some("refunded"),
            false,
            Some("FR"),
            "-7.75",
            5,
            "b@x.test",
            4,
            "carol",
            Some("c"),
            false,
        ),
        row(
            "alpha three",
            None,
            false,
            Some("DE"),
            "1.00",
            6,
            "d@x.test",
            6,
            "carol",
            Some("a"),
            false,
        ),
        row(
            "epsilon",
            Some("shipped"),
            true,
            Some("NL"),
            "3.30",
            7,
            "c@x.test",
            8,
            "dave",
            Some("d"),
            false,
        ),
        row(
            "alpha gone",
            Some("paid"),
            false,
            Some("FR"),
            "40.00",
            8,
            "e@x.test",
            2,
            "carol",
            Some("b"),
            true,
        ),
        row(
            "zeta gone",
            Some("placed"),
            true,
            None,
            "2.00",
            9,
            "a@x.test",
            5,
            "dave",
            None,
            true,
        ),
    ]
}

/// Noon UTC `days` days before `now`'s day.
pub fn noon(now: Timestamp, days: i64) -> Timestamp {
    let day = now.as_second().div_euclid(86_400) - days;
    Timestamp::from_second(day * 86_400 + 43_200).expect("time")
}

pub fn values(row: &Row, now: Timestamp) -> Values {
    let at = noon(now, row.days_ago);
    let day = laravel::time::tz::TimeZone::UTC.to_datetime(at).date();
    Values::new()
        .set("title", row.title.to_owned())
        .set("status", row.status.map(str::to_owned))
        .set("rush", row.rush)
        .set("country", row.country.map(str::to_owned))
        .set(
            "total",
            row.total.parse::<laravel::numeric::Decimal>().expect("decimal"),
        )
        .set("qty", row.qty)
        .set("email", row.email.to_owned())
        .set("placed_at", at)
        .set("placed_on", day)
        .set("owner", row.owner.to_owned())
        .set("secret", 7_i64)
        .set("internal", 3_i64)
        .set("size", row.size.map(str::to_owned))
        .set("deleted_at", row.trashed.then_some(at))
}

/// Seeds [`rows`].
pub async fn seed(app: &Application) {
    seed_rows(app, rows()).await;
}

/// Seeds `rows`.
pub async fn seed_rows(app: &Application, rows: Vec<Row>) {
    let now = Timestamp::now();
    let rows: Vec<Values> = rows.iter().map(|row| values(row, now)).collect();
    app.scope(async || common::insert_rows("m40_orders", rows).await)
        .await
        .expect("seed");
}

/// A plain order: `title` placed `days_ago`, paid, 1.00, by carol.
pub fn order(title: &'static str, days_ago: i64) -> Row {
    Row {
        title,
        status: Some("paid"),
        rush: false,
        country: None,
        total: "1.00",
        qty: 1,
        email: "a@x.test",
        days_ago,
        owner: "carol",
        size: None,
        trashed: false,
    }
}

/// The error's key: the first field's, or the error's own.
pub fn key_of(body: &Value) -> String {
    let error = &body["error"];
    error["field_keys"]
        .as_object()
        .and_then(|fields| fields.values().next())
        .and_then(|keys| keys[0]["key"].as_str())
        .or_else(|| error["key"].as_str())
        .unwrap_or_default()
        .to_owned()
}

/// `GET /resources/{slug}/aggregate?{query}` as `token`.
pub async fn aggregate(app: &Application, token: &str, slug: &str, query: &str) -> laravel::testing::TestResponse {
    app.get(format!("{API}/resources/{slug}/aggregate?{query}"))
        .token(token)
        .await
}

/// A body without its trace id, for byte comparisons.
pub fn untraced(body: &Value) -> String {
    let mut body = body.clone();
    if let Some(error) = body.get_mut("error").and_then(Value::as_object_mut) {
        error.remove("trace_id");
    }
    body.to_string()
}
