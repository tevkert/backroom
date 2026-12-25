//! The values only the server writes: an order's status, number, total and date. Every role's
//! manifest shows them read-only and in no write schema; creating works without them; naming one
//! is refused on every surface, by name when the actor can read it and as unknown when it can't.

use backroom::audit::{AuditLog, Outcome};
use laravel::testing::prelude::*;
use order_ops::models::Order;
use serde_json::{Value, json};

use crate::common::{self, API, Person};

const SERVER_VALUES: [&str; 5] = ["seq", "number", "status", "placed_on", "total_cents"];

/// Field `name` of Orders in `manifest`.
fn field<'a>(manifest: &'a Value, name: &str) -> &'a Value {
    manifest["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == "orders")
        .expect("orders")["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["x-admin"]["name"] == name)
        .unwrap_or_else(|| panic!("field {name}"))
}

/// How many refused writes on Orders `actor` has in the audit log.
async fn denied(app: &Application, actor: String) -> usize {
    app.scope(async move || {
        AuditLog::query()
            .filter(AuditLog::actor_id.eq(actor) & AuditLog::resource_slug.eq("orders"))
            .get()
            .await
    })
    .await
    .expect("audit")
    .into_iter()
    .filter(|entry| entry.outcome == Outcome::Denied)
    .count()
}

#[laravel::test(app = common::create)]
async fn every_role_reads_the_server_values_as_read_only_and_writes_none(app: Application) {
    for email in [
        "ada@example.com",
        "ben@example.com",
        "sam@example.com",
        "dina@example.com",
    ] {
        let person = Person::sign_in(&app, email).await;
        let manifest = person.get(&app, "/schema").await.assert_ok().json();
        for name in SERVER_VALUES {
            let admin = &field(&manifest, name)["x-admin"];
            assert_eq!(admin["read_only"], true, "{email}: {name}");
            assert_eq!(admin["writable_on_create"], false, "{email}: {name}");
            assert_eq!(admin["writable_on_update"], false, "{email}: {name}");
            assert!(admin.get("create_schema").is_none(), "{email}: {name}");
        }
        for name in ["status", "placed_on"] {
            assert_eq!(
                field(&manifest, name)["x-admin"]["server_value"],
                "set_on_create",
                "{email}: {name}"
            );
        }
        for name in ["seq", "number", "total_cents"] {
            assert!(
                field(&manifest, name).get("default").is_some(),
                "{email}: {name} has a server default"
            );
        }
    }
}

#[laravel::test(app = common::create)]
async fn sales_and_admins_create_orders_the_server_numbers_dates_and_totals(app: Application) {
    app.travel_to("2026-12-10T12:00:00Z".parse::<laravel::time::Timestamp>().unwrap());
    // OPS-003 is on sale (199.00) until 2099; OPS-002 is 18.50.
    let printer = common::product(&app, "OPS-003").await;
    let wrap = common::product(&app, "OPS-002").await;
    for (next, email) in [(1016, "ben@example.com"), (1017, "ada@example.com")] {
        let person = Person::sign_in(&app, email).await;
        let created = person
            .post(
                &app,
                "/resources/orders",
                json!({
                    "product_id": printer.id,
                    "quantity": 2,
                    "warehouse": "ams",
                    "customer": "Pier Nine",
                    "lines": { "rows": [{ "product_id": wrap.id, "quantity": 3 }] },
                }),
            )
            .await;
        assert_eq!(created.status(), 201, "{email}: {}", created.text());
        let data = &created.json()["data"];
        assert_eq!(data["status"], "pending", "{email}");
        assert_eq!(data["number"], format!("OP-{next}"), "{email}");
        assert_eq!(data["total_cents"], 2 * 19_900 + 3 * 1_850, "{email}");
        assert_eq!(data["placed_on"], "2026-12-10", "{email}");
    }
}

#[laravel::test(app = common::create)]
async fn after_op_9999_comes_op_10000(app: Application) {
    let printer = common::product(&app, "OPS-003").await;
    let template = common::order(&app, "OP-1001").await;
    app.scope(async move || {
        laravel::model::create!(Order {
            seq: 9999_i64,
            number: "OP-9999",
            customer: template.customer.clone(),
            reference: None::<String>,
            product_id: template.product_id,
            quantity: template.quantity,
            warehouse: template.warehouse.clone(),
            status: template.status,
            placed_on: template.placed_on,
            total_cents: template.total_cents,
        })
        .await
    })
    .await
    .expect("OP-9999 inserted");
    let ben = Person::sign_in(&app, "ben@example.com").await;
    let created = ben
        .post(
            &app,
            "/resources/orders",
            json!({ "product_id": printer.id, "quantity": 1, "warehouse": "utr", "customer": "Ten Thousand" }),
        )
        .await;
    assert_eq!(created.status(), 201, "{}", created.text());
    assert_eq!(created.json()["data"]["number"], "OP-10000");
}

#[laravel::test(app = common::create)]
async fn a_person_naming_a_server_value_is_refused_by_name_on_the_session_and_the_token(app: Application) {
    let order = common::order(&app, "OP-1001").await;
    let printer = common::product(&app, "OPS-003").await;
    let values = [
        ("seq", json!(5000)),
        ("number", json!("OP-5000")),
        ("status", json!("dispatched")),
        ("placed_on", json!("2026-01-01")),
        ("total_cents", json!(1)),
    ];
    for (email, role) in [("ben@example.com", "sales"), ("ada@example.com", "admin")] {
        let person = Person::sign_in(&app, email).await;
        let token = common::person_token(&app, email, role).await;
        let actor = format!("user:{}", person.user.id);
        // The token's refusals are audited under the same person.
        for (name, value) in &values {
            let audited = denied(&app, actor.clone()).await;
            let patched = person
                .patch(&app, &common::record(&order), json!({ *name: value }))
                .await;
            assert_eq!(patched.status(), 403, "{email} PATCH {name}: {}", patched.text());
            assert!(
                patched.json()["error"]["fields"].get(*name).is_some(),
                "{email}: {}",
                patched.text()
            );
            let created = person
                .post(
                    &app,
                    "/resources/orders",
                    json!({ "product_id": printer.id, "quantity": 1, "warehouse": "ams", "customer": "X", *name: value }),
                )
                .await;
            assert_eq!(created.status(), 403, "{email} POST {name}: {}", created.text());
            assert!(
                created.json()["error"]["fields"].get(*name).is_some(),
                "{email}: {}",
                created.text()
            );
            let bearer = app
                .patch(format!("{API}{}", common::record(&order)))
                .token(&token)
                .json(json!({ *name: value }))
                .await;
            assert_eq!(bearer.status(), 403, "{email} token PATCH {name}: {}", bearer.text());
            assert!(
                bearer.json()["error"]["fields"].get(*name).is_some(),
                "{email}: {}",
                bearer.text()
            );
            assert_eq!(
                denied(&app, actor.clone()).await,
                audited + 3,
                "{email}: each refusal is audited"
            );
        }
    }
    assert_eq!(common::order(&app, "OP-1001").await.status, order.status);
}

#[laravel::test(app = common::create)]
async fn the_agent_naming_a_server_value_is_refused_by_name_or_as_unknown(app: Application) {
    let order = common::order(&app, "OP-1001").await;
    let agent = common::assistant(&app).await;
    let actor = "agent:ops-assistant".to_owned();
    let readable = [
        ("number", json!("OP-5000")),
        ("status", json!("dispatched")),
        ("placed_on", json!("2026-01-01")),
        ("total_cents", json!(1)),
    ];
    for (name, value) in &readable {
        let audited = denied(&app, actor.clone()).await;
        let bearer = app
            .patch(format!("{API}{}", common::record(&order)))
            .token(&agent)
            .json(json!({ *name: value }))
            .await;
        assert_eq!(bearer.status(), 403, "PATCH {name}: {}", bearer.text());
        assert!(
            bearer.json()["error"]["fields"].get(*name).is_some(),
            "{}",
            bearer.text()
        );
        let called = common::mcp(
            &app,
            &agent,
            "orders_update",
            json!({ "id": order.id.to_string(), *name: value }),
        )
        .await;
        assert_eq!(called["isError"], true, "MCP {name}: {called}");
        assert_eq!(
            denied(&app, actor.clone()).await,
            audited + 2,
            "{name}: each refusal is audited"
        );
    }
    // `seq` isn't the agent's to read, so it doesn't exist for it.
    let bearer = app
        .patch(format!("{API}{}", common::record(&order)))
        .token(&agent)
        .json(json!({ "seq": 5000 }))
        .await;
    assert_eq!(bearer.status(), 422, "{}", bearer.text());
    assert_eq!(
        bearer.json()["error"]["fields"]["seq"][0],
        "Unknown field.",
        "{}",
        bearer.text()
    );
    let tools = common::mcp_tools(&app, &agent).await;
    let update = tools
        .iter()
        .find(|tool| tool["name"] == "orders_update")
        .expect("orders_update");
    let properties = update["inputSchema"]["properties"].as_object().expect("properties");
    for name in SERVER_VALUES {
        assert!(!properties.contains_key(name), "orders_update takes no {name}");
    }
    assert_eq!(common::order(&app, "OP-1001").await.status, order.status);
}
