//! Computed option inputs: `options(input = fn, ..)` on the action macro, the
//! `x-admin.options = "computed"` schema mark, membership in the request checks (run and dry run
//! alike, `422` on the field), the cap of 200 choices, the options endpoint authorized as the
//! action's availability, and the recheck as the requester at approval and at a run's start.
//!
//! MCP `{slug}_options` with `action` / `input` and the CLI verb are step 8's.

use crate::common;

use std::collections::{BTreeSet, HashMap};
use std::sync::{LazyLock, Mutex};

use backroom::Keys;
use backroom::approvals::ApprovalStatus;
use backroom::prelude::*;
use backroom::runs::{self, RunStatus};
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
        f.field(Parcel::owner);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["viewer"], Ops::READ)
            .allow(["worker"], Ops::READ | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![reparse, requeue, gated, overflow]
    }
}

// --- Providers and counters (tests run concurrently: each uses its own values) -----------------

/// Values a test offers on top of the fixed ones, and takes away again.
static EXTRA: LazyLock<Mutex<BTreeSet<String>>> = LazyLock::new(Mutex::default);
static COUNTS: LazyLock<Mutex<HashMap<String, usize>>> = LazyLock::new(Mutex::default);

fn offer(value: &str) {
    EXTRA.lock().unwrap().insert(value.to_owned());
}

fn retire(value: &str) {
    EXTRA.lock().unwrap().remove(value);
}

fn bump(key: String) {
    *COUNTS.lock().unwrap().entry(key).or_default() += 1;
}

fn counted(key: &str) -> usize {
    COUNTS.lock().unwrap().get(key).copied().unwrap_or(0)
}

/// The parsers: two for everyone, one more for admins, and whatever a test offers.
async fn parsers(ctx: &AdminContext) -> backroom::Result<Vec<Choice>> {
    let mut choices = vec![Choice::new("html", "HTML page"), Choice::new("json", "JSON feed")];
    if ctx.actor.has_role("admin") {
        choices.push(Choice::new("admin-only", "Admin only"));
    }
    choices.extend(
        EXTRA
            .lock()
            .unwrap()
            .iter()
            .map(|value| Choice::new(value.clone(), value.clone())),
    );
    Ok(choices)
}

async fn tags(_: &AdminContext) -> backroom::Result<Vec<Choice>> {
    Ok(["a", "b", "c"]
        .into_iter()
        .map(|tag| Choice::new(tag, tag.to_uppercase()))
        .collect())
}

/// One choice too many.
async fn too_many(_: &AdminContext) -> backroom::Result<Vec<Choice>> {
    Ok((0..201)
        .map(|n| Choice::new(n.to_string(), format!("Choice {n}")))
        .collect())
}

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct ReparseInput {
    /// The test scenario.
    pub scenario: String,
    /// The parser to use.
    pub parser: String,
    /// The parser to fall back to.
    pub fallback: Option<String>,
    /// Tags to add.
    #[serde(default)]
    pub tags: Vec<String>,
}

fn input(scenario: &str, parser: &str) -> ReparseInput {
    ReparseInput {
        scenario: scenario.to_owned(),
        parser: parser.to_owned(),
        fallback: None,
        tags: Vec::new(),
    }
}

/// Reparses at once.
#[backroom::action(
    mutating,
    roles("admin", "worker"),
    options(parser = parsers, fallback = parsers, tags = tags)
)]
async fn reparse(parcels: Targets<Parcel>, input: ReparseInput) -> backroom::Result<ActionResponse> {
    let _ = parcels;
    bump(format!("{}:reparse", input.scenario));
    Ok(ActionResponse::message("Reparsed."))
}

/// Reparses in the background.
#[backroom::action(mutating, roles("admin", "worker"), queued, options(parser = parsers))]
async fn requeue(parcels: Targets<Parcel>, input: ReparseInput) -> backroom::Result<ActionResponse> {
    let _ = parcels;
    bump(format!("{}:requeue", input.scenario));
    Ok(ActionResponse::message("Requeued."))
}

