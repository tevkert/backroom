//! Related tabs: polymorphic tabs (a
//! text id column bound as text), filtered tabs and latest panels read through the tab route, the
//! route's refusals, and MCP's `{slug}_tab`. Row 14 is a boot error, in `m28b_boot`.

use crate::common;

use backroom::prelude::*;
use laravel::model::{BelongsTo, create, model};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

#[model(table = "m28b_products")]
#[derive(Admin)]
pub struct Product {
    pub id: i64,
    pub name: String,
    pub supplier_id: Option<i64>,
}

#[model(table = "m28b_orders")]
#[derive(Admin)]
pub struct Order {
    pub id: i64,
    pub r#ref: String,
    pub product_id: Option<i64>,
}

#[model(table = "m28b_notes")]
#[derive(Admin)]
pub struct Note {
    pub id: i64,
    pub subject_type: String,
    pub subject_id: String,
    pub body: String,
    pub internal: bool,
}

#[model(table = "m28b_refunds")]
#[derive(Admin)]
pub struct Refund {
    pub id: i64,
    pub order_id: Option<i64>,
    #[belongs_to]
    pub order: BelongsTo<Option<Order>>,
    pub status: String,
    pub seq: i64,
}

#[backroom::resource]
impl ModelResource for Product {
    fn options(o: &mut Options<Self>) {
        o.related_morph("notes", Note::subject_type, "product", Note::subject_id)
            .filter(field(Note::internal).eq(false))
            .columns((Note::body,));
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk", "porter"], Ops::READ)
    }
}

#[backroom::resource]
impl ModelResource for Order {
    fn options(o: &mut Options<Self>) {
        o.related(Refund::order_id);
        o.related(Refund::order_id)
            .name("open-refunds")
            .label("Open refund requests")
            .filter(field(Refund::status).eq("open"));
        o.related(Refund::order_id)
            .name("newest-open")
            .latest(Refund::seq)
            .filter(field(Refund::status).eq("open"));
        o.related_morph("notes", Note::subject_type, "order", Note::subject_id);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk", "porter", "auditor"], Ops::READ)
    }
}

#[backroom::resource]
impl ModelResource for Note {
    fn fields(f: &mut Fields<Self>) {
        f.field(Note::subject_type).read_roles(["admin", "porter"]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk", "porter"], Ops::READ)
    }
}

#[backroom::resource]
impl ModelResource for Refund {
    fn fields(f: &mut Fields<Self>) {
        f.field(Refund::order_id).filterable(true);
        f.field(Refund::status).read_roles(["admin", "clerk"]);
    }

