//! Action inputs: `options(..)` on `#[input]` parameters, `#[input(long_text)]`, integer option
//! values, and `options_from::<M>(clause)`.

use crate::common;

use backroom::prelude::*;
use laravel::db::{Values, col};
use laravel::model::model;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

#[model(table = "m38_vendors")]
#[derive(Admin)]
pub struct Vendor {
    pub id: i64,
    pub name: String,
    pub region: String,
    pub active: bool,
}

#[backroom::resource]
impl ModelResource for Vendor {
    fn fields(f: &mut Fields<Self>) {
        f.field(Vendor::name).read_roles(["admin", "clerk", "unlisted"]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["noname"], Ops::READ)
            .scope(["clerk"], Ops::READ, field(Vendor::region).eq("n"))
    }
}

#[model(table = "m38_tasks")]
#[derive(Admin)]
pub struct Task {
    pub id: i64,
    pub title: String,
    pub status: String,
    pub vendor_id: Option<i64>,
    pub note: Option<String>,
}

#[backroom::resource]
impl ModelResource for Task {
    fn options(o: &mut Options<Self>) {
        o.slug("tasks");
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk", "blind", "noname", "unlisted"], Ops::READ | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![assign, assign_later, grade, mislevel]
    }
}

/// Assigns the tasks to an active vendor the caller may list, with a reason.
#[backroom::action(
    mutating,
    roles("admin", "clerk", "blind", "noname", "unlisted"),
    options(vendor = options_from::<Vendor>(field(Vendor::active).eq(true)))
)]
async fn assign(
    tasks: Targets<Task>,
    #[input(label = "Vendor")] vendor: i64,
    #[input(long_text, label = "Why")] reason: String,
) -> backroom::Result<ActionResponse> {
    let keys: Vec<i64> = tasks.keys().to_vec();
    let updated = Task::query()
        .filter(Task::id.is_in(keys))
        .update()
        .vendor_id(Some(vendor))
        .note(Some(reason))
        .await?;
    Ok(ActionResponse::message(format!("Assigned {updated}.")))
}

/// `assign`, after an admin approves it.
#[backroom::action(
    mutating,
    roles("admin", "clerk"),
    approval(by("admin")),
    options(vendor = options_from::<Vendor>(field(Vendor::active).eq(true)))
)]
async fn assign_later(tasks: Targets<Task>, #[input] vendor: i64) -> backroom::Result<ActionResponse> {
    let keys: Vec<i64> = tasks.keys().to_vec();
    Task::query()
        .filter(Task::id.is_in(keys))
        .update()
        .vendor_id(Some(vendor))
        .await?;
    Ok(ActionResponse::message("Assigned."))
}

async fn levels(_: &AdminContext) -> backroom::Result<Vec<Choice>> {
    Ok(vec![
        Choice::new(1_i64, "Low"),
        Choice::new(2_i64, "Mid"),
        Choice::new(3_i64, "High"),
    ])
}

async fn codes(_: &AdminContext) -> backroom::Result<Vec<Choice>> {
    Ok(vec![Choice::new("a", "Alpha"), Choice::new("b", "Beta")])
}

/// Integer and string computed options on `#[input]` parameters, one of them a list.
#[backroom::action(mutating, roles("admin"), options(level = levels, extra = levels, code = codes))]
async fn grade(
    tasks: Targets<Task>,
    #[input] level: i64,
    #[input] extra: Vec<i64>,
    #[input] code: Option<String>,
    #[input] note: LongText,
) -> backroom::Result<ActionResponse> {
    let _ = (extra, code, note);
    let keys: Vec<i64> = tasks.keys().to_vec();
    let updated = Task::query()
        .filter(Task::id.is_in(keys))
        .update()
        .status(format!("level-{level}"))
        .await?;
    Ok(ActionResponse::message(format!("Levelled {updated}.")))
}

/// A provider that offers strings for an integer input.
#[backroom::action(mutating, roles("admin"), options(level = codes))]
async fn mislevel(tasks: Targets<Task>, #[input] level: i64) -> backroom::Result<ActionResponse> {
    let _ = (tasks, level);
    Ok(ActionResponse::message("Never."))
}

async fn int_levels(_: &AdminContext) -> backroom::Result<Vec<Choice>> {
    Ok(vec![Choice::new(1_i64, "Low")])
}

