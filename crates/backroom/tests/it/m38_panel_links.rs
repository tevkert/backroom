//! Panel links in tool replies: `{slug}_get`, `{slug}_list` and a completed action answer
//! `panel_url` and an `Open in panel` line after their JSON, for a reader who is a person (a
//! session or a person's token, or an agent acting for one); agents and services that act for
//! no one get one only when the panel opts in. Never while impersonating, and never for a list
//! the panel can't show as asked.

use crate::common;

use backroom::prelude::*;
use backroom::tools::{ToolContent, ToolOutput, Toolset};
use backroom::{BackroomResult, PanelRuntime};
use laravel::db::values;
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

const ORIGIN: &str = "http://localhost";

#[model(table = "m38_parcels")]
#[derive(Admin)]
pub struct Parcel {
    pub id: i64,
    pub name: String,
    pub status: String,
    pub owner: String,
    pub deleted_at: Option<Timestamp>,
}

#[backroom::resource]
impl ModelResource for Parcel {
    fn fields(f: &mut Fields<Self>) {
        f.field(Parcel::id).filterable(true);
        f.field(Parcel::name).searchable(true).sortable(true);
        f.field(Parcel::status).filterable(true);
        f.field(Parcel::owner);
    }

    fn filters() -> Filters<Self> {
        filters![Filter::new("owned_by", |owner: String| field(Parcel::owner).eq(owner)).agent()]
    }

    fn views() -> Views<Self> {
        views![
            View::new("open", "Open")
                .filter(field(Parcel::status).eq("open"))
                .agent()
        ]
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["worker"], Ops::READ | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![ship, count_all]
    }
}

fn not_locked(_: &AdminContext, row: &Row) -> Option<String> {
    (row.get("status") == Some(&json!("locked"))).then(|| "This parcel is locked.".to_owned())
}

/// Ships what it can.
#[backroom::action(
    mutating,
    roles("admin", "worker"),
    on_refusal = skip_and_report,
    can_run(not_locked, Parcel::status)
)]
async fn ship(parcels: Targets<Parcel>) -> backroom::Result<ActionResponse> {
    let _ = parcels;
    Ok(ActionResponse::message("Shipped."))
}

/// Counts every parcel.
#[backroom::action(read_only, roles("admin", "worker"), standalone(Parcel))]
async fn count_all() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Counted."))
}

// --- Fixtures ----------------------------------------------------------------------------------

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

fn app_open_to_agents() -> Application {
    common::configure_with(common::panel().discover(module_path!()).agent_panel_links(true)).create()
}

fn app_without_origin() -> Application {
    common::configure_with(common::panel().discover(module_path!()))
        .with_config(|config, _| {
            config.section_mut::<laravel::config::app::App>().url = "ftp://example.test".to_owned();
        })
        .create()
}

async fn parcels(app: &Application, specs: &[(&str, &str)]) -> Vec<String> {
    let specs: Vec<(String, String)> = specs
        .iter()
        .map(|(name, status)| ((*name).to_owned(), (*status).to_owned()))
        .collect();
    app.scope(async move || {
        let mut ids = Vec::new();
        for (name, status) in specs {
            let id: i64 = laravel::db::table("m38_parcels")
                .insert_get_id(values! { name: name, status: status, owner: "team" }, "id")
                .await?;
            ids.push(id.to_string());
        }
        Ok::<_, laravel::Error>(ids)
    })
    .await
    .expect("parcels created")
}

/// An MCP call's raw result: its `content` blocks and `structuredContent`.
async fn mcp(app: &Application, raw: &str, name: &str, arguments: Value) -> Value {
    let response = app
        .post("/api/admin/mcp")
        .token(raw)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": arguments } }))
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    response.json()["result"].clone()
}

fn texts(result: &Value) -> Vec<String> {
    result["content"]
        .as_array()
        .expect("content")
        .iter()
        .filter_map(|block| block["text"].as_str().map(str::to_owned))
        .collect()
}

/// `(panel_url, the trailing text blocks)` of an in-process tool call's output.
fn link_of(output: &ToolOutput) -> (Option<String>, Vec<String>) {
    let lines = output
        .content
        .iter()
        .filter_map(|content| match content {
            ToolContent::Text(text) => Some(text.clone()),
            _ => None,
        })
        .collect();
    (output.value["panel_url"].as_str().map(str::to_owned), lines)
}

async fn runtime() -> PanelRuntime {
    backroom::panel().await.expect("panel runtime")
}

// --- L1 / L4 / L5: a person's token -----------------------------------------------------------

