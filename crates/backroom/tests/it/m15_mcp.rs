//! MCP: the run built-ins (`runs_get` with its bounded wait, `runs_list`,
//! `runs_cancel`), listed only on a panel with a queued action; queued action tools answering a
//! receipt; `dry_run` on every action tool; `target_query` on actions that run on all matching
//! records, mirroring `{slug}_list`'s per-actor arguments; `{slug}_options` with `action` / `input`
//! on a resource without relation fields; `view` in `structuredContent` with a plain rendering in
//! the text; a `reveals` action absent from an agent's `tools/list`; the tool-name reservation;
//! and every reply validating against its published output schema (`jsonschema`), whose root is
//! always `type: object`.

use crate::common;

use std::collections::{BTreeSet, HashMap};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use backroom::prelude::*;
use backroom::runs::{self, RunStatus};
use laravel::db::{col, values};
use laravel::model::{create, model};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

const API: &str = "/api/admin/v2";

#[model(table = "m15_parcels")]
#[derive(Admin)]
pub struct Parcel {
    pub id: i64,
    pub name: String,
    pub status: String,
    pub owner: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Parcel {
    fn fields(f: &mut Fields<Self>) {
        f.field(Parcel::id);
        f.field(Parcel::name).searchable(true);
        f.field(Parcel::status).filterable(true);
        f.field(Parcel::owner);
    }

    fn filters() -> Filters<Self> {
        filters![
            Filter::new("state", |state: String| field(Parcel::status).eq(state)).agent(),
            Filter::new("owned_by", |owner: String| field(Parcel::owner).eq(owner)),
        ]
    }

    fn views() -> Views<Self> {
        views![
            View::new("open", "Open")
                .filter(field(Parcel::status).eq("open"))
                .agent(),
            View::new("teamwork", "Team").filter(field(Parcel::owner).eq("team")),
        ]
    }

    fn policy() -> Policy<Self> {
        // Workers run actions unscoped (a standalone action has no records to scope) and read only
        // the team's parcels; runners only run actions (no list, no get); getters read one record
        // at a time.
        Policy::admins()
            .allow(["worker"], Ops::ACTIONS)
            .scope(["worker"], Ops::READ, field(Parcel::owner).eq("team"))
            .allow(["runner"], Ops::ACTIONS)
            .allow(["getter"], Ops::GET | Ops::ACTIONS)
            .allow(["viewer"], Ops::READ)
    }

    fn actions() -> Actions<Self> {
        actions![archive, nudge, stock, rotate, gated]
    }
}

// --- Counters (tests run concurrently: each uses its own scenario) -----------------------------

static COUNTS: LazyLock<Mutex<HashMap<String, usize>>> = LazyLock::new(Mutex::default);

fn bump(key: String, by: usize) {
    *COUNTS.lock().unwrap().entry(key).or_default() += by;
}

fn counted(key: &str) -> usize {
    COUNTS.lock().unwrap().get(key).copied().unwrap_or(0)
}

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct Plan {
    /// The test scenario.
    pub scenario: String,
}

/// Archives the selected or all matching parcels, two per chunk.
#[backroom::action(mutating, roles("admin", "worker", "getter"), queued, max_targets = 1_000)]
async fn archive(parcels: Targets<Parcel>, plan: Plan, progress: Progress) -> backroom::Result<ActionResponse> {
    bump(format!("{}:body", plan.scenario), 1);
    progress.total(parcels.len());
    progress.note("Archiving.");
    for chunk in parcels.chunks(2) {
        chunk
            .run(async move |rows: Vec<Parcel>| {
                let ids: Vec<i64> = rows.iter().map(|row| row.id).collect();
                laravel::db::table("m15_parcels")
                    .filter(col("id").is_in(ids))
                    .update(values! { status: "archived" })
                    .await?;
                Ok::<u64, BackroomError>(rows.len() as u64)
            })
            .await?;
        progress.checkpoint().await?;
    }
    Ok(ActionResponse::message("Archived."))
}

/// Nudges the selected parcels in the background.
#[backroom::action(mutating, roles("admin", "worker"), queued)]
async fn nudge(parcels: Targets<Parcel>, plan: Plan) -> backroom::Result<ActionResponse> {
    let _ = parcels;
    bump(format!("{}:nudge", plan.scenario), 1);
    Ok(ActionResponse::message("Nudged."))
}

static EXTRA: LazyLock<Mutex<BTreeSet<String>>> = LazyLock::new(Mutex::default);

/// The parsers: two for everyone.
async fn parsers(_: &AdminContext) -> backroom::Result<Vec<Choice>> {
    let mut choices = vec![Choice::new("html", "HTML page"), Choice::new("json", "JSON feed")];
    choices.extend(
        EXTRA
            .lock()
            .unwrap()
            .iter()
            .map(|value| Choice::new(value.clone(), value.clone())),
    );
    Ok(choices)
}

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct StockInput {
    /// The parser.
    pub parser: String,
    /// The parcels the view names.
    #[serde(default)]
    pub keys: Vec<i64>,
}

/// Checks stock and shows what's short.
#[backroom::action(read_only, roles("admin", "worker", "runner"), standalone(Parcel), options(parser = parsers))]
async fn stock(input: StockInput) -> backroom::Result<ActionResponse> {
    Ok(
        ActionResponse::message(format!("{} parcels are short.", input.keys.len())).view(
            TableData::new()
                .record("Parcel", "parcels")
                .number("Short by", Format::number())
                .rows(input.keys.iter().map(|key| cells![key, 2])),
        ),
    )
}

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct Rotation {
    /// The test scenario.
    pub scenario: String,
}

/// Issues a new key; the old one stops working.
#[backroom::action(mutating, roles("admin", "worker"), reveals)]
async fn rotate(parcel: One<Parcel>, rotation: Rotation) -> backroom::Result<ActionResponse> {
    let _ = parcel;
    bump(format!("{}:rotate", rotation.scenario), 1);
    Ok(ActionResponse::message("Key rotated.").reveal(Secret::new("Portal API key", "pk_live_1234")))
}

/// Archives once an admin agrees.
#[backroom::action(mutating, roles("admin", "worker"), approval(by("admin")))]
async fn gated(parcels: Targets<Parcel>, plan: Plan) -> backroom::Result<ActionResponse> {
    let _ = parcels;
    bump(format!("{}:gated", plan.scenario), 1);
    Ok(ActionResponse::message("Done."))
}

// --- Fixtures ----------------------------------------------------------------------------------

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

/// Parcels `(name, status, owner)`; their keys as strings.
async fn parcels(app: &Application, rows: &[(&str, &str, &str)]) -> Vec<String> {
    let rows: Vec<(String, String, String)> = rows
        .iter()
        .map(|(name, status, owner)| ((*name).to_owned(), (*status).to_owned(), (*owner).to_owned()))
        .collect();
    app.scope(async move || {
        let mut ids = Vec::new();
        for (name, status, owner) in &rows {
            let parcel = create!(Parcel {
                name: name.as_str(),
                status: status.as_str(),
                owner: owner.as_str(),
            })
            .await?;
            ids.push(parcel.id.to_string());
        }
        Ok::<_, laravel::Error>(ids)
    })
    .await
    .expect("parcels created")
}

/// The raw JSON-RPC result of `tools/call` (`structuredContent`, `content`, `isError`).
async fn call(app: &Application, raw: &str, name: &str, arguments: Value) -> Value {
    let response = app
        .post("/api/admin/mcp")
        .token(raw)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": arguments } }))
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    response.json()["result"].clone()
}

fn tool<'a>(tools: &'a [Value], name: &str) -> &'a Value {
    tools
        .iter()
        .find(|tool| tool["name"] == name)
        .unwrap_or_else(|| panic!("{name} is listed"))
}

