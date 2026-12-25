//! What an agent reads before it acts: a slim `tools/list`, the `{slug}_options` purposes and
//! scopes, action `target_ids` of either type, a stale write's `current_version`, a latest panel's
//! tab paging, a many field's flags that agree, each field's filter operators (text takes `in`), a
//! customer's orders without staff fields, a duplicate's complete `omitted`, the query
//! parameters `/schema` documents (`format`, `trashed`), a stale dry run's `current_version`, a
//! `standard` token's one story (schema, writes, receipts with `confirm_by` or `approver_roles`),
//! and page items that name their tab and export as CSV over MCP.

use app::models::User;
use backroom::Token;
use backroom_test_support::person_call;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

fn seeded() -> Application {
    crate::common::configure().seed(app::seeders::database).create()
}

async fn admin_token(app: &Application) -> String {
    person_token(app, "admin@example.com", "admin").await
}

async fn mint(app: &Application, token: Token) -> String {
    app.scope(async move || backroom::panel().await?.mint(token).await)
        .await
        .expect("token minted")
        .secret
        .expose()
        .to_owned()
}

/// A token for the own agent of the seeded person `email`, with `role`: MCP takes agents only.
async fn person_token(app: &Application, email: &'static str, role: &'static str) -> String {
    let id = app
        .scope(async move || User::query().filter(User::email.eq(email)).first().await)
        .await
        .expect("query")
        .expect("the seeded person")
        .id;
    mint(app, Token::delegated(id, "ergo").role(role)).await
}

async fn rpc(app: &Application, raw: &str, method: &str, params: Value) -> Value {
    let response = app
        .post("/api/admin/mcp")
        .token(raw)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }))
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    response.json()["result"].clone()
}

async fn call(app: &Application, raw: &str, name: &str, arguments: Value) -> Value {
    rpc(app, raw, "tools/call", json!({ "name": name, "arguments": arguments })).await
}

fn tool<'a>(tools: &'a Value, name: &str) -> &'a Value {
    tools["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .find(|tool| tool["name"] == name)
        .unwrap_or_else(|| panic!("no tool {name}"))
}

fn x_admin<'a>(schema: &'a Value, slug: &str, name: &str) -> &'a Value {
    &schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == slug)
        .unwrap_or_else(|| panic!("no resource {slug}"))["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["x-admin"]["name"] == name)
        .unwrap_or_else(|| panic!("no field {name}"))["x-admin"]
}

/// The admin's `tools/list` stays small: the action, widget, write and run tools' output schemas
/// are compact, the filters of list widgets and of `target_query` point at the list tool's, and
/// shared prose is short, with each rule in full once in the server's instructions. A connection
/// narrowed to one resource is a fraction of it. No description points at `x-admin`,
/// which MCP clients never see, and no schema needs `$ref` resolving.
#[laravel::test(app = seeded)]
async fn the_tool_list_stays_small(app: Application) {
    let admin = admin_token(&app).await;
    let tools = rpc(&app, &admin, "tools/list", json!({})).await;
    let text = tools.to_string();
    assert!(text.len() < SLIM_TOOLS_LIST, "tools/list is {} bytes", text.len());
    assert!(!text.contains("x-admin"), "a tool names x-admin");
    assert!(!text.contains("$ref"), "a tool schema needs $ref resolving");
    // A list widget tool and an action's `target_query` name the list tool's filters.
    for filters in [
        &tool(&tools, "orders_list_widgets")["inputSchema"]["properties"]["filters"],
        &tool(&tools, "orders_action_archive")["inputSchema"]["properties"]["target_query"]["properties"]["filters"],
    ] {
        assert!(filters.get("properties").is_none(), "{filters}");
        assert!(filters.to_string().contains("`orders_list`"), "{filters}");
    }
    assert!(tool(&tools, "orders_list")["inputSchema"]["properties"]["filters"]["properties"]["status"].is_object());
    // Every outcome branch still tells itself apart by `status` and its required keys.
    let outcome = &tool(&tools, "orders_action_archive")["outputSchema"];
    assert_eq!(outcome["oneOf"].as_array().map(Vec::len), Some(4), "{outcome}");
    // A write tool's output points at `_get`'s record shape instead of repeating it.
    let update = &tool(&tools, "orders_update")["outputSchema"];
    assert!(
        update.to_string().contains("shaped as `orders_get` returns its `data`"),
        "{update}"
    );
    assert!(tool(&tools, "orders_get")["outputSchema"]["properties"]["data"]["properties"]["number"].is_object());
}

/// The demo admin's `tools/list` ceiling, in bytes of compact JSON.
const SLIM_TOOLS_LIST: usize = 278_000;

