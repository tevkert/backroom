//! The schema in parts: `/schema/index` names what `/schema` holds for the caller and nothing else,
//! `/schema/resources/{slug}` and `/schema/pages/{page}` answer one entry of it field for field, each
//! with its own `ETag`, and what the caller may not see answers as what doesn't exist.

use backroom::prelude::*;
use laravel::model::model;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common;

const API: &str = "/api/admin/v2";

/// Parcels, which clerks read and act on.
#[model(table = "m15_parcels")]
#[derive(Admin)]
pub struct Parcel {
    pub id: i64,
    pub name: String,
    pub status: String,
    pub owner: String,
}

#[backroom::resource]
impl ModelResource for Parcel {
    fn options(o: &mut Options<Self>) {
        o.slug("slice-parcels").group("Shop");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Parcel::id);
        f.field(Parcel::name).searchable(true);
        f.field(Parcel::status);
        f.field(Parcel::owner).read_roles(["admin"]);
    }

    fn views() -> Views<Self> {
        views![
            View::new("everything", "Everything"),
            View::new("audited", "Audited").roles(["admin"])
        ]
    }

    fn metrics() -> Metrics<Self> {
        metrics![Metric::count("Parcels")]
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk"], Ops::READ | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![weigh, seal, audit]
    }
}

/// Weighs parcels.
#[backroom::action(read_only, roles("admin", "clerk"))]
async fn weigh(rows: Targets<Parcel>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Weighed {}.", rows.len())))
}

/// Seals parcels: for admins.
#[backroom::action(read_only, roles("admin"))]
async fn seal(rows: Targets<Parcel>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Sealed {}.", rows.len())))
}

/// Audits parcels: only where the audited view shows them.
#[backroom::action(read_only, roles("admin", "clerk"), show(row, view("audited")))]
async fn audit(rows: Targets<Parcel>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Audited {}.", rows.len())))
}

/// Safes, which only admins see; clerks may still run the check a page offers.
#[model(table = "m15_parcels")]
#[derive(Admin)]
pub struct Safe {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Safe {
    fn options(o: &mut Options<Self>) {
        o.slug("slice-safes");
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk"], Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![check_safes]
    }
}

/// Checks the safes.
#[backroom::action(read_only, roles("admin", "clerk"), standalone(Safe))]
async fn check_safes() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Checked."))
}

/// Opens the day.
#[backroom::action(standalone, read_only, roles("admin", "clerk"))]
async fn open_day() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Opened."))
}

/// Closes the books: for admins.
#[backroom::action(standalone, read_only, roles("admin"))]
async fn close_books() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Closed."))
}

/// Counts something, for everyone on the desk.
#[backroom::widget(roles("admin", "clerk"))]
async fn desk_count(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(3))
}

/// For admins.
#[backroom::widget(roles("admin"))]
async fn vault_count(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(7))
}

fn app() -> Application {
    common::configure_with(
        common::panel()
            .discover(module_path!())
            .widget(desk_count)
            .widget(vault_count)
            .page(
                Page::new("slice-desk", "Desk")
                    .group("Shop")
                    .action::<Safe>("check_safes")
                    .standalone_action(open_day)
                    .standalone_action(close_books)
                    .tab("day", "Day", |tab| {
                        tab.actions_inline(["open_day"])
                            // It stands in the header too, and is named once.
                            .action_group_of::<Safe>("Checks", ["check_safes"])
                            .record::<Parcel>(1)
                            .section_id("first-parcel")
                            .read_only()
                    })
                    .tab("books", "Books", |tab| tab.actions_inline(["close_books"])),
            )
            .page(
                Page::new("slice-vault", "Vault")
                    .roles(["admin"])
                    .standalone_action(close_books),
            ),
    )
    .create()
}

async fn get(app: &Application, raw: &str, path: &str) -> TestResponse {
    app.get(format!("{API}{path}")).token(raw).await
}