    fn policy() -> Policy<Self> {
        // The porter reads orders and notes, never refunds; the auditor reads refunds without
        // their status.
        Policy::admins().allow(["clerk", "auditor"], Ops::READ)
    }
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

/// The ids the tests read: product `p` and order `o` share the key text in notes' `subject_id`.
struct Seeded {
    p: i64,
    o: i64,
}

async fn seed(app: &Application) -> Seeded {
    app.scope(async || {
        let p = create!(Product {
            name: "p",
            supplier_id: None::<i64>
        })
        .await?
        .id;
        let o = create!(Order {
            r#ref: "o",
            product_id: None::<i64>
        })
        .await?
        .id;
        for (kind, subject, body, internal) in [
            ("product", p, "product note", false),
            ("product", p, "product secret", true),
            ("order", o, "order note", false),
            ("order", o + 1000, "another order", false),
        ] {
            create!(Note {
                subject_type: kind,
                subject_id: subject.to_string(),
                body: body,
                internal: internal
            })
            .await?;
        }
        for (status, seq) in [("open", 1_i64), ("closed", 3), ("open", 2)] {
            create!(Refund {
                order_id: Some(o),
                status: status,
                seq: seq
            })
            .await?;
        }
        Ok::<_, laravel::Error>(Seeded { p, o })
    })
    .await
    .expect("seeded")
}

async fn token(app: &Application, id: &str, roles: &[&str]) -> String {
    common::token(app, id, ActorKind::Human, roles).await
}

async fn get(app: &Application, token: &str, path: &str) -> laravel::testing::TestResponse {
    app.get(format!("{API}{path}")).token(token).await
}

fn related(schema: &Value, slug: &str) -> Vec<Value> {
    schema["resources"]
        .as_array()
        .and_then(|resources| resources.iter().find(|resource| resource["slug"] == slug))
        .and_then(|resource| resource["related"].as_array().cloned())
        .unwrap_or_default()
}

fn column(page: &Value, name: &str) -> Vec<Value> {
    page["data"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row[name].clone())
        .collect()
}

/// Each list has its id and kind; morph and filtered lists say they read the tab route, and
/// a filtered latest panel publishes its sort, not a child-list query.
#[laravel::test(app = app)]
async fn tabs_are_published_with_ids_and_kinds(app: Application) {
    let admin = token(&app, "user:1", &["admin"]).await;
    let schema = get(&app, &admin, "/schema").await.json();
    let lists = related(&schema, "orders");
    let summary: Vec<(Value, Value, Value)> = lists
        .iter()
        .map(|list| (list["tab"].clone(), list["kind"].clone(), list["via_tab"].clone()))
        .collect();
    assert_eq!(
        summary,
        [
            (json!("refunds"), json!("has_many"), Value::Null),
            (json!("open-refunds"), json!("has_many"), json!(true)),
            (json!("newest-open"), json!("latest"), json!(true)),
            (json!("notes"), json!("morph"), json!(true)),
        ],
        "{lists:?}"
    );
    assert!(lists[3].get("view_all").is_none());
    let latest = &lists[2];
    assert_eq!(latest["sort"], "-seq");
    assert!(latest.get("query_template").is_none(), "{latest}");
    assert_eq!(lists[0]["key"], "related.refunds.order_id", "a plain tab keeps its key");
    assert_eq!(lists[1]["key"], "tab.open-refunds");
    assert_eq!(lists[1]["label"], "Open refund requests");
}

/// A morph tab matches the discriminator and binds the integer key as text (on PostgreSQL
/// a `varchar = bigint` comparison would fail), and its static clause applies.
#[laravel::test(app = app)]
async fn morph_tabs_bind_the_key_and_the_discriminator(app: Application) {
    let ids = seed(&app).await;
    let admin = token(&app, "user:1", &["admin"]).await;
    let page = get(
        &app,
        &admin,
        &format!("/resources/products/records/{}/tabs/notes", ids.p),
    )
    .await;
    page.assert_ok();
    let page = page.json();
    assert_eq!(column(&page, "body"), [json!("product note")], "{page}");
    assert_eq!(page["total"], 1);
    let orders = get(&app, &admin, &format!("/resources/orders/records/{}/tabs/notes", ids.o))
        .await
        .json();
    assert_eq!(column(&orders, "body"), [json!("order note")], "{orders}");
}

/// A filtered tab and a filtered latest panel never show a child the filter
/// excludes, even the newest one.
#[laravel::test(app = app)]
async fn filtered_tabs_and_latest_panels_exclude_filtered_rows(app: Application) {
    let ids = seed(&app).await;
    let admin = token(&app, "user:1", &["admin"]).await;
    let open = get(
        &app,
        &admin,
        &format!("/resources/orders/records/{}/tabs/open-refunds?sort=seq", ids.o),
    )
    .await
    .json();
    assert_eq!(column(&open, "seq"), [json!(1), json!(2)], "{open}");
    assert_eq!(open["total"], 2);
    let newest = get(
        &app,
        &admin,
        &format!(
            "/resources/orders/records/{}/tabs/newest-open?sort=-seq&per_page=1",
            ids.o
        ),
    )
    .await
    .json();
    assert_eq!(column(&newest, "seq"), [json!(2)], "not the closed seq 3: {newest}");
    let all = get(
        &app,
        &admin,
        &format!("/resources/orders/records/{}/tabs/refunds", ids.o),
    )
    .await
    .json();
    assert_eq!(all["total"], 3, "the plain tab is served too");
}

/// A tab whose discriminator, predicate column or child `List` the viewer lacks
/// is hidden and `403` on the route (as an unknown tab); another parameter is a `422`; a parent
/// outside `Get` is a `404`.
#[laravel::test(app = app)]
async fn refused_tab_reads(app: Application) {
    let ids = seed(&app).await;
    let clerk = token(&app, "user:2", &["clerk"]).await;
    let porter = token(&app, "user:3", &["porter"]).await;
    let admin = token(&app, "user:1", &["admin"]).await;

    // The clerk can't read notes' discriminator: no notes tab, and the route says so.
    let schema = get(&app, &clerk, "/schema").await.json();
    let tabs: Vec<Value> = related(&schema, "orders")
        .iter()
        .map(|list| list["tab"].clone())
        .collect();
    assert_eq!(tabs, [json!("refunds"), json!("open-refunds"), json!("newest-open")]);
    // The porter reads notes but not refunds (no child `List`).
    let schema = get(&app, &porter, "/schema").await.json();
    let tabs: Vec<Value> = related(&schema, "orders")
        .iter()
        .map(|list| list["tab"].clone())
        .collect();
    assert_eq!(tabs, [json!("notes")]);
    let expected = |tab: &str| format!("You can't read `{tab}`.");
    for (raw, tab) in [
        (&clerk, "notes"),
        (&porter, "open-refunds"),
        (&porter, "refunds"),
        (&admin, "nope"),
    ] {
        let reply = get(&app, raw, &format!("/resources/orders/records/{}/tabs/{tab}", ids.o)).await;
        reply.assert_status(403);
        assert_eq!(reply.json()["error"]["message"], expected(tab), "{tab}");
    }
    get(
        &app,
        &admin,
        &format!("/resources/orders/records/{}/tabs/refunds?filter[status]=open", ids.o),
    )
    .await
    .assert_status(403);
    for query in ["view=x", "trashed=with", "count=false"] {
        let reply = get(
            &app,
            &admin,
            &format!("/resources/orders/records/{}/tabs/refunds?{query}", ids.o),
        )
        .await;
        reply.assert_status(422);
    }
    get(&app, &admin, "/resources/orders/records/999999/tabs/refunds")
        .await
        .assert_status(404);
}

/// A tab whose static clause reads a column the viewer can't read is hidden and `403`,
/// while the plain tab over the same child stays.
#[laravel::test(app = app)]
async fn a_tab_reading_an_unreadable_predicate_column_is_hidden(app: Application) {
    let ids = seed(&app).await;
    let auditor = token(&app, "user:4", &["auditor"]).await;
    let schema = get(&app, &auditor, "/schema").await.json();
    let tabs: Vec<Value> = related(&schema, "orders")
        .iter()
        .map(|list| list["tab"].clone())
        .collect();
    assert_eq!(tabs, [json!("refunds")]);
    get(
        &app,
        &auditor,
        &format!("/resources/orders/records/{}/tabs/refunds", ids.o),
    )
    .await
    .assert_ok();
    for tab in ["open-refunds", "newest-open"] {
        get(
            &app,
            &auditor,
            &format!("/resources/orders/records/{}/tabs/{tab}", ids.o),
        )
        .await
        .assert_status(403);
    }
}

/// MCP: `{slug}_tab` lists the published tab ids and reads a page.
#[laravel::test(app = app)]
async fn mcp_reads_a_tab(app: Application) {
    let ids = seed(&app).await;
    let admin = token(&app, "user:1", &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let tools = common::mcp_tools(&app, &admin_agent).await;
    let tool = tools
        .iter()
        .find(|tool| tool["name"] == "orders_tab")
        .expect("orders_tab");
    assert_eq!(
        tool["inputSchema"]["properties"]["tab"]["enum"],
        json!(["refunds", "open-refunds", "newest-open", "notes"]),
        "{tool}"
    );
    let page = common::mcp_call(
        &app,
        &admin_agent,
        "orders_tab",
        json!({ "id": ids.o, "tab": "open-refunds" }),
    )
    .await;
    assert_eq!(page["total"], 2, "{page}");
    let clerk = token(&app, "user:2", &["clerk"]).await;
    let clerk_agent = common::agent_of(&app, &clerk).await;
    let tools = common::mcp_tools(&app, &clerk_agent).await;
    let tool = tools
        .iter()
        .find(|tool| tool["name"] == "orders_tab")
        .expect("orders_tab");
    assert!(
        !tool["inputSchema"]["properties"]["tab"]["enum"]
            .as_array()
            .is_some_and(|tabs| tabs.contains(&json!("notes"))),
        "{tool}"
    );
}

#[path = "../../../backroom-contract/tests/support/openapi.rs"]
mod openapi;

#[laravel::test(app = app)]
async fn openapi_tab_paths_match_live_requests(app: Application) {
    let ids = seed(&app).await;
    let admin = token(&app, "user:1", &["admin"]).await;
    let run = app
        .command("backroom:openapi --surface api --kind human --role admin")
        .await;
    run.assert_successful();
    let doc = openapi::Document::new(serde_json::from_str(run.output()).unwrap());
    doc.structure();
    let paths = &doc.doc["paths"];
    for path in paths.as_object().unwrap().keys() {
        assert!(
            !path.contains("/tabs/tab.") && !path.contains("/tabs/related."),
            "{path}"
        );
    }
    for (tab, total) in [("open-refunds", 2), ("refunds", 3)] {
        assert!(paths[format!("/resources/orders/records/{{id}}/tabs/{tab}")]["get"].is_object());
        let path = format!("/resources/orders/records/{}/tabs/{tab}", ids.o);
        let op = doc.request("GET", &format!("{API}{path}"), &[], None, false);
        let reply = get(&app, &admin, &path).await;
        reply.assert_ok();
        assert_eq!(reply.json()["total"], total);
        doc.reply(op, 200, reply.header("content-type").unwrap(), reply.text().as_bytes());
    }
}
