//! Read-only tabs through an intermediate resource (`o.related_through`): a customer's payments
//! via its orders. Each side keeps its own `List` scope, the parent its `Get`; an actor who can't
//! read the path never sees the tab; tenants never mix; and the boot rules name what's wrong.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::common;

use backroom::prelude::*;
use laravel::db::Values;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

/// Customers, orders and payments, with the roles that reach them differently.
pub mod plain {
    use backroom::prelude::*;
    use laravel::model::{BelongsTo, model};
    use laravel::time::Timestamp;

    #[model(table = "m44_customers")]
    #[derive(Admin)]
    pub struct Customer {
        pub id: i64,
        pub name: String,
        pub team_id: Option<i64>,
    }

    #[backroom::resource]
    impl ModelResource for Customer {
        fn fields(f: &mut Fields<Self>) {
            f.field(Customer::name);
            f.remove(Customer::team_id);
        }

        fn options(o: &mut Options<Self>) {
            o.title(Customer::name);
            o.related_through(Order::customer_id, Payment::order_id);
            o.related_through(Order::customer_id, Payment::order_id)
                .name("paid")
                .label("Paid")
                .filter(field(Payment::status).eq("paid"));
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
                .allow(["clerk", "blindfk", "blindback", "noorders"], Ops::READ)
                .scope(["scoped"], Ops::READ, field(Customer::name).ne("secret"))
        }
    }

    #[model(table = "m44_orders")]
    #[derive(Admin)]
    pub struct Order {
        pub id: i64,
        pub customer_id: Option<i64>,
        #[belongs_to]
        pub customer: BelongsTo<Option<Customer>>,
        pub number: String,
        pub team_id: Option<i64>,
        pub deleted_at: Option<Timestamp>,
    }

    #[backroom::resource]
    impl ModelResource for Order {
        fn fields(f: &mut Fields<Self>) {
            // An agent reads the path through the order's key.
            f.field(Order::id);
            f.field(Order::number);
            f.field(Order::customer_id)
                .read_roles(["admin", "clerk", "scoped", "blindfk", "noorders"]);
            f.remove(Order::team_id);
        }

        fn options(o: &mut Options<Self>) {
            o.title(Order::number);
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
                .allow(["clerk", "blindfk", "blindback"], Ops::READ)
                .scope(["scoped"], Ops::READ, field(Order::number).ne("hidden"))
        }

        /// The orders fail to list for `agent:m44-broken`: the tabs through them can't be planned.
        async fn access(ctx: &AdminContext, op: Op, decided: Access) -> Result<Access, BackroomError> {
            if ctx.actor.id == "agent:m44-broken" && op == Op::List {
                return Err(BackroomError::Internal("the orders are unavailable".to_owned()));
            }
            Ok(decided)
        }
    }

    #[model(table = "m44_payments")]
    #[derive(Admin)]
    pub struct Payment {
        pub id: i64,
        pub order_id: Option<i64>,
        #[belongs_to]
        pub order: BelongsTo<Option<Order>>,
        pub amount: i64,
        pub status: String,
        pub team_id: Option<i64>,
        pub deleted_at: Option<Timestamp>,
    }

    #[backroom::resource]
    impl ModelResource for Payment {
        fn fields(f: &mut Fields<Self>) {
            // Not filterable: the tab's own predicate needn't be a client's filter.
            f.field(Payment::order_id).filterable(false).read_roles([
                "admin",
                "clerk",
                "scoped",
                "blindback",
                "noorders",
            ]);
            f.field(Payment::amount).filterable(true);
            f.field(Payment::status);
            f.remove(Payment::team_id);
        }

        fn options(o: &mut Options<Self>) {
            o.title(Payment::status);
            o.default_sort(Payment::amount, Direction::Asc);
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
                .allow(["clerk", "blindfk", "blindback", "noorders"], Ops::READ)
                .scope(["scoped"], Ops::READ, field(Payment::status).ne("void"))
        }
    }
}

/// The same tables, bound to the `team_id` tenant.
pub mod teams {
    use backroom::prelude::*;
    use laravel::model::{BelongsTo, model};
    use laravel::time::Timestamp;

