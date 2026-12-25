//! Named filters (the operand table on both surfaces), relation options over MCP,
//! preset views, navigation badges, and default filters as a home link.

use crate::common;

use crate::common::token;
use backroom::prelude::*;
use laravel::model::{BelongsTo, model};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

#[model]
#[derive(Admin)]
pub struct Crew {
    pub id: i64,
    pub name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Crew {
    fn options(o: &mut Options<Self>) {
        o.badge(Tone::Neutral);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Crew::id);
        f.field(Crew::name);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["ops", "bot"], Ops::READ)
    }
}

/// Where a shipment is.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema, laravel::Enum,
)]
#[serde(rename_all = "snake_case")]
pub enum ShipmentStatus {
    Pending,
    Paid,
    Refunded,
}

#[model]
#[derive(Admin)]
pub struct Shipment {
    pub id: i64,
    pub number: String,
    pub status: ShipmentStatus,
    pub quantity: i64,
    pub customer_email: String,
    pub crew_id: Option<i64>,
    pub active: bool,
    pub specs: Option<serde_json::Value>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    #[belongs_to]
    pub crew: BelongsTo<Option<Crew>>,
}

#[backroom::resource]
impl ModelResource for Shipment {
    fn options(o: &mut Options<Self>) {
        o.default_filters(field(Shipment::active).eq(true));
        o.per_page([10, 25]);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Shipment::id);
        f.field(Shipment::number);
        f.field(Shipment::status);
        f.field(Shipment::quantity).filterable(true).sortable(true);
        f.field(Shipment::active);
        f.field(Shipment::crew_id);
        f.field(Shipment::customer_email).read_roles(["admin", "ops"]);
    }

    fn filters() -> Filters<Self> {
        filters![
            Filter::toggle("big", || field(Shipment::quantity).ge(10_i64))
                .label("Big")
                .agent()
                .default(true),
            Filter::new("min_quantity", |n: i64| field(Shipment::quantity).ge(n))
                .label("At least … items")
                .agent(),
            Filter::new("customer", |email: String| field(Shipment::customer_email).eq(email)).label("Customer email"),
            Filter::new("color", |color: String| {
                Clause::sql((Shipment::specs,), Shipment::specs.path("color").eq(color))
            }),
            Filter::new("statuses", |statuses: Vec<ShipmentStatus>| field(Shipment::status)
                .is_in(statuses))
            .agent(),
            Filter::new("numbers", |numbers: Vec<String>| field(Shipment::number).is_in(numbers)).agent(),
            // Reads `active` only for values its sample builds never try: refused at runtime.
            Filter::new("odd", |n: i64| {
                if n > 100 {
                    field(Shipment::active).eq(true)
                } else {
                    field(Shipment::quantity).eq(n)
                }
            })
            .roles(["chaos"]),
        ]
    }

    fn views() -> Views<Self> {
        views![
            View::new("unpaid", "Unpaid")
                .filter(field(Shipment::status).eq(ShipmentStatus::Pending))
                .sort(Shipment::quantity, Direction::Asc)
                .help("Placed but not paid yet.")
                .badge(Tone::Warning)
                .default()
                .agent(),
            View::new("refunded", "Refunded").filter(field(Shipment::status).eq(ShipmentStatus::Refunded)),
            View::new("mine", "Mine").filter_with((Shipment::crew_id,), |ctx: &AdminContext| {
                backroom::parse_human_actor_id(&ctx.actor.id)
                    .and_then(|id| id.as_i64())
                    .map(|id| field(Shipment::crew_id).eq(id))
            }),
        ]
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["ops", "bot", "pricing"], Ops::READ).scope(
            ["narrow"],
            Ops::LIST,
            field(Shipment::quantity).lt(50_i64),
        )
    }
}

fn app() -> Application {
    common::configure_with(
        BackroomPanel::new("m12-views")
            .admin_roles(["admin"])
            .discover(module_path!()),
    )
    .create()
}

const API: &str = "/api/admin/v2";

