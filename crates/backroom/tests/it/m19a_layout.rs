//! The manifest's `layout` per actor (only tabs and panels
//! holding a field the actor gets), orphans and top-level panels joining the first tab, repeated
//! patches keeping placement, spans, and `inspect`'s Layout lines. The layout boot errors are in
//! `m19a_boot`.

use crate::common;

use backroom::inspect::{inspect, parse_actor, render};
use backroom::prelude::*;
use backroom::{FormLayout, FormPanel, FormTab, ModelStore};
use laravel::model::model;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

/// A catalog item laid out in two tabs, an admins-only tab, a top-level panel, an aside, and an
/// orphan field.
#[model(table = "l_items")]
#[derive(Admin)]
pub struct Item {
    pub id: i64,
    pub name: String,
    pub sku: String,
    pub description: Option<String>,
    pub note: Option<String>,
    pub secret: Option<String>,
    pub active: bool,
    pub cost_cents: Option<i32>,
}

#[backroom::resource]
impl ModelResource for Item {
    fn fields(f: &mut Fields<Self>) {
        f.tab("Catalog", |f| {
            f.panel("Basics", |f| {
                f.field(Item::name).span(2);
                f.field(Item::description).markdown().span_full().human_only();
            })
            .columns(3);
        });
        f.tab("Details", |f| {
            f.field(Item::sku).human_only();
        });
        f.tab("Restricted", |f| {
            f.field(Item::secret).read_roles(["admin"]).human_only();
        });
        f.panel("Status", |f| {
            f.field(Item::active).human_only();
        })
        .aside();
        f.panel("Internal", |f| {
            f.field(Item::cost_cents).human_only();
        })
        .description("Not shown to customers.")
        .collapsed();
        // A repeated patch outside every tab and panel keeps the placement.
        f.field(Item::name).label("Title");
        // `note` is in no tab or panel: it joins the first tab.
        f.human_only(Item::note);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk"], Ops::READ)
    }
}

fn app() -> Application {
    common::configure_with(
        BackroomPanel::new("m19a-layout")
            .admin_roles(["admin"])
            .discover(module_path!()),
    )
    .create()
}

async fn items(app: &Application, token: &str) -> Value {
    let schema = app.get(format!("{API}/schema")).token(token).await.json();
    schema["resources"]
        .as_array()
        .and_then(|resources| resources.iter().find(|resource| resource["slug"] == "items"))
        .cloned()
        .expect("items")
}

/// `name → (tab, panel, span)` as the manifest's fields say.
fn places(resource: &Value) -> Vec<(String, Value, Value, Value)> {
    resource["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .map(|field| {
            let admin = &field["x-admin"];
            (
                admin["name"].as_str().unwrap_or_default().to_owned(),
                admin["tab"].clone(),
                admin["panel"].clone(),
                admin["span"].clone(),
            )
        })
        .collect()
}

fn place<'a>(places: &'a [(String, Value, Value, Value)], name: &str) -> (&'a Value, &'a Value, &'a Value) {
    let (_, tab, panel, span) = places
        .iter()
        .find(|(field, ..)| field == name)
        .unwrap_or_else(|| panic!("{name}"));
    (tab, panel, span)
}

/// An admin gets every tab and panel; a top-level panel and an orphan join the first tab; an
/// aside has no tab; a repeated patch kept `name` in "Basics"; spans are published.
#[laravel::test(app = app)]
async fn the_admin_manifest_lists_the_whole_layout(app: Application) {
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let resource = items(&app, &admin).await;
    assert_eq!(
        resource["layout"],
        json!({
            "tabs": [
                { "key": "catalog", "label": "Catalog" },
                { "key": "details", "label": "Details" },
                { "key": "restricted", "label": "Restricted" },
            ],
            "panels": [
                { "name": "Basics", "tab": "catalog", "columns": 3, "aside": false, "collapsed": false, "description": null },
                { "name": "Internal", "tab": "catalog", "columns": 2, "aside": false, "collapsed": true, "description": "Not shown to customers." },
                { "name": "Status", "tab": null, "columns": 2, "aside": true, "collapsed": false, "description": null },
            ],
            "wide": true,
        })
    );
    let places = places(&resource);
    assert_eq!(place(&places, "name"), (&json!("catalog"), &json!("Basics"), &json!(2)));
    assert_eq!(
        place(&places, "description"),
        (&json!("catalog"), &json!("Basics"), &json!("full"))
    );
    assert_eq!(place(&places, "sku"), (&json!("details"), &Value::Null, &Value::Null));
    assert_eq!(place(&places, "note"), (&json!("catalog"), &Value::Null, &Value::Null));
    assert_eq!(
        place(&places, "cost_cents"),
        (&json!("catalog"), &json!("Internal"), &Value::Null)
    );
    assert_eq!(place(&places, "active"), (&Value::Null, &json!("Status"), &Value::Null));
    let name = resource["fields"]
        .as_array()
        .and_then(|fields| fields.iter().find(|field| field["x-admin"]["name"] == "name"))
        .expect("name");
    assert_eq!(name["title"], "Title", "the repeated patch applied: {name}");
}