/// The only reader of `tier`.
#[backroom::widget(roles("admin"), filters("tier"))]
async fn echo_tier(_: &AdminContext, q: WidgetQuery) -> backroom::Result<KeyValueData> {
    Ok(KeyValueData::new().entry("tier", q.filters().values("tier").join(","), None))
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!()).dashboard(|d| {
        d.filter(BoardFilter::select("tier", "Tier").options_with(int_levels))
            .widget(echo_tier)
            .rest()
    }))
    .create()
}

struct Tokens {
    admin: String,
    clerk: String,
    blind: String,
    noname: String,
    unlisted: String,
}

/// Vendors `Zed` (n), `Ann` (n), `Sud` (s), all active, and `Old` (n, inactive); one task.
/// Returns the tokens, the vendor ids by name order above, and the task.
async fn seed(app: &Application) -> (Tokens, Vec<i64>, i64) {
    let (vendors, task) = app
        .scope(async || -> laravel::Result<(Vec<i64>, i64)> {
            common::insert_rows(
                "m38_vendors",
                [
                    ("Zed", "n", true),
                    ("Ann", "n", true),
                    ("Sud", "s", true),
                    ("Old", "n", false),
                ]
                .into_iter()
                .map(|(name, region, active)| {
                    Values::new()
                        .set("name", name.to_owned())
                        .set("region", region.to_owned())
                        .set("active", active)
                })
                .collect(),
            )
            .await?;
            let mut ids = Vec::new();
            for name in ["Zed", "Ann", "Sud", "Old"] {
                ids.push(
                    laravel::db::table("m38_vendors")
                        .filter(col("name").eq(name))
                        .value::<i64>("id")
                        .await?
                        .expect("a vendor"),
                );
            }
            common::insert_rows(
                "m38_tasks",
                vec![
                    Values::new()
                        .set("title", "t".to_owned())
                        .set("status", "open".to_owned()),
                ],
            )
            .await?;
            let task = laravel::db::table("m38_tasks")
                .value::<i64>("id")
                .await?
                .expect("a task");
            Ok((ids, task))
        })
        .await
        .expect("seed");
    let tokens = Tokens {
        admin: common::token(app, "user:admin", ActorKind::Human, &["admin"]).await,
        clerk: common::token(app, "user:clerk", ActorKind::Human, &["clerk"]).await,
        blind: common::token(app, "user:blind", ActorKind::Human, &["blind"]).await,
        noname: common::token(app, "user:noname", ActorKind::Human, &["noname"]).await,
        unlisted: common::token(app, "user:unlisted", ActorKind::Human, &["unlisted"]).await,
    };
    (tokens, vendors, task)
}

async fn options(app: &Application, token: &str, action: &str, input: &str) -> TestResponse {
    app.get(format!("{API}/resources/tasks/actions/{action}/options/{input}"))
        .token(token)
        .await
}

async fn run(app: &Application, token: &str, action: &str, task: i64, input: Value) -> TestResponse {
    app.post(format!("{API}/resources/tasks/actions/{action}"))
        .token(token)
        .json(json!({ "target_ids": [task.to_string()], "input": input }))
        .await
}

fn values(response: &TestResponse) -> Vec<Value> {
    response.json()["data"]
        .as_array()
        .expect("choices")
        .iter()
        .map(|choice| choice["value"].clone())
        .collect()
}

fn labels(response: &TestResponse) -> Vec<Value> {
    response.json()["data"]
        .as_array()
        .expect("choices")
        .iter()
        .map(|choice| choice["label"].clone())
        .collect()
}

async fn input_schema(app: &Application, token: &str, action: &str) -> Value {
    let schema = app.get(format!("{API}/schema")).token(token).await.json();
    schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == "tasks")
        .and_then(|res| res["actions"].as_array())
        .and_then(|actions| actions.iter().find(|entry| entry["name"] == action))
        .map(|entry| entry["input_schema"].clone())
        .expect("the action's input schema")
}

// --- I1 / I2: `options(..)` and `long_text` on `#[input]` ------------------------------------------