fn names(tools: &[Value]) -> Vec<String> {
    tools
        .iter()
        .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
        .collect()
}

/// A successful reply's `structuredContent`, after checking it against the tool's published
/// output schema.
fn valid(tools: &[Value], name: &str, result: &Value) -> Value {
    assert_ne!(result["isError"], true, "{name} failed: {result}");
    let schema = &tool(tools, name)["outputSchema"];
    assert_eq!(schema["type"], "object", "{name}: {schema}");
    let validator = jsonschema::validator_for(schema).unwrap_or_else(|error| panic!("{name}: {error}\n{schema}"));
    let structured = &result["structuredContent"];
    let errors: Vec<String> = validator
        .iter_errors(structured)
        .map(|error| format!("{} at {}", error, error.instance_path()))
        .collect();
    assert!(errors.is_empty(), "{name}: {errors:?}\n{structured}\n{schema}");
    structured.clone()
}

/// A failed reply's error envelope.
fn failed(result: &Value) -> Value {
    assert_eq!(result["isError"], true, "{result}");
    result["structuredContent"]["error"].clone()
}

fn text(result: &Value) -> String {
    result["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|block| block["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

// --- Discovery ---------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn tools_list_adds_runs_dry_run_target_query_and_action_options(app: Application) {
    let worker = common::token(&app, "agent:list-worker", ActorKind::Agent, &["worker"]).await;
    let tools = common::mcp_tools(&app, &worker).await;
    let listed = names(&tools);
    for name in ["runs_get", "runs_list", "runs_cancel"] {
        assert!(listed.contains(&name.to_owned()), "{name}: {listed:?}");
    }
    assert!(
        !listed.contains(&"notify".to_owned()),
        "notify is listed only under the panel's opt-in"
    );
    let wait = &tool(&tools, "runs_get")["inputSchema"]["properties"]["wait_seconds"];
    assert_eq!(
        (wait["minimum"].clone(), wait["maximum"].clone()),
        (json!(0), json!(25)),
        "{wait}"
    );
    let list = &tool(&tools, "runs_list")["inputSchema"]["properties"];
    assert_eq!(list["scope"]["enum"], json!(["mine", "visible"]), "{list}");
    assert_eq!(list["per_page"]["maximum"], 100);

    for tool in tools.iter().filter(|tool| {
        tool["name"]
            .as_str()
            .is_some_and(|name| name.starts_with("parcels_action_"))
    }) {
        assert_eq!(
            tool["inputSchema"]["properties"]["dry_run"]["type"], "boolean",
            "every action tool takes dry_run: {tool}"
        );
    }

    let archive_tool = &tool(&tools, "parcels_action_archive")["inputSchema"];
    let query = &archive_tool["properties"]["target_query"];
    assert_eq!(query["type"], "object", "{archive_tool}");
    assert_eq!(query["additionalProperties"], false);
    assert_eq!(query["properties"]["view"]["enum"], json!(["open"]), "{query}");
    assert!(query["properties"].get("q").is_some(), "{query}");
    // `filters` points at the list tool's, which spells out the fields and named filters once.
    let pointer = &query["properties"]["filters"];
    assert_eq!(pointer["type"], "object", "{pointer}");
    assert!(pointer.get("properties").is_none(), "{pointer}");
    assert!(
        pointer["description"]
            .as_str()
            .is_some_and(|text| text.contains("`parcels_list`")),
        "{pointer}"
    );
    let list_schema = &tool(&tools, "parcels_list")["inputSchema"]["properties"];
    let filters = &list_schema["filters"]["properties"];
    assert!(filters.get("status").is_some(), "a filterable field: {list_schema}");
    assert!(
        filters.get("state").is_some(),
        "the agent's named filter: {list_schema}"
    );
    assert!(
        filters.get("owned_by").is_none(),
        "a named filter agents can't use: {list_schema}"
    );
    assert!(
        !archive_tool["required"]
            .as_array()
            .is_some_and(|required| required.contains(&json!("target_ids"))),
        "target_ids leaves required: {archive_tool}"
    );
    let nudge_tool = &tool(&tools, "parcels_action_nudge")["inputSchema"];
    assert!(nudge_tool["properties"].get("target_query").is_none(), "{nudge_tool}");
    assert_eq!(nudge_tool["required"], json!(["target_ids", "input"]), "{nudge_tool}");

    let options = &tool(&tools, "parcels_options")["inputSchema"];
    assert_eq!(options["properties"]["action"]["enum"], json!(["stock"]), "{options}");
    assert_eq!(options["properties"]["input"]["enum"], json!(["parser"]), "{options}");
    assert!(
        options["properties"].get("field").is_none(),
        "no relation fields: {options}"
    );
    assert_eq!(options["properties"]["limit"]["maximum"], 200);
    let parser = &tool(&tools, "parcels_action_stock")["inputSchema"]["properties"]["input"]["properties"]["parser"];
    assert!(
        parser["description"].as_str().is_some_and(
            |text| text.contains("One of the values `parcels_options` lists for action `stock`, input `parser`.")
        ),
        "{parser}"
    );
    assert!(parser.get("x-admin").is_none(), "{parser}");

    assert!(
        !listed.contains(&"parcels_action_rotate".to_owned()),
        "reveals is hidden from agents"
    );
    for tool in &tools {
        if let Some(schema) = tool.get("outputSchema") {
            assert_eq!(schema["type"], "object", "{}", tool["name"]);
        }
    }
    for name in ["parcels_action_archive", "parcels_action_stock"] {
        assert!(tool(&tools, name)["outputSchema"]["oneOf"].is_array(), "{name}");
    }

    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let tools = common::mcp_tools(&app, &admin_agent).await;
    assert!(
        !names(&tools).contains(&"parcels_action_rotate".to_owned()),
        "nor is it an admin's agent's"
    );
    let own = common::person_tools(&app, "user:1", &["admin"]).await;
    assert!(
        names(&own).contains(&"parcels_action_rotate".to_owned()),
        "a person sees it"
    );
    let statuses = &tool(&tools, "approvals_list")["inputSchema"]["properties"]["status"]["enum"];
    assert!(statuses.as_array().unwrap().contains(&json!("approved")), "{statuses}");
    let outcomes = &tool(&own, "audit_list")["inputSchema"]["properties"]["outcome"]["items"]["enum"];
    assert!(outcomes.as_array().unwrap().contains(&json!("queued")), "{outcomes}");
    for tool in &tools {
        if let Some(schema) = tool.get("outputSchema") {
            assert_eq!(schema["type"], "object", "{}", tool["name"]);
        }
    }

    let runner = common::token(&app, "agent:list-runner", ActorKind::Agent, &["runner"]).await;
    let listed = names(&common::mcp_tools(&app, &runner).await);
    assert!(listed.contains(&"parcels_options".to_owned()), "{listed:?}");
    assert!(!listed.contains(&"parcels_list".to_owned()), "{listed:?}");
    let getter = common::token(&app, "agent:list-getter", ActorKind::Agent, &["getter"]).await;
    let tools = common::mcp_tools(&app, &getter).await;
    let archive_tool = &tool(&tools, "parcels_action_archive")["inputSchema"];
    assert!(
        archive_tool["properties"].get("target_query").is_none(),
        "no list access, no query: {archive_tool}"
    );
    assert_eq!(archive_tool["required"], json!(["target_ids", "input"]));
}

#[laravel::test]
async fn a_panel_without_queued_actions_lists_no_run_tools() {
    let app = common::create();
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let listed = names(&common::mcp_tools(&app, &admin_agent).await);
    for name in ["runs_get", "runs_list", "runs_cancel", "notify"] {
        assert!(!listed.contains(&name.to_owned()), "{name}: {listed:?}");
    }
}

/// A resource slugged `runs` produces `runs_list` and `runs_get`.
struct Runs {
    store: ModelStore<Parcel>,
}

impl Resource for Runs {
    type Store = ModelStore<Parcel>;

    fn slug(&self) -> &'static str {
        "runs"
    }
    fn label(&self) -> &'static str {
        "Run"
    }
    fn plural_label(&self) -> &'static str {
        "Runs"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![FieldDef::new("id", FieldType::Integer)]
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
}

