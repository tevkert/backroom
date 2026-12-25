use crate::common;

use backroom::prelude::*;
use laravel::model::{BelongsTo, create, model};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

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
impl ModelResource for Order {
    fn options(o: &mut Options<Self>) {
        o.related(Refund::order_id);
        o.related(Refund::order_id).name("latest").latest(Refund::seq);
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
        f.field(Note::subject_type).filterable(true);
        f.field(Note::subject_id).filterable(true);
        f.field(Note::body).filterable(true);
        f.field(Note::id).read_roles(["admin"]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk", "porter"], Ops::READ)
    }
}

#[backroom::resource]
impl ModelResource for Refund {
    fn options(o: &mut Options<Self>) {
        o.default_sort(Refund::seq, Direction::Asc);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Refund::order_id).filterable(true);
        f.field(Refund::status)
            .filterable(true)
            .searchable(true)
            .read_roles(["admin", "clerk"]);
        f.field(Refund::id).filterable(true);
        f.field(Refund::seq).filterable(true);
    }

    fn filters() -> Filters<Self> {
        filters![Filter::new("min_seq", |n: i64| field(Refund::seq).ge(n)).agent()]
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

async fn seed(app: &Application) -> i64 {
    app.scope(async || {
        let o = create!(Order {
            r#ref: "o",
            product_id: None::<i64>
        })
        .await?
        .id;
        for (kind, subject, body, internal) in [
            ("product", o, "product note", false),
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
        for (status, seq) in [("open", 1_i64), ("closed", 2), ("open", 3)] {
            create!(Refund {
                order_id: Some(o),
                status: status,
                seq: seq
            })
            .await?;
        }
        Ok::<_, laravel::Error>(o)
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

#[laravel::test(app = app)]
async fn filters_stay_under_the_parent_and_tab(app: Application) {
    let o = seed(&app).await;
    let admin = token(&app, "user:1", &["admin"]).await;
    let path = |query: &str| format!("/resources/orders/records/{o}/tabs/{query}");
    for (query, expected) in [
        ("refunds?filter[seq][in]=1,2&filter[seq][in]=2,3", vec![2]),
        ("refunds?filter[min_seq]=2&q=open&filter[seq][ne]=2&sort=-seq", vec![3]),
        ("refunds?filter[order_id][null]=true", vec![]),
        ("open-refunds?filter[status]=closed", vec![]),
        ("latest?filter[seq][lt]=3", vec![2]),
        ("refunds?fields=&q=&page=&sort=seq", vec![1, 2, 3]),
        ("refunds?filter[status]=", vec![]),
    ] {
        let reply = get(&app, &admin, &path(query)).await;
        reply.assert_status(200);
        let page = reply.json();
        assert_eq!(
            page["total"],
            if query.starts_with("latest") { 2 } else { expected.len() },
            "{query} {page}"
        );
        assert_eq!(column(&page, "seq"), expected, "{query}");
    }
    for query in [
        "refunds?filter[order_id]=9999999",
        "notes?filter[subject_type]=product",
        "notes?filter[subject_id]=9999999",
        &format!("notes?filter[subject_id][ne]={o}"),
    ] {
        assert_eq!(get(&app, &admin, &path(query)).await.json()["total"], 0, "{query}");
    }
    for (query, status) in [
        ("missing?filter[seq]=2", 403),
        ("refunds?filter[unknown]=1", 403),
        ("refunds?filter[seq][bad]=1", 422),
        ("refunds?filter[seq][gt]=x", 422),
        ("refunds?view=x", 422),
        ("refunds?count=false", 422),
        ("refunds?cursor=x", 422),
        ("refunds?trashed=only", 422),
        ("refunds?filter[seq=2", 422),
    ] {
        get(&app, &admin, &path(query)).await.assert_status(status);
    }
    for (query, status) in [("filter[seq]=2", 404), ("filter[seq=2", 422), ("view=x", 422)] {
        get(
            &app,
            &admin,
            &format!("/resources/orders/records/99999999/tabs/refunds?{query}"),
        )
        .await
        .assert_status(status);
    }
    let auditor = token(&app, "user:4", &["auditor"]).await;
    get(&app, &auditor, &path("refunds?filter[status]=closed"))
        .await
        .assert_status(403);
    get(&app, &auditor, &path("open-refunds?filter[seq]=1"))
        .await
        .assert_status(403);
    let tabs = related(&get(&app, &admin, "/schema").await.json(), "orders");
    let tab = |name: &str| tabs.iter().find(|t| t["tab"] == name).unwrap();
    assert_eq!(tab("refunds")["view_all"], "filter[order_id][eq]={key}");
    assert_eq!(tab("latest")["view_all"], "filter[order_id][eq]={key}&sort=-seq");
    assert_eq!(
        tab("notes")["view_all"],
        "filter[subject_type][eq]=order&filter[subject_id][eq]={key}"
    );
    assert!(tab("open-refunds").get("view_all").is_none());
}

#[laravel::test(app = app)]
async fn tab_tools_keep_the_root_and_check_the_selected_child(app: Application) {
    let o = seed(&app).await;
    let admin = token(&app, "user:1", &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let tools = common::mcp_tools(&app, &admin_agent).await;
    let schema = &tools.iter().find(|t| t["name"] == "orders_tab").unwrap()["inputSchema"];
    for key in ["allOf", "anyOf", "oneOf", "if", "then", "else"] {
        assert!(schema.get(key).is_none());
    }
    assert_eq!(schema["required"], json!(["id", "tab"]));
    assert_eq!(schema["additionalProperties"], false);
    let props = &schema["properties"];
    assert_eq!(
        props["tab"]["enum"],
        json!(["refunds", "latest", "open-refunds", "newest-open", "notes"])
    );
    assert_eq!(
        props["tab"]["oneOf"][2],
        json!({"const":"open-refunds","title":"Open refund requests"})
    );
    assert_eq!(props["page"], json!({"type":"integer","minimum":1}));
    assert!(props["fields"].get("uniqueItems").is_none());
    for name in ["id", "per_page", "q", "sort", "fields", "filters"] {
        assert!(props.get(name).is_some());
    }
    for args in [
        json!({"id":o,"tab":"latest","page":1,"per_page":1}),
        json!({"id":o,"tab":"latest","sort":"","fields":["seq","seq"]}),
    ] {
        let page = common::mcp_call(&app, &admin_agent, "orders_tab", args).await;
        assert_eq!(page["data"][0]["seq"], 3, "{page}");
    }
    let page = common::mcp_call(
        &app,
        &admin_agent,
        "orders_tab",
        json!({"id":o,"tab":"refunds","sort":"-seq","q":"open","filters":{"seq":{"ne":1},"min_seq":2}}),
    )
    .await;
    assert_eq!(column(&page, "seq"), [3]);
    let clerk = token(&app, "user:2", &["clerk"]).await;
    let clerk_agent = common::agent_of(&app, &clerk).await;
    for name in ["notes", "refunds"] {
        let page = common::mcp_call(
            &app,
            &clerk_agent,
            "orders_tab",
            json!({"id":o,"tab":name,"filters":{"id":{"gt":0}}}),
        )
        .await;
        if name == "notes" {
            assert!(page.to_string().contains("can't filter"), "{page}");
        } else {
            assert_eq!(page["total"], 3, "{page}");
        }
    }
}