fn stamped(values: laravel::db::Values) -> laravel::db::Values {
    values
        .set(
            "created_at",
            "2026-01-01T00:00:00Z"
                .parse::<laravel::time::Timestamp>()
                .expect("timestamp"),
        )
        .set(
            "updated_at",
            "2026-01-01T00:00:00Z"
                .parse::<laravel::time::Timestamp>()
                .expect("timestamp"),
        )
}

async fn seed(app: &Application) {
    app.scope(async || -> laravel::Result<()> {
        for (id, name) in [(1_i64, "Alpha"), (2, "Bravo"), (3, "Charlie")] {
            laravel::db::table("crews")
                .insert(stamped(
                    laravel::db::Values::new().set("id", id).set("name", name.to_owned()),
                ))
                .await?;
        }
        let rows = [
            (
                "A-1",
                "pending",
                3,
                "a@x.example",
                Some(1),
                true,
                Some(r#"{"color":"red"}"#),
            ),
            ("A-2", "pending", 12, "b@x.example", Some(3), true, None),
            (
                "A,3",
                "paid",
                20,
                "c@x.example",
                Some(3),
                false,
                Some(r#"{"color":"blue"}"#),
            ),
            ("A\\4", "refunded", 60, "d@x.example", None, true, None),
        ];
        for (id, (number, status, quantity, email, crew, active, specs)) in (1_i64..).zip(rows) {
            laravel::db::table("shipments")
                .insert(stamped(
                    laravel::db::Values::new()
                        .set("id", id)
                        .set("number", number.to_owned())
                        .set("status", status.to_owned())
                        .set("quantity", quantity)
                        .set("customer_email", email.to_owned())
                        .set("crew_id", crew)
                        .set("active", active)
                        .set(
                            "specs",
                            specs.map(|text| serde_json::from_str::<serde_json::Value>(text).expect("specs")),
                        ),
                ))
                .await?;
        }
        common::sync_ids(&["crews", "shipments"]).await
    })
    .await
    .expect("seeded");
}

fn numbers(body: &Value) -> Vec<String> {
    body["data"]
        .as_array()
        .unwrap_or_else(|| panic!("rows: {body}"))
        .iter()
        .filter_map(|row| row["number"].as_str().map(str::to_owned))
        .collect()
}

async fn list(app: &Application, raw: &str, query: &str) -> laravel::testing::TestResponse {
    app.get(format!("{API}/resources/shipments?{query}")).token(raw).await
}

#[laravel::test(app = app)]
async fn named_filters_follow_the_operand_table_over_http(app: Application) {
    seed(&app).await;
    let admin = token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let pricing = token(&app, "user:pricing", ActorKind::Human, &["pricing"]).await;
    let ops = token(&app, "user:ops", ActorKind::Human, &["ops"]).await;

    for on in ["true", "1"] {
        let big = list(&app, &admin, &format!("filter[big]={on}&sort=id")).await;
        big.assert_ok();
        assert_eq!(numbers(&big.json()), ["A-2", "A,3", "A\\4"]);
    }
    let off = list(&app, &admin, "filter[big]=false").await;
    off.assert_status(422);
    assert_eq!(
        off.json()["error"]["fields"]["filter.big"][0],
        "This filter is on or absent."
    );
    let explicit = list(&app, &admin, "filter[big][eq]=true").await;
    explicit.assert_status(422);
    assert_eq!(
        explicit.json()["error"]["fields"]["filter.big"][0],
        "Named filters take one value: `filter[big]=…`."
    );
    let typed = list(&app, &admin, "filter[min_quantity]=20&sort=id").await.json();
    assert_eq!(numbers(&typed), ["A,3", "A\\4"]);
    list(&app, &admin, "filter[min_quantity]=lots").await.assert_status(422);

    // A filter over a column the actor can't read is unavailable: the same 403 as an unknown
    // name, malformed operand or not.
    for query in [
        "filter[customer]=a@x.example",
        "filter[customer][eq]=x",
        "filter[nope]=1",
    ] {
        let refused = list(&app, &pricing, query).await;
        refused.assert_forbidden();
        assert!(
            refused.json()["error"]["message"]
                .as_str()
                .expect("message")
                .starts_with("You can't filter by")
        );
    }
    let customer = list(&app, &ops, "filter[customer]=b@x.example").await.json();
    assert_eq!(numbers(&customer), ["A-2"]);

    // An opaque filter without `.roles` is for admins.
    list(&app, &ops, "filter[color]=red").await.assert_forbidden();
    let red = list(&app, &admin, "filter[color]=red").await.json();
    assert_eq!(numbers(&red), ["A-1"]);

    // Lists use the reversible comma encoding.
    let statuses = list(&app, &admin, "filter[statuses]=pending,refunded&sort=id")
        .await
        .json();
    assert_eq!(numbers(&statuses), ["A-1", "A-2", "A\\4"]);
    let escaped = list(&app, &admin, "filter[numbers]=A%5C%2C3,A%5C%5C4&sort=id")
        .await
        .json();
    assert_eq!(numbers(&escaped), ["A,3", "A\\4"], "{escaped}");
    let field_in = list(&app, &admin, "filter[quantity][in]=3,60&sort=id").await.json();
    assert_eq!(numbers(&field_in), ["A-1", "A\\4"]);

    // The API never applies defaults: the bare list is every row.
    let bare = list(&app, &admin, "").await.json();
    assert_eq!(bare["total"], 4);
}

#[laravel::test(app = app)]
async fn named_filters_follow_the_operand_table_over_mcp(app: Application) {
    seed(&app).await;
    let bot = token(&app, "agent:bot", ActorKind::Agent, &["bot"]).await;
    let call = |filters: Value| {
        let app = &app;
        let bot = bot.clone();
        async move { common::mcp_call(app, &bot, "shipments_list", json!({ "filters": filters })).await }
    };
    let big = call(json!({ "big": true })).await;
    assert_eq!(big["total"], 3, "{big}");
    let off = call(json!({ "big": false })).await;
    assert_eq!(
        off["error"]["fields"]["filter.big"][0], "This filter is on or absent.",
        "{off}"
    );
    let typed = call(json!({ "min_quantity": "20" })).await;
    assert_eq!(typed["error"]["code"], "validation_failed", "JSON stays typed: {typed}");
    let typed = call(json!({ "min_quantity": 20 })).await;
    assert_eq!(typed["total"], 2, "{typed}");
    let bare = call(json!({ "quantity": 5 })).await;
    assert_eq!(
        bare["error"]["fields"]["filters.quantity"][0], "Give each field an object of operators.",
        "{bare}"
    );
    let hidden = call(json!({ "customer": "a@x.example" })).await;
    assert_eq!(hidden["error"]["code"], "forbidden", "{hidden}");
    let explicit = call(json!({ "big": { "eq": true } })).await;
    assert_eq!(explicit["error"]["code"], "validation_failed", "{explicit}");

    let tools = common::mcp_tools(&app, &bot).await;
    let list = tools
        .iter()
        .find(|tool| tool["name"] == "shipments_list")
        .expect("shipments_list");
    let properties = &list["inputSchema"]["properties"];
    assert_eq!(properties["filters"]["properties"]["big"]["const"], true);
    assert!(properties["filters"]["properties"].get("customer").is_none());
    assert!(properties["filters"]["properties"].get("color").is_none());
    assert_eq!(properties["view"]["enum"], json!(["unpaid"]), "{properties}");
    assert_eq!(
        properties["view"]["oneOf"][0]["description"],
        "Placed but not paid yet."
    );
    assert!(
        list["description"]
            .as_str()
            .expect("description")
            .contains("The panel opens on view Unpaid."),
        "{list}"
    );
    let options = tools
        .iter()
        .find(|tool| tool["name"] == "shipments_options")
        .expect("shipments_options");
    assert_eq!(
        options["inputSchema"]["properties"]["field"]["enum"],
        json!(["crew_id"])
    );
    let picked = common::mcp_call(
        &app,
        &bot,
        "shipments_options",
        json!({ "field": "crew_id", "q": "rav" }),
    )
    .await;
    assert_eq!(picked["data"], json!([{ "value": 2, "label": "Bravo" }]), "{picked}");
}

#[laravel::test(app = app)]
async fn views_narrow_sort_and_count_in_scope(app: Application) {
    seed(&app).await;
    let admin = token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let unpaid = list(&app, &admin, "view=unpaid").await.json();
    assert_eq!(numbers(&unpaid), ["A-1", "A-2"], "the view's sort applies: {unpaid}");
    let sorted = list(&app, &admin, "view=unpaid&sort=-quantity").await.json();
    assert_eq!(numbers(&sorted), ["A-2", "A-1"], "an explicit sort wins");
    let chips = list(&app, &admin, "view=unpaid&filter[big]=true").await.json();
    assert_eq!(numbers(&chips), ["A-2"], "chips stay");
    list(&app, &admin, "view=nope").await.assert_forbidden();

    let counts = app.get(format!("{API}/resources/shipments/views")).token(&admin).await;
    counts.assert_ok();
    assert_eq!(counts.header("cache-control"), Some("private, no-store"));
    assert_eq!(
        counts.json()["data"],
        json!([
            { "name": "unpaid", "count": 2, "exact": true },
            { "name": "refunded", "count": 1, "exact": true },
        ]),
        "`mine` is hidden from a token without a user id"
    );
    let narrow = token(&app, "user:3", ActorKind::Human, &["narrow"]).await;
    let narrowed = app
        .get(format!("{API}/resources/shipments/views"))
        .token(&narrow)
        .await
        .json();
    assert_eq!(
        narrowed["data"],
        json!([
            { "name": "unpaid", "count": 2, "exact": true },
            { "name": "refunded", "count": 0, "exact": true },
            { "name": "mine", "count": 2, "exact": true },
        ]),
        "view counts follow the List scope"
    );
    let mine = list(&app, &narrow, "view=mine&sort=id").await.json();
    assert_eq!(numbers(&mine), ["A-2", "A,3"]);
    list(&app, &admin, "view=mine").await.assert_forbidden();
}

#[laravel::test(app = app)]
async fn manifests_publish_available_filters_views_badges_and_home(app: Application) {
    seed(&app).await;
    let admin = token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let pricing = token(&app, "user:pricing", ActorKind::Human, &["pricing"]).await;
    let schema = app.get(format!("{API}/schema")).token(&admin).await.json();
    let shipments = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == "shipments")
        .expect("shipments")
        .clone();
    assert_eq!(
        shipments["home"],
        "?view=unpaid&filter[big]=true&filter[active][eq]=true"
    );
    assert_eq!(shipments["badge"], json!({ "tone": "warning", "view": "unpaid" }));
    let views: Vec<&str> = shipments["views"]
        .as_array()
        .expect("views")
        .iter()
        .filter_map(|view| view["name"].as_str())
        .collect();
    assert_eq!(views, ["unpaid", "refunded"], "`mine` needs a user id");
    assert_eq!(shipments["scope_dynamic"], true, "a `filter_with` view revalidates");
    let filters: Vec<&str> = shipments["filters"]
        .as_array()
        .expect("filters")
        .iter()
        .filter_map(|filter| filter["name"].as_str())
        .collect();
    assert_eq!(
        filters,
        ["big", "min_quantity", "customer", "color", "statuses", "numbers"]
    );
    assert_eq!(shipments["filters"][0]["input_schema"]["const"], true);

    let schema = app.get(format!("{API}/schema")).token(&pricing).await.json();
    let shipments = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == "shipments")
        .expect("shipments")
        .clone();
    let filters: Vec<&str> = shipments["filters"]
        .as_array()
        .expect("filters")
        .iter()
        .filter_map(|filter| filter["name"].as_str())
        .collect();
    assert_eq!(filters, ["big", "min_quantity", "statuses", "numbers"]);

    let badges = app.get(format!("{API}/badges")).token(&admin).await;
    badges.assert_ok();
    assert_eq!(
        badges.json()["data"],
        json!({
            "crews": { "count": 3, "exact": true, "tone": "neutral", "view": null, "label": null },
            "shipments": { "count": 2, "exact": true, "tone": "warning", "view": "unpaid", "label": "Unpaid" },
        })
    );
    app.scope(async || {
        laravel::db::table("shipments")
            .filter(laravel::db::col("status").eq("pending"))
            .delete()
            .await
    })
    .await
    .expect("deleted");
    let badges = app.get(format!("{API}/badges")).token(&admin).await.json();
    assert!(badges["data"].get("shipments").is_none(), "0 gives no badge: {badges}");
}

