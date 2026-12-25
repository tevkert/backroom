//! Screens on the wire: `resources[].screens` carries only the modes an actor can reach, with only
//! the fields it may see, and nothing else moves (two resources over one table, one with screens
//! and one without, answer the same manifest and the same MCP tools). A move sends the action's
//! own request with `expected_versions`, which the dry run and the run both check.

use crate::common::{self, token};

use backroom::prelude::*;
use laravel::db::{col, values};
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

macro_rules! issue_fields {
    ($f:ident, $model:ident) => {{
        $f.field($model::number);
        $f.field($model::status);
        $f.field($model::quantity);
        $f.field($model::customer_email).read_roles(["admin", "ops"]);
        $f.field($model::id);
        $f.field($model::priority);
    }};
}

fn policy<M>() -> Policy<M> {
    Policy::admins()
        .allow(["ops", "viewer", "bot"], Ops::READ)
        .allow(["writer"], Ops::READ | Ops::CREATE | Ops::UPDATE)
}

#[model(table = "issues")]
#[derive(Admin)]
pub struct M57Plain {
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
impl ModelResource for M57Plain {
    fn options(o: &mut Options<Self>) {
        o.slug("m57-plain");
    }

    fn fields(f: &mut Fields<Self>) {
        issue_fields!(f, M57Plain);
    }

    fn policy() -> Policy<Self> {
        policy()
    }

    fn actions() -> Actions<Self> {
        actions![close_plain]
    }
}

/// Closes the issues.
#[backroom::action(mutating, roles("admin"))]
async fn close_plain(issues: Targets<M57Plain>) -> backroom::Result<ActionResponse> {
    let _ = issues.models().await?;
    Ok(ActionResponse::message("Closed."))
}

#[model(table = "issues")]
#[derive(Admin)]
pub struct M57Screened {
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
impl ModelResource for M57Screened {
    fn options(o: &mut Options<Self>) {
        o.slug("m57-screened");
        o.screens(|s| {
            s.index("ext-board", (M57Screened::number, M57Screened::status))
                .optional(M57Screened::customer_email)
                .label("Board");
            s.detail("ext-review").label("Review");
            s.create("ext-compose", (M57Screened::number, M57Screened::quantity))
                .label("Compose");
            s.edit(
                "ext-compose",
                (M57Screened::number, M57Screened::quantity, M57Screened::customer_email),
            );
        });
    }

    fn fields(f: &mut Fields<Self>) {
        issue_fields!(f, M57Screened);
    }

    fn policy() -> Policy<Self> {
        policy()
    }

