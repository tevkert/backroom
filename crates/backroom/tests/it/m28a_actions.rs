//! Generic actions and
//! `Targets::for_each_chunk`.

use crate::common;

use backroom::Progress;
use backroom::prelude::*;
use backroom::runs::{Run, RunStatus};
use laravel::model::{Column, Model, create, model};
use laravel::testing::prelude::*;
use serde_json::Value;

const API: &str = "/api/admin/v2";

#[model(table = "m28a_tasks")]
#[derive(Admin)]
pub struct Task {
    pub id: i64,
    pub title: String,
    pub done: bool,
}

#[backroom::resource]
impl ModelResource for Task {
    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk"], Ops::READ | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![
            close,
            tidy,
            retitle,
            finish::<Self>(),
            reopen::<Self>(),
            reopen_noted::<Self>()
        ]
    }
}

#[model(table = "m28a_chores")]
#[derive(Admin)]
pub struct Chore {
    pub id: i64,
    pub title: String,
    pub done: bool,
}

#[backroom::resource]
impl ModelResource for Chore {
    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk"], Ops::READ | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![finish::<Self>(), reopen::<Self>()]
    }
}

/// A model one generic action finishes.
pub trait Closable: Model<Key = i64> + Send + Sync {
    /// The word for one record, in the action's message.
    const NOUN: &'static str;
    /// The column that says it's done.
    const DONE: Column<Self, bool>;
    /// Sets `done` on these keys.
    fn mark(keys: Vec<i64>, done: bool) -> impl Future<Output = laravel::Result<u64>> + Send;
}

impl Closable for Task {
    const NOUN: &'static str = "task";
    const DONE: Column<Self, bool> = Task::done;
    async fn mark(keys: Vec<i64>, done: bool) -> laravel::Result<u64> {
        Task::query().filter(Task::id.is_in(keys)).update().done(done).await
    }
}

impl Closable for Chore {
    const NOUN: &'static str = "chore";
    const DONE: Column<Self, bool> = Chore::done;
    async fn mark(keys: Vec<i64>, done: bool) -> laravel::Result<u64> {
        Chore::query().filter(Chore::id.is_in(keys)).update().done(done).await
    }
}

fn not_done<M: Closable>(_: &AdminContext, row: &Row) -> Option<String> {
    (row.get("done") == Some(&json!(true))).then(|| format!("This {} is already done.", M::NOUN))
}

fn plan_done<M: Closable>(_: &AdminContext, _: &Row, _: &Value) -> Value {
    let mut plan = serde_json::Map::new();
    plan.insert(M::DONE.name().to_owned(), json!(true));
    Value::Object(plan)
}

/// Finishes the records after an admin approves, in the background; bound by `where` only.
#[backroom::action(
    mutating,
    roles("admin", "clerk"),
    queued,
    approval(by("admin")),
    can_run(not_done::<M>, M::DONE),
    preview(plan_done::<M>, M::DONE)
)]
pub async fn finish<M>(targets: Targets<M>) -> backroom::Result<ActionResponse>
where
    M: Closable,
{
    let marked = M::mark(targets.keys(), true).await?;
    Ok(ActionResponse::message(format!("Finished {marked} {}.", M::NOUN)))
}

/// A concrete input whose path ends in the parameter's name.
pub mod inputs {
    #[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
    pub struct M {
        pub note: String,
    }
}

/// Reopens the records with a note: its input is `inputs::M`, not the parameter `M`.
#[backroom::action(mutating, roles("admin"))]
pub async fn reopen_noted<M: Closable>(targets: Targets<M>, input: inputs::M) -> backroom::Result<ActionResponse> {
    let marked = M::mark(targets.keys(), false).await?;
    Ok(ActionResponse::message(format!(
        "Reopened {marked} {}: {}",
        M::NOUN,
        input.note
    )))
}

/// Reopens the records at once; bound inline.
#[backroom::action(mutating, roles("admin"))]
pub async fn reopen<M: Closable>(targets: Targets<M>) -> backroom::Result<ActionResponse> {
    let marked = M::mark(targets.keys(), false).await?;
    Ok(ActionResponse::message(format!("Reopened {marked} {}.", M::NOUN)))
}

