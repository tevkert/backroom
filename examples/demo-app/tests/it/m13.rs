//! The demo's record lifecycle walkthrough: a bot's refused field write names the field, the writer bot can't
//! own an article while a human writer's create fills its server values, unique SKUs, the
//! cleanup bot's trash, a permanent delete its owner confirms, and the agent-facing `/schema` and
//! MCP tools.

use backroom::{AccessMode, Token};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

async fn mint(app: &Application, token: Token) -> String {
    app.scope(async move || backroom::panel().await?.mint(token).await)
        .await
        .expect("token minted")
        .secret
        .expose()
        .to_owned()
}

async fn mcp(app: &Application, raw: &str, name: &str, arguments: Value) -> Value {
    let response = app
        .post("/api/admin/mcp")
        .token(raw)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": arguments } }))
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    let text = response.json()["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    serde_json::from_str(&text).unwrap_or(Value::String(text))
}

async fn tools(app: &Application, raw: &str) -> Vec<String> {
    let response = app
        .post("/api/admin/mcp")
        .token(raw)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }))
        .header("accept", "application/json, text/event-stream")
        .await;
    response.json()["result"]["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
        .collect()
}

#[laravel::test(app = crate::common::create)]
async fn bots_write_through_one_refusal_rule_and_server_values(app: Application) {
    let moderator = mint(&app, Token::agent("moderator-agent").role("moderator")).await;
    let draft = mcp(
        &app,
        &moderator,
        "articles_list",
        json!({ "filters": { "status": { "eq": "draft" } } }),
    )
    .await;
    let id = draft["data"][0]["id"].clone();
    let refused = mcp(
        &app,
        &moderator,
        "articles_update",
        json!({ "id": id, "status": "published" }),
    )
    .await;
    assert_eq!(refused["error"]["code"], "forbidden", "{refused}");
    assert_eq!(
        refused["error"]["fields"]["status"],
        json!(["You can't change this field."])
    );

    // An agent has no user key to own an article, so the writer bot has no create tool
    // and its create is refused.
    let bot = mint(&app, Token::agent("writer-bot").role("writer")).await;
    assert!(!tools(&app, &bot).await.contains(&"articles_create".to_owned()));
    let refused = app
        .post(format!("{API}/resources/articles"))
        .token(&bot)
        .json(json!({ "title": "Hello from a bot", "body": "Drafted by the writer bot." }))
        .await;
    refused.assert_status(403);
    assert_eq!(refused.json()["error"]["key"], "refusal.no_owner", "{}", refused.text());

    // A human writer's create is hers, with its server values filled; she reads only her own.
    let wren: i64 = app
        .scope(async || {
            laravel::db::table("users")
                .filter(laravel::db::col("email").eq("wren@example.com"))
                .value("id")
                .await
        })
        .await
        .expect("query")
        .expect("the seeded writer");
    let writer = mint(&app, Token::delegated(wren, "drafts").role("writer")).await;
    let created = mcp(
        &app,
        &writer,
        "articles_create",
        json!({ "title": "Hello from a writer", "body": "Drafted by Wren." }),
    )
    .await;
    assert_eq!(created["data"]["status"], "draft", "{created}");
    assert_eq!(created["data"]["slug"], "hello-from-a-writer");
    assert_eq!(created["data"]["author_id"], wren);
    assert_eq!(created["data"]["last_edited_by"], format!("agent:user:{wren}/drafts"));
    let forged = mcp(
        &app,
        &writer,
        "articles_create",
        json!({ "title": "Forged", "body": "x", "author_id": 1 }),
    )
    .await;
    assert_eq!(forged["error"]["code"], "forbidden", "{forged}");
    let mine = app.get(format!("{API}/resources/articles")).token(&writer).await;
    mine.assert_ok();
    let authors: Vec<Value> = mine.json()["data"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["author_id"].clone())
        .collect();
    assert_eq!(authors.len(), 3, "her two seeded drafts and the new one");
    assert!(authors.iter().all(|author| *author == wren), "{authors:?}");

    let admin = mint(&app, Token::human(1).role("admin")).await;
    app.post(format!("{API}/resources/products"))
        .token(&admin)
        .json(json!({ "name": "Tote", "sku": "BAG-0001", "price": "1.00", "cost_cents": 1 }))
        .await
        .assert_status(201);
    let taken = app
        .post(format!("{API}/resources/products"))
        .token(&admin)
        .json(json!({ "name": "Copy", "sku": "BAG-0001", "price": "1.00", "cost_cents": 1 }))
        .await;
    taken.assert_status(422);
    assert_eq!(taken.json()["error"]["fields"]["sku"], json!(["Already taken."]));
    let by_admin = app
        .post(format!("{API}/resources/articles"))
        .token(&admin)
        .json(json!({ "title": "By the admin", "body": "x" }))
        .await;
    by_admin.assert_status(201);
    assert_eq!(by_admin.json()["data"]["author_id"], 1);
    app.get(format!("{API}/resources/articles?trashed=only"))
        .token(&admin)
        .await
        .assert_status(422);
}

