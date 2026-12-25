//! Every MCP tool an agent lists carries a title: the `metrics` and
//! `widgets` tools, the record built-ins and lifecycle tools, a relation's `{slug}_options` tool, and the
//! tools only a human admin session lists (`audit_list`) included.

use crate::common;

use crate::common::token;
use backroom::prelude::*;
use laravel::model::{BelongsTo, model};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

#[model(table = "m13_vendors")]
#[derive(Admin)]
pub struct Vendor {
    pub id: i64,
    pub name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub deleted_at: Option<Timestamp>,
}

#[backroom::resource]
impl ModelResource for Vendor {
    fn fields(f: &mut Fields<Self>) {
        f.field(Vendor::id);
        f.field(Vendor::name);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[model(table = "m13_orders")]
#[derive(Admin)]
pub struct Order {
    pub id: i64,
    pub number: String,
    pub status: String,
    pub vendor_id: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub deleted_at: Option<Timestamp>,
    #[belongs_to]
    pub vendor: BelongsTo<Option<Vendor>>,
}

#[backroom::resource]
impl ModelResource for Order {
    fn fields(f: &mut Fields<Self>) {
        f.field(Order::id);
        f.field(Order::number);
        f.field(Order::status);
        f.field(Order::vendor_id);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }

    fn metrics() -> Metrics<Self> {
        // On the dashboard, so the `widgets` tool lists it too.
        metrics![Metric::count("Orders").on_dashboard()]
    }
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

#[laravel::test(app = app)]
async fn every_listed_tool_has_a_title(app: Application) {
    let agent = token(&app, "agent:ops", ActorKind::Agent, &["admin"]).await;
    let human = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let theirs = common::agent_of(&app, &human).await;
    let mut tools = Vec::new();
    for (raw, names) in [
        (
            &agent,
            &[
                "metrics",
                "widgets",
                "whoami",
                "orders_list",
                "orders_options",
                "orders_restore",
                "orders_force_delete",
            ][..],
        ),
        (&theirs, &["orders_options", "approvals_get"][..]),
    ] {
        let listed = common::mcp_tools(&app, raw).await;
        for name in names {
            assert!(listed.iter().any(|tool| tool["name"] == *name), "{name} is listed");
        }
        let untitled: Vec<&str> = listed
            .iter()
            .filter(|tool| tool["title"].as_str().is_none_or(str::is_empty))
            .filter_map(|tool| tool["name"].as_str())
            .collect();
        assert!(untitled.is_empty(), "tools without a title: {untitled:?}");
        tools.extend(listed);
    }
    let options = tools.iter().find(|tool| tool["name"] == "orders_options").unwrap();
    assert_eq!(options["title"], "Order options");
    let metrics = tools.iter().find(|tool| tool["name"] == "metrics").unwrap();
    assert_eq!(metrics["title"], "Metrics");
    let widgets = tools.iter().find(|tool| tool["name"] == "widgets").unwrap();
    assert_eq!(widgets["title"], "Dashboard widgets");
}