/// Closes the tasks two at a time; a task titled `boom` fails its chunk.
#[backroom::action(mutating, roles("admin"), queued)]
async fn close(tasks: Targets<Task>, progress: Progress) -> backroom::Result<ActionResponse> {
    let closed = tasks
        .for_each_chunk(2, &progress, async |rows: Vec<Task>| {
            if rows.iter().any(|task| task.title == "boom") {
                return Err(BackroomError::Internal("boom".into()));
            }
            let keys: Vec<i64> = rows.iter().map(|task| task.id).collect();
            Ok(Task::query().filter(Task::id.is_in(keys)).update().done(true).await?)
        })
        .await?;
    Ok(ActionResponse::message(format!("Closed {closed}.")))
}

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct RetitleInput {
    pub suffix: String,
}

/// Appends the input's suffix to each title: a chunk closure that captures state (the suffix),
/// in a queued body whose future must be `Send`.
#[backroom::action(mutating, roles("admin"), queued)]
async fn retitle(tasks: Targets<Task>, input: RetitleInput, progress: Progress) -> backroom::Result<ActionResponse> {
    let suffix = input.suffix;
    let renamed = tasks
        .for_each_chunk(2, &progress, |rows: Vec<Task>| {
            let suffix = suffix.clone();
            async move {
                let mut renamed = 0;
                for task in rows {
                    renamed += Task::query()
                        .filter(Task::id.eq(task.id))
                        .update()
                        .title(format!("{}{suffix}", task.title))
                        .await?;
                }
                Ok::<_, laravel::Error>(renamed)
            }
        })
        .await?;
    Ok(ActionResponse::message(format!("Renamed {renamed} with {suffix}.")))
}

