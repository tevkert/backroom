//! The Orders screens as each person's manifest describes them (pinned as `schema.<role>.json`,
//! the manifests the SPA's compatibility gate mounts with), and nothing of them for agents.

use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common::{self, API, Person};
use crate::golden;

/// Each seeded person and the role their golden is named after.
const PEOPLE: [(&str, &str); 4] = [
    ("ada@example.com", "admin"),
    ("ben@example.com", "sales"),
    ("sam@example.com", "supervisor"),
    ("dina@example.com", "dispatcher"),
];

fn orders(manifest: &Value) -> &Value {
    manifest["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == "orders")
        .expect("orders")
}

/// The fields of Orders this manifest lets its reader change on an edit.
fn writable_on_update(manifest: &Value) -> Vec<String> {
    orders(manifest)["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .filter(|field| field["x-admin"]["writable_on_update"] == true)
        .filter_map(|field| field["x-admin"]["name"].as_str().map(str::to_owned))
        .collect()
}

#[laravel::test(app = common::create)]
async fn each_persons_manifest_matches_its_golden(app: Application) {
    for (email, role) in PEOPLE {
        let person = Person::sign_in(&app, email).await;
        let manifest = person.get(&app, "/schema").await.assert_ok().json();
        assert!(
            !manifest["resources"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["slug"] == "suppliers")
        );
        golden::check(&format!("schema.{role}.json"), &golden::mask_schema(manifest));
    }
}

#[laravel::test(app = common::create)]
async fn each_role_gets_the_screens_it_may_use(app: Application) {
    let board = json!({ "tag": "ops-board", "label": "Board", "fields": ["number", "status", "customer", "placed_on", "total_cents", "warehouse"] });
    let review = json!({ "tag": "ops-review", "label": "Review" });
    let claims = json!(["product_id", "quantity", "warehouse"]);
    for (email, role) in PEOPLE {
        let person = Person::sign_in(&app, email).await;
        let manifest = person.get(&app, "/schema").await.assert_ok().json();
        let screens = &orders(&manifest)["screens"];
        assert_eq!(screens["index"], board, "{role}");
        assert_eq!(screens["detail"], review, "{role}");
        assert_eq!(
            screens["edit"],
            json!({ "tag": "ops-compose", "fields": claims }),
            "{role}"
        );
        let writable = writable_on_update(&manifest);
        match role {
            "dispatcher" => {
                assert!(screens.get("create").is_none(), "Dina creates no order: {screens}");
                assert_eq!(writable, ["notes"], "the dispatcher writes only the notes");
            }
            "supervisor" => {
                assert!(screens.get("create").is_none(), "{screens}");
                assert_eq!(writable, ["warehouse", "notes"]);
            }
            _ => {
                assert_eq!(
                    screens["create"],
                    json!({ "tag": "ops-compose", "label": "Order", "fields": claims }),
                    "{role}"
                );
                for name in ["product_id", "quantity", "warehouse", "notes"] {
                    assert!(writable.iter().any(|one| one == name), "{role}: {name} in {writable:?}");
                }
            }
        }
    }
}

#[laravel::test(app = common::create)]
async fn agents_get_nothing_of_the_screens(app: Application) {
    let agent = common::assistant(&app).await;
    let tools = common::mcp_tools(&app, &agent).await;
    let text = serde_json::to_string(&tools).expect("tools");
    assert!(!text.contains("ops-") && !text.contains("screens"), "{text}");
    // What the CLI's `schema` prints: the screens are one key of each resource, and nothing else
    // in it names a screen's element.
    let mut schema = app.get(format!("{API}/schema")).token(&agent).await.assert_ok().json();
    for resource in schema["resources"].as_array_mut().expect("resources") {
        resource.as_object_mut().expect("a resource").remove("screens");
    }
    let text = schema.to_string();
    assert!(
        !text.contains("ops-board") && !text.contains("ops-review") && !text.contains("ops-compose"),
        "{text}"
    );
}

#[laravel::test(app = common::native)]
async fn native_fixtures_are_admin_only(app: Application) {
    app.command("order-ops:native-fixtures").await.assert_successful();
    for (email, role) in PEOPLE {
        let session = Person::sign_in(&app, email).await;
        let manifest = session.get(&app, "/schema").await.assert_ok().json();
        for slug in ["suppliers", "supplier-contacts"] {
            assert_eq!(
                manifest["resources"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|r| r["slug"] == slug),
                role == "admin",
                "{role} {slug}"
            );
        }
        if role == "admin" {
            assert_eq!(manifest["dashboard"]["resource_lists"][0]["id"], "flagged");
            assert_eq!(
                session.get(&app, "/resources/suppliers").await.assert_ok().json()["total"],
                30
            );
        }
    }
}