/// A role that can't read `secret` gets no "Restricted" tab.
#[laravel::test(app = app)]
async fn a_narrow_role_gets_no_empty_tab(app: Application) {
    let clerk = common::token(&app, "user:clerk", ActorKind::Human, &["clerk"]).await;
    let layout = items(&app, &clerk).await["layout"].clone();
    let tabs: Vec<&str> = layout["tabs"]
        .as_array()
        .expect("tabs")
        .iter()
        .filter_map(|tab| tab["key"].as_str())
        .collect();
    assert_eq!(tabs, ["catalog", "details"]);
}

/// An agent reads only `name`: one tab and one panel (the aside holds nothing it reads); still wide,
/// for the 3-column panel.
#[laravel::test(app = app)]
async fn an_agent_sees_only_tabs_with_fields_it_reads(app: Application) {
    let bot = common::token(&app, "agent:bot", ActorKind::Agent, &["admin"]).await;
    let layout = items(&app, &bot).await["layout"].clone();
    assert_eq!(
        layout,
        json!({
            "tabs": [{ "key": "catalog", "label": "Catalog" }],
            "panels": [
                { "name": "Basics", "tab": "catalog", "columns": 3, "aside": false, "collapsed": false, "description": null },
            ],
            "wide": true,
        })
    );
}

/// `inspect` lists the fields by tab and aside, the orphan under the first tab.
#[laravel::test(app = app)]
async fn inspect_lists_fields_by_tab(app: Application) {
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let report = app
        .scope(async move || inspect(&runtime, "items", parse_actor("human:admin").expect("actor")).await)
        .await
        .expect("report");
    let text = render(&report);
    for line in [
        "  tab Catalog: name, description, cost_cents, id, note\n",
        "  tab Details: sku\n",
        "  tab Restricted: secret\n",
        "  aside Status: active\n",
        "  panel Basics (3 columns): name, description\n",
        "  panel Internal (collapsed): cost_cents\n",
        "`description`: Markdown",
    ] {
        assert!(text.contains(line), "{line:?} in:\n{text}");
    }
}

/// A hand-written resource over `l_items`. Its `cost_cents` names a panel on the
/// second tab and no tab of its own.
struct Shelf {
    store: ModelStore<Item>,
}

fn shelf_fields() -> Vec<FieldDef> {
    vec![
        FieldDef::new("id", FieldType::Integer).read_only(),
        FieldDef::new("name", FieldType::String),
        FieldDef::new("cost_cents", FieldType::Integer).panel("Costs"),
    ]
}

impl Resource for Shelf {
    type Store = ModelStore<Item>;

    fn slug(&self) -> &'static str {
        "shelf"
    }
    fn label(&self) -> &'static str {
        "Shelf"
    }
    fn plural_label(&self) -> &'static str {
        "Shelves"
    }
    fn fields(&self) -> Vec<FieldDef> {
        shelf_fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn access<'a>(&'a self, _ctx: &'a AdminContext, _op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async { Ok(Access::Allow) })
    }
    fn layout(&self) -> FormLayout {
        FormLayout::new(
            vec![FormTab::new("general", "General"), FormTab::new("pricing", "Pricing")],
            vec![FormPanel::new("Costs").tab("pricing")],
        )
    }
}

fn shelf_app() -> Application {
    common::configure_with(
        BackroomPanel::new("m19a-layout-custom")
            .admin_roles(["admin"])
            .resource(Shelf {
                store: ModelStore::<Item>::read_only(shelf_fields()),
            }),
    )
    .create()
}