    #[model(table = "m44_customers")]
    #[derive(Admin)]
    pub struct TeamCustomer {
        pub id: i64,
        pub name: String,
        pub team_id: i64,
    }

    #[backroom::resource]
    impl ModelResource for TeamCustomer {
        fn options(o: &mut Options<Self>) {
            o.tenant(TeamCustomer::team_id);
            o.title(TeamCustomer::name);
            o.related_through(TeamOrder::customer_id, TeamPayment::order_id);
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(TeamCustomer::id);
            f.field(TeamCustomer::team_id);
            f.field(TeamCustomer::name);
        }

        fn policy() -> Policy<Self> {
            Policy::admins().allow(["bot"], Ops::ALL)
        }
    }

    #[model(table = "m44_orders")]
    #[derive(Admin)]
    pub struct TeamOrder {
        pub id: i64,
        pub customer_id: Option<i64>,
        #[belongs_to]
        pub customer: BelongsTo<Option<TeamCustomer>>,
        pub number: String,
        pub team_id: i64,
        pub deleted_at: Option<Timestamp>,
    }

    #[backroom::resource]
    impl ModelResource for TeamOrder {
        fn options(o: &mut Options<Self>) {
            o.tenant(TeamOrder::team_id);
            o.title(TeamOrder::number);
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(TeamOrder::id);
            // Only the exempt staff read an order's team: the kernel's tenant pin on the path
            // doesn't need the reader to see it.
            f.field(TeamOrder::team_id).read_roles(["platform"]);
            f.field(TeamOrder::customer_id);
            f.field(TeamOrder::number);
        }

        fn policy() -> Policy<Self> {
            Policy::admins().allow(["bot"], Ops::ALL)
        }
    }

    #[model(table = "m44_payments")]
    #[derive(Admin)]
    pub struct TeamPayment {
        pub id: i64,
        pub order_id: Option<i64>,
        #[belongs_to]
        pub order: BelongsTo<Option<TeamOrder>>,
        pub amount: i64,
        pub status: String,
        pub team_id: i64,
        pub deleted_at: Option<Timestamp>,
    }

    #[backroom::resource]
    impl ModelResource for TeamPayment {
        fn options(o: &mut Options<Self>) {
            o.tenant(TeamPayment::team_id);
            o.title(TeamPayment::status);
            o.default_sort(TeamPayment::amount, Direction::Asc);
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(TeamPayment::id);
            f.field(TeamPayment::team_id);
            f.field(TeamPayment::order_id);
            f.field(TeamPayment::amount);
            f.field(TeamPayment::status);
        }

        fn policy() -> Policy<Self> {
            Policy::admins().allow(["bot"], Ops::ALL)
        }
    }
}

/// The same path keyed and tenant-bound by UUIDs: the customer's key, the order's column to it
/// and every team.
pub mod uuids {
    use backroom::prelude::*;
    use laravel::model::{BelongsTo, model};

    #[model(table = "m44_uuid_customers")]
    #[derive(Admin)]
    pub struct UuidCustomer {
        pub id: uuid::Uuid,
        pub name: String,
        pub team_id: uuid::Uuid,
    }

    #[backroom::resource]
    impl ModelResource for UuidCustomer {
        fn options(o: &mut Options<Self>) {
            o.tenant(UuidCustomer::team_id);
            o.title(UuidCustomer::name);
            o.related_through(UuidOrder::customer_id, UuidPayment::order_id);
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(UuidCustomer::id);
            f.field(UuidCustomer::team_id);
            f.field(UuidCustomer::name);
        }

        fn policy() -> Policy<Self> {
            Policy::admins().allow(["bot"], Ops::ALL)
        }
    }

    #[model(table = "m44_uuid_orders")]
    #[derive(Admin)]
    pub struct UuidOrder {
        pub id: i64,
        pub customer_id: Option<uuid::Uuid>,
        #[belongs_to]
        pub customer: BelongsTo<Option<UuidCustomer>>,
        pub number: String,
        pub team_id: uuid::Uuid,
    }