#[laravel::test(app = crate::common::create)]
async fn the_cleanup_bot_trashes_pending_orders_and_an_admin_confirms_the_purge(app: Application) {
    let cleanup = mint(&app, Token::agent("cleanup-bot").role("cleanup")).await;
    let admin = mint(&app, Token::human(1).role("admin")).await;
    let product = app
        .post(format!("{API}/resources/products"))
        .token(&admin)
        .json(json!({ "name": "Mug", "sku": "MUG-0001", "price": "9.00", "cost_cents": 300 }))
        .await;
    product.assert_status(201);
    let product_id = product.json()["data"]["id"].clone();
    for number in ["T-1001", "T-1002", "T-1003"] {
        let created = app
            .post(format!("{API}/resources/orders"))
            .token(&admin)
            .json(json!({
                "number": number,
                "product_id": product_id,
                "customer_email": "c@example.com",
                "quantity": 1,
                "total_cents": 900,
                "placed_on": "2026-12-01",
            }))
            .await;
        created.assert_status(201);
        assert_eq!(created.json()["data"]["status"], "pending");
    }
    let pending = mcp(&app, &cleanup, "orders_list", json!({ "per_page": 2 })).await;
    let ids: Vec<String> = pending["data"]
        .as_array()
        .expect("orders")
        .iter()
        .map(|row| row["id"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(ids.len(), 2, "{pending}");
    for id in &ids {
        let trashed = mcp(&app, &cleanup, "orders_delete", json!({ "id": id })).await;
        assert!(trashed.get("error").is_none(), "{trashed}");
    }
    let only = mcp(&app, &cleanup, "orders_list", json!({ "trashed": "only" })).await;
    assert_eq!(only["data"].as_array().map(Vec::len), Some(2), "{only}");
    // Deleting for good isn't its job, and nobody could confirm it for an agent of its own.
    let refused = mcp(&app, &cleanup, "orders_force_delete", json!({ "target_ids": [ids[0]] })).await;
    assert!(refused.get("error").is_some(), "{refused}");
    // An admin's own agent asks that admin, who confirms it in their session.
    let tidy = mint(
        &app,
        Token::delegated(1, "tidy").role("admin").mode(AccessMode::Standard),
    )
    .await;
    let receipt = mcp(&app, &tidy, "orders_force_delete", json!({ "target_ids": [ids[0]] })).await;
    assert_eq!(receipt["status"], "pending_approval", "{receipt}");
    assert_eq!(receipt["confirm_by"], "user:1", "{receipt}");
    let approval = receipt["approval_id"].as_str().unwrap().to_owned();
    app.post(format!("{API}/approvals/{approval}/approve"))
        .token(&admin)
        .json(json!({}))
        .await
        .assert_not_found();
    let ada = app
        .scope(async || app::models::User::find(1).await)
        .await
        .expect("query")
        .expect("Ada");
    app.post(format!("/admin/api/v2/approvals/{approval}/approve"))
        .acting_as(&ada)
        .json(json!({}))
        .await
        .assert_ok();
    let purged = app
        .get(format!("{API}/audit?event=resource.force_deleted"))
        .token(&admin)
        .await;
    assert_eq!(purged.json()["data"][0]["approved_by_id"], "user:1");
    let restored = app
        .post(format!("{API}/resources/orders/actions/@restore"))
        .token(&admin)
        .json(json!({ "target_ids": [ids[1]] }))
        .await;
    restored.assert_ok();
}

#[laravel::test(app = crate::common::create)]
async fn agents_learn_their_token_and_limits_and_never_read_the_audit_log(app: Application) {
    let moderator = mint(
        &app,
        Token::agent("moderator-agent").role("moderator").name("Moderator"),
    )
    .await;
    let schema = app.get(format!("{API}/schema")).token(&moderator).await;
    assert_eq!(schema.json()["actor"]["token"]["name"], "Moderator");
    assert_eq!(schema.json()["panel"]["limits"]["max_targets"], 100);
    let admin = mint(&app, Token::human(1).role("admin")).await;
    app.get(format!("{API}/audit")).token(&admin).await.assert_ok();
    let helper = mint(&app, Token::delegated(1, "helper").role("admin")).await;
    assert!(!tools(&app, &helper).await.contains(&"audit_list".to_owned()));
    assert!(!tools(&app, &moderator).await.contains(&"audit_list".to_owned()));
    let feed = mint(&app, Token::service("catalog-feed").role("ops").read_only()).await;
    assert!(!tools(&app, &feed).await.contains(&"audit_list".to_owned()));
    let direct = mcp(&app, &feed, "audit_list", json!({})).await;
    assert_eq!(direct["error"]["code"], "not_found", "{direct}");
}