#[laravel::test]
async fn a_resource_slugged_runs_collides_with_the_run_tools() {
    let panel = BackroomPanel::new("boot").resource(Runs {
        store: ModelStore::<Parcel>::read_only(vec![FieldDef::new("id", FieldType::Integer)]),
    });
    let error = crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel);
        })
        .create()
        .boot()
        .await
        .map(drop)
        .map_err(|error| error.to_string())
        .expect_err("booting should fail");
    assert!(
        error.contains("`runs_list`") && error.contains("built-in tools"),
        "{error}"
    );
}

// --- Runs ----------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_queued_action_answers_a_receipt_and_the_run_tools_follow_it(app: Application) {
    let ids = parcels(
        &app,
        &[("a", "open", "team"), ("b", "open", "team"), ("c", "open", "team")],
    )
    .await;
    let worker = common::token(&app, "agent:mcp-runs", ActorKind::Agent, &["worker"]).await;
    let tools = common::mcp_tools(&app, &worker).await;
    let result = call(
        &app,
        &worker,
        "parcels_action_archive",
        json!({ "target_ids": ids, "input": { "scenario": "mcp-runs" } }),
    )
    .await;
    let receipt = valid(&tools, "parcels_action_archive", &result);
    assert_eq!(receipt["status"], "queued", "{receipt}");
    let run_id = receipt["run_id"].as_str().expect("a run id").to_owned();
    assert!(
        text(&result).contains("Runs in the background; poll runs_get."),
        "{}",
        text(&result)
    );
    assert!(text(&result).contains(&run_id), "{}", text(&result));
    assert_eq!(counted("mcp-runs:body"), 1, "sync ran it inline");

    let got = valid(
        &tools,
        "runs_get",
        &call(&app, &worker, "runs_get", json!({ "id": run_id })).await,
    );
    assert_eq!(got["data"]["status"], "succeeded", "{got}");
    assert_eq!(got["data"]["progress"]["done"], 3);
    assert_eq!(
        got["data"]["result"]["message"], "Archived.",
        "its requester sees the result"
    );
    let http = app.get(format!("{API}/runs/{run_id}")).token(&worker).await.json();
    assert_eq!(got["data"], http["data"], "the same projection as GET /runs/{{id}}");

    let listed = valid(&tools, "runs_list", &call(&app, &worker, "runs_list", json!({})).await);
    assert_eq!(listed["data"][0]["id"], run_id.as_str(), "{listed}");
    assert_eq!(listed["data"][0]["result"], Value::Null, "lists carry no stored output");
    assert_eq!(
        (listed["page"].clone(), listed["has_more"].clone()),
        (json!(1), json!(false))
    );
    let active = valid(
        &tools,
        "runs_list",
        &call(
            &app,
            &worker,
            "runs_list",
            json!({ "scope": "visible", "status": "active" }),
        )
        .await,
    );
    assert_eq!(active["data"], json!([]), "{active}");

    let ended = failed(&call(&app, &worker, "runs_cancel", json!({ "id": run_id })).await);
    assert_eq!(ended["code"], "conflict", "{ended}");
    for bad in [json!(26), json!(-1), json!("5"), json!(1.5)] {
        let error = failed(&call(&app, &worker, "runs_get", json!({ "id": run_id, "wait_seconds": bad })).await);
        assert_eq!(error["code"], "validation_failed", "{bad}: {error}");
        assert!(error["fields"]["wait_seconds"].is_array(), "{error}");
    }
    let unknown = failed(&call(&app, &worker, "runs_list", json!({ "scope": "everyone" })).await);
    assert_eq!(unknown["code"], "validation_failed", "{unknown}");
    let stray = failed(&call(&app, &worker, "runs_get", json!({ "id": run_id, "extra": 1 })).await);
    assert_eq!(stray["code"], "validation_failed", "{stray}");

    // The projection matrix's MCP legs: another agent holding `admin` sees nothing; a human
    // admin sees the run's metadata but not its output.
    let other = common::token(&app, "agent:mcp-other", ActorKind::Agent, &["admin"]).await;
    let hidden = failed(&call(&app, &other, "runs_get", json!({ "id": run_id })).await);
    assert_eq!(hidden["code"], "not_found", "{hidden}");
    let theirs = call(&app, &other, "runs_list", json!({ "scope": "visible" })).await;
    assert_eq!(theirs["structuredContent"]["data"], json!([]), "{theirs}");
    let ada = async |name: &str, arguments: Value| {
        let value = common::person_call(&app, "user:1", &["admin"], name, arguments)
            .await
            .expect("an answer");
        json!({ "structuredContent": value })
    };
    let admin_tools = common::person_tools(&app, "user:1", &["admin"]).await;
    let seen = valid(
        &admin_tools,
        "runs_get",
        &ada("runs_get", json!({ "id": run_id })).await,
    );
    assert_eq!(seen["data"]["status"], "succeeded");
    assert_eq!(seen["data"]["result"], Value::Null, "{seen}");
    assert_eq!(seen["data"]["result_withheld"], true, "{seen}");
    let visible = valid(
        &admin_tools,
        "runs_list",
        &ada("runs_list", json!({ "scope": "visible" })).await,
    );
    assert!(
        visible["data"]
            .as_array()
            .unwrap()
            .iter()
            .any(|run| run["id"] == run_id.as_str()),
        "{visible}"
    );
}