    #[backroom::resource]
    impl ModelResource for UuidOrder {
        fn options(o: &mut Options<Self>) {
            o.tenant(UuidOrder::team_id);
            o.title(UuidOrder::number);
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(UuidOrder::id);
            f.field(UuidOrder::team_id);
            f.field(UuidOrder::customer_id);
            f.field(UuidOrder::number);
        }

        fn policy() -> Policy<Self> {
            Policy::admins().allow(["bot"], Ops::ALL)
        }
    }

    #[model(table = "m44_uuid_payments")]
    #[derive(Admin)]
    pub struct UuidPayment {
        pub id: i64,
        pub order_id: Option<i64>,
        #[belongs_to]
        pub order: BelongsTo<Option<UuidOrder>>,
        pub amount: i64,
        pub team_id: uuid::Uuid,
    }

    #[backroom::resource]
    impl ModelResource for UuidPayment {
        fn options(o: &mut Options<Self>) {
            o.tenant(UuidPayment::team_id);
            o.title(UuidPayment::amount);
            o.default_sort(UuidPayment::amount, Direction::Asc);
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(UuidPayment::id);
            f.field(UuidPayment::team_id);
            f.field(UuidPayment::order_id);
            f.field(UuidPayment::amount);
        }

        fn policy() -> Policy<Self> {
            Policy::admins().allow(["bot"], Ops::ALL)
        }
    }
}

fn app() -> Application {
    common::configure_with(common::panel().discover(concat!(module_path!(), "::plain"))).create()
}

fn uuid_app() -> Application {
    common::configure_with(
        BackroomPanel::new("main")
            .admin_roles(["admin"])
            .tenancy(Tenancy::claim("team_id").exempt(["platform"]))
            .discover(concat!(module_path!(), "::uuids")),
    )
    .create()
}

fn tenant_app() -> Application {
    common::configure_with(
        BackroomPanel::new("main")
            .admin_roles(["admin"])
            .tenancy(Tenancy::claim("team_id").exempt(["platform"]))
            .discover(concat!(module_path!(), "::teams")),
    )
    .create()
}

async fn insert(app: &Application, table: &'static str, rows: Vec<Values>) -> Vec<i64> {
    crate::m44_fixtures::insert(app, table, rows).await
}

async fn customer(app: &Application, name: &str, team: Option<i64>) -> i64 {
    insert(
        app,
        "m44_customers",
        vec![Values::new().set("name", name).set("team_id", team)],
    )
    .await[0]
}

async fn order(app: &Application, customer: i64, number: &str, team: Option<i64>, trashed: bool) -> i64 {
    let mut row = Values::new()
        .set("customer_id", customer)
        .set("number", number)
        .set("team_id", team);
    if trashed {
        row = row.set("deleted_at", laravel::time::Timestamp::now());
    }
    insert(app, "m44_orders", vec![row]).await[0]
}

/// Payments `(order, amount, status, trashed)` with `team`; their ids.
async fn payments(app: &Application, team: Option<i64>, rows: &[(Option<i64>, i64, &str, bool)]) -> Vec<i64> {
    let rows = rows
        .iter()
        .map(|(order, amount, status, trashed)| {
            let row = Values::new()
                .set("order_id", *order)
                .set("amount", *amount)
                .set("status", *status)
                .set("team_id", team);
            if *trashed {
                row.set("deleted_at", laravel::time::Timestamp::now())
            } else {
                row
            }
        })
        .collect();
    insert(app, "m44_payments", rows).await
}

/// Ann's orders `A1` (live), `hidden` (outside the scoped role's orders) and `gone` (trashed),
/// Bob's `B1`, and a `secret` customer; payments on each.
struct Seeded {
    ann: i64,
    bob: i64,
    secret: i64,
    a1: i64,
}