    fn actions() -> Actions<Self> {
        actions![close, close_later]
    }
}

/// Closes the issues.
#[backroom::action(mutating, roles("admin"))]
async fn close(issues: Targets<M57Screened>) -> backroom::Result<ActionResponse> {
    let _ = issues.models().await?;
    Ok(ActionResponse::message("Closed."))
}

/// Closes the issues once an admin agrees.
#[backroom::action(mutating, roles("admin"), approval(by("admin")))]
async fn close_later(issues: Targets<M57Screened>) -> backroom::Result<ActionResponse> {
    let _ = issues.models().await?;
    Ok(ActionResponse::message("Closed."))
}

/// An index that needs a field some readers lack, and a key only admins read.
#[model(table = "issues")]
#[derive(Admin)]
pub struct M57Strict {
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
impl ModelResource for M57Strict {
    fn options(o: &mut Options<Self>) {
        o.slug("m57-strict");
        o.screens(|s| {
            s.index("ext-board", (M57Strict::number, M57Strict::customer_email));
            s.detail("ext-review");
        });
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(M57Strict::number);
        f.field(M57Strict::customer_email).read_roles(["admin", "ops"]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["ops", "viewer"], Ops::READ)
    }
}

/// The key, hidden from `ops`.
#[model(table = "issues")]
#[derive(Admin)]
pub struct M57Keyless {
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
impl ModelResource for M57Keyless {
    fn options(o: &mut Options<Self>) {
        o.slug("m57-keyless");
        o.title(M57Keyless::number);
        o.screens(|s| {
            s.index("ext-board", (M57Keyless::number,));
        });
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(M57Keyless::id).read_roles(["admin"]);
        f.field(M57Keyless::number);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["ops"], Ops::READ)
    }
}

fn ext() -> Extension {
    Extension::new("ext", laravel::embed!("tests/m57_ext"))
        .abi(1)
        .module("eager.js")
        .lazy_module("screens.js", ["ext-board"])
        .element("ext-review")
        .element("ext-compose")
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!()).extension(ext())).create()
}

fn resource(schema: &Value, slug: &str) -> Value {
    schema["resources"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|resource| resource["slug"] == slug)
        .cloned()
        .unwrap_or_else(|| panic!("{slug} in the schema"))
}

async fn schema_as(app: &Application, actor: &str, roles: &[&str]) -> Value {
    let token = token(app, actor, ActorKind::Human, roles).await;
    app.get(format!("{API}/schema")).token(&token).await.json()
}

/// `value` with the screened resource's names read as the plain one's and its screens, actions
/// and their names left out, so the two compare.
fn as_plain(value: &Value) -> Value {
    let rename = |text: &str| {
        text.replace("screened", "plain")
            .replace("Screened", "Plain")
            .replace("close_later", "")
    };
    match value {
        Value::Object(object) => Value::Object(
            object
                .iter()
                .filter(|(key, _)| key.as_str() != "screens" && key.as_str() != "actions")
                .map(|(key, value)| (rename(key), as_plain(value)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(as_plain).collect()),
        Value::String(text) => Value::String(rename(text)),
        other => other.clone(),
    }
}

#[laravel::test(app = app)]
async fn each_actor_gets_the_modes_it_can_reach(app: Application) {
    let admin = schema_as(&app, "user:m57-admin", &["admin"]).await;
    assert_eq!(
        resource(&admin, "m57-screened")["screens"],
        json!({
            "index": { "tag": "ext-board", "label": "Board", "fields": ["number", "status", "customer_email"] },
            "detail": { "tag": "ext-review", "label": "Review" },
            "create": { "tag": "ext-compose", "label": "Compose", "fields": ["number", "quantity"] },
            "edit": { "tag": "ext-compose", "fields": ["number", "quantity", "customer_email"] },
        })
    );
    // Nothing else moves, and a resource without screens has no key.
    assert!(resource(&admin, "m57-plain").get("screens").is_none());
    assert_eq!(
        as_plain(&resource(&admin, "m57-screened")),
        as_plain(&resource(&admin, "m57-plain"))
    );

    // A reader: the index without the field it can't read, the detail, no forms.
    let viewer = schema_as(&app, "user:m57-viewer", &["viewer"]).await;
    assert_eq!(
        resource(&viewer, "m57-screened")["screens"],
        json!({
            "index": { "tag": "ext-board", "label": "Board", "fields": ["number", "status"] },
            "detail": { "tag": "ext-review", "label": "Review" },
        })
    );
    // An index needs every required field, and the key.
    assert_eq!(
        resource(&viewer, "m57-strict")["screens"],
        json!({ "detail": { "tag": "ext-review" } })
    );
    assert!(!viewer.to_string().contains("customer_email"), "no hidden name leaks");
    let ops = schema_as(&app, "user:m57-ops", &["ops"]).await;
    assert_eq!(
        resource(&ops, "m57-strict")["screens"]["index"],
        json!({ "tag": "ext-board", "fields": ["number", "customer_email"] })
    );
    assert!(
        resource(&ops, "m57-keyless").get("screens").is_none(),
        "no key, no index"
    );
    assert_eq!(
        resource(&admin, "m57-keyless")["screens"]["index"]["fields"],
        json!(["number"])
    );

    // A writer can't fill the required field it can't read, so it may not create: no create
    // screen. Its edit screen claims only the fields its edit form shows.
    let writer = schema_as(&app, "user:m57-writer", &["writer"]).await;
    let screened = resource(&writer, "m57-screened");
    assert_eq!(screened["abilities"]["create"], false);
    assert_eq!(
        screened["screens"],
        json!({
            "index": { "tag": "ext-board", "label": "Board", "fields": ["number", "status"] },
            "detail": { "tag": "ext-review", "label": "Review" },
            "edit": { "tag": "ext-compose", "fields": ["number", "quantity"] },
        })
    );
}

fn headless_app() -> Application {
    common::configure_with(common::panel().discover(module_path!()).extension(ext()).no_web()).create()
}

/// A headless panel's manifest: no resource carries `screens`, and a resource with screens
/// answers exactly what the same resource without them does, apart from its names and actions.
/// The CLI's `schema` prints this reply as it is.
#[laravel::test(app = headless_app)]
async fn a_headless_panels_schema_is_unchanged(app: Application) {
    let admin = schema_as(&app, "user:m57-admin", &["admin"]).await;
    let text = admin.to_string();
    assert!(!text.contains("\"screens\"") && !text.contains("ext-board"), "{text}");
    let screened = resource(&admin, "m57-screened");
    let plain = resource(&admin, "m57-plain");
    assert!(screened.get("screens").is_none());
    assert_eq!(
        screened["actions"].as_array().map(Vec::len),
        plain["actions"].as_array().map(|actions| actions.len() + 1),
        "its one more action"
    );
    assert_eq!(as_plain(&screened), as_plain(&plain));
}

#[laravel::test(app = app)]
async fn mcp_tools_are_unchanged(app: Application) {
    let bot = token(&app, "agent:m57-bot", ActorKind::Agent, &["writer"]).await;
    let tools = common::mcp_tools(&app, &bot).await;
    let tool = |name: &str| tools.iter().find(|tool| tool["name"] == name).cloned();
    for suffix in ["list", "get", "create", "update"] {
        assert_eq!(
            tool(&format!("m57-screened_{suffix}")).map(|tool| as_plain(&tool)),
            tool(&format!("m57-plain_{suffix}")).map(|tool| as_plain(&tool)),
            "{suffix}"
        );
    }
    let text = serde_json::to_string(&tools).expect("tools");
    assert!(!text.contains("ext-") && !text.contains("screens"), "{text}");
}

async fn issue(app: &Application) -> String {
    let id: i64 = app
        .scope(async move || {
            laravel::db::table("issues")
                .insert_get_id(
                    values! {
                        number: "ORD-1",
                        status: "open",
                        customer_email: "a@example.com",
                        quantity: 1,
                        gift: false,
                        created_at: Timestamp::now(),
                        updated_at: Timestamp::now(),
                    },
                    "id",
                )
                .await
        })
        .await
        .expect("issue created");
    id.to_string()
}

#[laravel::test(app = app)]
async fn a_moves_dry_run_and_run_refuse_a_stale_version(app: Application) {
    let id = issue(&app).await;
    let admin = token(&app, "user:m57-admin", ActorKind::Human, &["admin"]).await;
    let list = app
        .get(format!(
            "{API}/resources/m57-screened?fields=number,status&versions=1&with=row_actions"
        ))
        .token(&admin)
        .await
        .json();
    let version = list["versions"][&id].as_str().expect("the row's version").to_owned();
    let body = json!({ "target_ids": [id.clone()], "expected_versions": { id.clone(): version } });
    let dry = app
        .post(format!("{API}/resources/m57-screened/actions/close/dry-run"))
        .token(&admin)
        .json(body.clone())
        .await;
    assert_eq!(dry.json()["status"], "dry_run", "{}", dry.json());
    // Approval: the request waits under the version the card was drawn with.
    let pending = app
        .post(format!("{API}/resources/m57-screened/actions/close_later"))
        .token(&admin)
        .json(body.clone())
        .await;
    assert_eq!(pending.json()["status"], "pending_approval", "{}", pending.json());

    let changed = id.parse::<i64>().unwrap();
    app.scope(async move || {
        laravel::db::table("issues")
            .filter(col("id").eq(changed))
            .update(values! { status: "moved" })
            .await
    })
    .await
    .expect("issue moved");
    for path in ["close/dry-run", "close"] {
        let stale = app
            .post(format!("{API}/resources/m57-screened/actions/{path}"))
            .token(&admin)
            .json(body.clone())
            .await;
        stale.assert_status(409);
        assert_eq!(
            stale.json()["error"]["code"],
            "stale_context",
            "{path}: {}",
            stale.json()
        );
    }
}

#[laravel::test(app=app)]
async fn openapi_does_not_infer_a_hidden_key(app: Application) {
    let run = app
        .command("backroom:openapi --surface api --kind human --role ops")
        .await;
    run.assert_successful();
    let doc: Value = serde_json::from_str(run.output()).unwrap();
    let get = &doc["paths"]["/resources/m57-keyless"]["get"];
    let fields = &get["responses"]["200"]["content"]["application/json"]["schema"]["allOf"][1]["properties"]["data"]["items"]
        ["properties"];
    assert!(fields["number"].is_object());
    assert!(fields.get("id").is_none());
}