#[laravel::test(app = app)]
async fn runs_get_waits_for_a_change_and_returns_a_terminal_run_at_once(app: Application) {
    let ids = parcels(&app, &[("w", "open", "team")]).await;
    let worker = common::token(&app, "agent:mcp-wait", ActorKind::Agent, &["worker"]).await;
    let tools = common::mcp_tools(&app, &worker).await;
    let queue = app.scope(async || laravel::queue::fake()).await;
    let receipt = valid(
        &tools,
        "parcels_action_nudge",
        &call(
            &app,
            &worker,
            "parcels_action_nudge",
            json!({ "target_ids": ids, "input": { "scenario": "mcp-wait" } }),
        )
        .await,
    );
    let run_id = receipt["run_id"].as_str().unwrap().to_owned();
    drop(queue);

    let started = Instant::now();
    let waited = valid(
        &tools,
        "runs_get",
        &call(&app, &worker, "runs_get", json!({ "id": run_id, "wait_seconds": 1 })).await,
    );
    assert_eq!(waited["data"]["status"], "queued", "{waited}");
    assert!(
        started.elapsed() >= Duration::from_millis(900),
        "{:?}",
        started.elapsed()
    );

    let started = Instant::now();
    let deliver = {
        let id = run_id.clone();
        let app = &app;
        async move {
            tokio::time::sleep(Duration::from_millis(700)).await;
            app.scope(async move || runs::execute(&id).await)
                .await
                .expect("run executed");
        }
    };
    let (changed, ()) = futures::join!(
        call(&app, &worker, "runs_get", json!({ "id": run_id, "wait_seconds": 20 })),
        deliver
    );
    let changed = valid(&tools, "runs_get", &changed);
    assert_ne!(changed["data"]["status"], "queued", "{changed}");
    assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());

    let started = Instant::now();
    let done = valid(
        &tools,
        "runs_get",
        &call(&app, &worker, "runs_get", json!({ "id": run_id, "wait_seconds": 25 })).await,
    );
    assert_eq!(done["data"]["status"], "succeeded", "{done}");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "a terminal run comes back at once"
    );
}

