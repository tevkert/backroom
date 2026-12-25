//! Options: static `.choices(..)`, and
//! option providers (`options_with`) on a field, a list filter and a board filter: the routes, the
//! checks on writes, list filters and board items, memoisation, and the run-time refusals with
//! the provider's call count (the boot errors are in `m28b_boot`).

use std::collections::HashMap;
use std::sync::Mutex;

use crate::common;

use backroom::prelude::*;
use laravel::model::{create, model};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

#[model(table = "m28b_tickets")]
#[derive(Admin)]
pub struct Ticket {
    pub id: i64,
    pub title: String,
    pub priority: i64,
    pub warehouse: Option<String>,
    pub owner_id: Option<i64>,
}

/// Provider calls by provider and actor (each test acts as its own users, so counts don't mix).
static CALLS: Mutex<Option<HashMap<(String, String), usize>>> = Mutex::new(None);

fn called(provider: &str, ctx: &AdminContext) {
    let mut calls = CALLS.lock().expect("calls");
    *calls
        .get_or_insert_with(HashMap::new)
        .entry((provider.to_owned(), ctx.actor.id.clone()))
        .or_default() += 1;
}

fn calls(provider: &str, actor: &str) -> usize {
    CALLS
        .lock()
        .expect("calls")
        .as_ref()
        .and_then(|calls| calls.get(&(provider.to_owned(), actor.to_owned())).copied())
        .unwrap_or_default()
}

async fn warehouses(ctx: &AdminContext) -> backroom::Result<Vec<(String, String)>> {
    called("warehouses", ctx);
    // An actor whose provider misbehaves.
    match ctx.actor.id.as_str() {
        "user:many" => return Ok((0..201).map(|n| (format!("w{n}"), format!("W{n}"))).collect()),
        "user:twice" => return Ok(vec![("north".into(), "North".into()), ("north".into(), "Again".into())]),
        _ => {}
    }
    Ok(vec![
        ("north".into(), "North hub".into()),
        ("south".into(), "South hub".into()),
    ])
}

/// The warehouses another filter offers, read through the panel (a provider that asks another).
async fn relayed(ctx: &AdminContext) -> backroom::Result<Vec<(String, String)>> {
    let registry = laravel::container::resolve::<backroom::PanelRegistry>()
        .await
        .map_err(backroom::BackroomError::from_laravel)?;
    let rt = registry.get(ctx.panel()).expect("the panel");
    let offered = backroom::filters::filter_options(rt, ctx, "tickets", "in_warehouse", None, 10).await?;
    Ok(offered
        .into_iter()
        .map(|choice| (choice.value.as_str().unwrap_or_default().to_owned(), choice.label))
        .collect())
}

async fn owners(ctx: &AdminContext) -> backroom::Result<Vec<(i64, &'static str)>> {
    called("owners", ctx);
    Ok(vec![(7, "Ann"), (9, "Bob")])
}

async fn sites(ctx: &AdminContext) -> backroom::Result<Vec<Choice>> {
    called("sites", ctx);
    Ok(vec![Choice::new("ams", "Amsterdam"), Choice::new("ber", "Berlin")])
}

#[backroom::resource]
impl ModelResource for Ticket {
    fn fields(f: &mut Fields<Self>) {
        f.field(Ticket::priority)
            .choices([(0, "Low"), (1, "Normal"), (2, "High")]);
        f.field(Ticket::warehouse).options_with(warehouses);
        f.field(Ticket::owner_id).options_with(owners);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["viewer"], Ops::READ)
            .allow(["writer"], Ops::UPDATE)
    }

    fn filters() -> Filters<Self> {
        filters![
            Filter::new("in_warehouse", |w: String| backroom::prelude::field(Ticket::warehouse)
                .eq(w))
            .options_with(warehouses)
            .agent(),
            Filter::new("in_warehouses", |w: Vec<String>| backroom::prelude::field(
                Ticket::warehouse
            )
            .is_in(w))
            .options_with(warehouses)
            .agent(),
            Filter::new("titled", |t: String| backroom::prelude::field(Ticket::title).eq(t)),
            Filter::new("relayed", |w: String| backroom::prelude::field(Ticket::warehouse).eq(w))
                .options_with(relayed)
                .agent(),
        ]
    }
}