#[laravel::test(app = app)]
async fn a_named_filter_built_outside_its_boot_columns_is_refused(app: Application) {
    seed(&app).await;
    let chaos = token(&app, "user:chaos", ActorKind::Human, &["admin", "chaos"]).await;
    list(&app, &chaos, "filter[odd]=12").await.assert_ok();
    let misbuilt = list(&app, &chaos, "filter[odd]=500").await;
    assert_eq!(misbuilt.status(), 500, "{}", misbuilt.text());
}

/// The tab counts of a list under chips and a search: each tab counts the rows its list would show
/// with the same chips and search, so a tab never promises rows its list then says aren't there.
#[laravel::test(app = app)]
async fn view_counts_follow_the_lists_chips_and_search(app: Application) {
    seed(&app).await;
    let admin = token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let views = async |query: &str| {
        let reply = app
            .get(format!("{API}/resources/shipments/views?{query}"))
            .token(&admin)
            .await;
        reply.assert_ok();
        reply.json()["data"].clone()
    };
    assert_eq!(
        views("filter[big]=true").await,
        json!([
            { "name": "unpaid", "count": 1, "exact": true },
            { "name": "refunded", "count": 1, "exact": true },
        ]),
        "a named filter narrows every tab"
    );
    assert_eq!(
        views("filter[active][eq]=false").await,
        json!([
            { "name": "unpaid", "count": 0, "exact": true },
            { "name": "refunded", "count": 0, "exact": true },
        ]),
        "a column chip narrows every tab"
    );
    assert_eq!(
        views("q=A-2").await,
        json!([
            { "name": "unpaid", "count": 1, "exact": true },
            { "name": "refunded", "count": 0, "exact": true },
        ]),
        "the search narrows every tab"
    );
    assert_eq!(
        views("filter[active][eq]=true&sort=-quantity&page=2&per_page=10&view=refunded").await,
        views("filter[active][eq]=true").await,
        "sort, paging and the current view don't change a tab's count"
    );

    // Every tab's count is the list's count on that tab with the same chips and search.
    for query in [
        "filter[big]=true",
        "filter[quantity][lt]=20",
        "q=A",
        "filter[statuses]=pending,refunded&q=A",
    ] {
        let counts = views(query).await;
        for entry in counts.as_array().expect("counts") {
            let view = entry["name"].as_str().expect("a view");
            let counted = app
                .get(format!("{API}/resources/shipments/count?{query}&view={view}"))
                .token(&admin)
                .await
                .json();
            assert_eq!(entry["count"], counted["total"], "{query} on {view}");
        }
    }
}

/// A chip or search the list refuses is refused by the tab counts too, with the same status,
/// rather than counted without it.
#[laravel::test(app = app)]
async fn view_counts_refuse_what_the_list_refuses(app: Application) {
    seed(&app).await;
    let admin = token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let pricing = token(&app, "user:pricing", ActorKind::Human, &["pricing"]).await;
    for (who, query) in [
        (&admin, "filter[nope][eq]=1"),
        (&admin, "filter[quantity][zz]=1"),
        (&admin, "filter[quantity][ge]=lots"),
        (&admin, "filter[min_quantity]=lots"),
        (&pricing, "filter[customer_email][eq]=a@x.example"),
        (&pricing, "filter[customer]=a@x.example"),
        (&admin, "filter[odd]=1"),
    ] {
        let listed = list(&app, who, query).await;
        let counted = app
            .get(format!("{API}/resources/shipments/views?{query}"))
            .token(who)
            .await;
        assert!(
            listed.status().is_client_error(),
            "the list refuses {query}: {}",
            listed.status()
        );
        assert_eq!(counted.status(), listed.status(), "{query}: {}", counted.text());
        assert_eq!(
            counted.json()["error"]["code"],
            listed.json()["error"]["code"],
            "{query}"
        );
    }
}