#[laravel::test(app = app)]
async fn runs_cancel_and_the_start_checks_over_mcp(app: Application) {
    let ids = parcels(&app, &[("x", "open", "team")]).await;
    let worker = common::token(&app, "agent:mcp-cancel", ActorKind::Agent, &["worker"]).await;
    let tools = common::mcp_tools(&app, &worker).await;
    let queue = app.scope(async || laravel::queue::fake()).await;
    let queued = call(
        &app,
        &worker,
        "parcels_action_nudge",
        json!({ "target_ids": ids, "input": { "scenario": "mcp-cancel" } }),
    )
    .await;
    let run_id = queued["structuredContent"]["run_id"].as_str().unwrap().to_owned();
    let cancelled = valid(
        &tools,
        "runs_cancel",
        &call(&app, &worker, "runs_cancel", json!({ "id": run_id })).await,
    );
    assert_eq!(cancelled["data"]["status"], "cancelled", "{cancelled}");
    let reader = common::token(&app, "agent:mcp-reader", ActorKind::Agent, &["viewer"]).await;
    let hidden = failed(&call(&app, &reader, "runs_cancel", json!({ "id": run_id })).await);
    assert_eq!(hidden["code"], "not_found", "another actor's run: {hidden}");

    // Queued over MCP, then the token is revoked: the start checks refuse it.
    let revoked = common::token(&app, "agent:mcp-revoked", ActorKind::Agent, &["worker"]).await;
    let queued = call(
        &app,
        &revoked,
        "parcels_action_nudge",
        json!({ "target_ids": ids, "input": { "scenario": "mcp-revoked" } }),
    )
    .await;
    let revoked_run = queued["structuredContent"]["run_id"].as_str().unwrap().to_owned();
    drop(queue);
    let id = revoked_run.clone();
    app.scope(async move || {
        let token = backroom::security::tokens::authenticate(
            &laravel::resolve::<backroom::PanelRegistry>()
                .await
                .map(|registry| registry.default_panel().clone())
                .expect("panel"),
            &revoked,
        )
        .await?;
        backroom::security::tokens::revoke_trusted(token.token_id.as_deref().unwrap()).await?;
        runs::execute(&id).await
    })
    .await
    .unwrap();
    let id = revoked_run.clone();
    let run = app
        .scope(async move || runs::find(&id).await)
        .await
        .unwrap()
        .expect("run exists");
    assert_eq!(run.status, RunStatus::Denied);
    assert_eq!(run.surface, Surface::Mcp);
    assert_eq!(counted("mcp-revoked:nudge"), 0);
}