/// A connection that asks for the orders alone lists few tools, and every one of them works as it
/// does without the header.
#[laravel::test(app = seeded)]
async fn a_connection_for_the_orders_is_small(app: Application) {
    let admin = admin_token(&app).await;
    let response = app
        .post("/api/admin/mcp")
        .token(&admin)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }))
        .header("accept", "application/json, text/event-stream")
        .header("x-backroom-resources", "orders")
        .await;
    response.assert_ok();
    let tools = response.json()["result"].clone();
    let count = tools["tools"].as_array().map_or(0, Vec::len);
    let bytes = tools.to_string().len();
    assert!(
        (1..=32).contains(&count) && bytes < 65_000,
        "{count} tools, {bytes} bytes"
    );
    tool(&tools, "orders_list");
    tool(&tools, "whoami");
}

/// The index says of every resource and page what the whole schema does: each ability is there for
/// one resource of the demo and not for another, and pages have sections outside tabs and in them.
#[laravel::test(app = seeded)]
async fn the_index_agrees_with_the_schema(app: Application) {
    let admin = admin_token(&app).await;
    let read = async |path: &str| {
        let response = app.get(format!("{API}{path}")).token(&admin).await;
        response.assert_ok();
        response.json()
    };
    let (schema, index) = (read("/schema").await, read("/schema/index").await);
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let (whole, brief) = (list(&schema["resources"]), list(&index["resources"]));
    assert_eq!(whole.len(), brief.len());
    let mut seen = std::collections::BTreeMap::<&str, std::collections::BTreeSet<bool>>::new();
    for (whole, brief) in whole.iter().zip(&brief) {
        let offers = |name: &str| list(&whole["actions"]).iter().any(|action| action["name"] == name);
        for (ability, may) in [
            ("reorder", !whole["reorder"].is_null()),
            ("explore", !whole["abilities"]["explore"].is_null()),
            ("import", offers("@import_check")),
            ("restore", offers("@restore")),
            ("force_delete", offers("@force_delete")),
            ("create", whole["abilities"]["create"] == true),
        ] {
            assert_eq!(brief["abilities"][ability], may, "{ability} of {}", whole["slug"]);
            seen.entry(ability).or_default().insert(may);
        }
    }
    assert!(seen.values().all(|said| said.len() == 2), "{seen:?}");

    let (mut outside, mut inside, mut buttons) = (0, 0, 0);
    for (whole, brief) in list(&schema["pages"]).iter().zip(list(&index["pages"])) {
        let tabs = list(&whole["tabs"]);
        let tabbed: Vec<Value> = tabs.iter().flat_map(|tab| list(&tab["sections"])).collect();
        let sections = list(&whole["sections"]);
        let records = |blocks: &[Value]| -> Vec<Value> {
            let record = blocks.iter().filter(|block| block["kind"] == "record");
            record.map(|block| block["section"].clone()).collect()
        };
        outside += records(&sections).len();
        inside += records(&tabbed).len();
        assert_eq!(
            list(&brief["sections"]),
            [records(&sections), records(&tabbed)].concat()
        );
        let mut actions: Vec<Value> = Vec::new();
        let blocks = sections.iter().chain(&tabbed);
        for action in list(&whole["actions"])
            .into_iter()
            .chain(blocks.flat_map(|block| list(&block["actions"])))
        {
            let named = json!({ "resource": action["resource"], "action": action["action"] });
            if !actions.contains(&named) {
                actions.push(named);
            }
        }
        buttons += actions.len();
        assert_eq!(list(&brief["actions"]), actions);
    }
    assert!(outside + inside > 0 && buttons > 0, "{outside} {inside} {buttons}");
}

/// An agent finds its way with the index and one resource, not the whole schema.
#[laravel::test(app = seeded)]
async fn the_schemas_parts_stay_small(app: Application) {
    let admin = admin_token(&app).await;
    for (path, most) in [("/schema/index", 10_000), ("/schema/resources/orders", 45_000)] {
        let part = app.get(format!("{API}{path}")).token(&admin).await;
        part.assert_ok();
        let bytes = part.text().len();
        assert!(bytes < most, "{path} is {bytes} bytes");
    }
}

