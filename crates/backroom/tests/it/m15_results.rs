//! Structured results (`view`): `ActionResponse::view` is validated with the
//! response (a bad currency, 51 rows, or an unknown record resource fails the direct action with
//! a `500` and a rollback, and a run or an approval with `bad_response`), record cells are
//! projected per viewer under its `Get` scope (`null` for a key it can't open), the wire form is
//! `{ data, records, actors? }`, and a stored view goes through the fail-closed decoder: an
//! unknown shape, version, or a float where a decimal string belongs reads `view_unavailable`.

use crate::common;

use backroom::approvals::ApprovalStatus;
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
        f.field(Parcel::name);
        f.field(Parcel::status);
        f.field(Parcel::owner);
    }

    fn policy() -> Policy<Self> {
        // Workers run actions unscoped (a standalone action has no records to scope) and read
        // only the team's parcels.
        Policy::admins()
            .allow(["worker"], Ops::ACTIONS)
            .scope(["worker"], Ops::READ, field(Parcel::owner).eq("team"))
    }

    fn actions() -> Actions<Self> {
        actions![stock, spoil, spoil_later, spoil_gated, report_later, report_gated]
    }
}

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct Check {
    /// The test scenario.
    pub scenario: String,
    /// The parcels the view names.
    #[serde(default)]
    pub keys: Vec<i64>,
}

/// A table naming parcels by key, with a number per row.
fn shortages(keys: &[i64]) -> TableData {
    TableData::new()
        .record("Parcel", "parcels")
        .number("Short by", Format::number())
        .rows(keys.iter().map(|key| cells![key, 2]))
}

/// What a broken view looks like, by scenario.
fn broken(scenario: &str) -> WidgetData {
    match scenario {
        "currency" => ValueCard::new(Num::from(5), Format::currency("eur")).into_widget_data(),
        "rows" => shortages(&(0..51).collect::<Vec<_>>()).into_widget_data(),
        _ => TableData::new()
            .record("Parcel", "nowhere")
            .rows([cells![1]])
            .into_widget_data(),
    }
}

/// Checks stock and shows what's short.
#[backroom::action(read_only, roles("admin", "worker"), standalone(Parcel))]
async fn stock(check: Check) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("{} parcels are short.", check.keys.len())).view(shortages(&check.keys)))
}

/// Writes, then answers with a view that doesn't validate.
#[backroom::action(mutating, roles("admin", "worker"))]
async fn spoil(parcels: Targets<Parcel>, check: Check) -> backroom::Result<ActionResponse> {
    let ids = parcels.keys();
    laravel::db::table("m15_parcels")
        .filter(col("id").is_in(ids))
        .update(values! { status: "spoiled" })
        .await?;
    let mut response = ActionResponse::message("Spoiled.");
    response.view = Some(broken(&check.scenario));
    Ok(response)
}

/// In the background, a view that doesn't validate.
#[backroom::action(read_only, roles("admin", "worker"), queued)]
async fn spoil_later(parcels: Targets<Parcel>, check: Check) -> backroom::Result<ActionResponse> {
    let _ = parcels;
    let mut response = ActionResponse::message("Spoiled later.");
    response.view = Some(broken(&check.scenario));
    Ok(response)
}

/// After approval, a view that doesn't validate.
#[backroom::action(read_only, roles("admin", "worker"), approval(by("admin")))]
async fn spoil_gated(parcels: Targets<Parcel>, check: Check) -> backroom::Result<ActionResponse> {
    let _ = parcels;
    let mut response = ActionResponse::message("Spoiled after approval.");
    response.view = Some(broken(&check.scenario));
    Ok(response)
}

/// In the background, a good view.
#[backroom::action(read_only, roles("admin", "worker"), queued)]
async fn report_later(parcels: Targets<Parcel>, check: Check) -> backroom::Result<ActionResponse> {
    let _ = parcels;
    Ok(ActionResponse::message("Reported.").view(shortages(&check.keys)))
}