#[laravel::test(app = app)]
async fn runs_list_answers_the_same_rows_as_the_api(app: Application) {
    let ids = parcels(&app, &[("p", "open", "team")]).await;
    let worker = common::token(&app, "agent:mcp-pages", ActorKind::Agent, &["worker"]).await;
    let tools = common::mcp_tools(&app, &worker).await;
    let queue = app.scope(async || laravel::queue::fake()).await;
    for index in 0..12 {
        call(
            &app,
            &worker,
            "parcels_action_nudge",
            json!({ "target_ids": ids, "input": { "scenario": format!("page-{index}") } }),
        )
        .await;
    }
    drop(queue);
    let mcp = valid(
        &tools,
        "runs_list",
        &call(
            &app,
            &worker,
            "runs_list",
            json!({ "scope": "visible", "status": "active", "resource": "parcels", "page": 2, "per_page": 10 }),
        )
        .await,
    );
    let http = app
        .get(format!(
            "{API}/runs?scope=visible&status=active&resource=parcels&page=2&per_page=10"
        ))
        .token(&worker)
        .await
        .json();
    assert_eq!(mcp["data"].as_array().map(Vec::len), Some(2), "{mcp}");
    assert_eq!(mcp["data"], http["data"]);
    assert_eq!((mcp["page"].clone(), mcp["per_page"].clone()), (json!(2), json!(10)));
}

// --- Dry run and all matching ----------------------------------------------------------------

#[laravel::test(app = app)]
async fn dry_runs_and_target_queries_over_mcp(app: Application) {
    let ids = parcels(
        &app,
        &[("o1", "open", "team"), ("o2", "open", "team"), ("c1", "closed", "team")],
    )
    .await;
    let worker = common::token(&app, "agent:mcp-dry", ActorKind::Agent, &["worker"]).await;
    let tools = common::mcp_tools(&app, &worker).await;
    let dry = valid(
        &tools,
        "parcels_action_archive",
        &call(
            &app,
            &worker,
            "parcels_action_archive",
            json!({ "target_query": { "filters": { "state": "open" } }, "input": { "scenario": "mcp-dry" }, "dry_run": true }),
        )
        .await,
    );
    assert_eq!(dry["status"], "dry_run", "{dry}");
    assert_eq!(dry["targets"]["matched"], 2, "{dry}");
    assert!(dry["queued"]["timeout_seconds"].is_u64(), "{dry}");
    assert_eq!(counted("mcp-dry:body"), 0);
    let by_view = valid(
        &tools,
        "parcels_action_archive",
        &call(
            &app,
            &worker,
            "parcels_action_archive",
            json!({ "target_query": { "view": "open", "q": "o" }, "input": { "scenario": "mcp-dry" }, "dry_run": true }),
        )
        .await,
    );
    assert_eq!(by_view["targets"]["matched"], 2, "{by_view}");
    let by_field = valid(
        &tools,
        "parcels_action_archive",
        &call(
            &app,
            &worker,
            "parcels_action_archive",
            json!({ "target_query": { "filters": { "status": { "eq": "closed" } } }, "input": { "scenario": "mcp-dry" }, "dry_run": true }),
        )
        .await,
    );
    assert_eq!(by_field["targets"]["matched"], 1, "{by_field}");

    let both = failed(
        &call(
            &app,
            &worker,
            "parcels_action_archive",
            json!({ "target_ids": [ids[0]], "target_query": {}, "input": { "scenario": "mcp-dry" } }),
        )
        .await,
    );
    assert_eq!(both["code"], "validation_failed", "{both}");
    let narrow = failed(
        &call(
            &app,
            &worker,
            "parcels_action_nudge",
            json!({ "target_query": {}, "input": { "scenario": "mcp-dry" } }),
        )
        .await,
    );
    assert_eq!(narrow["code"], "validation_failed", "{narrow}");

    let queued = valid(
        &tools,
        "parcels_action_archive",
        &call(
            &app,
            &worker,
            "parcels_action_archive",
            json!({ "target_query": { "filters": { "state": "open" } }, "input": { "scenario": "mcp-all" } }),
        )
        .await,
    );
    assert_eq!(queued["status"], "queued", "{queued}");
    let run = valid(
        &tools,
        "runs_get",
        &call(&app, &worker, "runs_get", json!({ "id": queued["run_id"] })).await,
    );
    assert_eq!(run["data"]["matched_count"], 2, "{run}");
    assert_eq!(
        run["data"]["target_query"],
        json!({ "filters": { "state": "open" } }),
        "{run}"
    );

    let gated_tool = valid(
        &tools,
        "parcels_action_gated",
        &call(
            &app,
            &worker,
            "parcels_action_gated",
            json!({ "target_ids": [ids[2]], "input": { "scenario": "mcp-gated" } }),
        )
        .await,
    );
    assert_eq!(gated_tool["status"], "pending_approval", "{gated_tool}");
    let gated_dry = valid(
        &tools,
        "parcels_action_gated",
        &call(
            &app,
            &worker,
            "parcels_action_gated",
            json!({ "target_ids": [ids[2]], "input": { "scenario": "mcp-gated" }, "dry_run": true }),
        )
        .await,
    );
    assert_eq!(gated_dry["approval"]["by"], json!(["admin"]), "{gated_dry}");
}