#[laravel::test(app = app)]
async fn input_parameters_take_options_and_long_text(app: Application) {
    let (t, _, task) = seed(&app).await;
    let schema = input_schema(&app, &t.admin, "assign").await;
    assert_eq!(
        schema["properties"]["vendor"]["x-admin"]["options"], "computed",
        "{schema}"
    );
    assert_eq!(schema["properties"]["reason"]["x-admin"]["kind"], "text", "{schema}");
    assert_eq!(schema["properties"]["reason"]["type"], "string", "{schema}");
    assert_eq!(schema["properties"]["reason"]["title"], "Why", "{schema}");
    let level = input_schema(&app, &t.admin, "grade").await;
    assert_eq!(
        level["properties"]["note"]["x-admin"]["kind"], "text",
        "LongText keeps working: {level}"
    );

    let codes = options(&app, &t.admin, "grade", "code").await;
    codes.assert_ok();
    assert_eq!(values(&codes), [json!("a"), json!("b")]);
    let picked = run(
        &app,
        &t.admin,
        "grade",
        task,
        json!({ "level": 1, "extra": [], "code": "b", "note": "x" }),
    )
    .await;
    assert_eq!(picked.status(), 200, "{}", picked.text());
    let wrong = run(
        &app,
        &t.admin,
        "grade",
        task,
        json!({ "level": 1, "extra": [], "code": "z", "note": "x" }),
    )
    .await;
    wrong.assert_status(422);
    assert!(wrong.json()["error"]["fields"]["code"].is_array(), "{}", wrong.text());
}

// --- I3: integer values -----------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn integer_options_compare_as_integers(app: Application) {
    let (t, _, task) = seed(&app).await;
    let offered = options(&app, &t.admin, "grade", "level").await;
    offered.assert_ok();
    assert_eq!(values(&offered), [json!(1), json!(2), json!(3)]);
    let searched = app
        .get(format!("{API}/resources/tasks/actions/grade/options/level?q=2"))
        .token(&t.admin)
        .await;
    assert_eq!(values(&searched), [json!(2)], "the value's text matches");

    let body = |level: Value, extra: Value| json!({ "level": level, "extra": extra, "note": "x" });
    let ok = run(&app, &t.admin, "grade", task, body(json!(2), json!([1, 3]))).await;
    assert_eq!(ok.status(), 200, "{}", ok.text());
    for (level, extra, field) in [
        (json!(8), json!([]), "level"),
        (json!(2), json!([1, 8]), "extra"),
        (json!(2.5), json!([]), "level"),
    ] {
        let refused = run(&app, &t.admin, "grade", task, body(level.clone(), extra.clone())).await;
        refused.assert_status(422);
        assert!(
            refused.json()["error"]["fields"][field].is_array(),
            "{level} {extra}: {}",
            refused.text()
        );
    }
    // A string for an integer input never matches (the schema refuses it first).
    run(&app, &t.admin, "grade", task, body(json!("2"), json!([])))
        .await
        .assert_status(422);
    run(&app, &t.admin, "grade", task, body(json!(2), json!(["1"])))
        .await
        .assert_status(422);

    // A provider that offers strings for an integer input is the app's bug.
    options(&app, &t.admin, "mislevel", "level").await.assert_status(500);
    run(&app, &t.admin, "mislevel", task, json!({ "level": 1 }))
        .await
        .assert_status(500);
}

/// An integer still offered at the decision passes; one no longer offered refuses the request.
#[laravel::test(app = app)]
async fn an_integer_option_is_checked_again_at_approval(app: Application) {
    let (t, vendors, task) = seed(&app).await;
    let requested = app
        .post(format!("{API}/resources/tasks/actions/assign_later"))
        .token(&t.clerk)
        .json(json!({ "target_ids": [task.to_string()], "input": { "vendor": vendors[1] } }))
        .await;
    requested.assert_status(202);
    let id = requested.json()["approval_id"]
        .as_str()
        .expect("an approval")
        .to_owned();
    // `Ann` leaves the clause before the decision.
    app.scope(async move || {
        laravel::db::table("m38_vendors")
            .filter(col("name").eq("Ann"))
            .update(Values::new().set("active", false))
            .await
    })
    .await
    .expect("retired");
    let approved = app
        .post(format!("{API}/approvals/{id}/approve"))
        .token(&t.admin)
        .json(json!({}))
        .await;
    approved.assert_status(403);
    let approval = app.get(format!("{API}/approvals/{id}")).token(&t.clerk).await.json();
    assert_eq!(approval["data"]["status"], "rejected", "{approval}");
    // A policy refusal's reason stays on the row; viewers read the generic one.
    let stored = app
        .scope(async move || {
            laravel::db::table("backroom_approvals")
                .filter(col("id").eq(id))
                .value::<String>("decision_reason")
                .await
        })
        .await
        .expect("approval");
    assert_eq!(stored.as_deref(), Some("An input is no longer valid."));
    let task_vendor = app
        .scope(async move || laravel::db::table("m38_tasks").value::<i64>("vendor_id").await)
        .await
        .expect("task");
    assert_eq!(task_vendor, None, "nothing ran");
}

