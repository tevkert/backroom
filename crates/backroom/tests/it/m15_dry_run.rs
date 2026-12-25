//! The dry run: one set of request checks in a mode that never audits, writes,
//! dispatches or locks. Each refusal of the run answers the same status and projected body as a
//! dry run, and a dry run leaves the audit log, approvals, runs, the key ledger and the quotas as
//! they were; MCP built-ins read `dry_run` before their audited pre-authorization.

use crate::common;

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use backroom::approvals::ActionRequest;
use backroom::prelude::*;
use backroom::{ActionOutcome, Keys};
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
        f.field(Parcel::name);
        f.field(Parcel::status);
        f.field(Parcel::owner).human_only();
        // People read the owner; agents don't.
        f.field(Parcel::owner);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["viewer"], Ops::READ).scope(
            ["worker"],
            Ops::READ | Ops::ACTIONS,
            field(Parcel::owner).eq("team"),
        )
    }

    fn actions() -> Actions<Self> {
        actions![sweep, reassign, guarded, touch, pick, rotate]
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
}

#[backroom::resource]
impl ModelResource for Order {
    fn fields(f: &mut Fields<Self>) {
        f.field(Order::id);
        f.field(Order::number);
        f.field(Order::status);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["trasher"], Ops::LIST | Ops::GET | Ops::DELETE)
            .allow(["restorer"], Ops::RESTORE)
    }
}

static BODIES: LazyLock<Mutex<HashMap<String, usize>>> = LazyLock::new(Mutex::default);

fn bump(key: &str) {
    *BODIES.lock().unwrap().entry(key.to_owned()).or_default() += 1;
}

fn ran(key: &str) -> usize {
    BODIES.lock().unwrap().get(key).copied().unwrap_or(0)
}

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct Plan {
    /// The test scenario.
    pub scenario: String,
}

fn open_only(_: &AdminContext, row: &Row) -> Option<String> {
    (row.get("status") == Some(&json!("locked"))).then(|| "This parcel is locked.".to_owned())
}

fn plan_sweep(_: &AdminContext, _: &Row, _: &Value) -> Value {
    json!({ "status": "swept" })
}

fn plan_owner(_: &AdminContext, _: &Row, _: &Value) -> Value {
    json!({ "owner": "night" })
}

/// Sweeps in the background.
#[backroom::action(
    mutating,
    roles("admin", "worker"),
    queued,
    can_run(open_only, Parcel::status),
    preview(plan_sweep, Parcel::status)
)]
async fn sweep(parcels: Targets<Parcel>, plan: Plan) -> backroom::Result<ActionResponse> {
    let _ = parcels;
    bump(&format!("{}:sweep", plan.scenario));
    Ok(ActionResponse::message("Swept."))
}

/// Hands parcels to the night shift, at once.
#[backroom::action(mutating, roles("admin", "worker"), preview(plan_owner, Parcel::owner))]
async fn reassign(parcels: Targets<Parcel>, plan: Plan) -> backroom::Result<ActionResponse> {
    let _ = parcels;
    bump(&format!("{}:reassign", plan.scenario));
    Ok(ActionResponse::message("Reassigned."))
}

/// Needs an admin's approval, then runs in the background.
#[backroom::action(mutating, roles("admin", "worker"), queued, approval(by("admin")))]
async fn guarded(parcels: Targets<Parcel>, plan: Plan) -> backroom::Result<ActionResponse> {
    let _ = parcels;
    bump(&format!("{}:guarded", plan.scenario));
    Ok(ActionResponse::message("Guarded."))
}

/// Shows a new portal key, once.
#[backroom::action(mutating, roles("admin", "worker"), reveals)]
async fn rotate(parcel: One<Parcel>, plan: Plan) -> backroom::Result<ActionResponse> {
    let _ = parcel;
    bump(&format!("{}:rotate", plan.scenario));
    Ok(ActionResponse::message("Rotated.").reveal(Secret::new("Portal key", "pk_live_parity")))
}

async fn parsers(_: &AdminContext) -> backroom::Result<Vec<Choice>> {
    Ok(vec![Choice::new("html", "HTML"), Choice::new("json", "JSON")])
}

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct PickPlan {
    /// The test scenario.
    pub scenario: String,
    /// The parser, from the app's list.
    pub parser: String,
}