/// The same tickets, whose warehouse defaults to one the provider doesn't offer.
#[model(table = "m28b_tickets")]
#[derive(Admin)]
pub struct Stock {
    pub id: i64,
    pub title: String,
    pub priority: i64,
    pub warehouse: Option<String>,
}

#[backroom::resource]
impl ModelResource for Stock {
    fn options(o: &mut Options<Self>) {
        o.slug("stocks");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Stock::priority).default(0);
        f.field(Stock::warehouse).options_with(warehouses).default("west");
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// Echoes the board's site values.
#[backroom::widget(roles("admin"), filters("site"))]
async fn echo_site(_: &AdminContext, q: WidgetQuery) -> backroom::Result<KeyValueData> {
    Ok(KeyValueData::new().entry("sites", q.filters().values("site").join(","), None))
}

/// Another item reading the site, so a board-level request has two.
#[backroom::widget(roles("admin"), filters("site"))]
async fn echo_site_too(_: &AdminContext, q: WidgetQuery) -> backroom::Result<KeyValueData> {
    Ok(KeyValueData::new().entry("sites", q.filters().values("site").join(","), None))
}

/// The only reader of `vault`: a role the tests' admins don't hold.
#[backroom::widget(roles("boss"), filters("vault"))]
async fn vault_only(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(1))
}

async fn depots(ctx: &AdminContext) -> backroom::Result<Vec<Choice>> {
    called("depots", ctx);
    Ok(vec![Choice::new("ams", "Amsterdam"), Choice::new("ber", "Berlin")])
}

/// Echoes the board's depot values.
#[backroom::widget(roles("admin"), filters("depot"))]
async fn echo_depot(_: &AdminContext, q: WidgetQuery) -> backroom::Result<KeyValueData> {
    Ok(KeyValueData::new().entry("depots", q.filters().values("depot").join(","), None))
}

/// A dynamic filter's default: the values the provider offers apply, in its order (`par` isn't
/// offered).
fn depot() -> BoardFilter {
    BoardFilter::select("depot", "Depot")
        .options_with(depots)
        .multiple()
        .default(["par", "ber", "ams"])
}

fn site() -> BoardFilter {
    BoardFilter::select("site", "Site").options_with(sites).multiple()
}

fn vault() -> BoardFilter {
    BoardFilter::select("vault", "Vault").options_with(sites)
}

fn app() -> Application {
    common::configure_with(
        common::panel()
            .discover(module_path!())
            .dashboard(|d| {
                d.filter(site())
                    .filter(vault())
                    .filter(depot())
                    .widget(echo_site)
                    .widget(echo_site_too)
                    .widget(echo_depot)
                    .widget(vault_only)
                    .rest()
            })
            .page(
                Page::new("ops", "Ops")
                    .filter(site())
                    .filter(vault())
                    .widget(echo_site)
                    .widget(vault_only),
            ),
    )
    .create()
}

fn field<'a>(schema: &'a Value, name: &str) -> &'a Value {
    schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == "tickets")
        .and_then(|resource| resource["fields"].as_array())
        .and_then(|fields| fields.iter().find(|field| field["x-admin"]["name"] == name))
        .expect("the field")
}

/// Integer choices publish values and labels, and writes take only those values.
#[laravel::test(app = app)]
async fn choices_label_integer_values_and_refuse_others(app: Application) {
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let schema = app.get(format!("{API}/schema")).token(&admin).await;
    schema.assert_ok();
    let schema = schema.json();
    let priority = field(&schema, "priority");
    assert_eq!(priority["enum"], json!([0, 1, 2]), "{priority}");
    assert_eq!(
        priority["oneOf"],
        json!([
            { "const": 0, "title": "Low" },
            { "const": 1, "title": "Normal" },
            { "const": 2, "title": "High" },
        ]),
        "{priority}"
    );

    let refused = app
        .post(format!("{API}/resources/tickets"))
        .token(&admin)
        .json(json!({ "title": "a", "priority": 5 }))
        .await;
    refused.assert_status(422);
    assert_eq!(
        refused.json()["error"]["fields"]["priority"][0],
        "Must be one of: 0 (Low), 1 (Normal), 2 (High).",
        "{}",
        refused.json()
    );
    app.post(format!("{API}/resources/tickets"))
        .token(&admin)
        .json(json!({ "title": "b", "priority": 2 }))
        .await
        .assert_status(201);
}