async fn read(app: &Application, raw: &str, path: &str) -> Value {
    let response = get(app, raw, path).await;
    response.assert_ok();
    response.json()
}

async fn admin(app: &Application) -> String {
    common::token(app, "user:slice-admin", ActorKind::Human, &["admin"]).await
}

async fn clerk(app: &Application) -> String {
    common::token(app, "user:slice-clerk", ActorKind::Human, &["clerk"]).await
}

/// The entries of `list`, by `key`.
fn named(list: &Value, key: &str) -> Vec<String> {
    list.as_array()
        .expect("a list")
        .iter()
        .map(|entry| entry[key].as_str().expect("a name").to_owned())
        .collect()
}

fn entry<'v>(list: &'v Value, key: &str, name: &str) -> &'v Value {
    list.as_array()
        .expect("a list")
        .iter()
        .find(|entry| entry[key] == name)
        .unwrap_or_else(|| panic!("no {name} in {list}"))
}

/// The error a refusal says, without what differs between two requests.
fn refusal(response: &TestResponse) -> Value {
    let mut body = response.json();
    if let Some(error) = body.get_mut("error").and_then(Value::as_object_mut) {
        error.remove("trace_id");
    }
    body
}

#[laravel::test(app = app)]
async fn a_slice_is_its_entry_of_the_schema(app: Application) {
    for raw in [admin(&app).await, clerk(&app).await] {
        let schema = read(&app, &raw, "/schema").await;
        let resources = schema["resources"].as_array().expect("resources");
        let pages = schema["pages"].as_array().expect("pages");
        assert!(!resources.is_empty() && !pages.is_empty(), "{schema}");
        for resource in resources {
            let slug = resource["slug"].as_str().expect("a slug");
            let slice = read(&app, &raw, &format!("/schema/resources/{slug}")).await;
            assert_eq!(&slice, resource, "{slug}");
        }
        for page in pages {
            let id = page["id"].as_str().expect("an id");
            let slice = read(&app, &raw, &format!("/schema/pages/{id}")).await;
            assert_eq!(&slice, page, "{id}");
        }
    }
}

#[laravel::test(app = app)]
async fn the_index_names_what_the_schema_holds(app: Application) {
    for raw in [admin(&app).await, clerk(&app).await] {
        let schema = read(&app, &raw, "/schema").await;
        let index = read(&app, &raw, "/schema/index").await;
        for key in ["panel", "actor", "identity", "tenancy", "widgets"] {
            assert_eq!(index[key], schema[key], "{key}");
        }
        assert_eq!(named(&index["resources"], "slug"), named(&schema["resources"], "slug"));
        assert_eq!(named(&index["pages"], "id"), named(&schema["pages"], "id"));
        for resource in schema["resources"].as_array().expect("resources") {
            let brief = entry(&index["resources"], "slug", resource["slug"].as_str().expect("a slug"));
            for key in ["label", "plural_label", "group"] {
                assert_eq!(brief[key], resource[key], "{key}");
            }
            for key in ["actions", "views", "metrics"] {
                assert_eq!(brief[key], json!(named(&resource[key], "name")), "{key} of {brief}");
            }
        }
        // The route map and the conventions stay on the whole schema, which the index points to.
        assert!(index.get("endpoints").is_none() && index.get("conventions").is_none());
        assert_eq!(
            index["schema_paths"],
            json!({
                "index": "/schema/index",
                "resource": "/schema/resources/{slug}",
                "page": "/schema/pages/{page}",
                "full": "/schema",
            })
        );
    }
}