/// `/schema` and the options tool say up front which purposes a field's options take and which
/// columns a scoped picker needs: `ship_country_id` lists for display only (and refuses a write
/// purpose), `ship_city_id` is scoped by `ship_country_id`. A many field the admin may link isn't
/// also `read_only`.
#[laravel::test(app = seeded)]
async fn options_name_their_purposes_and_scopes(app: Application) {
    let admin = admin_token(&app).await;
    let schema = app.get(format!("{API}/schema")).token(&admin).await.json();
    assert_eq!(
        x_admin(&schema, "orders", "ship_country_id")["option_purposes"],
        json!(["display"])
    );
    assert_eq!(
        x_admin(&schema, "orders", "ship_city_id")["option_purposes"],
        json!(["display", "create", "set"])
    );
    let tags = x_admin(&schema, "articles", "tags");
    assert_eq!(tags["option_purposes"], json!(["display", "create", "set", "attach"]));
    assert_eq!(tags["writable"], true, "{tags}");
    assert!(tags.get("read_only").is_none(), "{tags}");
    let refused = app
        .get(format!(
            "{API}/resources/orders/options?field=ship_country_id&purpose=create"
        ))
        .token(&admin)
        .await;
    refused.assert_status(422);

    let tools = rpc(&app, &admin, "tools/list", json!({})).await;
    let options = &tool(&tools, "orders_options")["inputSchema"]["properties"];
    let purpose = options["purpose"]["description"].as_str().expect("purpose");
    assert!(
        purpose.contains("`ship_country_id`: display;") && purpose.contains("`ship_city_id`: display, create, set"),
        "{purpose}"
    );
    let with = options["with"]["description"].as_str().expect("with");
    assert!(with.contains("`ship_city_id` takes `ship_country_id`"), "{with}");
    // The example names this resource's own parent column, not a made-up one.
    assert!(with.contains(r#"`{ "ship_country_id": 3 }`"#), "{with}");
    assert!(!with.contains(r#"{ "country_id""#), "{with}");
    assert!(
        options["purpose"]["enum"]
            .as_array()
            .is_some_and(|purposes| purposes.contains(&json!("write"))),
        "{options}"
    );
}

/// Action tools take `target_ids` as strings or integers, as the server reads them.
#[laravel::test(app = seeded)]
async fn action_target_ids_take_integers(app: Application) {
    let admin = admin_token(&app).await;
    let tools = rpc(&app, &admin, "tools/list", json!({})).await;
    let ids = &tool(&tools, "products_action_take_off_sale")["inputSchema"]["properties"]["target_ids"];
    assert_eq!(ids["items"]["type"], json!(["string", "integer"]), "{ids}");
    let listed = call(&app, &admin, "products_list", json!({ "per_page": 1 })).await;
    let product = listed["structuredContent"]["data"][0]["id"]
        .as_i64()
        .expect("an integer key");
    let dry = call(
        &app,
        &admin,
        "products_action_take_off_sale",
        json!({ "target_ids": [product], "dry_run": true }),
    )
    .await;
    assert_ne!(dry["isError"], true, "{dry}");
    assert_eq!(dry["structuredContent"]["status"], "dry_run", "{dry}");
}

/// A stale `expected_version` answers `record_changed` with the version to retry with, as REST's
/// `409` does.
#[laravel::test(app = seeded)]
async fn a_stale_write_names_the_current_version(app: Application) {
    let admin = admin_token(&app).await;
    let listed = call(&app, &admin, "articles_list", json!({ "per_page": 1 })).await;
    let article = listed["structuredContent"]["data"][0]["id"].clone();
    let got = call(&app, &admin, "articles_get", json!({ "id": article })).await;
    let version = got["structuredContent"]["version"].clone();
    assert!(version.is_string(), "{got}");
    let stale = call(
        &app,
        &admin,
        "articles_update",
        json!({ "id": article, "title": "Stale", "expected_version": "0-stale" }),
    )
    .await;
    assert_eq!(stale["isError"], true, "{stale}");
    let error = &stale["structuredContent"]["error"];
    assert_eq!(error["code"], "record_changed", "{stale}");
    assert_eq!(error["current_version"], version, "{stale}");
    // The version it names is the one a retry succeeds with.
    let retried = call(
        &app,
        &admin,
        "articles_update",
        json!({ "id": article, "title": "Fresh", "expected_version": error["current_version"] }),
    )
    .await;
    assert_ne!(retried["isError"], true, "{retried}");
}

/// A product's "Latest order" tab is its newest order alone, as the panel shows it; `per_page`
/// still pages it.
#[laravel::test(app = seeded)]
async fn the_latest_order_tab_is_one_row(app: Application) {
    let admin = admin_token(&app).await;
    let orders = app
        .get(format!("{API}/resources/orders?per_page=100"))
        .token(&admin)
        .await
        .json();
    let mut counts = std::collections::BTreeMap::<i64, usize>::new();
    for row in orders["data"].as_array().expect("orders") {
        if let Some(product) = row["product_id"].as_i64() {
            *counts.entry(product).or_default() += 1;
        }
    }
    let (product, count) = counts.into_iter().max_by_key(|(_, count)| *count).expect("a product");
    assert!(count >= 2, "a product with several orders ({count})");
    let newest = app
        .get(format!(
            "{API}/resources/orders?filter[product_id][eq]={product}&sort=-placed_on&per_page=1"
        ))
        .token(&admin)
        .await
        .json();
    let tab = app
        .get(format!("{API}/resources/products/records/{product}/tabs/orders-latest"))
        .token(&admin)
        .await
        .json();
    assert_eq!(tab["data"], newest["data"], "{tab}");
    assert!(
        tab["total"].as_u64().is_some_and(|total| total >= 2),
        "the tab still counts them all: {tab}"
    );
    let tool = call(
        &app,
        &admin,
        "products_tab",
        json!({ "id": product, "tab": "orders-latest" }),
    )
    .await;
    assert_eq!(tool["structuredContent"]["data"], newest["data"], "{tool}");
    let two = app
        .get(format!(
            "{API}/resources/products/records/{product}/tabs/orders-latest?per_page=2"
        ))
        .token(&admin)
        .await
        .json();
    assert_eq!(two["data"].as_array().map(Vec::len), Some(2), "{two}");
}

/// `/schema` lists the operators each filterable field takes, the ones the kernel accepts: text
/// takes `in` too (REST's comma list and MCP's array, 1 to 100 values), numbers compare, a switch
/// takes `eq`, and an operator the field doesn't take answers `422` naming those it does.
#[laravel::test(app = seeded)]
async fn filters_publish_their_operators_and_text_takes_in(app: Application) {
    let admin = admin_token(&app).await;
    let schema = app.get(format!("{API}/schema")).token(&admin).await.json();
    assert_eq!(
        x_admin(&schema, "products", "sku")["filter_operators"],
        json!(["eq", "ne", "contains", "in", "null"])
    );
    assert_eq!(
        x_admin(&schema, "products", "price")["filter_operators"],
        json!(["eq", "ne", "gt", "gte", "lt", "lte", "in", "null"])
    );
    assert_eq!(
        x_admin(&schema, "products", "active")["filter_operators"],
        json!(["eq", "null"])
    );
    assert_eq!(
        x_admin(&schema, "orders", "created_at")["filter_operators"],
        json!(["gt", "gte", "lt", "lte", "within", "null"])
    );
    assert_eq!(
        x_admin(&schema, "orders", "placed_on")["filter_operators"],
        json!(["eq", "gt", "gte", "lt", "lte", "within", "null"])
    );
    assert_eq!(
        x_admin(&schema, "orders", "quantity")["filter_operators"],
        json!(["eq", "ne", "gt", "gte", "lt", "lte", "in", "null"])
    );
    // The demo's lists: Orders infers its quick filters, Products names them.
    let quick = |slug: &str| {
        schema["resources"]
            .as_array()
            .and_then(|resources| resources.iter().find(|resource| resource["slug"] == slug))
            .map(|resource| resource["quick_filters"].clone())
            .unwrap_or_default()
    };
    assert_eq!(quick("orders"), json!(["status", "placed_on"]));
    assert_eq!(quick("products"), json!(["low_stock", "price_band"]));
    // A field the caller can't filter by publishes none.
    let name = x_admin(&schema, "products", "name");
    assert!(name.get("filter_operators").is_none(), "{name}");
    // The refusal names a way on that holds for every field: this one can't be searched either.
    let refused = app
        .get(format!("{API}/resources/products?filter[views][eq]=1"))
        .token(&admin)
        .await;
    refused.assert_status(403);
    assert_eq!(
        refused.json()["error"]["message"],
        "You can't filter by `views`: filter by a field the schema marks `filterable` (or use `q` on searchable fields)."
    );

    let products = app
        .get(format!("{API}/resources/products?per_page=3"))
        .token(&admin)
        .await
        .json();
    let skus: Vec<String> = products["data"]
        .as_array()
        .expect("products")
        .iter()
        .map(|row| row["sku"].as_str().expect("a sku").to_owned())
        .collect();
    assert_eq!(skus.len(), 3, "{products}");
    let sorted = |value: &Value| -> Vec<String> {
        let mut found: Vec<String> = value["data"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|row| row["sku"].as_str().expect("a sku").to_owned())
            .collect();
        found.sort();
        found
    };
    let picked = app
        .get(format!(
            "{API}/resources/products?filter[sku][in]={},{}",
            skus[0], skus[2]
        ))
        .token(&admin)
        .await;
    picked.assert_ok();
    let mut expected = vec![skus[0].clone(), skus[2].clone()];
    expected.sort();
    assert_eq!(sorted(&picked.json()), expected);
    let listed = call(
        &app,
        &admin,
        "products_list",
        json!({ "filters": { "sku": { "in": [skus[1], "NO-SUCH-SKU"] } } }),
    )
    .await;
    assert_ne!(listed["isError"], true, "{listed}");
    assert_eq!(sorted(&listed["structuredContent"]), vec![skus[1].clone()]);
    let tools = rpc(&app, &admin, "tools/list", json!({})).await;
    let operand =
        &tool(&tools, "products_list")["inputSchema"]["properties"]["filters"]["properties"]["sku"]["properties"]["in"];
    assert_eq!(operand["maxItems"], 100, "{operand}");

    // 101 values are refused, as is an operator text doesn't take.
    let many: Vec<String> = (0..101).map(|n| format!("S{n}")).collect();
    let refused = app
        .get(format!("{API}/resources/products?filter[sku][in]={}", many.join(",")))
        .token(&admin)
        .await;
    refused.assert_status(422);
    assert!(
        refused.json()["error"]["fields"].get("filter.sku").is_some(),
        "{}",
        refused.text()
    );
    let refused = app
        .get(format!("{API}/resources/products?filter[sku][gt]=A"))
        .token(&admin)
        .await;
    refused.assert_status(422);
    assert!(
        refused.text().contains("eq, ne, contains, in, null"),
        "{}",
        refused.text()
    );
}

/// A customer reads their own orders without the shop's internals: the warehouse note, who placed
/// and handles the order, who created it and when it was trashed. Staff still read them.
#[laravel::test(app = seeded)]
async fn customers_read_their_orders_without_staff_fields(app: Application) {
    const STAFF_ONLY: [&str; 5] = ["note", "owner_id", "assigned_to", "created_by", "deleted_at"];
    let customer = person_token(&app, "sam@example.net", "customer").await;
    let fields = |schema: &Value| -> Vec<String> {
        schema["resources"]
            .as_array()
            .expect("resources")
            .iter()
            .find(|res| res["slug"] == "orders")
            .expect("orders")["fields"]
            .as_array()
            .expect("fields")
            .iter()
            .map(|field| field["x-admin"]["name"].as_str().expect("a name").to_owned())
            .collect()
    };
    let schema = app.get(format!("{API}/schema")).token(&customer).await.json();
    let seen = fields(&schema);
    assert!(
        seen.contains(&"number".to_owned()) && seen.contains(&"status".to_owned()),
        "{seen:?}"
    );
    for name in STAFF_ONLY {
        assert!(!seen.contains(&name.to_owned()), "a customer sees {name}: {seen:?}");
    }
    let orders = app.get(format!("{API}/resources/orders")).token(&customer).await;
    orders.assert_ok();
    let rows = orders.json()["data"].as_array().cloned().expect("rows");
    assert!(!rows.is_empty(), "Sam has orders: {}", orders.text());
    for row in &rows {
        for name in STAFF_ONLY {
            assert!(row.get(name).is_none(), "a customer reads {name}: {row}");
        }
    }
    let refused = app
        .get(format!("{API}/resources/orders?filter[assigned_to][eq]=1"))
        .token(&customer)
        .await;
    assert_eq!(refused.status().as_u16(), 403, "{}", refused.text());

    for (email, role) in [("admin@example.com", "admin"), ("ops@example.com", "ops")] {
        let staff = person_token(&app, email, role).await;
        let seen = fields(&app.get(format!("{API}/schema")).token(&staff).await.json());
        for name in ["note", "owner_id", "assigned_to", "created_by"] {
            assert!(seen.contains(&name.to_owned()), "{role} lost {name}: {seen:?}");
        }
    }
}

/// A duplicate's `omitted` names every readable field the copy leaves out: a field a create can't
/// write (`active` starts off sale), a unique one (`sku`), the resource's exceptions (`stock`), and
/// the many field the copy starts without (`categories`).
#[laravel::test(app = seeded)]
async fn a_duplicate_names_the_many_fields_it_leaves_out(app: Application) {
    let admin = admin_token(&app).await;
    let listed = call(&app, &admin, "products_list", json!({ "per_page": 1 })).await;
    let product = listed["structuredContent"]["data"][0]["id"].clone();
    // A new product needs its cost, which only people set: the copy is a person's to make.
    let person = mint(&app, Token::human(1).role("admin")).await;
    let draft = app
        .get(format!("{API}/resources/products/records/{product}/duplicate"))
        .token(&person)
        .await;
    draft.assert_ok();
    let draft = draft.json();
    let omitted = draft["omitted"].as_array().expect("omitted");
    for name in ["categories", "active", "sku", "stock"] {
        assert!(omitted.contains(&json!(name)), "{name} isn't named: {draft}");
        assert!(draft["data"].get(name).is_none(), "{name} is copied: {draft}");
    }
    let tool = person_call(
        &app,
        "user:1",
        &["admin"],
        "products_duplicate",
        json!({ "id": product }),
    )
    .await
    .expect("a copy");
    assert_eq!(tool["omitted"], draft["omitted"], "{tool}");
    let refused = call(&app, &admin, "products_duplicate", json!({ "id": product })).await;
    assert_eq!(refused["isError"], true, "{refused}");
}

/// A `standard` agent acting for the seeded admin, with the admin role.
async fn standard_token(app: &Application) -> (String, String) {
    use backroom::security::tokens::{self, MintRequest};
    let admin_id = app
        .scope(async || User::query().filter(User::email.eq("admin@example.com")).first().await)
        .await
        .expect("query")
        .expect("the seeded admin")
        .id;
    let request = MintRequest::new("Standard helper", backroom::ActorKind::Agent)
        .roles(["admin"])
        .access_mode(backroom::AccessMode::Standard)
        .on_behalf_of(format!("user:{admin_id}"))
        .label("ergonomics");
    let raw = app
        .scope(async move || tokens::mint_trusted("test", request).await)
        .await
        .expect("token minted")
        .secret
        .expose()
        .to_owned();
    (raw, format!("user:{admin_id}"))
}

fn resource<'a>(schema: &'a Value, slug: &str) -> &'a Value {
    schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == slug)
        .unwrap_or_else(|| panic!("no resource {slug}"))
}

/// `/schema` documents the query parameters an agent otherwise guesses: `format` on the item
/// routes, `trashed` on the list (and, per resource, only where the caller may read the trash),
/// what a dry run's `refused` means, and who decides a pending request.
#[laravel::test(app = seeded)]
async fn the_schema_documents_formats_trash_and_refusals(app: Application) {
    let admin = admin_token(&app).await;
    let schema = app.get(format!("{API}/schema")).token(&admin).await.json();
    let paths: Vec<&str> = schema["endpoints"]
        .as_array()
        .expect("endpoints")
        .iter()
        .filter_map(|route| route["path"].as_str())
        .collect();
    for path in [
        "/widgets/{id}?format={json|csv}",
        "/pages/{page}/items/{item}?format={json|csv}",
    ] {
        assert!(paths.contains(&path), "{path} in {paths:?}");
    }
    let conventions = &schema["conventions"];
    assert!(
        conventions["list"]["trashed"]
            .as_str()
            .is_some_and(|text| text.contains("`only`"))
    );
    assert!(
        conventions["dry_runs"]
            .as_str()
            .is_some_and(|text| text.contains("confirmation_unsupported"))
    );
    assert!(
        conventions["approvals"]
            .as_str()
            .is_some_and(|text| text.contains("approver_roles"))
    );
    assert!(
        conventions["items"]
            .as_str()
            .is_some_and(|text| text.contains("format=csv"))
    );
    // Products keep deleted records and the admin may read them; articles delete for good.
    assert_eq!(
        resource(&schema, "products")["list_query"],
        json!({ "trashed": { "enum": ["with", "only"] } })
    );
    assert_eq!(resource(&schema, "articles")["list_query"], Value::Null);
    let listed = app
        .get(format!("{API}/resources/products?trashed=only"))
        .token(&admin)
        .await;
    listed.assert_ok();
    // A person without trash access isn't offered it.
    let ops = person_token(&app, "ops@example.com", "ops").await;
    let schema = app.get(format!("{API}/schema")).token(&ops).await.json();
    assert_eq!(resource(&schema, "products")["list_query"], Value::Null);
    app.get(format!("{API}/resources/products?trashed=only"))
        .token(&ops)
        .await
        .assert_status(403);
}

/// A dry run with a stale `If-Match` answers the `409` the real write does, `current_version`
/// included, for an update and a delete.
#[laravel::test(app = seeded)]
async fn a_stale_dry_run_names_the_current_version(app: Application) {
    let admin = admin_token(&app).await;
    let listed = app
        .get(format!("{API}/resources/articles?per_page=1"))
        .token(&admin)
        .await
        .json();
    let id = listed["data"][0]["id"].clone();
    let got = app
        .get(format!("{API}/resources/articles/records/{id}"))
        .token(&admin)
        .await
        .json();
    let version = got["version"].clone();
    assert!(version.is_string(), "{got}");
    let stale = app
        .patch(format!("{API}/resources/articles/records/{id}/dry-run"))
        .token(&admin)
        .header("if-match", "\"0-stale\"")
        .json(json!({ "title": "Renamed" }))
        .await;
    stale.assert_status(409);
    let body = stale.json();
    assert_eq!(body["error"]["code"], "record_changed", "{body}");
    assert_eq!(body["error"]["current_version"], version, "{body}");
    let stale = app
        .delete(format!("{API}/resources/articles/records/{id}/dry-run"))
        .token(&admin)
        .header("if-match", "\"0-stale\"")
        .await;
    stale.assert_status(409);
    assert_eq!(stale.json()["error"]["current_version"], version);
}

/// A `standard` token's schema says what it may do in one voice: `abilities` and the fields offer
/// the direct writes, which run at once, and over MCP their tools are listed. Its delete waits for
/// the person it acts for (`confirm_by`), its publish for an admin (`approver_roles`), and both
/// receipts say so.
#[laravel::test(app = seeded)]
async fn a_standard_token_reads_one_story(app: Application) {
    let (helper, owner) = standard_token(&app).await;
    let schema = app.get(format!("{API}/schema")).token(&helper).await.json();
    assert_eq!(schema["actor"]["access_mode"], "standard", "{}", schema["actor"]);
    let articles = resource(&schema, "articles");
    for op in ["create", "update", "delete"] {
        assert_eq!(articles["abilities"][op], true, "{}", articles["abilities"]);
    }
    let title = articles["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["x-admin"]["name"] == "title")
        .expect("title");
    assert_eq!(title["x-admin"]["writable_on_update"], true, "{title}");

    let admin = admin_token(&app).await;
    let listed = app
        .get(format!("{API}/resources/articles?per_page=2&sort=id"))
        .token(&admin)
        .await
        .json();
    let (first, second) = (listed["data"][0]["id"].clone(), listed["data"][1]["id"].clone());
    let dry = app
        .patch(format!("{API}/resources/articles/records/{first}/dry-run"))
        .token(&helper)
        .json(json!({ "title": "Renamed" }))
        .await;
    dry.assert_ok();
    let dry = dry.json();
    assert_eq!(dry["refused"], Value::Null, "{dry}");

    let tools = rpc(&app, &helper, "tools/list", json!({})).await;
    let names: Vec<&str> = tools["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert!(names.contains(&"articles_update"), "{names:?}");
    let renamed = call(
        &app,
        &helper,
        "articles_update",
        json!({ "id": first, "title": "Renamed" }),
    )
    .await;
    assert_ne!(renamed["isError"], true, "{renamed}");
    assert_eq!(renamed["structuredContent"]["data"]["title"], "Renamed", "{renamed}");

    let deleted = app
        .delete(format!("{API}/resources/articles/records/{second}"))
        .token(&helper)
        .await;
    deleted.assert_status(202);
    let deleted = deleted.json();
    assert_eq!(deleted["status"], "pending_approval", "{deleted}");
    assert_eq!(deleted["confirm_by"], owner.as_str(), "{deleted}");
    assert_eq!(deleted["approver_roles"], json!([]), "{deleted}");
    let published = app
        .post(format!("{API}/resources/articles/actions/publish"))
        .token(&helper)
        .json(json!({ "target_ids": [first], "reason": "Ready" }))
        .await;
    published.assert_status(202);
    let published = published.json();
    assert_eq!(published["status"], "pending_approval", "{published}");
    assert_eq!(published["confirm_by"], Value::Null, "{published}");
    assert_eq!(published["approver_roles"], json!(["admin"]), "{published}");
}

/// A page's items name the tab that holds them, on REST and MCP; dashboard items name their
/// `kind`. A table item exports as CSV over MCP (`format: "csv"`) as `?format=csv` does over
/// REST, and `format=json` is the default spelled out.
#[laravel::test(app = seeded)]
async fn page_items_name_their_tab_and_export_over_mcp(app: Application) {
    let admin = admin_token(&app).await;
    let items = app
        .get(format!("{API}/pages/operations/items"))
        .token(&admin)
        .await
        .json();
    let tab_of = |items: &Value, id: &str| {
        items
            .as_array()
            .expect("items")
            .iter()
            .find(|item| item["id"] == id)
            .unwrap_or_else(|| panic!("no item {id}"))
            .get("tab")
            .cloned()
    };
    assert_eq!(tab_of(&items["data"], "orders-report"), Some(json!("orders")));
    assert_eq!(tab_of(&items["data"], "operations-notes"), None);
    assert_eq!(tab_of(&items["data"], "metric:orders:revenue"), None);
    let one = app
        .get(format!("{API}/pages/operations/items/orders-report?format=json"))
        .token(&admin)
        .await;
    one.assert_ok();
    assert_eq!(one.json()["data"]["tab"], "orders");
    let rest_csv = app
        .get(format!("{API}/pages/operations/items/orders-report?format=csv"))
        .token(&admin)
        .await;
    rest_csv.assert_ok();
    let rest_csv = rest_csv.text();

    let page = call(&app, &admin, "pages_get", json!({ "id": "operations" })).await;
    assert_eq!(
        tab_of(&page["structuredContent"]["items"], "orders-report"),
        Some(json!("orders"))
    );
    let exported = call(
        &app,
        &admin,
        "pages_get",
        json!({ "id": "operations", "items": ["orders-report"], "format": "csv" }),
    )
    .await;
    assert_ne!(exported["isError"], true, "{exported}");
    let csv = exported["structuredContent"]["csv"].as_str().expect("csv").to_owned();
    assert_eq!(exported["content"][0]["text"], csv.as_str());
    assert_eq!(csv.lines().next(), rest_csv.lines().next(), "the same header");
    assert_eq!(exported["structuredContent"]["items"][0]["id"], "orders-report");
    let two = call(
        &app,
        &admin,
        "pages_get",
        json!({ "id": "operations", "items": ["orders-report", "operations-notes"], "format": "csv" }),
    )
    .await;
    assert_eq!(two["structuredContent"]["error"]["code"], "validation_failed", "{two}");
    let not_table = call(
        &app,
        &admin,
        "widgets",
        json!({ "ids": ["order-revenue"], "format": "csv" }),
    )
    .await;
    assert_eq!(
        not_table["structuredContent"]["error"]["code"], "bad_request",
        "{not_table}"
    );

    let board = call(&app, &admin, "widgets", json!({})).await;
    let kinds: Vec<(&str, &str)> = board["structuredContent"]["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| {
            (
                item["id"].as_str().unwrap_or_default(),
                item["kind"].as_str().unwrap_or_default(),
            )
        })
        .collect();
    assert!(kinds.contains(&("order-revenue", "widget")), "{kinds:?}");
    assert!(
        kinds
            .iter()
            .any(|(id, kind)| id.starts_with("metric:") && *kind == "metric"),
        "{kinds:?}"
    );
    assert!(
        kinds.iter().all(|(_, kind)| ["widget", "metric"].contains(kind)),
        "{kinds:?}"
    );
}

/// An ops agent discovers `restock` and its view from `/schema`, REST conventions document
/// `expected_versions`, curl `@…` uploads and import progress counts, MCP `pages_list` includes
/// action-only tabs (`prices`), `orders_import` documents its `idempotency_key` rule, product
/// duplication leaves out nested source SKUs (`variants`, `specs`), and refund approval answers
/// with a positive tone.
#[laravel::test(app = seeded)]
async fn schema_mcp_and_demo_ergonomics_regressions(app: Application) {
    let admin = admin_token(&app).await;
    let person = mint(&app, Token::human(1).role("admin")).await;
    let ops = mint(&app, Token::agent("ops-ergo").role("ops")).await;

    let ops_schema = app.get(format!("{API}/schema")).token(&ops).await.assert_ok().json();
    let products = ops_schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|r| r["slug"] == "products")
        .expect("products");
    assert!(
        products["actions"]
            .as_array()
            .expect("actions")
            .iter()
            .any(|a| a["name"] == "restock"),
        "ops sees restock in /schema: {products}"
    );
    assert!(
        products["views"]
            .as_array()
            .expect("views")
            .iter()
            .any(|v| v["name"] == "restock"),
        "ops sees restock view in /schema: {products}"
    );

    let conventions = &ops_schema["conventions"];
    assert!(
        conventions["actions"]
            .as_str()
            .is_some_and(|s| s.contains("expected_versions") && s.contains("stale_context")),
        "{conventions}"
    );
    assert!(
        conventions["uploads"]
            .as_str()
            .is_some_and(|s| s.contains("--form-string") && s.contains("application/octet-stream")),
        "{conventions}"
    );
    assert!(
        conventions["runs"]
            .as_str()
            .is_some_and(|s| s.contains("result.data.rejected") && s.contains("result.data.failed")),
        "{conventions}"
    );

    let tools = rpc(&app, &admin, "tools/list", json!({})).await;
    let import_key = &tool(&tools, "orders_import")["inputSchema"]["properties"]["idempotency_key"]["description"];
    assert!(
        import_key.as_str().is_some_and(|s| s.contains("import:<check>")),
        "{import_key}"
    );

    let pages = call(&app, &admin, "pages_list", json!({})).await;
    let ops_page = pages["structuredContent"]["pages"]
        .as_array()
        .expect("pages")
        .iter()
        .find(|p| p["id"] == "operations")
        .expect("operations page");
    let prices_tab = ops_page["tabs"]
        .as_array()
        .expect("tabs")
        .iter()
        .find(|t| t["id"] == "prices")
        .expect("prices action-only tab in pages_list");
    assert!(
        prices_tab["actions"]
            .as_array()
            .is_some_and(|a| a.contains(&json!("page_operations_action_check_file"))),
        "{prices_tab}"
    );

    let listed = call(&app, &admin, "products_list", json!({ "q": "CER-0202", "per_page": 5 })).await;
    let bowl_id = listed["structuredContent"]["data"]
        .as_array()
        .expect("products")
        .iter()
        .find(|p| p["sku"] == "CER-0202")
        .expect("CER-0202")["id"]
        .clone();
    let draft = app
        .get(format!("{API}/resources/products/records/{bowl_id}/duplicate"))
        .token(&person)
        .await
        .assert_ok()
        .json();
    for field in ["variants", "specs"] {
        assert!(
            draft["data"].get(field).is_none(),
            "{field} leaked into duplicate: {draft}"
        );
        assert!(
            draft["omitted"].as_array().expect("omitted").contains(&json!(field)),
            "{field} missing from omitted: {draft}"
        );
    }

    let pending = app
        .get(format!("{API}/resources/refund-requests?per_page=10"))
        .token(&admin)
        .await
        .assert_ok()
        .json();
    let req = pending["data"]
        .as_array()
        .expect("refund requests")
        .iter()
        .find(|r| r["status"] == "pending")
        .expect("pending refund request");
    let req_id = req["id"].to_string();
    let fetched = app
        .get(format!("{API}/resources/refund-requests/records/{req_id}"))
        .token(&person)
        .await
        .assert_ok()
        .json();
    let decided = app
        .post(format!("{API}/resources/refund-requests/actions/decide_request"))
        .token(&person)
        .json(json!({
            "target_ids": [req_id],
            "input": { "refund": true, "note": "Approved in test." },
            "expected_versions": { req_id: fetched["version"] }
        }))
        .await
        .assert_ok()
        .json();
    assert_eq!(decided["tone"], "positive", "{decided}");
}