async fn token(app: &Application, id: &str, roles: &[&str]) -> String {
    common::token(app, id, ActorKind::Human, roles).await
}

async fn get(app: &Application, token: &str, path: &str) -> laravel::testing::TestResponse {
    app.get(format!("{API}{path}")).token(token).await
}

/// A field's provider options publish `dynamic`, are served (typed, searched) by `/options`,
/// and checked on create; one provider call per request.
#[laravel::test(app = app)]
async fn field_options_are_served_and_checked_on_create(app: Application) {
    let admin = token(&app, "user:field-admin", &["admin"]).await;
    let schema = get(&app, &admin, "/schema").await.json();
    assert_eq!(field(&schema, "warehouse")["x-admin"]["options"], "dynamic");
    assert_eq!(field(&schema, "owner_id")["x-admin"]["options"], "dynamic");

    let served = get(&app, &admin, "/resources/tickets/options?field=warehouse&q=south").await;
    served.assert_ok();
    assert_eq!(
        served.json()["data"],
        json!([{ "value": "south", "label": "South hub" }])
    );
    let typed = get(&app, &admin, "/resources/tickets/options?field=owner_id")
        .await
        .json();
    assert_eq!(
        typed["data"],
        json!([{ "value": 7, "label": "Ann" }, { "value": 9, "label": "Bob" }])
    );

    let before = calls("warehouses", "user:field-admin");
    let refused = app
        .post(format!("{API}/resources/tickets"))
        .token(&admin)
        .json(json!({ "title": "a", "priority": 0, "warehouse": "east", "owner_id": 8 }))
        .await;
    refused.assert_status(422);
    let error = refused.json()["error"].clone();
    assert_eq!(
        error["fields"]["warehouse"][0], "Pick one of the offered values.",
        "{error}"
    );
    assert_eq!(
        error["fields"]["owner_id"][0], "Pick one of the offered values.",
        "{error}"
    );
    assert_eq!(calls("warehouses", "user:field-admin"), before + 1, "once per request");

    for body in [
        json!({ "title": "b", "priority": 0, "warehouse": "north", "owner_id": 9 }),
        json!({ "title": "c", "priority": 0, "warehouse": null, "owner_id": null }),
        json!({ "title": "d", "priority": 0 }),
    ] {
        let created = app
            .post(format!("{API}/resources/tickets"))
            .token(&admin)
            .json(body.clone())
            .await;
        created.assert_status(201);
    }
}

/// On update a value is checked only when it changes, so a stored value no longer offered
/// doesn't block an unrelated edit.
#[laravel::test(app = app)]
async fn an_update_checks_only_a_changed_value(app: Application) {
    let admin = token(&app, "user:update-admin", &["admin"]).await;
    let id = app
        .scope(async || {
            create!(Ticket {
                title: "old",
                priority: 0_i64,
                warehouse: Some("retired".to_owned()),
                owner_id: None::<i64>
            })
            .await
            .map(|ticket| ticket.id)
        })
        .await
        .expect("seeded");
    let writer = token(&app, "user:blind-options", &["writer"]).await;
    for suffix in ["/dry-run", ""] {
        for value in ["retired", "gone"] {
            let response = app
                .patch(format!("{API}/resources/tickets/records/{id}{suffix}"))
                .token(&writer)
                .json(json!({"warehouse":value}))
                .await;
            response.assert_status(422);
            assert_eq!(
                response.json()["error"]["fields"]["warehouse"][0],
                "Pick one of the offered values."
            );
        }
        let response = app
            .patch(format!("{API}/resources/tickets/records/{id}{suffix}"))
            .token(&writer)
            .json(json!({"title":"blind"}))
            .await;
        assert!(response.status().is_success(), "{}", response.text());
    }
    let patch = async |body: Value| {
        app.patch(format!("{API}/resources/tickets/records/{id}"))
            .token(&admin)
            .json(body)
            .await
    };
    patch(json!({ "title": "renamed", "warehouse": "retired" }))
        .await
        .assert_ok();
    let refused = patch(json!({ "warehouse": "gone" })).await;
    refused.assert_status(422);
    assert_eq!(
        refused.json()["error"]["fields"]["warehouse"][0],
        "Pick one of the offered values."
    );
    patch(json!({ "warehouse": "south" })).await.assert_ok();
    patch(json!({ "warehouse": null })).await.assert_ok();
}