/// What the caller may not see isn't named: a resource, a view, an action for others, an action whose
/// only views are hidden, a page, a tab and the action in it, a widget.
#[laravel::test(app = app)]
async fn the_index_names_nothing_the_caller_may_not_see(app: Application) {
    let index = read(&app, &clerk(&app).await, "/schema/index").await;
    let parcels = entry(&index["resources"], "slug", "slice-parcels");
    assert_eq!(parcels["group"], "Shop");
    assert_eq!(parcels["actions"], json!(["weigh"]), "{parcels}");
    assert_eq!(parcels["views"], json!(["everything"]), "{parcels}");
    assert_eq!(
        parcels["abilities"],
        json!({
            "get": true, "create": false, "update": false, "delete": false, "soft_delete": false,
            "duplicate": false, "reorder": false, "explore": true, "import": false, "restore": false,
            "force_delete": false,
        })
    );
    // A page's action keeps the resource it belongs to, which this caller can't list.
    assert_eq!(
        index["pages"],
        json!([{
            "id": "slice-desk",
            "title": "Desk",
            "group": "Shop",
            "tabs": ["day"],
            "actions": [
                { "resource": "slice-safes", "action": "check_safes" },
                { "resource": "page.slice-desk", "action": "open_day" },
            ],
            "sections": ["first-parcel"],
        }])
    );
    let said = index.to_string();
    for hidden in ["vault", "close_books", "seal", "audited", "\"audit\"", "books"] {
        assert!(!said.contains(hidden), "{hidden} in {said}");
    }
    assert_eq!(
        named(&index["resources"], "slug")
            .iter()
            .filter(|slug| *slug == "slice-safes")
            .count(),
        0
    );

    let whole = read(&app, &admin(&app).await, "/schema/index").await;
    let parcels = entry(&whole["resources"], "slug", "slice-parcels");
    assert_eq!(parcels["actions"], json!(["weigh", "seal", "audit"]), "{parcels}");
    assert_eq!(parcels["abilities"]["create"], true, "{parcels}");
    entry(&whole["resources"], "slug", "slice-safes");
    assert_eq!(named(&whole["pages"], "id"), ["slice-desk", "slice-vault"]);
    assert_eq!(whole["pages"][0]["tabs"], json!(["day", "books"]));
}

#[laravel::test(app = app)]
async fn a_hidden_part_is_one_that_doesnt_exist(app: Application) {
    let clerk = clerk(&app).await;
    let missing = get(&app, &clerk, "/schema/resources/slice-nowhere").await;
    missing.assert_not_found();
    let missing = refusal(&missing);
    // A resource the clerk can't list, and the owner of a page's actions, which nobody lists.
    for slug in ["slice-safes", "page.slice-desk", "page.slice-vault"] {
        let hidden = get(&app, &clerk, &format!("/schema/resources/{slug}")).await;
        hidden.assert_not_found();
        assert_eq!(refusal(&hidden), missing, "{slug}");
    }
    let missing = get(&app, &clerk, "/schema/pages/slice-nowhere").await;
    missing.assert_not_found();
    let hidden = get(&app, &clerk, "/schema/pages/slice-vault").await;
    hidden.assert_not_found();
    assert_eq!(refusal(&hidden), refusal(&missing));
}

#[laravel::test(app = app)]
async fn each_part_has_its_own_etag(app: Application) {
    let clerk = clerk(&app).await;
    let mut tags = Vec::new();
    for path in [
        "/schema",
        "/schema/index",
        "/schema/resources/slice-parcels",
        "/schema/pages/slice-desk",
    ] {
        let first = get(&app, &clerk, path).await;
        first.assert_ok();
        assert_eq!(first.header("cache-control"), Some("private, no-cache"), "{path}");
        let tag = first.header("etag").expect("an ETag").to_owned();
        let again = app
            .get(format!("{API}{path}"))
            .token(&clerk)
            .header("if-none-match", &tag)
            .await;
        again.assert_status(304);
        assert!(again.text().is_empty(), "{path}");
        // Another part's tag doesn't stand for this one.
        for other in &tags {
            let other = app
                .get(format!("{API}{path}"))
                .token(&clerk)
                .header("if-none-match", other)
                .await;
            other.assert_ok();
        }
        tags.push(tag);
    }
}