/// Picks a parser from computed options, at once.
#[backroom::action(mutating, roles("admin", "worker"), options(parser = parsers))]
async fn pick(parcels: Targets<Parcel>, plan: PickPlan) -> backroom::Result<ActionResponse> {
    let _ = parcels;
    bump(&format!("{}:pick", plan.scenario));
    Ok(ActionResponse::message("Picked."))
}

/// Runs at once.
#[backroom::action(mutating, roles("admin", "worker"))]
async fn touch(parcels: Targets<Parcel>, plan: Plan) -> backroom::Result<ActionResponse> {
    let _ = parcels;
    bump(&format!("{}:touch", plan.scenario));
    Ok(ActionResponse::message("Touched."))
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

async fn parcels(app: &Application, specs: &[(&str, &str, &str)]) -> Vec<String> {
    let specs: Vec<(String, String, String)> = specs
        .iter()
        .map(|(name, status, owner)| ((*name).to_owned(), (*status).to_owned(), (*owner).to_owned()))
        .collect();
    app.scope(async move || {
        let mut ids = Vec::new();
        for (name, status, owner) in specs {
            let made = create!(Parcel {
                name: name.as_str(),
                status: status.as_str(),
                owner: owner.as_str(),
            })
            .await?;
            ids.push(made.id.to_string());
        }
        Ok::<_, laravel::Error>(ids)
    })
    .await
    .expect("parcels created")
}

/// The rows a dry run must never change: audit rows, approvals, runs, ledger keys, and quotas.
async fn footprint(app: &Application) -> [i64; 6] {
    [
        common::count(app, "SELECT COUNT(*) FROM backroom_audit_logs").await,
        common::count(app, "SELECT COUNT(*) FROM backroom_approvals").await,
        common::count(app, "SELECT COUNT(*) FROM backroom_runs").await,
        common::count(app, "SELECT COUNT(*) FROM backroom_action_keys").await,
        common::count(app, "SELECT COUNT(*) FROM backroom_quotas").await,
        common::count(app, "SELECT COALESCE(SUM(count), 0) FROM backroom_quotas").await,
    ]
}

/// The error body without its per-request trace ID.
fn projected(mut body: Value) -> Value {
    if let Some(error) = body.get_mut("error").and_then(Value::as_object_mut) {
        error.remove("trace_id");
    }
    body
}

/// Dry-runs `body` (nothing changes), then runs it: both answer `status` with the same body.
async fn parity(app: &Application, raw: &str, path: &str, body: Value, status: u16) -> Value {
    let before = footprint(app).await;
    let dry = app
        .post(format!("{API}{path}/dry-run"))
        .token(raw)
        .json(body.clone())
        .await;
    let dry_status = dry.status().as_u16();
    let dry_body = projected(dry.json());
    assert_eq!(footprint(app).await, before, "a dry run writes nothing: {dry_body}");
    let run = app.post(format!("{API}{path}")).token(raw).json(body).await;
    let run_body = projected(run.json());
    assert_eq!(dry_status, status, "dry run of {path}: {dry_body}");
    assert_eq!(run.status().as_u16(), status, "run of {path}: {run_body}");
    assert_eq!(dry_body, run_body, "the same projected body");
    dry_body
}

#[laravel::test(app = app)]
async fn each_refusal_of_the_run_answers_the_same_from_a_dry_run(app: Application) {
    let ids = parcels(
        &app,
        &[
            ("p1", "open", "team"),
            ("p2", "open", "team"),
            ("locked", "locked", "team"),
            ("theirs", "open", "other"),
        ],
    )
    .await;
    let worker = common::token(&app, "agent:worker", ActorKind::Agent, &["worker"]).await;
    let viewer = common::token(&app, "user:7", ActorKind::Human, &["viewer"]).await;
    let reader = common::token_with(&app, "user:8", ActorKind::Human, &["admin"], true).await;
    let input = json!({ "scenario": "parity" });
    let path = "/resources/parcels/actions/sweep";

    // Roles.
    let roles = parity(
        &app,
        &viewer,
        path,
        json!({ "target_ids": [ids[0]], "input": input }),
        403,
    )
    .await;
    assert_eq!(roles["error"]["code"], "forbidden", "{roles}");
    // Scope: a target outside the worker's scope.
    parity(
        &app,
        &worker,
        path,
        json!({ "target_ids": [ids[3]], "input": input }),
        404,
    )
    .await;
    // The read-only ceiling.
    parity(
        &app,
        &reader,
        path,
        json!({ "target_ids": [ids[0]], "input": input }),
        403,
    )
    .await;
    // Count.
    let many: Vec<String> = (0..101).map(|n| n.to_string()).collect();
    let count = parity(&app, &worker, path, json!({ "target_ids": many, "input": input }), 422).await;
    assert!(count["error"]["fields"]["target_ids"].is_array(), "{count}");
    // Schema.
    parity(&app, &worker, path, json!({ "target_ids": [ids[0]], "input": {} }), 422).await;
    // A `can_run` refusal.
    let refused = parity(
        &app,
        &worker,
        path,
        json!({ "target_ids": [ids[2]], "input": input }),
        403,
    )
    .await;
    assert!(
        refused["error"]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("locked"),
        "{refused}"
    );
    // A computed option the caller isn't offered.
    let options = parity(
        &app,
        &worker,
        "/resources/parcels/actions/pick",
        json!({ "target_ids": [ids[0]], "input": { "scenario": "parity", "parser": "xml" } }),
        422,
    )
    .await;
    assert_eq!(
        options["error"]["fields"]["parser"],
        json!(["Pick one of the offered values."]),
        "{options}"
    );
    // A secret for an agent, and a person's reveal without its key.
    let secret = parity(
        &app,
        &worker,
        "/resources/parcels/actions/rotate",
        json!({ "target_ids": [ids[0]], "input": input, "idempotency_key": "parity-rotate" }),
        403,
    )
    .await;
    assert_eq!(
        secret["error"]["message"], "This action shows a secret, so a person must run it directly.",
        "{secret}"
    );
    // A dry run ignores the key: a person's keyless reveal
    // previews; only its run is refused for the missing key.
    let person = common::token(&app, "user:9", ActorKind::Human, &["admin"]).await;
    let before = footprint(&app).await;
    let keyless = json!({ "target_ids": [ids[0]], "input": input });
    let dry = app
        .post(format!("{API}/resources/parcels/actions/rotate/dry-run"))
        .token(&person)
        .json(keyless.clone())
        .await;
    assert_eq!(dry.json()["status"], "dry_run", "{}", dry.json());
    assert_eq!(footprint(&app).await, before, "a dry run writes nothing");
    let run = app
        .post(format!("{API}/resources/parcels/actions/rotate"))
        .token(&person)
        .json(keyless)
        .await;
    run.assert_status(422);
    assert!(
        run.json()["error"]["fields"]["idempotency_key"].is_array(),
        "{}",
        run.json()
    );
    // Both selectors, and a query on an action that runs on the selection.
    parity(
        &app,
        &worker,
        path,
        json!({ "target_ids": [ids[0]], "target_query": { "q": "p" }, "input": input }),
        422,
    )
    .await;
    // An immediate action takes the same checks.
    parity(
        &app,
        &viewer,
        "/resources/parcels/actions/touch",
        json!({ "target_ids": [ids[0]], "input": input }),
        403,
    )
    .await;
    assert_eq!(
        ran("parity:sweep") + ran("parity:touch") + ran("parity:pick") + ran("parity:rotate"),
        0,
        "no body ran"
    );
}

#[laravel::test(app = app)]
async fn a_full_quota_refuses_an_immediately_queued_run_but_not_a_gated_one(app: Application) {
    let ids = parcels(&app, &[("p1", "open", "team")]).await;
    let worker = common::token(&app, "agent:full", ActorKind::Agent, &["worker"]).await;
    app.scope(async || {
        laravel::db::table("backroom_quotas")
            .insert(laravel::db::values! {
                actor_kind: "agent",
                actor_id: "agent:full",
                name: "runs",
                window_start: 0_i64,
                count: 20_i64,
            })
            .await
    })
    .await
    .expect("quota filled");
    let body = json!({ "target_ids": [ids[0]], "input": { "scenario": "full" } });
    let full = parity(&app, &worker, "/resources/parcels/actions/sweep", body.clone(), 429).await;
    assert_eq!(full["error"]["code"], "too_many_runs", "{full}");

    // A gated request is admitted at approve: its dry run says it needs approval.
    let before = footprint(&app).await;
    let dry = app
        .post(format!("{API}/resources/parcels/actions/guarded/dry-run"))
        .token(&worker)
        .json(body)
        .await;
    dry.assert_ok();
    let dry = dry.json();
    assert_eq!(dry["status"], "dry_run");
    assert_eq!(
        dry["approval"],
        json!({ "by": ["admin"], "ttl_seconds": 3600 }),
        "{dry}"
    );
    assert_eq!(dry["queued"]["timeout_seconds"], 600, "{dry}");
    assert_eq!(footprint(&app).await, before);
    assert_eq!(ran("full:sweep") + ran("full:guarded"), 0);
}

#[laravel::test(app = app)]
async fn an_unreloadable_requester_of_a_deferred_run_is_refused_by_the_dry_run_too(app: Application) {
    let ids = parcels(&app, &[("p1", "open", "team")]).await;
    let before = footprint(&app).await;
    app.scope(async move || {
        let panel = backroom::panel().await?;
        let fixed = panel.acting_as(Actor::human("ops").roles(["worker"]));
        let request = || ActionRequest::targets([ids[0].clone()]).input(json!({ "scenario": "fixed" }));
        // Immediate: the fixed identity runs as today, and the dry run says so.
        let immediate = fixed.dry_run("parcels", "touch", request()).await?;
        assert_eq!(immediate.targets.runnable, 1);
        assert!(immediate.queued.is_none() && immediate.approval.is_none());
        // Deferred: it couldn't be re-authenticated later, so both refuse.
        let dry = fixed.dry_run("parcels", "sweep", request()).await;
        assert!(matches!(dry, Err(BackroomError::Forbidden(_))), "{dry:?}");
        let gated = fixed.dry_run("parcels", "guarded", request()).await;
        assert!(matches!(gated, Err(BackroomError::Forbidden(_))), "{gated:?}");
        Ok::<_, BackroomError>(())
    })
    .await
    .unwrap();
    assert_eq!(footprint(&app).await, before, "no audit row, nothing stored");
}

#[laravel::test(app = app)]
async fn a_dry_run_reports_targets_changes_and_the_path_the_submit_takes(app: Application) {
    let ids = parcels(&app, &[("p1", "open", "team"), ("p2", "open", "team")]).await;
    let ada = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let agent = common::token(&app, "agent:planner", ActorKind::Agent, &["worker"]).await;
    let body = json!({ "target_ids": ids, "input": { "scenario": "report" }, "idempotency_key": "k-1" });
    let before = footprint(&app).await;

    let dry = app
        .post(format!("{API}/resources/parcels/actions/sweep/dry-run"))
        .token(&ada)
        .json(body.clone())
        .await;
    dry.assert_ok();
    let dry = dry.json();
    assert_eq!(dry["status"], "dry_run");
    assert_eq!(dry["targets"]["matched"], 2, "{dry}");
    assert_eq!(dry["targets"]["runnable"], 2);
    assert_eq!(dry["targets"]["titles"], json!(["p1", "p2"]));
    assert_eq!(dry["targets"]["skipped"], json!([]));
    assert_eq!(dry["targets"]["query"], false);
    assert_eq!(dry["targets"]["max_targets"], 100);
    assert_eq!(dry["approval"], Value::Null);
    assert_eq!(dry["queued"], json!({ "timeout_seconds": 600 }));
    assert_eq!(
        dry["changes"],
        json!([
            { "id": ids[0], "fields": { "status": { "before": "open", "after": "swept" } } },
            { "id": ids[1], "fields": { "status": { "before": "open", "after": "swept" } } },
        ])
    );
    assert_eq!(dry["changes_hidden"], 0);

    // Planned values on a column the caller can't read stay hidden.
    let hidden = app
        .post(format!("{API}/resources/parcels/actions/reassign/dry-run"))
        .token(&agent)
        .json(body.clone())
        .await;
    hidden.assert_ok();
    let hidden = hidden.json();
    assert_eq!(hidden["changes"], Value::Null, "{hidden}");
    assert_eq!(hidden["changes_hidden"], 1, "one previewed column it can't read");
    assert_eq!(hidden["queued"], Value::Null);

    // The key is ignored: nothing claimed it, and the real request runs.
    assert_eq!(footprint(&app).await, before);
    assert_eq!(ran("report:sweep") + ran("report:reassign"), 0);
    let run = app
        .post(format!("{API}/resources/parcels/actions/sweep"))
        .token(&ada)
        .json(body)
        .await;
    run.assert_status(202);
    assert_eq!(ran("report:sweep"), 1);
}

#[laravel::test(app = app)]
async fn acting_dry_runs_through_the_same_checks(app: Application) {
    let ids = parcels(&app, &[("p1", "open", "team"), ("locked", "locked", "team")]).await;
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let before = footprint(&app).await;
    let ada_id = ada.id;
    app.scope(async move || {
        let panel = backroom::panel().await?;
        let acting = panel.user(ada_id).await?;
        let dry = acting
            .dry_run(
                "parcels",
                "sweep",
                ActionRequest::targets([ids[0].clone()]).input(json!({ "scenario": "acting" })),
            )
            .await?;
        assert_eq!(dry.targets.matched, 1);
        assert!(dry.queued.is_some());
        let refused = acting
            .dry_run(
                "parcels",
                "sweep",
                ActionRequest::targets([ids[1].clone()]).input(json!({ "scenario": "acting" })),
            )
            .await;
        assert!(matches!(refused, Err(BackroomError::Forbidden(_))), "{refused:?}");
        // The run itself is unchanged.
        let outcome = acting
            .run(
                sweep,
                Keys::<Parcel>(vec![ids[0].parse().unwrap()]),
                Plan {
                    scenario: "acting".to_owned(),
                },
            )
            .await?;
        assert!(matches!(outcome, ActionOutcome::Queued(_)));
        Ok::<_, BackroomError>(())
    })
    .await
    .unwrap();
    assert!(footprint(&app).await[2] > before[2], "only the real run wrote");
}

// --- Built-ins: restore and force delete ------------------------------------------------------

async fn order(app: &Application, raw: &str, number: &str) -> String {
    let created = app
        .post(format!("{API}/resources/orders"))
        .token(raw)
        .json(json!({ "number": number, "status": "pending" }))
        .await;
    created.assert_status(201);
    created.json()["data"]["id"].to_string()
}

async fn trash(app: &Application, raw: &str, id: &str) -> String {
    let response = app
        .delete(format!("{API}/resources/orders/records/{id}"))
        .token(raw)
        .await;
    response.assert_status(204);
    response
        .headers()
        .get("backroom-trashed-at")
        .and_then(|value| value.to_str().ok())
        .expect("a soft delete names its trash")
        .to_owned()
}

#[laravel::test(app = app)]
async fn an_obsolete_undo_marker_answers_the_runs_409(app: Application) {
    let ada = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let id = order(&app, &ada, "U-1").await;
    let first = trash(&app, &ada, &id).await;
    app.post(format!("{API}/resources/orders/actions/@restore"))
        .token(&ada)
        .json(json!({ "target_ids": [id] }))
        .await
        .assert_ok();
    let second = trash(&app, &ada, &id).await;

    let stale = parity(
        &app,
        &ada,
        "/resources/orders/actions/@restore",
        json!({ "target_ids": [id], "if_trashed_at": first }),
        409,
    )
    .await;
    assert_eq!(stale["error"]["code"], "record_changed", "{stale}");

    // The current marker dry-runs clean, and the record stays in the trash.
    let before = footprint(&app).await;
    let dry = app
        .post(format!("{API}/resources/orders/actions/@restore/dry-run"))
        .token(&ada)
        .json(json!({ "target_ids": [id], "if_trashed_at": second }))
        .await;
    dry.assert_ok();
    assert_eq!(dry.json()["targets"]["runnable"], 1);
    assert_eq!(footprint(&app).await, before);
    let still = app
        .get(format!("{API}/resources/orders/records/{id}?trashed=with"))
        .token(&ada)
        .await;
    assert_eq!(still.json()["trashed"], true);
}

/// A built-in's audited check also reads the records it names: an actor allowed `@restore` but not
/// `Get` isn't offered `orders_restore`, and its call answers as a nonexistent tool, restores
/// nothing and is audited as denied.
#[laravel::test(app = app)]
async fn an_unlisted_restore_its_read_refuses_is_audited(app: Application) {
    let ada = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let restorer = common::token(&app, "agent:restorer", ActorKind::Agent, &["restorer"]).await;
    let id = order(&app, &ada, "M-1").await;
    trash(&app, &ada, &id).await;
    let tools = common::mcp_tools(&app, &restorer).await;
    assert!(!tools.iter().any(|tool| tool["name"] == "orders_restore"));
    let before = footprint(&app).await;
    let run = common::mcp_call(&app, &restorer, "orders_restore", json!({ "target_ids": [id] })).await;
    assert_eq!(run["error"]["code"], "not_found", "{run}");
    assert_eq!(footprint(&app).await[0], before[0] + 1, "the denial is audited");
    let still = app
        .get(format!("{API}/resources/orders/records/{id}?trashed=with"))
        .token(&ada)
        .await;
    assert_eq!(still.json()["trashed"], true);
}

#[laravel::test(app = app)]
async fn mcp_built_ins_read_dry_run_before_their_audited_authorization(app: Application) {
    let ada = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let ada_agent = common::agent_of(&app, &ada).await;
    let trasher = common::token(&app, "agent:trasher", ActorKind::Agent, &["trasher"]).await;
    let id = order(&app, &ada, "M-1").await;
    trash(&app, &ada, &id).await;

    // Denied, unaudited, with the same answer as the run's.
    let before = footprint(&app).await;
    let dry = common::mcp_call(
        &app,
        &trasher,
        "orders_restore",
        json!({ "target_ids": [id], "dry_run": true }),
    )
    .await;
    // The tool isn't listed for the trasher: a nonexistent tool's reply, the run's denial still audited.
    assert_eq!(dry["error"]["code"], "not_found", "{dry}");
    assert_eq!(footprint(&app).await, before, "no denied row for a dry run");
    let run = common::mcp_call(&app, &trasher, "orders_restore", json!({ "target_ids": [id] })).await;
    assert_eq!(projected(run.clone()), projected(dry), "{run}");
    assert_eq!(footprint(&app).await[0], before[0] + 1, "the run's denial is audited");

    // Allowed: the admin's dry run answers the dry run and restores nothing.
    let before = footprint(&app).await;
    let dry = common::mcp_call(
        &app,
        &ada_agent,
        "orders_restore",
        json!({ "target_ids": [id], "dry_run": true }),
    )
    .await;
    assert_eq!(dry["status"], "dry_run", "{dry}");
    assert_eq!(dry["targets"]["runnable"], 1, "{dry}");
    let purge = common::mcp_call(
        &app,
        &ada_agent,
        "orders_force_delete",
        json!({ "target_ids": [id], "dry_run": true }),
    )
    .await;
    assert_eq!(purge["status"], "dry_run", "{purge}");
    assert_eq!(footprint(&app).await, before);
    let still = app
        .get(format!("{API}/resources/orders/records/{id}?trashed=with"))
        .token(&ada)
        .await;
    assert_eq!(still.json()["trashed"], true);

    // Action tools take `dry_run` too.
    let ids = parcels(&app, &[("p1", "open", "team")]).await;
    let worker = common::token(&app, "agent:mcp-worker", ActorKind::Agent, &["worker"]).await;
    let dry = common::mcp_call(
        &app,
        &worker,
        "parcels_action_sweep",
        json!({ "target_ids": [ids[0]], "input": { "scenario": "mcp" }, "dry_run": true }),
    )
    .await;
    assert_eq!(dry["status"], "dry_run", "{dry}");
    assert_eq!(dry["queued"]["timeout_seconds"], 600);
    assert_eq!(footprint(&app).await, before);
    assert_eq!(ran("mcp:sweep"), 0);
}

#[laravel::test(app = app)]
async fn missing_targets_and_unknown_actions_answer_as_the_run(app: Application) {
    let ada = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    // `@restore` with no targets is the run's 422.
    parity(
        &app,
        &ada,
        "/resources/orders/actions/@restore",
        json!({ "target_ids": [] }),
        422,
    )
    .await;
    // An unknown action is the run's 404.
    parity(&app, &ada, "/resources/orders/actions/nope", json!({}), 404).await;
}

#[laravel::test(app = app)]
async fn the_manifest_says_which_actions_preview_for_the_caller(app: Application) {
    let entry = async |raw: &str, name: &str| {
        let schema = app.get(format!("{API}/schema")).token(raw).await;
        schema.assert_ok();
        let manifest = schema.json();
        manifest["resources"]
            .as_array()
            .unwrap()
            .iter()
            .find(|res| res["slug"] == "parcels")
            .and_then(|res| {
                res["actions"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|action| action["name"] == name)
                    .cloned()
            })
            .unwrap_or_else(|| panic!("{name} in the manifest"))
    };
    let ada = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let agent = common::token(&app, "agent:planner", ActorKind::Agent, &["worker"]).await;
    assert_eq!(entry(&ada, "sweep").await["preview"], true);
    assert_eq!(entry(&ada, "reassign").await["preview"], true);
    assert_eq!(entry(&ada, "touch").await["preview"], false);
    assert_eq!(entry(&agent, "sweep").await["preview"], true);
    assert_eq!(
        entry(&agent, "reassign").await["preview"],
        false,
        "its preview sets a column the agent can't read"
    );
}