// --- I5 / I6 / I7: `options_from` -------------------------------------------------------------------

#[laravel::test(app = app)]
async fn options_from_lists_what_the_caller_may_list(app: Application) {
    let (t, vendors, task) = seed(&app).await;
    let admin = options(&app, &t.admin, "assign", "vendor").await;
    admin.assert_ok();
    assert_eq!(
        labels(&admin),
        [json!("Ann"), json!("Sud"), json!("Zed")],
        "active, by title"
    );
    assert_eq!(
        values(&admin),
        [json!(vendors[1]), json!(vendors[2]), json!(vendors[0])]
    );
    let clerk = options(&app, &t.clerk, "assign", "vendor").await;
    clerk.assert_ok();
    assert_eq!(labels(&clerk), [json!("Ann"), json!("Zed")], "inside the clerk's scope");
    // Outside the clerk's scope, or outside the clause: refused at submit.
    for vendor in [vendors[2], vendors[3]] {
        let refused = run(
            &app,
            &t.clerk,
            "assign",
            task,
            json!({ "vendor": vendor, "reason": "r" }),
        )
        .await;
        refused.assert_status(422);
    }
    let ran = run(
        &app,
        &t.clerk,
        "assign",
        task,
        json!({ "vendor": vendors[0], "reason": "r" }),
    )
    .await;
    assert_eq!(ran.status(), 200, "{}", ran.text());
}

#[laravel::test(app = app)]
async fn options_from_refuses_a_caller_who_cant_list_the_model(app: Application) {
    let (t, vendors, task) = seed(&app).await;
    // `blind` may run the action but neither list vendors nor read their titles; `unlisted` reads
    // titles but may not list vendors; `noname` may list them but not read titles.
    for token in [&t.blind, &t.unlisted, &t.noname] {
        let refused = options(&app, token, "assign", "vendor").await;
        refused.assert_status(403);
        assert_eq!(
            refused.json()["error"]["message"],
            "You can't read this input's options."
        );
        let submitted = run(
            &app,
            token,
            "assign",
            task,
            json!({ "vendor": vendors[0], "reason": "r" }),
        )
        .await;
        submitted.assert_status(403);
    }
    let untouched = app
        .scope(async move || laravel::db::table("m38_tasks").value::<i64>("vendor_id").await)
        .await
        .expect("task");
    assert_eq!(untouched, None, "nothing ran");
}

#[laravel::test(app = app)]
async fn options_from_refuses_more_than_200_records(app: Application) {
    let (t, _, _) = seed(&app).await;
    app.scope(async || {
        common::insert_rows(
            "m38_vendors",
            (0..200)
                .map(|n| {
                    Values::new()
                        .set("name", format!("v{n:03}"))
                        .set("region", "n".to_owned())
                })
                .collect(),
        )
        .await
    })
    .await
    .expect("vendors");
    let refused = options(&app, &t.admin, "assign", "vendor").await;
    refused.assert_status(500);
}

// --- I9: a board filter's provider keeps string values ----------------------------------------------

#[laravel::test(app = app)]
async fn a_board_filter_provider_with_integer_values_is_refused(app: Application) {
    let (t, _, _) = seed(&app).await;
    app.get(format!("{API}/filters/tier/options"))
        .token(&t.admin)
        .await
        .assert_status(500);
}

// --- U1: `ActionResponse::updated` ------------------------------------------------------------------

#[test]
fn updated_says_how_many_changed() {
    let all = ActionResponse::updated(5, 5);
    assert_eq!(all.message.as_deref(), Some("Updated 5."));
    assert_eq!(all.tone, Tone::Positive);
    assert_eq!(all.data, json!({ "updated": 5, "total": 5 }));
    let some = ActionResponse::updated(3, 5);
    assert_eq!(some.message.as_deref(), Some("Updated 3 of 5."));
    assert_eq!(some.tone, Tone::Warning);
    let none = ActionResponse::updated(0, 5);
    assert_eq!(none.message.as_deref(), Some("Updated 0 of 5."));
    assert_eq!(none.tone, Tone::Neutral);
}
