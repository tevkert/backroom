//! What an order accepts: a quantity of 1–50, one of the warehouses, and lines that don't repeat
//! the order's own product, checked on the order on every write that can break it.

use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common::{self, Person};

/// The `paths` a `422` names.
fn paths(reply: &Value) -> Vec<Value> {
    reply["error"]["paths"].as_array().cloned().unwrap_or_default()
}

fn names_line(reply: &Value, index: u64) -> bool {
    paths(reply)
        .iter()
        .any(|path| path["field"] == "lines" && path["path"] == json!([index, "product_id"]))
}

#[laravel::test(app = common::create)]
async fn quantity_and_warehouse_are_checked(app: Application) {
    let ben = Person::sign_in(&app, "ben@example.com").await;
    let jack = common::product(&app, "OPS-001").await;
    for (field, value) in [
        ("quantity", json!(0)),
        ("quantity", json!(51)),
        ("warehouse", json!("lisbon")),
    ] {
        let mut body = json!({ "product_id": jack.id, "quantity": 1, "warehouse": "ams", "customer": "Checks" });
        body[field] = value.clone();
        let refused = ben.post(&app, "/resources/orders", body).await;
        assert_eq!(refused.status(), 422, "{field} {value}: {}", refused.text());
        assert!(
            refused.json()["error"]["fields"].get(field).is_some(),
            "{}",
            refused.text()
        );
    }
}

#[laravel::test(app = common::create)]
async fn a_new_line_repeating_the_orders_product_is_refused_on_its_row(app: Application) {
    let ben = Person::sign_in(&app, "ben@example.com").await;
    let jack = common::product(&app, "OPS-001").await;
    let tape = common::product(&app, "OPS-006").await;
    let refused = ben
        .post(
            &app,
            "/resources/orders",
            json!({
                "product_id": jack.id, "quantity": 1, "warehouse": "ams", "customer": "Twice",
                "lines": { "rows": [{ "product_id": tape.id, "quantity": 1 }, { "product_id": jack.id, "quantity": 2 }] },
            }),
        )
        .await;
    assert_eq!(refused.status(), 422, "{}", refused.text());
    let reply = refused.json();
    assert!(names_line(&reply, 1), "{reply}");
    assert!(!names_line(&reply, 0), "{reply}");
    assert_eq!(
        paths(&reply)[0]["message"],
        "Add more of the same product to the quantity instead.",
        "{reply}"
    );
}

#[laravel::test(app = common::create)]
async fn an_edit_that_makes_a_line_repeat_the_orders_product_is_refused(app: Application) {
    // OP-1008: a hand truck (OPS-008), with lines of stretch wrap (OPS-002) and tape (OPS-006).
    let ben = Person::sign_in(&app, "ben@example.com").await;
    let order = common::order(&app, "OP-1008").await;
    let wrap = common::product(&app, "OPS-002").await;
    let tape = common::product(&app, "OPS-006").await;
    let truck = common::product(&app, "OPS-008").await;
    let path = common::record(&order);
    let record = ben.get(&app, &path).await.assert_ok().json();
    let lines = record["inline"]["lines"].clone();
    let rows: Vec<Value> = lines["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| json!({ "id": row["id"], "product_id": row["product_id"], "quantity": row["quantity"] }))
        .collect();

    // The order's product changed to the first line's, the lines left out.
    let refused = ben.patch(&app, &path, json!({ "product_id": wrap.id })).await;
    assert_eq!(refused.status(), 422, "{}", refused.text());
    assert!(names_line(&refused.json(), 0), "{}", refused.text());

    // The order's product changed to the second line's, the lines sent unchanged.
    let refused = ben
        .patch(
            &app,
            &path,
            json!({ "product_id": tape.id, "lines": { "rows": rows.clone(), "version": lines["version"] } }),
        )
        .await;
    assert_eq!(refused.status(), 422, "{}", refused.text());
    assert!(names_line(&refused.json(), 1), "{}", refused.text());

    // A new line of the order's own product.
    let mut more = rows.clone();
    more.push(json!({ "product_id": truck.id, "quantity": 1 }));
    let refused = ben
        .patch(
            &app,
            &path,
            json!({ "lines": { "rows": more, "version": lines["version"] } }),
        )
        .await;
    assert_eq!(refused.status(), 422, "{}", refused.text());
    assert!(names_line(&refused.json(), 2), "{}", refused.text());

    // The first row sent without its product (only its quantity changed): the repeat is still
    // the second row, not the first.
    let mut partial = rows.clone();
    partial[0] = json!({ "id": rows[0]["id"], "quantity": 4 });
    let refused = ben
        .patch(
            &app,
            &path,
            json!({ "product_id": tape.id, "lines": { "rows": partial, "version": lines["version"] } }),
        )
        .await;
    assert_eq!(refused.status(), 422, "{}", refused.text());
    assert!(names_line(&refused.json(), 1), "{}", refused.text());
    assert!(!names_line(&refused.json(), 0), "{}", refused.text());

    let after = common::order(&app, "OP-1008").await;
    assert_eq!(
        (after.product_id, after.total_cents),
        (order.product_id, order.total_cents)
    );
}

#[laravel::test(app = common::create)]
async fn an_edit_against_an_old_version_is_refused(app: Application) {
    let ben = Person::sign_in(&app, "ben@example.com").await;
    let order = common::order(&app, "OP-1002").await;
    let refused = ben
        .send(app.patch(format!("{}{}", common::SESSION, common::record(&order))))
        .header("if-match", "\"not-the-version\"")
        .json(json!({ "quantity": 3 }))
        .await;
    assert_eq!(refused.status(), 409, "{}", refused.text());
    assert_eq!(refused.json()["error"]["code"], "record_changed", "{}", refused.text());
    assert_eq!(common::order(&app, "OP-1002").await.quantity, order.quantity);
}