/// Closes the open tasks two at a time. A chunk with `spoil` also finishes the task titled
/// `spoiled` behind the loop's back, so its chunk's re-check skips it; a chunk with `stop`
/// cancels the run, so the loop stops at the next checkpoint.
#[backroom::action(mutating, roles("admin"), queued, can_run(not_done::<Task>, Task::done))]
async fn tidy(tasks: Targets<Task>, progress: Progress) -> backroom::Result<ActionResponse> {
    let closed = tasks
        .for_each_chunk(2, &progress, async |rows: Vec<Task>| {
            let titles: Vec<&str> = rows.iter().map(|task| task.title.as_str()).collect();
            if titles.contains(&"spoil") {
                Task::query()
                    .filter(Task::title.eq("spoiled"))
                    .update()
                    .done(true)
                    .await?;
            }
            if titles.contains(&"stop") {
                let run = Run::query()
                    .filter(Run::status.eq(RunStatus::Running))
                    .first()
                    .await?
                    .ok_or_else(|| BackroomError::Internal("no running run".into()))?;
                let panel = backroom::panel().await?;
                let requester = panel.acting_as(Actor::human("user:1").roles(["admin"]));
                requester.runs().cancel(&run.id).await?;
            }
            let keys: Vec<i64> = rows.iter().map(|task| task.id).collect();
            Ok::<_, BackroomError>(Task::query().filter(Task::id.is_in(keys)).update().done(true).await?)
        })
        .await?;
    Ok(ActionResponse::message(format!("Closed {closed}.")))
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

async fn tasks(app: &Application, titles: &[&str]) -> Vec<i64> {
    let titles: Vec<String> = titles.iter().map(|title| (*title).to_owned()).collect();
    app.scope(async move || {
        let mut ids = Vec::new();
        for title in titles {
            ids.push(
                create!(Task {
                    title: title.as_str(),
                    done: false,
                })
                .await?
                .id,
            );
        }
        Ok::<_, laravel::Error>(ids)
    })
    .await
    .expect("tasks created")
}

async fn done(app: &Application, ids: &[i64]) -> Vec<bool> {
    let ids = ids.to_vec();
    app.scope(async move || {
        let mut found = Task::query().filter(Task::id.is_in(ids)).get().await?;
        found.sort_by_key(|task| task.id);
        Ok::<_, laravel::Error>(found.into_iter().map(|task| task.done).collect())
    })
    .await
    .expect("tasks read")
}

async fn run(app: &Application, ids: &[i64]) -> Value {
    run_action(app, "close", ids).await
}

async fn run_action(app: &Application, action: &str, ids: &[i64]) -> Value {
    run_action_with(app, action, ids, json!({})).await
}

async fn run_action_with(app: &Application, action: &str, ids: &[i64], input: Value) -> Value {
    let raw = common::token(app, "user:1", ActorKind::Human, &["admin"]).await;
    let target_ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
    let response = app
        .post(format!("{API}/resources/tasks/actions/{action}"))
        .token(&raw)
        .json(json!({ "target_ids": target_ids, "input": input }))
        .await;
    response.assert_status(202);
    let run_id = response.json()["run_id"].as_str().expect("a run id").to_owned();
    let shown = app.get(format!("{API}/runs/{run_id}")).token(&raw).await;
    shown.assert_ok();
    shown.json()["data"].clone()
}

#[laravel::test(app = app)]
async fn for_each_chunk_runs_every_chunk_and_counts_progress(app: Application) {
    let ids = tasks(&app, &["a", "b", "c", "d", "e"]).await;
    let run = run(&app, &ids).await;
    assert_eq!(run["status"], "succeeded", "{run}");
    assert_eq!(run["result"]["message"], "Closed 5.");
    assert_eq!(
        run["progress"],
        json!({ "total": 5, "done": 5, "failed": 0, "skipped": 0 })
    );
    assert_eq!(done(&app, &ids).await, [true; 5]);
}

#[laravel::test(app = app)]
async fn a_chunk_closure_may_capture_the_actions_input(app: Application) {
    let ids = tasks(&app, &["a", "b", "c"]).await;
    let run = run_action_with(&app, "retitle", &ids, json!({ "suffix": "!" })).await;
    assert_eq!(run["status"], "succeeded", "{run}");
    assert_eq!(run["result"]["message"], "Renamed 3 with !.");
    let titles = app
        .scope(async move || {
            let mut found = Task::query().filter(Task::id.is_in(ids)).get().await?;
            found.sort_by_key(|task| task.id);
            Ok::<_, laravel::Error>(found.into_iter().map(|task| task.title).collect::<Vec<_>>())
        })
        .await
        .expect("tasks read");
    assert_eq!(titles, ["a!", "b!", "c!"]);
}

#[laravel::test(app = app)]
async fn a_failing_chunk_stops_the_loop_after_the_chunks_before_it(app: Application) {
    let ids = tasks(&app, &["a", "b", "boom", "d", "e"]).await;
    let run = run(&app, &ids).await;
    assert_eq!(run["status"], "failed", "{run}");
    assert_eq!(
        done(&app, &ids).await,
        [true, true, false, false, false],
        "the first chunk committed; the failing one rolled back and the last never ran"
    );
}

async fn chores(app: &Application, titles: &[&str]) -> Vec<i64> {
    let titles: Vec<String> = titles.iter().map(|title| (*title).to_owned()).collect();
    app.scope(async move || {
        let mut ids = Vec::new();
        for title in titles {
            ids.push(
                create!(Chore {
                    title: title.as_str(),
                    done: false,
                })
                .await?
                .id,
            );
        }
        Ok::<_, laravel::Error>(ids)
    })
    .await
    .expect("chores created")
}

async fn chores_done(app: &Application, ids: &[i64]) -> Vec<bool> {
    let ids = ids.to_vec();
    app.scope(async move || {
        let mut found = Chore::query().filter(Chore::id.is_in(ids)).get().await?;
        found.sort_by_key(|chore| chore.id);
        Ok::<_, laravel::Error>(found.into_iter().map(|chore| chore.done).collect())
    })
    .await
    .expect("chores read")
}

#[laravel::test(app = app)]
async fn a_target_that_fails_its_chunks_recheck_is_skipped_and_not_counted(app: Application) {
    let ids = tasks(&app, &["spoil", "b", "spoiled", "d"]).await;
    let run = run_action(&app, "tidy", &ids).await;
    assert_eq!(run["status"], "succeeded", "{run}");
    assert_eq!(run["result"]["message"], "Closed 3.", "the skipped target isn't summed");
    assert_eq!(
        run["progress"],
        json!({ "total": 4, "done": 3, "failed": 0, "skipped": 1 })
    );
    assert_eq!(done(&app, &ids).await, [true; 4]);
}

#[laravel::test(app = app)]
async fn cancelling_the_run_stops_the_loop_at_the_next_checkpoint(app: Application) {
    let ids = tasks(&app, &["stop", "b", "c", "d"]).await;
    let run = run_action(&app, "tidy", &ids).await;
    assert_eq!(run["status"], "cancelled", "{run}");
    assert_eq!(run["progress"]["done"], 2, "{run}");
    assert_eq!(
        done(&app, &ids).await,
        [true, true, false, false],
        "the chunk before the checkpoint committed; the next never ran"
    );
}

/// A clerk asks for `finish` on `slug`; `can_run` refuses the done first record; the dry run
/// previews the rest; an admin approves; the queued run replays it.
async fn finish_through_approval(app: &Application, slug: &str, noun: &str, ids: &[i64]) -> Value {
    let clerk = common::token(app, "user:2", ActorKind::Human, &["clerk"]).await;
    let admin = common::token(app, "user:1", ActorKind::Human, &["admin"]).await;
    let all: Vec<String> = ids.iter().map(ToString::to_string).collect();
    let refused = app
        .post(format!("{API}/resources/{slug}/actions/finish/dry-run"))
        .token(&clerk)
        .json(json!({ "target_ids": all }))
        .await;
    refused.assert_status(403);
    let message = refused.json()["error"]["message"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(
        message.contains(&format!("This {noun} is already done.")),
        "the generic check names its model: {message}"
    );

    let open = all[1..].to_vec();
    let body = json!({ "target_ids": open });
    let dry = app
        .post(format!("{API}/resources/{slug}/actions/finish/dry-run"))
        .token(&clerk)
        .json(body.clone())
        .await;
    dry.assert_ok();
    let dry = dry.json();
    assert_eq!(dry["targets"]["runnable"], open.len(), "{dry}");
    assert_eq!(dry["approval"]["by"], json!(["admin"]), "{dry}");
    assert_eq!(
        dry["changes"][0],
        json!({ "id": open[0], "fields": { "done": { "before": false, "after": true } } }),
        "the generic preview names its model's column: {dry}"
    );

    let receipt = app
        .post(format!("{API}/resources/{slug}/actions/finish"))
        .token(&clerk)
        .json(body)
        .await;
    receipt.assert_status(202);
    let approval = receipt.json()["approval_id"].as_str().expect("an approval").to_owned();
    let approved = app
        .post(format!("{API}/approvals/{approval}/approve"))
        .token(&admin)
        .json(json!({}))
        .await;
    approved.assert_ok();
    let run_id = approved.json()["data"]["run_id"]
        .as_str()
        .expect("handed off to a run")
        .to_owned();
    // The result goes to the requester only.
    let shown = app.get(format!("{API}/runs/{run_id}")).token(&clerk).await;
    shown.assert_ok();
    shown.json()["data"].clone()
}

#[laravel::test(app = app)]
async fn one_generic_action_runs_on_two_resources_with_its_checks_approval_and_queue(app: Application) {
    let task_ids = tasks(&app, &["a", "b", "c"]).await;
    let chore_ids = chores(&app, &["x", "y"]).await;
    // The first record of each is already done, so `can_run` skips it.
    app.scope({
        let (task, chore) = (task_ids[0], chore_ids[0]);
        async move || {
            Task::mark(vec![task], true).await?;
            Chore::mark(vec![chore], true).await?;
            Ok::<_, laravel::Error>(())
        }
    })
    .await
    .expect("marked");

    let schema = app
        .get(format!("{API}/schema"))
        .token(&common::token(&app, "user:1", ActorKind::Human, &["admin"]).await)
        .await;
    schema.assert_ok();
    let schema = schema.json();
    for slug in ["tasks", "chores"] {
        let resource = schema["resources"]
            .as_array()
            .expect("resources")
            .iter()
            .find(|resource| resource["slug"] == slug)
            .unwrap_or_else(|| panic!("{slug} published"));
        let names: Vec<&str> = resource["actions"]
            .as_array()
            .expect("actions")
            .iter()
            .filter_map(|action| action["name"].as_str())
            .collect();
        assert!(
            names.contains(&"finish") && names.contains(&"reopen"),
            "{slug}: {names:?}"
        );
    }

    let run = finish_through_approval(&app, "tasks", "task", &task_ids).await;
    assert_eq!(run["status"], "succeeded", "{run}");
    assert_eq!(run["result"]["message"], "Finished 2 task.");
    assert_eq!(done(&app, &task_ids).await, [true; 3]);
    assert_eq!(
        chores_done(&app, &chore_ids).await,
        [true, false],
        "the chores are untouched"
    );

    let run = finish_through_approval(&app, "chores", "chore", &chore_ids).await;
    assert_eq!(run["status"], "succeeded", "{run}");
    assert_eq!(run["result"]["message"], "Finished 1 chore.");
    assert_eq!(chores_done(&app, &chore_ids).await, [true, true]);

    // The inline-bound one runs at once on each.
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    for (slug, id, noun) in [("tasks", task_ids[2], "task"), ("chores", chore_ids[1], "chore")] {
        let reopened = app
            .post(format!("{API}/resources/{slug}/actions/reopen"))
            .token(&admin)
            .json(json!({ "target_ids": [id.to_string()] }))
            .await;
        reopened.assert_ok();
        assert_eq!(reopened.json()["message"], format!("Reopened 1 {noun}."), "{slug}");
    }
    assert_eq!(done(&app, &task_ids).await, [true, true, false]);
    assert_eq!(chores_done(&app, &chore_ids).await, [true, false]);
}