/// After approval, a good view.
#[backroom::action(read_only, roles("admin", "worker"), approval(by("admin")))]
async fn report_gated(parcels: Targets<Parcel>, check: Check) -> backroom::Result<ActionResponse> {
    let _ = parcels;
    Ok(ActionResponse::message("Reported after approval.").view(shortages(&check.keys)))
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

async fn parcel(app: &Application, name: &str, owner: &str) -> i64 {
    let (name, owner) = (name.to_owned(), owner.to_owned());
    app.scope(async move || {
        create!(Parcel {
            name: name.as_str(),
            status: "open",
            owner: owner.as_str(),
        })
        .await
    })
    .await
    .expect("parcel created")
    .id
}

async fn status_of(app: &Application, id: i64) -> String {
    app.scope(async move || Parcel::find(id).await)
        .await
        .expect("parcel read")
        .expect("parcel exists")
        .status
}

async fn executed_rows(app: &Application, action: &str) -> i64 {
    common::count_sql(
        app,
        format!(
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE event = 'action.executed' AND action_name = '{action}' AND outcome = 'ok'"
        ),
    )
    .await
}

// --- Validation ----------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn an_invalid_view_fails_a_direct_action_and_rolls_it_back(app: Application) {
    let id = parcel(&app, "p1", "team").await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    for scenario in ["currency", "rows", "resource"] {
        let response = app
            .post(format!("{API}/resources/parcels/actions/spoil"))
            .token(&admin)
            .json(json!({ "target_ids": [id.to_string()], "input": { "scenario": scenario } }))
            .await;
        response.assert_status(500);
        assert_eq!(status_of(&app, id).await, "open", "{scenario}: the write rolled back");
    }
    assert_eq!(executed_rows(&app, "spoil").await, 0);
}

#[laravel::test(app = app)]
async fn an_invalid_view_fails_a_run_and_an_approval_as_a_bad_response(app: Application) {
    let id = parcel(&app, "p1", "team").await;
    let admin = common::user(&app, "lead@example.com", "admin").await;
    let admin_id = admin.id;
    let (run, approval) = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let bot = panel.mint(Token::agent("spoiler").role("worker")).await?.acting;
            let input = || Check {
                scenario: "rows".to_owned(),
                keys: Vec::new(),
            };
            let receipt = bot
                .run(spoil_later, backroom::Keys(vec![id]), input())
                .await?
                .queued()?;
            let run = runs::find(&receipt.run_id).await?.expect("run");
            let pending = bot
                .run(spoil_gated, backroom::Keys(vec![id]), input())
                .await?
                .pending()?;
            let person = panel.user(admin_id).await?;
            let approved = person.approve(pending.approval_id.as_str(), None).await;
            assert!(matches!(approved, Err(BackroomError::Internal(_))), "{approved:?}");
            let approval = backroom::approvals::find(&pending.approval_id)
                .await?
                .expect("approval");
            Ok::<_, BackroomError>((run, approval))
        })
        .await
        .unwrap();
    assert_eq!(run.status, RunStatus::Failed);
    let error: Value = serde_json::from_str(run.error_json.as_deref().unwrap_or("null")).unwrap();
    assert_eq!(error["code"], "bad_response", "{error}");
    assert_eq!(approval.status, ApprovalStatus::Failed);
    let result = approval.result.unwrap_or_default();
    assert_eq!(result["error"]["code"], "bad_response", "{result}");
}

// --- Projection ----------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn record_cells_the_viewer_cant_open_are_null(app: Application) {
    let ours = parcel(&app, "Ours", "team").await;
    let theirs = parcel(&app, "Theirs", "other").await;
    let gone = theirs + 1_000;
    let worker = common::token(&app, "agent:stock", ActorKind::Agent, &["worker"]).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let body = json!({ "input": { "scenario": "stock", "keys": [ours, theirs, gone] } });

    let shown = app
        .post(format!("{API}/resources/parcels/actions/stock"))
        .token(&worker)
        .json(body.clone())
        .await;
    shown.assert_ok();
    let shown = shown.json();
    assert_eq!(shown["status"], "completed");
    let view = &shown["view"];
    assert_eq!(view["data"]["kind"], "table", "{shown}");
    let cells: Vec<Value> = view["data"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row[0].clone())
        .collect();
    assert_eq!(cells, vec![json!(ours), Value::Null, Value::Null], "{view}");
    assert_eq!(
        view["records"],
        json!({ "parcels": { ours.to_string(): { "title": "Ours", "link": true } } }),
        "{view}"
    );
    // The other cells are the author's output to the caller.
    assert_eq!(view["data"]["rows"][1][1], 2);

    let for_admin = app
        .post(format!("{API}/resources/parcels/actions/stock"))
        .token(&admin)
        .json(body)
        .await
        .json();
    let cells: Vec<Value> = for_admin["view"]["data"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row[0].clone())
        .collect();
    assert_eq!(cells, vec![json!(ours), json!(theirs), Value::Null], "{for_admin}");
    assert_eq!(
        for_admin["view"]["records"]["parcels"][theirs.to_string()]["title"],
        "Theirs"
    );
}