/// A list filter's options route, and its operands checked against the provider (`422` on
/// `filter.<name>`, each list element), once per request.
#[laravel::test(app = app)]
async fn filter_options_are_served_and_operands_checked(app: Application) {
    let admin = token(&app, "user:filter-admin", &["admin"]).await;
    let schema = get(&app, &admin, "/schema").await.json();
    let filters = schema["resources"]
        .as_array()
        .and_then(|resources| resources.iter().find(|resource| resource["slug"] == "tickets"))
        .map(|resource| resource["filters"].clone())
        .expect("filters");
    let dynamic: Vec<&str> = filters
        .as_array()
        .expect("filters")
        .iter()
        .filter(|filter| filter["options"] == "dynamic")
        .filter_map(|filter| filter["name"].as_str())
        .collect();
    assert_eq!(dynamic, ["in_warehouse", "in_warehouses", "relayed"]);

    let served = get(&app, &admin, "/resources/tickets/filters/in_warehouse/options?limit=1").await;
    served.assert_ok();
    assert_eq!(
        served.json()["data"],
        json!([{ "value": "north", "label": "North hub" }])
    );

    get(&app, &admin, "/resources/tickets?filter[in_warehouse]=north")
        .await
        .assert_ok();
    get(&app, &admin, "/resources/tickets?filter[in_warehouses]=north,south")
        .await
        .assert_ok();
    let before = calls("warehouses", "user:filter-admin");
    for query in ["filter[in_warehouse]=east", "filter[in_warehouses]=north,east"] {
        let refused = get(&app, &admin, &format!("/resources/tickets?{query}")).await;
        refused.assert_status(422);
        let name = query.split(['[', ']']).nth(1).expect("name");
        assert!(
            refused.json()["error"]["fields"][format!("filter.{name}")].is_array(),
            "{query}: {}",
            refused.json()
        );
    }
    assert_eq!(calls("warehouses", "user:filter-admin"), before + 2, "once per request");
}

/// An options route for a field the actor can't write, a filter without `List`, an
/// unknown or provider-less one, and a board filter outside the viewer's visible filters: refused
/// before the provider runs (zero calls).
#[laravel::test(app = app)]
async fn refused_options_routes_never_run_the_provider(app: Application) {
    let viewer = token(&app, "user:viewer", &["viewer"]).await;
    let nobody = token(&app, "user:nobody", &["nobody"]).await;
    let admin = token(&app, "user:refusal-admin", &["admin"]).await;

    // The viewer reads tickets but writes none: no field options (as an unknown field).
    let field = get(&app, &viewer, "/resources/tickets/options?field=warehouse").await;
    field.assert_status(403);
    // …and may list them, so the filter options are served.
    get(&app, &viewer, "/resources/tickets/filters/in_warehouse/options")
        .await
        .assert_ok();
    assert_eq!(calls("warehouses", "user:viewer"), 1, "only the served filter");

    for path in [
        "/resources/tickets/filters/in_warehouse/options",
        "/resources/tickets/filters/nope/options",
        "/resources/nope/filters/in_warehouse/options",
    ] {
        get(&app, &nobody, path).await.assert_status(404);
    }
    for path in [
        "/resources/tickets/filters/titled/options",
        "/filters/vault/options",
        "/filters/nope/options",
        "/pages/ops/filters/vault/options",
        "/pages/nope/filters/site/options",
    ] {
        let reply = get(&app, &admin, path).await;
        reply.assert_status(404);
    }
    assert_eq!(calls("warehouses", "user:nobody"), 0);
    assert_eq!(
        calls("sites", "user:refusal-admin"),
        0,
        "a hidden filter on a visible page"
    );
    let visible = get(&app, &admin, "/filters/site/options?q=ber").await;
    visible.assert_ok();
    assert_eq!(visible.json()["data"], json!([{ "value": "ber", "label": "Berlin" }]));
    get(&app, &admin, "/pages/ops/filters/site/options").await.assert_ok();
    assert_eq!(calls("sites", "user:refusal-admin"), 2);
}