// --- Options, views, secrets -------------------------------------------------------------------

#[laravel::test(app = app)]
async fn action_options_over_mcp_match_the_endpoint(app: Application) {
    let runner = common::token(&app, "agent:mcp-options", ActorKind::Agent, &["runner"]).await;
    let tools = common::mcp_tools(&app, &runner).await;
    let options = valid(
        &tools,
        "parcels_options",
        &call(
            &app,
            &runner,
            "parcels_options",
            json!({ "action": "stock", "input": "parser" }),
        )
        .await,
    );
    let http = app
        .get(format!("{API}/resources/parcels/actions/stock/options/parser"))
        .token(&runner)
        .await
        .json();
    assert_eq!(options["data"], http["data"], "{options}");
    assert_eq!(options["data"].as_array().map(Vec::len), Some(2), "{options}");
    let searched = valid(
        &tools,
        "parcels_options",
        &call(
            &app,
            &runner,
            "parcels_options",
            json!({ "action": "stock", "input": "parser", "q": "json", "limit": 200 }),
        )
        .await,
    );
    assert_eq!(
        searched["data"],
        json!([{ "value": "json", "label": "JSON feed" }]),
        "{searched}"
    );

    for (arguments, field) in [
        (json!({ "action": "stock", "input": "keys" }), "input"),
        (json!({ "action": "stock" }), "input"),
        (json!({ "input": "parser" }), "action"),
        (
            json!({ "field": "owner", "action": "stock", "input": "parser" }),
            "field",
        ),
        (json!({ "action": "stock", "input": "parser", "limit": 201 }), "limit"),
    ] {
        let error = failed(&call(&app, &runner, "parcels_options", arguments.clone()).await);
        assert_eq!(error["code"], "validation_failed", "{arguments}: {error}");
        assert!(error["fields"][field].is_array(), "{arguments}: {error}");
    }
    let viewer = common::token(&app, "agent:mcp-options-viewer", ActorKind::Agent, &["viewer"]).await;
    let refused = failed(
        &call(
            &app,
            &viewer,
            "parcels_options",
            json!({ "action": "stock", "input": "parser" }),
        )
        .await,
    );
    // The viewer isn't offered the tool, so it is refused as a nonexistent one.
    assert_eq!(refused["code"], "not_found", "{refused}");
    let unknown = failed(
        &call(
            &app,
            &runner,
            "parcels_options",
            json!({ "action": "nope", "input": "parser" }),
        )
        .await,
    );
    assert_eq!(
        unknown["code"], "forbidden",
        "an unknown action reads as one it can't run: {unknown}"
    );

    let stocked = valid(
        &tools,
        "parcels_action_stock",
        &call(
            &app,
            &runner,
            "parcels_action_stock",
            json!({ "input": { "parser": "json" } }),
        )
        .await,
    );
    assert_eq!(stocked["status"], "completed", "{stocked}");
    let offered = failed(
        &call(
            &app,
            &runner,
            "parcels_action_stock",
            json!({ "input": { "parser": "xml" } }),
        )
        .await,
    );
    assert_eq!(offered["code"], "validation_failed", "{offered}");
}