async fn seed(app: &Application) -> Seeded {
    let ann = customer(app, "ann", None).await;
    let bob = customer(app, "bob", None).await;
    let secret = customer(app, "secret", None).await;
    let a1 = order(app, ann, "A1", None, false).await;
    let hidden = order(app, ann, "hidden", None, false).await;
    let gone = order(app, ann, "gone", None, true).await;
    let b1 = order(app, bob, "B1", None, false).await;
    let s1 = order(app, secret, "S1", None, false).await;
    payments(
        app,
        None,
        &[
            (Some(a1), 10, "paid", false),
            (Some(a1), 20, "void", false),
            (Some(hidden), 30, "paid", false),
            (Some(b1), 40, "paid", false),
            (Some(gone), 50, "paid", false),
            (Some(a1), 60, "paid", true),
            (None, 70, "paid", false),
            (Some(s1), 80, "paid", false),
        ],
    )
    .await;
    Seeded { ann, bob, secret, a1 }
}

async fn token(app: &Application, role: &str) -> String {
    common::token(app, &format!("user:m44-{role}"), ActorKind::Human, &[role]).await
}

async fn get(app: &Application, token: &str, path: &str) -> laravel::testing::TestResponse {
    app.get(format!("{API}{path}")).token(token).await
}

/// The amounts of a tab page, in order.
fn amounts(page: &Value) -> Vec<i64> {
    page["data"]
        .as_array()
        .unwrap_or_else(|| panic!("rows: {page}"))
        .iter()
        .map(|row| row["amount"].as_i64().expect("amount"))
        .collect()
}

async fn tab(app: &Application, token: &str, customer: i64, tab: &str, query: &str) -> Value {
    let reply = get(
        app,
        token,
        &format!("/resources/customers/records/{customer}/tabs/{tab}{query}"),
    )
    .await;
    reply.assert_ok();
    reply.json()
}

fn related(schema: &Value, slug: &str) -> Vec<Value> {
    schema["resources"]
        .as_array()
        .and_then(|resources| resources.iter().find(|resource| resource["slug"] == slug))
        .and_then(|resource| resource["related"].as_array().cloned())
        .unwrap_or_default()
}