/// Board filter values are checked against the provider (`422` on
/// `filters.<name>`), each item request runs it once, and a board-level request runs it once for
/// all its items.
#[laravel::test(app = app)]
async fn board_filter_values_are_checked_once_per_request(app: Application) {
    let admin = token(&app, "user:board-admin", &["admin"]).await;
    let schema = get(&app, &admin, "/schema").await.json();
    let filters = schema["dashboard"]["filters"].as_array().cloned().unwrap_or_default();
    let site = filters.iter().find(|filter| filter["name"] == "site").expect("site");
    assert_eq!(site["options"], "dynamic", "{site}");
    assert!(
        filters.iter().all(|filter| filter["name"] != "vault"),
        "no item the admin sees reads vault: {filters:?}"
    );

    let item = get(&app, &admin, "/widgets/echo-site?filter[site]=ber,ams").await;
    item.assert_ok();
    assert_eq!(
        item.json()["data"]["data"]["entries"][0]["value"],
        "ams,ber",
        "{}",
        item.json()
    );
    assert_eq!(calls("sites", "user:board-admin"), 1);

    let refused = get(&app, &admin, "/widgets/echo-site?filter[site]=par").await;
    refused.assert_status(422);
    let keys: Vec<String> = refused.json()["error"]["field_keys"]
        .as_object()
        .map(|keys| keys.keys().cloned().collect())
        .unwrap_or_default();
    assert_eq!(keys, ["filters.site"], "{}", refused.json());
    assert_eq!(calls("sites", "user:board-admin"), 2);

    let board = get(&app, &admin, "/widgets?filter[site]=ams").await;
    board.assert_ok();
    assert_eq!(calls("sites", "user:board-admin"), 3, "one run for every item");
    get(&app, &admin, "/pages/ops/items?filter[site]=ams").await.assert_ok();
    assert_eq!(calls("sites", "user:board-admin"), 4);
    // A request that sets no dynamic filter runs no provider.
    get(&app, &admin, "/widgets").await.assert_ok();
    assert_eq!(calls("sites", "user:board-admin"), 4);
}

/// More than 200 choices, or a duplicate value, is a logged `500` naming the provider.
#[laravel::test(app = app)]
async fn an_oversized_or_duplicated_provider_is_an_internal_error(app: Application) {
    for actor in ["user:many", "user:twice"] {
        let raw = token(&app, actor, &["admin"]).await;
        let reply = get(&app, &raw, "/resources/tickets/options?field=warehouse").await;
        reply.assert_status(500);
    }
}