/// Reparses once an admin approves.
#[backroom::action(mutating, roles("admin", "worker"), approval(by("admin")), options(parser = parsers))]
async fn gated(parcels: Targets<Parcel>, input: ReparseInput) -> backroom::Result<ActionResponse> {
    let _ = parcels;
    bump(format!("{}:gated", input.scenario));
    Ok(ActionResponse::message("Reparsed after approval."))
}

/// Offers more choices than allowed.
#[backroom::action(read_only, roles("admin", "worker"), options(parser = too_many))]
async fn overflow(parcels: Targets<Parcel>, input: ReparseInput) -> backroom::Result<ActionResponse> {
    let _ = parcels;
    bump(format!("{}:overflow", input.scenario));
    Ok(ActionResponse::message("Done."))
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

async fn parcels(app: &Application, n: usize) -> Vec<Parcel> {
    app.scope(async move || {
        let mut made = Vec::new();
        for index in 1..=n {
            made.push(
                create!(Parcel {
                    name: format!("p{index}"),
                    status: "open",
                    owner: "team",
                })
                .await?,
            );
        }
        Ok::<_, laravel::Error>(made)
    })
    .await
    .expect("parcels created")
}

fn ids(parcels: &[Parcel]) -> Vec<String> {
    parcels.iter().map(|parcel| parcel.id.to_string()).collect()
}

fn keys(parcels: &[Parcel]) -> Keys<Parcel> {
    Keys(parcels.iter().map(|parcel| parcel.id).collect())
}

/// The error body without its per-request trace ID.
fn projected(mut body: Value) -> Value {
    if let Some(error) = body.get_mut("error").and_then(Value::as_object_mut) {
        error.remove("trace_id");
    }
    body
}

/// Dry-runs `body`, then runs it: both answer `status` with the same projected body.
async fn parity(app: &Application, raw: &str, path: &str, body: Value, status: u16) -> Value {
    let dry = app
        .post(format!("{API}{path}/dry-run"))
        .token(raw)
        .json(body.clone())
        .await;
    let dry_status = dry.status().as_u16();
    let dry_body = projected(dry.json());
    let run = app.post(format!("{API}{path}")).token(raw).json(body).await;
    let run_body = projected(run.json());
    assert_eq!(dry_status, status, "dry run of {path}: {dry_body}");
    assert_eq!(run.status().as_u16(), status, "run of {path}: {run_body}");
    assert_eq!(dry_body, run_body, "the same projected body");
    dry_body
}

fn picked(body: &Value, field: &str) -> bool {
    body["error"]["fields"][field] == json!(["Pick one of the offered values."])
}

// --- Membership at request ------------------------------------------------------------------

#[laravel::test(app = app)]
async fn values_outside_the_offered_choices_are_refused_by_run_and_dry_run(app: Application) {
    let made = parcels(&app, 1).await;
    let worker = common::token(&app, "agent:picker", ActorKind::Agent, &["worker"]).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let path = "/resources/parcels/actions/reparse";
    let body = |input: Value| json!({ "target_ids": ids(&made), "input": input });

    // A value no provider offers.
    let unknown = parity(
        &app,
        &worker,
        path,
        body(json!({ "scenario": "member", "parser": "xml" })),
        422,
    )
    .await;
    assert!(picked(&unknown, "parser"), "{unknown}");
    // A value offered to admins only is refused to this caller...
    let not_mine = parity(
        &app,
        &worker,
        path,
        body(json!({ "scenario": "member", "parser": "admin-only" })),
        422,
    )
    .await;
    assert!(picked(&not_mine, "parser"), "{not_mine}");
    // ... and runs for an admin.
    app.post(format!("{API}{path}"))
        .token(&admin)
        .json(body(json!({ "scenario": "member-admin", "parser": "admin-only" })))
        .await
        .assert_ok();
    assert_eq!(counted("member-admin:reparse"), 1);
    // `Option<String>`: `null` passes, a value must be offered.
    let fallback = parity(
        &app,
        &worker,
        path,
        body(json!({ "scenario": "member", "parser": "html", "fallback": "xml" })),
        422,
    )
    .await;
    assert!(picked(&fallback, "fallback"), "{fallback}");
    // `Vec<String>`: every value must be offered.
    let tagged = parity(
        &app,
        &worker,
        path,
        body(json!({ "scenario": "member", "parser": "html", "tags": ["a", "z"] })),
        422,
    )
    .await;
    assert!(picked(&tagged, "tags"), "{tagged}");
    assert_eq!(counted("member:reparse"), 0, "no refused request ran");

    // Offered values run, and a dry run of them answers `200`.
    let good = body(json!({ "scenario": "member-ok", "parser": "json", "fallback": null, "tags": ["a", "c"] }));
    app.post(format!("{API}{path}/dry-run"))
        .token(&worker)
        .json(good.clone())
        .await
        .assert_ok();
    app.post(format!("{API}{path}"))
        .token(&worker)
        .json(good)
        .await
        .assert_ok();
    assert_eq!(counted("member-ok:reparse"), 1);
}

#[laravel::test(app = app)]
async fn more_than_200_choices_is_the_authors_bug(app: Application) {
    let made = parcels(&app, 1).await;
    let worker = common::token(&app, "agent:overflow", ActorKind::Agent, &["worker"]).await;
    let listed = app
        .get(format!("{API}/resources/parcels/actions/overflow/options/parser"))
        .token(&worker)
        .await;
    listed.assert_status(500);
    let run = app
        .post(format!("{API}/resources/parcels/actions/overflow"))
        .token(&worker)
        .json(json!({ "target_ids": ids(&made), "input": { "scenario": "overflow", "parser": "1" } }))
        .await;
    run.assert_status(500);
    assert_eq!(counted("overflow:overflow"), 0);
}

// --- The endpoint and the schema ----------------------------------------------------------------

#[laravel::test(app = app)]
async fn the_options_endpoint_answers_as_the_action_is_available(app: Application) {
    let worker = common::token(&app, "agent:lister", ActorKind::Agent, &["worker"]).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let viewer = common::token(&app, "user:7", ActorKind::Human, &["viewer"]).await;
    let url = |input: &str, query: &str| format!("{API}/resources/parcels/actions/reparse/options/{input}{query}");

    let listed = app.get(url("tags", "")).token(&worker).await;
    listed.assert_ok();
    assert_eq!(
        listed.json(),
        json!({ "data": [
            { "value": "a", "label": "A" },
            { "value": "b", "label": "B" },
            { "value": "c", "label": "C" },
        ] })
    );
    // Per caller: an admin is offered one more parser (other tests offer their own values too).
    let values = |body: &Value| -> Vec<String> {
        body["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|choice| choice["value"].as_str().map(str::to_owned))
            .collect()
    };
    let for_worker = values(&app.get(url("parser", "")).token(&worker).await.json());
    assert!(
        for_worker.starts_with(&["html".to_owned(), "json".to_owned()])
            && !for_worker.contains(&"admin-only".to_owned()),
        "{for_worker:?}"
    );
    let for_admin = values(&app.get(url("parser", "")).token(&admin).await.json());
    assert!(for_admin.contains(&"admin-only".to_owned()), "{for_admin:?}");
    // `q` matches the label or the value, ignoring case; `limit` caps the answer.
    let searched = app.get(url("parser", "?q=FEED")).token(&worker).await.json();
    assert_eq!(searched["data"], json!([{ "value": "json", "label": "JSON feed" }]));
    let limited = app.get(url("tags", "?limit=2")).token(&worker).await.json();
    assert_eq!(limited["data"].as_array().map(Vec::len), Some(2), "{limited}");
    app.get(url("tags", "?limit=0")).token(&worker).await.assert_status(422);

    // An input without computed options, or none at all, is `404`.
    app.get(url("scenario", "")).token(&worker).await.assert_status(404);
    app.get(url("nope", "")).token(&worker).await.assert_status(404);
    app.get(format!("{API}/resources/parcels/actions/missing/options/parser"))
        .token(&worker)
        .await
        .assert_status(404);
    // A caller who can't run the action gets nothing.
    app.get(url("parser", "")).token(&viewer).await.assert_status(403);
}

#[laravel::test(app = app)]
async fn option_inputs_are_marked_computed_in_the_schema(app: Application) {
    let worker = common::token(&app, "agent:schema", ActorKind::Agent, &["worker"]).await;
    let manifest = app.get(format!("{API}/schema")).token(&worker).await.json();
    let parcels = manifest["resources"]
        .as_array()
        .and_then(|resources| resources.iter().find(|res| res["slug"] == "parcels"))
        .expect("parcels in the manifest");
    let entry = parcels["actions"]
        .as_array()
        .and_then(|actions| actions.iter().find(|action| action["name"] == "reparse"))
        .expect("reparse in the manifest");
    let properties = &entry["input_schema"]["properties"];
    for input in ["parser", "fallback", "tags"] {
        assert_eq!(
            properties[input]["x-admin"]["options"], "computed",
            "{input}: {properties}"
        );
    }
    assert!(properties["scenario"].get("x-admin").is_none(), "{properties}");
    // The canonical types stay as they were.
    assert_eq!(properties["fallback"]["type"], json!(["string", "null"]));
    assert_eq!(properties["tags"]["type"], "array");
}

// --- Rechecked as the requester later ------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_run_whose_option_disappeared_is_denied_at_start(app: Application) {
    let made = parcels(&app, 1).await;
    offer("beta-start");
    let run_id = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let bot = panel.mint(Token::agent("starter").role("worker")).await?.acting;
            let queue = laravel::queue::fake();
            let receipt = bot
                .run(requeue, keys(&made), input("start-gone", "beta-start"))
                .await?
                .queued()?;
            drop(queue);
            retire("beta-start");
            runs::execute(&receipt.run_id).await?;
            Ok::<_, BackroomError>(receipt.run_id)
        })
        .await
        .unwrap();
    let run = app
        .scope(async move || runs::find(&run_id).await)
        .await
        .unwrap()
        .expect("run");
    assert_eq!(run.status, RunStatus::Denied);
    let error = run.error_json.unwrap_or_default();
    assert!(error.contains("An input is no longer valid."), "{error}");
    assert_eq!(counted("start-gone:requeue"), 0, "the body never ran");
}

#[laravel::test(app = app)]
async fn an_approval_whose_option_disappeared_is_rejected(app: Application) {
    let made = parcels(&app, 1).await;
    let admin = common::user(&app, "admin@example.com", "admin").await;
    let admin_id = admin.id;
    offer("beta-approve");
    let (status, reason, outcome) = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let bot = panel.mint(Token::agent("asker").role("worker")).await?.acting;
            let receipt = bot
                .run(gated, keys(&made), input("approve-gone", "beta-approve"))
                .await?
                .pending()?;
            retire("beta-approve");
            let person = panel.user(admin_id).await?;
            let outcome = person.approve(receipt.approval_id.as_str(), None).await;
            let approval = backroom::approvals::find(&receipt.approval_id)
                .await?
                .expect("approval");
            Ok::<_, BackroomError>((approval.status, approval.decision_reason, outcome))
        })
        .await
        .unwrap();
    assert!(matches!(outcome, Err(BackroomError::Forbidden(_))), "{outcome:?}");
    assert_eq!(status, ApprovalStatus::Rejected);
    assert_eq!(reason.as_deref(), Some("An input is no longer valid."));
    assert_eq!(counted("approve-gone:gated"), 0, "the body never ran");
}
