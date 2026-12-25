//! The server and the SPA agree on a resource form's fields per mode. The server's decide what a
//! create or edit screen may claim and what `inspect` reports as the native remainder; the SPA's
//! (`formFieldsOf`) are what the form draws. This test writes the actor's schema entry and the
//! server's names to `ui/test/fixtures/form-fields.json` (`UPDATE_GOLDEN=1`), and the SPA suite
//! checks its own names against them.

use crate::common::{self, token};

use backroom::prelude::*;
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

#[model(table = "issues")]
#[derive(Admin)]
pub struct M57Drift {
    pub id: i64,
    pub number: String,
    pub status: String,
    pub priority: Option<String>,
    pub customer_email: String,
    pub quantity: i64,
    pub gift: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for M57Drift {
    fn options(o: &mut Options<Self>) {
        o.slug("m57-drift");
        o.screens(|s| {
            s.create("ext-compose", M57Drift::number);
            s.edit("ext-compose", M57Drift::number);
        });
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(M57Drift::number);
        // Written on create, shown disabled on edit.
        f.field(M57Drift::status).read_only_on_update();
        f.field(M57Drift::customer_email);
        f.field(M57Drift::quantity);
        f.field(M57Drift::gift);
        // Read-only in the main column: shown disabled on edit, absent on create.
        f.field(M57Drift::created_at);
        f.panel("Side", |f| {
            // Read-only in the aside with a default: on create it shows as the starting value.
            f.field(M57Drift::priority).read_only().default("normal");
            // Derived: in the aside, a value on edit only.
            f.computed("shout", (M57Drift::number,), |(number,): (String,)| {
                number.to_uppercase()
            });
        })
        .aside();
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

fn app() -> Application {
    let ext = Extension::new("ext", laravel::embed!("tests/m57_ext"))
        .abi(1)
        .module("eager.js")
        .element("ext-compose");
    common::configure_with(common::panel().discover(module_path!()).extension(ext)).create()
}

fn fixture() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ui/test/fixtures/form-fields.json")
}

#[laravel::test(app = app)]
async fn the_server_and_the_spa_list_the_same_form_fields(app: Application) {
    let token = token(&app, "user:m57-drift", ActorKind::Human, &["admin"]).await;
    let schema: Value = app.get(format!("{API}/schema")).token(&token).await.json();
    let resource = schema["resources"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|resource| resource["slug"] == "m57-drift")
        .cloned()
        .expect("m57-drift in the schema");
    let run = app
        .command("backroom:inspect m57-drift --kind human --role admin --json")
        .await;
    run.assert_successful();
    let report: Value = serde_json::from_str(run.output()).expect("json");
    // The claimed field leads each form, so the claim and the native remainder are the form in order.
    let names = |mode: &str| -> Vec<String> {
        let screen = &report["screens"][mode];
        let listed = |key: &str| {
            screen[key]
                .as_array()
                .unwrap_or_else(|| panic!("{mode}.{key} in {screen}"))
                .iter()
                .map(|name| name.as_str().expect("a name").to_owned())
                .collect::<Vec<_>>()
        };
        [listed("fields"), listed("native")].concat()
    };
    let create = names("create");
    let edit = names("edit");
    // What the fixture covers: a read-only aside field with a default shows on create; a field
    // read-only on update and read-only ones (a timestamp, a derived aside value) show on edit;
    // the key never shows.
    assert_eq!(
        create,
        ["number", "status", "customer_email", "quantity", "gift", "priority"]
    );
    assert_eq!(
        edit,
        [
            "number",
            "status",
            "customer_email",
            "quantity",
            "gift",
            "created_at",
            "priority",
            "updated_at",
            "shout"
        ]
    );

    // What the form reads of the entry, and nothing that could differ from one database to another.
    let form = json!({
        "slug": resource["slug"],
        "id_field": resource["id_field"],
        "fields": resource["fields"],
        "layout": resource["layout"],
    });
    let text = format!(
        "{}\n",
        serde_json::to_string_pretty(&json!({ "resource": form, "create": create, "edit": edit })).expect("json")
    );
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(fixture(), &text).expect("write the fixture");
        return;
    }
    let held = std::fs::read_to_string(fixture()).unwrap_or_default();
    assert!(
        held == text,
        "ui/test/fixtures/form-fields.json is out of date: rerun with UPDATE_GOLDEN=1, then the SPA suite"
    );
}