#[laravel::test(app = app)]
async fn a_persons_tool_replies_link_to_what_they_read(app: Application) {
    let ids = parcels(&app, &[("box a", "open"), ("box b", "locked"), ("box c", "open")]).await;
    let ada = common::token(&app, "user:ada", ActorKind::Human, &["admin"]).await;
    let ada_agent = common::agent_of(&app, &ada).await;

    let listed = mcp(
        &app,
        &ada_agent,
        "parcels_list",
        json!({ "view": "open", "q": "box", "sort": "-name", "filters": { "status": { "eq": "open" }, "owned_by": "team" }, "page": 2 }),
    )
    .await;
    let url = "http://localhost/admin/resources/parcels?view=open&q=box&sort=-name&filter[status][eq]=open&filter[owned_by]=team";
    assert_eq!(listed["structuredContent"]["panel_url"], url, "{listed}");
    let lines = texts(&listed);
    assert_eq!(lines.len(), 2, "the JSON block, then the link: {listed}");
    assert!(serde_json::from_str::<Value>(&lines[0]).is_ok(), "{}", lines[0]);
    assert_eq!(lines[1], format!("Open in panel: {url}"));

    let got = mcp(&app, &ada_agent, "parcels_get", json!({ "id": ids[0] })).await;
    let record = format!("{ORIGIN}/admin/resources/parcels/records/{}", ids[0]);
    assert_eq!(got["structuredContent"]["panel_url"], record.as_str(), "{got}");
    assert_eq!(texts(&got).last().cloned(), Some(format!("Open in panel: {record}")));

    // A completed action links to what it completed: one record, or the list of several.
    let one = mcp(
        &app,
        &ada_agent,
        "parcels_action_ship",
        json!({ "target_ids": [ids[2]] }),
    )
    .await;
    let record = format!("{ORIGIN}/admin/resources/parcels/records/{}", ids[2]);
    assert_eq!(one["structuredContent"]["panel_url"], record.as_str(), "{one}");
    let several = mcp(&app, &ada_agent, "parcels_action_ship", json!({ "target_ids": ids })).await;
    let list = format!(
        "{ORIGIN}/admin/resources/parcels?filter[id][in]={}%2C{}",
        ids[0], ids[2]
    );
    assert_eq!(several["structuredContent"]["panel_url"], list.as_str(), "{several}");
    // A standalone action has nothing to open.
    let counted = mcp(&app, &ada_agent, "parcels_action_count_all", json!({})).await;
    assert!(counted["structuredContent"].get("panel_url").is_none(), "{counted}");
    // Nor does a list the panel can't show as asked.
    let with_trash = mcp(&app, &ada_agent, "parcels_list", json!({ "trashed": "with" })).await;
    assert!(
        with_trash["structuredContent"].get("panel_url").is_none(),
        "{with_trash}"
    );
    assert_eq!(texts(&with_trash).len(), 1, "{with_trash}");
}

#[laravel::test(app = app_without_origin)]
async fn without_a_valid_app_url_the_link_is_the_panels_path(app: Application) {
    let ids = parcels(&app, &[("box", "open")]).await;
    let id = ids[0].clone();
    let output = app
        .scope(async move || {
            let rt = runtime().await;
            let person = rt.context(Actor::human("user:7").roles(["worker"]), Surface::Web, "t");
            let args = json!({ "id": id }).as_object().cloned().unwrap();
            Toolset::new(&rt, &person).call("parcels_get", args).await
        })
        .await
        .unwrap();
    let path = format!("/admin/resources/parcels/records/{}", ids[0]);
    assert_eq!(
        link_of(&output),
        (
            Some(path.clone()),
            vec![format!("Open in panel (relative to the panel's site): {path}")]
        )
    );
}

// --- L2: who reads it ---------------------------------------------------------------------------

/// `parcels_get` as an agent acting for a person, an agent for no one, and a service.
async fn links_by_reader(app: &Application, id: String) -> [(Option<String>, Vec<String>); 3] {
    let owner = common::user(app, "owner@example.com", "worker").await;
    app.scope(async move || {
        let rt = runtime().await;
        let call = async |token: Token| -> BackroomResult<(Option<String>, Vec<String>)> {
            let acting = rt.mint(token).await?.acting;
            let output = acting.tools().call("parcels_get", json!({ "id": id })).await?;
            Ok(link_of(&output))
        };
        BackroomResult::Ok([
            call(Token::delegated(owner.id, "helper").role("worker")).await?,
            call(Token::agent("loner").role("worker")).await?,
            call(Token::service("cron").role("worker")).await?,
        ])
    })
    .await
    .unwrap()
}

#[laravel::test(app = app)]
async fn an_agent_gets_a_link_only_when_a_person_reads_it(app: Application) {
    let ids = parcels(&app, &[("box", "open")]).await;
    let [delegated, agent, service] = links_by_reader(&app, ids[0].clone()).await;
    let record = format!("{ORIGIN}/admin/resources/parcels/records/{}", ids[0]);
    assert_eq!(delegated.0.as_deref(), Some(record.as_str()));
    assert_eq!(delegated.1, vec![format!("Open in panel: {record}")]);
    assert_eq!(agent, (None, Vec::new()));
    assert_eq!(service, (None, Vec::new()));
}

#[laravel::test(app = app_open_to_agents)]
async fn a_panel_may_link_every_agent_and_service(app: Application) {
    let ids = parcels(&app, &[("box", "open")]).await;
    let [delegated, agent, service] = links_by_reader(&app, ids[0].clone()).await;
    let record = format!("{ORIGIN}/admin/resources/parcels/records/{}", ids[0]);
    for (reader, link) in [("delegated", delegated), ("agent", agent), ("service", service)] {
        assert_eq!(link.0.as_deref(), Some(record.as_str()), "{reader}");
    }
}

// --- L3: never while impersonating --------------------------------------------------------------

#[laravel::test(app = app)]
async fn an_impersonating_context_gets_no_link(app: Application) {
    let ids = parcels(&app, &[("box", "open")]).await;
    let (plain, impersonating) = app
        .scope(async move || {
            let rt = runtime().await;
            let person = rt.context(Actor::human("user:7").roles(["worker"]), Surface::Web, "t");
            let impersonated = backroom::testing::impersonated(person.clone(), Actor::human("user:1").roles(["admin"]));
            let args = |id: &str| json!({ "id": id }).as_object().cloned().unwrap();
            let plain = Toolset::new(&rt, &person).call("parcels_get", args(&ids[0])).await?;
            let impersonating = Toolset::new(&rt, &impersonated)
                .call("parcels_get", args(&ids[0]))
                .await?;
            BackroomResult::Ok((link_of(&plain), link_of(&impersonating)))
        })
        .await
        .unwrap();
    assert!(plain.0.is_some(), "{plain:?}");
    assert_eq!(impersonating, (None, Vec::new()));
}
