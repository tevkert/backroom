//! Form elements on the wire: `layout.panels[].form_element` reaches the manifest only on a bound
//! panel the actor sees, and nothing else moves (two resources over one table, one bound and one
//! not, answer the same MCP tools). The shell loads only eager entry modules; lazy ones are in
//! `bootstrap.extensions[].lazy`, with `lazy_only` for an extension without an eager entry, and
//! are served like any other module.

use crate::common::{self, token, user};

use backroom::prelude::*;
use laravel::model::model;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};
use sha2::Digest;

const API: &str = "/api/admin/v2";

/// The fields both resources share; `bound` adds the form elements.
macro_rules! issue_fields {
    ($f:ident, $model:ident, $bound:expr) => {{
        let order = $f.panel("Order", |f| {
            f.field($model::number);
            f.field($model::quantity);
        });
        if $bound {
            order.form_element("ext-order");
        }
        let flags = $f.group("flags", |f| {
            f.field($model::status);
            f.field($model::gift);
        });
        if $bound {
            flags.form_element("ext-flags");
        }
        let contact = $f.panel("Contact", |f| {
            f.field($model::customer_email).read_roles(["admin", "ops"]);
        });
        if $bound {
            contact.form_element("ext-contact");
        }
        $f.field($model::id);
        $f.field($model::priority);
    }};
}

#[model(table = "issues")]
#[derive(Admin)]
pub struct M56Plain {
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
impl ModelResource for M56Plain {
    fn options(o: &mut Options<Self>) {
        o.slug("m56-plain");
    }

    fn fields(f: &mut Fields<Self>) {
        issue_fields!(f, M56Plain, false);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["ops", "viewer", "bot"], Ops::READ)
            .allow(["writer"], Ops::READ | Ops::CREATE | Ops::UPDATE)
    }
}

#[model(table = "issues")]
#[derive(Admin)]
pub struct M56Bound {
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
impl ModelResource for M56Bound {
    fn options(o: &mut Options<Self>) {
        o.slug("m56-bound");
    }

    fn fields(f: &mut Fields<Self>) {
        issue_fields!(f, M56Bound, true);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["ops", "viewer", "bot"], Ops::READ)
            .allow(["writer"], Ops::READ | Ops::CREATE | Ops::UPDATE)
    }
}

const EAGER_JS: &[u8] = include_bytes!("../m56_ext/eager.js");
const PRICING_JS: &[u8] = include_bytes!("../m56_ext/pricing.js");
const OTHER_JS: &[u8] = include_bytes!("../m56_ext/other.js");
const PRICING_CSS: &[u8] = include_bytes!("../m56_ext/pricing.css");

fn hash(bytes: &[u8]) -> String {
    hex::encode(&sha2::Sha256::digest(bytes)[..8])
}

/// The bound resource's elements: one tag lazy, two eager.
fn ext() -> Extension {
    Extension::new("ext", laravel::embed!("tests/m56_ext"))
        .abi(1)
        .module("eager.js")
        .lazy_module("pricing.js", ["ext-order"])
        .element("ext-flags")
        .element("ext-contact")
        .stylesheet("pricing.css")
}

/// Only lazy entries: its stylesheet waits for a form that needs one of its elements.
fn solo() -> Extension {
    Extension::new("solo", laravel::embed!("tests/m56_ext"))
        .abi(1)
        .lazy_module("other.js", ["solo-form"])
        .stylesheet("pricing.css")
}

/// An eager entry that only sets things up, and lazy tags: not lazy-only.
fn setup() -> Extension {
    Extension::new("setup", laravel::embed!("tests/m56_ext"))
        .abi(1)
        .module("eager.js")
        .lazy_module("pricing.js", ["setup-form"])
}

/// No lazy entry: its bootstrap is as before.
fn plain() -> Extension {
    Extension::new("plain", laravel::embed!("tests/m56_ext"))
        .abi(1)
        .module("eager.js")
        .element("plain-view")
}

fn app() -> Application {
    common::configure_with(
        common::panel()
            .discover(module_path!())
            .extension(ext())
            .extension(solo())
            .extension(setup())
            .extension(plain()),
    )
    .create()
}

fn layout<'a>(schema: &'a Value, slug: &str) -> &'a Value {
    &schema["resources"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|resource| resource["slug"] == slug)
        .unwrap_or_else(|| panic!("{slug} in the schema"))["layout"]
}

fn panel<'a>(layout: &'a Value, name: &str) -> Option<&'a Value> {
    layout["panels"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|panel| panel["name"] == name)
}