/// The manifest publishes each field's resolved tab (its own, else its panel's,
/// else the first), so a custom resource's field in a second-tab panel is on that tab, as
/// `inspect` and the layout's projection already put it.
#[laravel::test(app = shelf_app)]
async fn a_custom_resource_field_takes_its_panel_tab(app: Application) {
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let schema = app.get(format!("{API}/schema")).token(&admin).await.json();
    let shelf = schema["resources"]
        .as_array()
        .and_then(|resources| resources.iter().find(|resource| resource["slug"] == "shelf"))
        .cloned()
        .expect("shelf");
    let places = places(&shelf);
    assert_eq!(
        place(&places, "cost_cents"),
        (&json!("pricing"), &json!("Costs"), &Value::Null)
    );
    assert_eq!(place(&places, "name"), (&json!("general"), &Value::Null, &Value::Null));
    let tabs: Vec<&str> = shelf["layout"]["tabs"]
        .as_array()
        .expect("tabs")
        .iter()
        .filter_map(|tab| tab["key"].as_str())
        .collect();
    assert_eq!(tabs, ["general", "pricing"]);
}

/// A panels-only resource with default panels (two columns, open).
#[model(table = "l_items")]
#[derive(Admin)]
pub struct PlainItem {
    pub id: i64,
    pub name: String,
    pub sku: String,
    pub description: Option<String>,
    pub note: Option<String>,
    pub secret: Option<String>,
    pub active: bool,
    pub cost_cents: Option<i32>,
}

#[backroom::resource]
impl ModelResource for PlainItem {
    fn options(o: &mut Options<Self>) {
        o.slug("plain-items");
    }

    fn fields(f: &mut Fields<Self>) {
        f.panel("Basics", |f| {
            f.field(PlainItem::name);
            f.field(PlainItem::sku);
        });
        f.panel("Internal", |f| {
            f.field(PlainItem::cost_cents);
        });
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// A panels-only resource whose panels set one column and start collapsed.
#[model(table = "l_items")]
#[derive(Admin)]
pub struct TightItem {
    pub id: i64,
    pub name: String,
    pub sku: String,
    pub description: Option<String>,
    pub note: Option<String>,
    pub secret: Option<String>,
    pub active: bool,
    pub cost_cents: Option<i32>,
}

#[backroom::resource]
impl ModelResource for TightItem {
    fn options(o: &mut Options<Self>) {
        o.slug("tight-items");
    }

    fn fields(f: &mut Fields<Self>) {
        f.panel("Basics", |f| {
            f.field(TightItem::name);
            f.field(TightItem::sku);
        })
        .columns(1);
        f.panel("Internal", |f| {
            f.field(TightItem::cost_cents);
        })
        .collapsed();
        // An aside with settings reports them on its own entry.
        f.panel("Side", |f| {
            f.field(TightItem::active);
        })
        .aside()
        .columns(1)
        .collapsed();
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

async fn inspected(app: &Application, slug: &'static str) -> (Value, String) {
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let report = app
        .scope(async move || inspect(&runtime, slug, parse_actor("human:admin").expect("actor")).await)
        .await
        .expect("report");
    let text = render(&report);
    (report, text)
}

/// The text's "Layout" section, through the line before the next section's heading.
fn layout_section(text: &str) -> Option<String> {
    let start = text.find("\nLayout\n")?;
    let rest = &text[start + 1..];
    let end = rest[1..].find("\n\n").map_or(rest.len(), |index| index + 2);
    Some(rest[..end].to_owned())
}

/// Default panels on a panels-only resource add nothing to `inspect` (no
/// `layout` key, no "Layout" section, as before); `.columns(1)` and `.collapsed()` are reported.
#[laravel::test(app = app)]
async fn inspect_reports_panel_settings_only_when_set(app: Application) {
    let (report, text) = inspected(&app, "plain-items").await;
    assert_eq!(report.get("layout"), None, "{report}");
    assert_eq!(layout_section(&text), None, "{text}");
    let (report, text) = inspected(&app, "tight-items").await;
    assert_eq!(
        report["layout"],
        json!([
            { "aside": "Side", "columns": 1, "collapsed": true, "fields": ["active"] },
            { "panel": "Basics", "columns": 1, "collapsed": false, "fields": ["name", "sku"] },
            { "panel": "Internal", "columns": 2, "collapsed": true, "fields": ["cost_cents"] },
        ])
    );
    assert_eq!(
        layout_section(&text).as_deref(),
        Some(
            "Layout\n  aside Side (1 column, collapsed): active\n  panel Basics (1 column): name, sku\n  panel Internal \
             (collapsed): cost_cents\n"
        ),
        "{text}"
    );
}