/// The tab holds exactly the payments of the customer's live orders (not a trashed order's, not
/// a trashed payment, not another customer's or an orphan's), and publishes as a through tab.
#[laravel::test(app = app)]
async fn the_tab_lists_the_payments_of_the_customers_orders(app: Application) {
    let ids = seed(&app).await;
    let clerk = token(&app, "clerk").await;
    let page = tab(&app, &clerk, ids.ann, "payments", "").await;
    assert_eq!(amounts(&page), [10, 20, 30], "{page}");
    assert_eq!(page["total"], 3);
    let bob = tab(&app, &clerk, ids.bob, "payments", "").await;
    assert_eq!(amounts(&bob), [40]);

    let schema = get(&app, &clerk, "/schema").await.json();
    let lists = related(&schema, "customers");
    let summary: Vec<(Value, Value, Value, Value, Value)> = lists
        .iter()
        .map(|list| {
            (
                list["tab"].clone(),
                list["kind"].clone(),
                list["via_tab"].clone(),
                list["through"].clone(),
                list["field"].clone(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            (
                json!("payments"),
                json!("through"),
                json!(true),
                json!("orders"),
                json!("order_id")
            ),
            (
                json!("paid"),
                json!("through"),
                json!(true),
                json!("orders"),
                json!("order_id")
            ),
        ],
        "{lists:?}"
    );
    assert_eq!(lists[0]["key"], "tab.payments");
    assert!(lists[0].get("view_all").is_none());
    assert!(lists[0].get("query_template").is_none(), "{}", lists[0]);
}

/// Paging, sorting, search and the tab's own `.filter(..)` all apply on top of the path.
#[laravel::test(app = app)]
async fn paging_sorting_search_and_the_filter_apply(app: Application) {
    let ids = seed(&app).await;
    let clerk = token(&app, "clerk").await;
    let filtered = tab(
        &app,
        &clerk,
        ids.ann,
        "payments",
        "?filter[amount][gte]=20&sort=-amount",
    )
    .await;
    assert_eq!(amounts(&filtered), [30, 20]);
    assert_eq!(filtered["total"], 2);
    let first = tab(&app, &clerk, ids.ann, "payments", "?per_page=2").await;
    assert_eq!(amounts(&first), [10, 20]);
    assert_eq!(first["total"], 3);
    let second = tab(&app, &clerk, ids.ann, "payments", "?per_page=2&page=2").await;
    assert_eq!(amounts(&second), [30]);
    let sorted = tab(&app, &clerk, ids.ann, "payments", "?sort=-amount").await;
    assert_eq!(amounts(&sorted), [30, 20, 10]);
    let searched = tab(&app, &clerk, ids.ann, "payments", "?q=void").await;
    assert_eq!(amounts(&searched), [20]);
    let paid = tab(&app, &clerk, ids.ann, "paid", "").await;
    assert_eq!(amounts(&paid), [10, 30], "{paid}");
}

/// Each side keeps its own scope: the parent's `Get` (a miss is `404`), the order's `List` (a
/// hidden order hides its payments) and the payment's `List`.
#[laravel::test(app = app)]
async fn every_side_keeps_its_scope(app: Application) {
    let ids = seed(&app).await;
    let scoped = token(&app, "scoped").await;
    let page = tab(&app, &scoped, ids.ann, "payments", "").await;
    assert_eq!(
        amounts(&page),
        [10],
        "no void payment, nothing of the hidden order: {page}"
    );
    let reply = get(
        &app,
        &scoped,
        &format!("/resources/customers/records/{}/tabs/payments", ids.secret),
    )
    .await;
    reply.assert_status(404);
}

/// An actor who can't read the path (the payment's column, the order's column to the customer)
/// or list the orders has no tab, and the route refuses it; a column that isn't filterable hides
/// nothing.
#[laravel::test(app = app)]
async fn an_unreadable_path_hides_the_tab(app: Application) {
    let ids = seed(&app).await;
    for role in ["blindfk", "blindback", "noorders"] {
        let raw = token(&app, role).await;
        let schema = get(&app, &raw, "/schema").await.json();
        assert!(related(&schema, "customers").is_empty(), "{role}: {schema}");
        let reply = get(
            &app,
            &raw,
            &format!("/resources/customers/records/{}/tabs/payments", ids.ann),
        )
        .await;
        reply.assert_status(403);
        assert_eq!(reply.json()["error"]["message"], "You can't read `payments`.", "{role}");
    }
}

/// The tab is a read: MCP's `{slug}_tab` pages it, and no write names it.
#[laravel::test(app = app)]
async fn mcp_pages_the_tab_and_no_write_names_it(app: Application) {
    let ids = seed(&app).await;
    let raw = common::token(&app, "agent:m44-clerk", ActorKind::Agent, &["clerk"]).await;
    let tools = common::mcp_tools(&app, &raw).await;
    let tool = tools
        .iter()
        .find(|tool| tool["name"] == "customers_tab")
        .unwrap_or_else(|| {
            panic!(
                "{:?}",
                tools.iter().map(|tool| tool["name"].clone()).collect::<Vec<_>>()
            )
        });
    assert_eq!(
        tool["inputSchema"]["properties"]["tab"]["enum"],
        json!(["payments", "paid"])
    );
    let page = common::mcp_call(
        &app,
        &raw,
        "customers_tab",
        json!({ "id": ids.ann.to_string(), "tab": "payments" }),
    )
    .await;
    assert_eq!(amounts(&page), [10, 20, 30], "{page}");

    let admin = token(&app, "admin").await;
    for path in [
        format!("/resources/customers/records/{}/tabs/payments", ids.ann),
        format!("/resources/customers/records/{}/relations/payments", ids.ann),
    ] {
        let reply = app
            .post(format!("{API}{path}"))
            .token(&admin)
            .json(json!({ "ids": [1] }))
            .await;
        assert!(reply.status().as_u16() >= 400, "{path}: {}", reply.status());
    }
    let attach = app
        .post(format!("{API}/resources/customers/actions/@attach.payments"))
        .token(&admin)
        .json(json!({ "target_ids": [ids.ann.to_string()], "input": { "ids": [ids.a1] } }))
        .await;
    assert!(attach.status().as_u16() >= 400, "{}", attach.status());
}

/// A tab that can't be planned for the actor is left out of MCP's tools as of the schema; the
/// rest of the tool list still answers.
#[laravel::test(app = app)]
async fn a_tab_that_fails_to_plan_is_left_out(app: Application) {
    let raw = common::token(&app, "agent:m44-broken", ActorKind::Agent, &["clerk"]).await;
    let schema = get(&app, &raw, "/schema").await.json();
    assert!(related(&schema, "customers").is_empty());
    let names: Vec<Value> = common::mcp_tools(&app, &raw)
        .await
        .iter()
        .map(|tool| tool["name"].clone())
        .collect();
    assert!(names.contains(&json!("customers_list")), "{names:?}");
    assert!(!names.contains(&json!("customers_tab")), "{names:?}");
}

/// The statements one tab page costs, under a query listener.
async fn statements(app: &Application, customer: i64) -> usize {
    let raw = token(app, "clerk").await;
    let seen = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&seen);
    let path = format!("{API}/resources/customers/records/{customer}/tabs/payments");
    let client = app.clone();
    app.scope(async move || {
        laravel::db::listen(move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        client.get(path).token(&raw).await.assert_ok();
    })
    .await;
    seen.load(Ordering::SeqCst)
}

/// One page query, one count and the labels: the same for 3 payments as for 300.
#[laravel::test(app = app)]
async fn a_page_costs_the_same_for_3_and_300_payments(app: Application) {
    let small = customer(&app, "small", None).await;
    let big = customer(&app, "big", None).await;
    let small_order = order(&app, small, "s", None, false).await;
    let big_order = order(&app, big, "b", None, false).await;
    payments(&app, None, &[(Some(small_order), 1, "paid", false); 3]).await;
    let rows: Vec<(Option<i64>, i64, &str, bool)> = (0..300)
        .map(|amount| (Some(big_order), amount, "paid", false))
        .collect();
    payments(&app, None, &rows).await;
    let few = statements(&app, small).await;
    let many = statements(&app, big).await;
    assert!(few > 0, "the listener saw the reads");
    assert_eq!(few, many, "no statement per row");
}

async fn claimed(app: &Application, id: &str, roles: &[&str], claims: Value) -> String {
    use backroom::security::tokens::{self, MintRequest};
    let request = MintRequest::new(format!("{id} token"), ActorKind::Agent)
        .actor_id(id)
        .roles(roles.iter().copied())
        .claims(backroom::claims::Claims::from_json(&claims).expect("claims"));
    app.scope(async move || tokens::mint_trusted("test", request).await)
        .await
        .expect("minted")
        .secret
        .expose()
        .to_owned()
}

/// Another tenant's order or payment never shows on a record, for a bound actor or an exempt
/// one: the parent's tenant pins both sides of the path.
#[laravel::test(app = tenant_app)]
async fn tenants_never_mix(app: Application) {
    let ann = customer(&app, "ann", Some(1)).await;
    let mine = order(&app, ann, "A1", Some(1), false).await;
    // Rows linked across tenants outside the kernel: another team's order of this customer, and
    // another team's payment on this customer's order.
    let theirs = order(&app, ann, "X1", Some(2), false).await;
    payments(
        &app,
        Some(1),
        &[(Some(mine), 10, "paid", false), (Some(theirs), 20, "paid", false)],
    )
    .await;
    payments(
        &app,
        Some(2),
        &[(Some(mine), 30, "paid", false), (Some(theirs), 40, "paid", false)],
    )
    .await;
    let bound = claimed(&app, "agent:m44-bound", &["bot"], json!({ "team_id": 1 })).await;
    let staff = claimed(&app, "agent:m44-staff", &["platform", "bot"], json!({ "team_id": 2 })).await;
    for raw in [&bound, &staff] {
        // The bound bot can't read an order's team, and still has the tab.
        let schema = get(&app, raw, "/schema").await.json();
        assert_eq!(related(&schema, "team-customers").len(), 1, "{schema}");
        let reply = get(
            &app,
            raw,
            &format!("/resources/team-customers/records/{ann}/tabs/team-payments"),
        )
        .await;
        reply.assert_ok();
        let page = reply.json();
        assert_eq!(amounts(&page), [10], "{page}");
    }
}

/// A UUID parent key and UUID tenants publish and pin the tab like integers: the schema lists
/// it, the route pages it for a bound and an exempt actor, and MCP lists its tool.
#[laravel::test(app = uuid_app)]
async fn uuid_keys_and_tenants_publish_the_tab(app: Application) {
    let (one, two) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
    let ann = uuid::Uuid::new_v4();
    app.scope(async || {
        common::insert_rows(
            "m44_uuid_customers",
            vec![Values::new().set("id", ann).set("name", "ann").set("team_id", one)],
        )
        .await
    })
    .await
    .expect("customer");
    let orders = insert(
        &app,
        "m44_uuid_orders",
        vec![
            Values::new()
                .set("customer_id", ann)
                .set("number", "A1")
                .set("team_id", one),
            Values::new()
                .set("customer_id", ann)
                .set("number", "X1")
                .set("team_id", two),
        ],
    )
    .await;
    let payment = |order: i64, amount: i64, team: uuid::Uuid| {
        Values::new()
            .set("order_id", order)
            .set("amount", amount)
            .set("team_id", team)
    };
    insert(
        &app,
        "m44_uuid_payments",
        vec![
            payment(orders[0], 10, one),
            payment(orders[1], 20, one),
            payment(orders[0], 30, two),
        ],
    )
    .await;
    let bound = claimed(&app, "agent:m44-bound", &["bot"], json!({ "team_id": one.to_string() })).await;
    let staff = claimed(
        &app,
        "agent:m44-staff",
        &["platform", "bot"],
        json!({ "team_id": two.to_string() }),
    )
    .await;
    for raw in [&bound, &staff] {
        let schema = get(&app, raw, "/schema").await.json();
        assert_eq!(related(&schema, "uuid-customers").len(), 1);
        let reply = get(
            &app,
            raw,
            &format!("/resources/uuid-customers/records/{ann}/tabs/uuid-payments"),
        )
        .await;
        reply.assert_ok();
        assert_eq!(amounts(&reply.json()), [10]);
        let tools = common::mcp_tools(&app, raw).await;
        assert!(
            tools.iter().any(|tool| tool["name"] == "uuid-customers_tab"),
            "{:?}",
            tools.iter().map(|tool| tool["name"].clone()).collect::<Vec<_>>()
        );
    }
}

/// The boot rules, each naming what's wrong.
pub mod boot {
    use std::cell::Cell;

    use backroom::prelude::*;
    use laravel::foundation::ApplicationBuilder;
    use laravel::model::{BelongsTo, model};
    use laravel::testing::prelude::*;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Case {
        Valid,
        Ghost,
        NotToMiddle,
        NotToParent,
        Latest,
        Far,
        Tenancy,
    }

    thread_local! {
        static CASE: Cell<Case> = const { Cell::new(Case::Valid) };
    }

    #[model(table = "m44_boot_customers")]
    #[derive(Admin)]
    pub struct Client {
        pub id: i64,
        pub name: String,
        pub team_id: i64,
    }

    #[backroom::resource]
    impl ModelResource for Client {
        fn options(o: &mut Options<Self>) {
            match CASE.get() {
                Case::Ghost => {
                    o.related_through(Ghost::client_id, Charge::ghost_id);
                }
                Case::NotToMiddle => {
                    o.related_through(Purchase::client_id, Charge::client_id);
                }
                Case::NotToParent => {
                    o.related_through(Purchase::other_id, Charge::purchase_id);
                }
                Case::Latest => {
                    o.related_through(Purchase::client_id, Charge::purchase_id)
                        .latest(Charge::amount);
                }
                Case::Far => {
                    o.related_through(Purchase::client_id, FarCharge::purchase_id);
                }
                Case::Tenancy => {
                    o.global();
                    o.related_through(Purchase::client_id, Charge::purchase_id);
                }
                Case::Valid => {
                    o.related_through(Purchase::client_id, Charge::purchase_id);
                }
            }
        }
    }

    #[model(table = "m44_boot_others")]
    #[derive(Admin)]
    pub struct Other {
        pub id: i64,
        pub name: String,
        pub team_id: i64,
    }

    #[backroom::resource]
    impl ModelResource for Other {
        fn options(o: &mut Options<Self>) {
            if CASE.get() == Case::Tenancy {
                o.tenant(Other::team_id);
            }
        }
    }

    #[model(table = "m44_boot_purchases")]
    #[derive(Admin)]
    pub struct Purchase {
        pub id: i64,
        pub client_id: i64,
        #[belongs_to]
        pub client: BelongsTo<Client>,
        pub other_id: i64,
        #[belongs_to]
        pub other: BelongsTo<Other>,
        pub team_id: i64,
    }

    #[backroom::resource]
    impl ModelResource for Purchase {
        fn options(o: &mut Options<Self>) {
            if CASE.get() == Case::Tenancy {
                o.tenant(Purchase::team_id);
            }
        }
    }

    /// An intermediate with no resource.
    #[model(table = "m44_boot_ghosts")]
    pub struct Ghost {
        pub id: i64,
        pub client_id: i64,
    }

    #[model(table = "m44_boot_charges")]
    #[derive(Admin)]
    pub struct Charge {
        pub id: i64,
        pub purchase_id: i64,
        #[belongs_to]
        pub purchase: BelongsTo<Purchase>,
        pub client_id: i64,
        #[belongs_to]
        pub client: BelongsTo<Client>,
        pub ghost_id: i64,
        pub amount: i64,
        pub team_id: i64,
    }

    #[backroom::resource]
    impl ModelResource for Charge {
        fn options(o: &mut Options<Self>) {
            if CASE.get() == Case::Tenancy {
                o.tenant(Charge::team_id);
            }
        }
    }

    /// A child on another connection than its intermediate.
    #[model(connection = "analytics", table = "m44_boot_far_charges")]
    #[derive(Admin)]
    pub struct FarCharge {
        pub id: i64,
        pub purchase_id: i64,
        #[belongs_to]
        pub purchase: BelongsTo<Purchase>,
        pub team_id: i64,
    }

    #[backroom::resource]
    impl ModelResource for FarCharge {
        fn options(o: &mut Options<Self>) {
            if CASE.get() == Case::Tenancy {
                o.global();
            }
        }
    }

    fn application(panel: BackroomPanel) -> ApplicationBuilder {
        crate::common::with_wire_contract(Application::configure())
            .for_testing(env!("CARGO_MANIFEST_DIR"))
            .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
            .with_providers(|providers| {
                providers.add(panel);
            })
    }

    fn panel() -> BackroomPanel {
        let panel = BackroomPanel::new("m44")
            .admin_roles(["admin"])
            .discover(module_path!());
        if CASE.get() == Case::Tenancy {
            panel.tenancy(Tenancy::claim("team_id"))
        } else {
            panel
        }
    }

    async fn boot_error(case: Case) -> String {
        CASE.set(case);
        application(panel())
            .create()
            .boot()
            .await
            .expect_err("booting should fail")
            .to_string()
    }

    fn has(error: &str, expected: &str) {
        assert!(error.contains(expected), "expected `{expected}` in: {error}");
    }

    #[laravel::test]
    async fn a_valid_declaration_boots() {
        CASE.set(Case::Valid);
        application(panel()).create().boot().await.expect("boots");
    }

    #[laravel::test]
    async fn the_path_runs_from_the_child_to_the_parent() {
        has(&boot_error(Case::Ghost).await, "has no registered resource");
        has(
            &boot_error(Case::NotToMiddle).await,
            "through tab `charges`: `client_id` isn't a relation of `charges` to `purchases`",
        );
        has(
            &boot_error(Case::NotToParent).await,
            "through tab `charges`: `other_id` isn't a relation of `purchases` to `clients`",
        );
    }

    #[laravel::test]
    async fn a_through_tab_is_never_a_latest_panel() {
        has(&boot_error(Case::Latest).await, "a through tab can't be a latest panel");
    }

    #[laravel::test]
    async fn the_path_stays_on_one_connection() {
        has(&boot_error(Case::Far).await, "connection");
    }

    #[laravel::test]
    async fn a_global_parent_never_reaches_a_tenants_rows() {
        has(
            &boot_error(Case::Tenancy).await,
            "resource `clients`: a global resource can't reach the tenant-bound `purchases` (a through tab)",
        );
    }
}