#[laravel::test(app = app)]
async fn a_reply_without_a_view_says_null(app: Application) {
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let id = parcel(&app, "p1", "team").await;
    let reply = app
        .post(format!("{API}/resources/parcels/actions/report_later"))
        .token(&admin)
        .json(json!({ "target_ids": [id.to_string()], "input": { "scenario": "plain", "keys": [id] } }))
        .await;
    reply.assert_status(202);
    let run_id = reply.json()["run_id"].as_str().unwrap().to_owned();
    let run = app.get(format!("{API}/runs/{run_id}")).token(&admin).await.json();
    let result = &run["data"]["result"];
    assert_eq!(result["message"], "Reported.", "{run}");
    assert_eq!(result["view"]["data"]["rows"][0][0], json!(id), "{result}");
    assert_eq!(
        result["view"]["records"]["parcels"][id.to_string()],
        json!({ "title": "p1", "link": true })
    );
    assert!(
        result.get("view_unavailable").is_none_or(|flag| flag == false),
        "{result}"
    );
}

// --- Stored views fail closed -------------------------------------------------------------------

/// A change to a stored view.
type Edit = Box<dyn FnOnce(&mut Value) + Send>;

/// Rewrites the stored view of run `id` with `edit`.
async fn tamper(app: &Application, id: &str, edit: impl FnOnce(&mut Value) + Send + 'static) {
    let id = id.to_owned();
    app.scope(async move || {
        let run = runs::find(&id).await?.expect("run");
        let mut stored: Value = serde_json::from_str(run.result_json.as_deref().unwrap_or("{}"))?;
        edit(&mut stored["view"]);
        laravel::db::table("backroom_runs")
            .filter(col("id").eq(id.clone()))
            .update(values! { result_json: stored.to_string() })
            .await?;
        Ok::<_, laravel::Error>(())
    })
    .await
    .expect("stored view rewritten");
}

#[laravel::test(app = app)]
async fn a_stored_view_that_doesnt_decode_is_unavailable(app: Application) {
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let id = parcel(&app, "p1", "team").await;
    let edits: Vec<(&str, Edit)> = vec![
        ("version", Box::new(|view: &mut Value| view["v"] = json!(99))),
        (
            "shape",
            Box::new(|view: &mut Value| view["data"]["kind"] = json!("hologram")),
        ),
        (
            "float",
            Box::new(|view: &mut Value| {
                // The number cell's exact decimal string replaced by a JSON float.
                view["data"]["body"]["rows"][0][1] = json!({ "num": { "int": 2.5 } });
            }),
        ),
    ];
    for (case, edit) in edits {
        let reply = app
            .post(format!("{API}/resources/parcels/actions/report_later"))
            .token(&admin)
            .json(json!({ "target_ids": [id.to_string()], "input": { "scenario": case, "keys": [id] } }))
            .await;
        reply.assert_status(202);
        let run_id = reply.json()["run_id"].as_str().unwrap().to_owned();
        let before = app.get(format!("{API}/runs/{run_id}")).token(&admin).await.json();
        assert!(before["data"]["result"]["view"].is_object(), "{case}: {before}");
        tamper(&app, &run_id, edit).await;
        let after = app.get(format!("{API}/runs/{run_id}")).token(&admin).await.json();
        let result = &after["data"]["result"];
        assert_eq!(result["view"], Value::Null, "{case}: {result}");
        assert_eq!(result["view_unavailable"], true, "{case}: {result}");
        assert_eq!(result["message"], "Reported.", "{case}: the rest still shows");
    }
}

#[laravel::test(app = app)]
async fn an_approvals_stored_view_shows_to_its_requester(app: Application) {
    let id = parcel(&app, "p1", "team").await;
    let admin = common::user(&app, "boss@example.com", "admin").await;
    let admin_id = admin.id;
    let raw = common::token(&app, "agent:asker", ActorKind::Agent, &["worker"]).await;
    let pending = app
        .post(format!("{API}/resources/parcels/actions/report_gated"))
        .token(&raw)
        .json(json!({ "target_ids": [id.to_string()], "input": { "scenario": "gated", "keys": [id] } }))
        .await;
    pending.assert_status(202);
    let approval_id = pending.json()["approval_id"].as_str().unwrap().to_owned();
    let approval = approval_id.clone();
    app.scope(async move || {
        let panel = backroom::panel().await?;
        panel.user(admin_id).await?.approve(approval.as_str(), None).await
    })
    .await
    .unwrap();
    let shown = app
        .get(format!("{API}/approvals/{approval_id}"))
        .token(&raw)
        .await
        .json();
    let result = &shown["data"]["result"];
    assert_eq!(result["message"], "Reported after approval.", "{shown}");
    assert_eq!(result["view"]["data"]["rows"][0][0], json!(id), "{result}");
    assert_eq!(result["view"]["records"]["parcels"][id.to_string()]["link"], true);
}