/// MCP: `{slug}_options` takes `filter`, and the write tools and the list filter say which
/// call lists the values.
#[laravel::test(app = app)]
async fn mcp_lists_provider_options(app: Application) {
    let admin = token(&app, "user:mcp-admin", &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let tools = common::mcp_tools(&app, &admin_agent).await;
    let tool = |name: &str| {
        tools
            .iter()
            .find(|tool| tool["name"] == name)
            .cloned()
            .unwrap_or_else(|| panic!("{name}"))
    };
    let options = tool("tickets_options");
    assert_eq!(
        options["inputSchema"]["properties"]["filter"]["enum"],
        json!(["in_warehouse", "in_warehouses", "relayed"]),
        "{options}"
    );
    let fields = options["inputSchema"]["properties"]["field"]["enum"].clone();
    assert!(
        fields
            .as_array()
            .is_some_and(|fields| fields.contains(&json!("warehouse"))),
        "{fields}"
    );
    let create = tool("tickets_create");
    let note = create["inputSchema"]["properties"]["warehouse"]["description"]
        .as_str()
        .unwrap_or_default();
    assert!(
        note.contains("One of the values `tickets_options` lists with `field: warehouse`."),
        "{note}"
    );
    let list = tool("tickets_list");
    let note = list["inputSchema"]["properties"]["filters"]["properties"]["in_warehouse"]["description"]
        .as_str()
        .unwrap_or_default();
    assert!(
        note.contains("`tickets_options` lists with `filter: in_warehouse`"),
        "{note}"
    );

    let listed = common::mcp_call(
        &app,
        &admin_agent,
        "tickets_options",
        json!({ "filter": "in_warehouse", "q": "north" }),
    )
    .await;
    assert_eq!(
        listed["data"],
        json!([{ "value": "north", "label": "North hub" }]),
        "{listed}"
    );
    let mixed = common::mcp_call(
        &app,
        &admin_agent,
        "tickets_options",
        json!({ "filter": "in_warehouse", "field": "warehouse" }),
    )
    .await;
    assert!(mixed.to_string().contains("Give `filter` alone"), "{mixed}");
    // The write arguments don't go with `filter` either.
    for (name, value) in [("key", json!("north")), ("id", json!(1)), ("with", json!({ "x": 1 }))] {
        let mut arguments = json!({ "filter": "in_warehouse" });
        arguments[name] = value;
        let mixed = common::mcp_call(&app, &admin_agent, "tickets_options", arguments).await;
        assert!(mixed.to_string().contains("Give `filter` alone"), "{name}: {mixed}");
    }
}

/// A provider that asks another provider in the same request doesn't wait on itself.
#[laravel::test(app = app)]
async fn a_provider_may_ask_another(app: Application) {
    let admin = token(&app, "user:relay-admin", &["admin"]).await;
    let served = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        get(&app, &admin, "/resources/tickets/filters/relayed/options"),
    )
    .await
    .expect("no deadlock");
    served.assert_ok();
    assert_eq!(
        served.json()["data"].as_array().map(Vec::len),
        Some(2),
        "{}",
        served.json()
    );
}

/// A create checks the effective value (a default too), and an update the value it leaves
/// when that differs from the stored one.
#[laravel::test(app = app)]
async fn a_default_must_be_offered_too(app: Application) {
    let admin = token(&app, "user:stock-admin", &["admin"]).await;
    let create = async |body: Value| {
        app.post(format!("{API}/resources/stocks"))
            .token(&admin)
            .json(body)
            .await
    };
    let refused = create(json!({ "title": "a" })).await;
    refused.assert_status(422);
    assert_eq!(
        refused.json()["error"]["fields"]["warehouse"],
        json!(["Pick one of the offered values."]),
        "{}",
        refused.json()
    );
    create(json!({ "title": "b", "warehouse": "north" }))
        .await
        .assert_status(201);
    create(json!({ "title": "c", "warehouse": null }))
        .await
        .assert_status(201);
}

/// A default's provider runs only for a filter some item the viewer may see reads (`depot` is
/// read by an admin's item only): a hidden one never runs, nor breaks the board.
#[laravel::test(app = app)]
async fn a_hidden_default_runs_no_provider(app: Application) {
    let boss = token(&app, "user:depot-boss", &["boss"]).await;
    get(&app, &boss, "/widgets").await.assert_ok();
    assert_eq!(
        calls("depots", "user:depot-boss"),
        0,
        "no item the boss sees reads `depot`"
    );
    let admin = token(&app, "user:depot-reader", &["admin"]).await;
    get(&app, &admin, "/widgets").await.assert_ok();
    assert_eq!(calls("depots", "user:depot-reader"), 1, "once for its reader");
}

/// A dynamic board filter's default applies: the offered values, in the provider's order.
#[laravel::test(app = app)]
async fn a_dynamic_board_default_applies(app: Application) {
    let admin = token(&app, "user:depot-admin", &["admin"]).await;
    let item = get(&app, &admin, "/widgets/echo-depot").await;
    item.assert_ok();
    assert_eq!(
        item.json()["data"]["data"]["entries"][0]["value"],
        "ams,ber",
        "{}",
        item.json()
    );
    let chosen = get(&app, &admin, "/widgets/echo-depot?filter[depot]=ber").await;
    assert_eq!(
        chosen.json()["data"]["data"]["entries"][0]["value"],
        "ber",
        "{}",
        chosen.json()
    );
}