#[laravel::test(app = app)]
async fn a_view_comes_back_structured_and_as_plain_text(app: Application) {
    let ids = parcels(&app, &[("Blue mug", "open", "team"), ("Secret box", "open", "secret")]).await;
    let worker = common::token(&app, "agent:mcp-view", ActorKind::Agent, &["worker"]).await;
    let tools = common::mcp_tools(&app, &worker).await;
    let keys: Vec<i64> = ids.iter().map(|id| id.parse().unwrap()).collect();
    let result = call(
        &app,
        &worker,
        "parcels_action_stock",
        json!({ "input": { "parser": "html", "keys": keys } }),
    )
    .await;
    let stocked = valid(&tools, "parcels_action_stock", &result);
    let view = &stocked["view"];
    assert_eq!(view["data"]["kind"], "table", "{stocked}");
    assert_eq!(view["data"]["rows"][0][0], keys[0], "{view}");
    assert_eq!(
        view["data"]["rows"][1][0],
        Value::Null,
        "out of the worker's scope: {view}"
    );
    assert_eq!(view["records"]["parcels"][&ids[0]]["title"], "Blue mug", "{view}");
    let text = text(&result);
    assert!(text.contains("2 parcels are short."), "{text}");
    assert!(text.contains("Parcel | Short by"), "{text}");
    assert!(text.contains("Blue mug | 2"), "{text}");
    assert!(text.contains("— | 2"), "{text}");
    assert!(!text.contains("Secret box"), "{text}");
}

#[laravel::test(app = app)]
async fn no_agent_reaches_a_reveals_action_over_mcp(app: Application) {
    let ids = parcels(&app, &[("Supplier", "open", "team")]).await;
    let worker = common::token(&app, "agent:mcp-secret", ActorKind::Agent, &["worker"]).await;
    // An admin's own agent holds the admin's role, and still isn't the admin.
    let helper = common::token(&app, "agent:helper", ActorKind::Agent, &["admin"]).await;
    for raw in [&worker, &helper] {
        assert!(!names(&common::mcp_tools(&app, raw).await).contains(&"parcels_action_rotate".to_owned()));
        let refused = failed(
            &call(
                &app,
                raw,
                "parcels_action_rotate",
                json!({ "target_ids": [ids[0]], "input": { "scenario": "mcp-bot" }, "idempotency_key": "k1" }),
            )
            .await,
        );
        assert_eq!(refused["code"], "not_found", "{refused}");
    }
    assert_eq!(counted("mcp-bot:rotate"), 0);
}

#[laravel::test(app = app)]
async fn a_record_read_offers_a_reveals_action_only_to_those_who_could_run_it(app: Application) {
    let ids = parcels(&app, &[("Supplier", "open", "team")]).await;
    let worker = common::token(&app, "agent:mcp-record", ActorKind::Agent, &["worker"]).await;
    let ada = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;

    // An agent's record read: over HTTP and MCP, `rotate` is absent and its other actions stay.
    let record = app
        .get(format!("{API}/resources/parcels/records/{}", ids[0]))
        .token(&worker)
        .await;
    record.assert_ok();
    let actions = record.json()["actions"].clone();
    assert!(
        actions.get("rotate").is_none(),
        "a reveals action is hidden from an agent: {actions}"
    );
    assert!(actions.get("archive").is_some(), "{actions}");
    let tools = common::mcp_tools(&app, &worker).await;
    let got = valid(
        &tools,
        "parcels_get",
        &call(&app, &worker, "parcels_get", json!({ "id": ids[0] })).await,
    );
    assert!(got["actions"].get("rotate").is_none(), "over MCP too: {got}");
    assert!(got["actions"].get("archive").is_some(), "{got}");

    // A person's record read offers it.
    let record = app
        .get(format!("{API}/resources/parcels/records/{}", ids[0]))
        .token(&ada)
        .await;
    record.assert_ok();
    let actions = record.json()["actions"].clone();
    assert!(
        actions
            .as_object()
            .is_some_and(|actions| actions.contains_key("rotate")),
        "{actions}"
    );
}

#[laravel::test(app = app)]
async fn every_mcp_reply_is_private_and_never_stored(app: Application) {
    let ids = parcels(&app, &[("Supplier", "open", "team")]).await;
    let ada = common::token(&app, "agent:helper", ActorKind::Agent, &["admin"]).await;
    let read = app
        .post("/api/admin/mcp")
        .token(&ada)
        .json(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "parcels_get",
                "arguments": { "id": ids[0] },
            },
        }))
        .header("accept", "application/json, text/event-stream")
        .await;
    read.assert_ok();
    assert_eq!(read.json()["result"]["structuredContent"]["data"]["name"], "Supplier");
    assert_eq!(
        read.header("cache-control").unwrap_or_default(),
        "private, no-store",
        "the MCP reply carrying a record"
    );
    let listed = app
        .post("/api/admin/mcp")
        .token(&ada)
        .json(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }))
        .header("accept", "application/json, text/event-stream")
        .await;
    listed.assert_ok();
    assert_eq!(
        listed.header("cache-control").unwrap_or_default(),
        "private, no-store",
        "every MCP reply"
    );
}