/// `value` with every `form_element` key removed and the bound resource's names read as the plain
/// one's, so the two resources compare.
fn as_plain(value: &Value) -> Value {
    let rename = |text: &str| text.replace("bound", "plain").replace("Bound", "Plain");
    match value {
        Value::Object(object) => Value::Object(
            object
                .iter()
                .filter(|(key, _)| key.as_str() != "form_element")
                .map(|(key, value)| (rename(key), as_plain(value)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(as_plain).collect()),
        Value::String(text) => Value::String(rename(text)),
        other => other.clone(),
    }
}

#[laravel::test(app = app)]
async fn the_manifest_carries_the_binding_on_a_panel_the_actor_sees(app: Application) {
    let admin = token(&app, "user:m56-admin", ActorKind::Human, &["admin"]).await;
    let schema = app.get(format!("{API}/schema")).token(&admin).await.json();
    let bound = layout(&schema, "m56-bound");
    for (name, tag) in [
        ("Order", "ext-order"),
        ("flags", "ext-flags"),
        ("Contact", "ext-contact"),
    ] {
        let panel = panel(bound, name).unwrap_or_else(|| panic!("{name} in {bound}"));
        assert_eq!(panel["form_element"], tag, "{panel}");
    }
    let plain = layout(&schema, "m56-plain");
    assert!(!plain.to_string().contains("form_element"), "{plain}");
    // Nothing else in the layout or the fields moves.
    assert_eq!(as_plain(bound), *plain);
    let resource = |slug: &str| {
        schema["resources"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|resource| resource["slug"] == slug)
            .cloned()
            .expect("resource")
    };
    assert_eq!(as_plain(&resource("m56-bound")), resource("m56-plain"));

    // A reader who can't read the contact's one field gets neither the panel nor its key.
    let viewer = token(&app, "user:m56-viewer", ActorKind::Human, &["viewer"]).await;
    let schema = app.get(format!("{API}/schema")).token(&viewer).await.json();
    let bound = layout(&schema, "m56-bound");
    assert!(panel(bound, "Contact").is_none(), "{bound}");
    assert!(!schema.to_string().contains("ext-contact"), "{schema}");
    assert_eq!(panel(bound, "Order").expect("Order")["form_element"], "ext-order");
}

#[laravel::test(app = app)]
async fn mcp_tools_are_unchanged(app: Application) {
    let bot = token(&app, "agent:m56-staff-bot", ActorKind::Agent, &["ops"]).await;
    let tools = common::mcp_tools(&app, &bot).await;
    let tool = |name: &str| {
        tools
            .iter()
            .find(|tool| tool["name"] == name)
            .cloned()
            .unwrap_or_else(|| panic!("{name} in {tools:?}"))
    };
    for suffix in ["list", "get"] {
        assert_eq!(
            as_plain(&tool(&format!("m56-bound_{suffix}"))),
            tool(&format!("m56-plain_{suffix}")),
            "{suffix}"
        );
    }
    let text = serde_json::to_string(&tools).expect("tools");
    assert!(!text.contains("form_element") && !text.contains("ext-order"), "{text}");
    // An agent that writes gets the same write tools from both: `update`, and no `create` from
    // either (the customer's email, which a new issue needs, isn't the agent's to write).
    let writer = token(&app, "agent:m56-writer-bot", ActorKind::Agent, &["writer"]).await;
    let tools = common::mcp_tools(&app, &writer).await;
    let named = |name: &str| tools.iter().find(|tool| tool["name"] == name).cloned();
    let bound = named("m56-bound_update").expect("m56-bound_update");
    assert!(bound["inputSchema"].to_string().contains("quantity"), "{bound}");
    assert_eq!(as_plain(&bound), named("m56-plain_update").expect("m56-plain_update"));
    assert_eq!(
        named("m56-bound_create").map(|tool| as_plain(&tool)),
        named("m56-plain_create")
    );
    let text = serde_json::to_string(&tools).expect("tools");
    assert!(!text.contains("form_element") && !text.contains("ext-order"), "{text}");
}

#[laravel::test(app = app)]
async fn the_shell_loads_eager_entries_and_names_the_lazy_ones(app: Application) {
    let admin = user(&app, "admin@example.com", "admin").await;
    let html = app.get("/admin").acting_as(&admin).await.assert_ok().text();
    let eager = hash(EAGER_JS);
    for id in ["ext", "setup", "plain"] {
        let script = format!(r#"<script type="module" async src="/vendor/backroom/ext/main/{id}/eager.js?id={eager}""#);
        assert!(html.contains(&script), "{script} in {html}");
    }
    for (index, _) in html.match_indices("<script") {
        let tag = &html[index..index + html[index..].find('>').expect("tag end")];
        assert!(!tag.contains("pricing.js") && !tag.contains("other.js"), "{tag}");
    }
    let pricing = hash(PRICING_JS);
    let other = hash(OTHER_JS);
    let css = hash(PRICING_CSS);
    assert_eq!(
        common::bootstrap_of(&html)["extensions"],
        json!([
            {
                "id": "ext",
                "elements": ["ext-order", "ext-flags", "ext-contact"],
                "stylesheets": [format!("/vendor/backroom/ext/main/ext/pricing.css?id={css}")],
                "lazy": [{ "url": format!("/vendor/backroom/ext/main/ext/pricing.js?id={pricing}"), "elements": ["ext-order"] }],
            },
            {
                "id": "solo",
                "elements": ["solo-form"],
                "stylesheets": [format!("/vendor/backroom/ext/main/solo/pricing.css?id={css}")],
                "lazy": [{ "url": format!("/vendor/backroom/ext/main/solo/other.js?id={other}"), "elements": ["solo-form"] }],
                "lazy_only": true,
            },
            {
                "id": "setup",
                "elements": ["setup-form"],
                "stylesheets": [],
                "lazy": [{ "url": format!("/vendor/backroom/ext/main/setup/pricing.js?id={pricing}"), "elements": ["setup-form"] }],
            },
            { "id": "plain", "elements": ["plain-view"], "stylesheets": [] },
        ])
    );
}

fn header<'a>(response: &'a TestResponse, name: &str) -> &'a str {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
}

#[laravel::test(app = app)]
async fn a_lazy_entry_is_served_like_an_eager_one(app: Application) {
    let id = hash(PRICING_JS);
    let versioned = app
        .get(format!("/vendor/backroom/ext/main/ext/pricing.js?id={id}"))
        .await;
    versioned.assert_ok();
    assert_eq!(versioned.text().as_bytes(), PRICING_JS);
    assert_eq!(header(&versioned, "content-type"), "text/javascript; charset=utf-8");
    assert_eq!(
        header(&versioned, "cache-control"),
        "public, max-age=31536000, immutable"
    );
    let bare = app.get("/vendor/backroom/ext/main/ext/pricing.js").await;
    bare.assert_ok();
    assert_eq!(header(&bare, "cache-control"), "public, no-cache");
}
