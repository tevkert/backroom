//! Relative form clauses resolve on the panel's calendar.
use crate::common;
use backroom::prelude::*;
use backroom::runs::{self, RunStatus};
use backroom::{Keys, Token};
use laravel::db::Values;
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::{
    SignedDuration, Timestamp,
    civil::{Date, DateTime},
};
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";
const ROOT: &str = "/api/admin/v2/resources/parcels";
const HEADER: &str = "Backroom-Form-Today";
const TODAY: &str = "2026-03-08";

#[model(table = "m42_orders")]
#[derive(Admin)]
pub struct Parcel {
    pub id: i64,
    pub title: String,
    pub placed_on: Option<Date>,
    pub placed_local: Option<DateTime>,
    pub placed_at: Option<Timestamp>,
    pub note: Option<String>,
    pub risk: Option<i64>,
    pub cap: Option<i64>,
    pub weight: Option<f64>,
    pub budget: Option<laravel::numeric::Decimal>,
    pub customer_id: Option<i64>,
}

#[backroom::resource]
impl ModelResource for Parcel {
    fn fields(f: &mut Fields<Self>) {
        f.field(Parcel::note).visible_when(Clause::eq_today(Parcel::placed_on));
        f.field(Parcel::risk).readonly_when(Clause::lt_today(Parcel::placed_on));
        f.field(Parcel::weight)
            .visible_when(Clause::lte_today(Parcel::placed_local));
        f.field(Parcel::cap).visible_when(Clause::eq_today(Parcel::placed_at));
        f.field(Parcel::budget)
            .visible_when(Clause::gt_today(Parcel::placed_at));
        f.field(Parcel::customer_id)
            .visible_when(Clause::gte_today(Parcel::placed_at) | Clause::before_days(Parcel::placed_on, 1));
    }
    fn policy() -> Policy<Self> {
        Policy::admins().allow(["worker"], Ops::READ | Ops::ACTIONS)
    }
    async fn after_update(ctx: &AdminContext, _: &Self, saved: &Self) -> backroom::Result<()> {
        if saved.title == "Outer" {
            let rt = backroom::panel().await?;
            let preview = backroom::ActionRequest::targets([saved.id.to_string()]).input(json!({"day":TODAY}));
            Box::pin(backroom::approvals::dry_run(&rt, ctx, "parcels", "check_day", preview)).await?;
        }
        Ok(())
    }
    fn actions() -> Actions<Self> {
        actions![check_day, send_later, ask_first, rename]
    }
}

fn date(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"type":"string","format":"date"})
}

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct Input {
    #[schemars(schema_with = "date")]
    pub day: String,
    pub detail: Option<String>,
}

#[backroom::action(read_only,roles("admin"), visible_when(detail, When::input("day").eq_today()))]
async fn check_day(_parcels: Targets<Parcel>, _input: Input) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Done"))
}

#[backroom::action(destructive,queued,roles("worker"), visible_when(detail, When::input("day").eq_today()))]
async fn send_later(_parcels: Targets<Parcel>, _input: Input) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Queued"))
}

#[backroom::action(mutating,approval(by("admin")),roles("worker"), visible_when(detail, When::input("day").eq_today()))]
async fn ask_first(_parcels: Targets<Parcel>, _input: Input) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Approved"))
}

#[backroom::action(mutating, roles("admin"))]
async fn rename(ctx: &AdminContext, _parcel: One<Parcel>) -> backroom::Result<ActionResponse> {
    let rt = backroom::panel().await?;
    let data = backroom::Row::from_iter([("title".into(), json!("Renamed"))]);
    backroom::security::enforce::update(&rt, ctx, "parcels", "1", data, None).await?;
    Ok(ActionResponse::message("Done"))
}

fn app() -> Application {
    let app = common::configure_with(
        common::panel()
            .timezone(jiff::tz::TimeZone::get("America/New_York").unwrap())
            .discover(module_path!())
            .page(Page::new("desk", "Desk").record::<Parcel>(1).section_id("one")),
    )
    .create();
    app.travel_to("2026-03-09T03:59:40Z".parse::<Timestamp>().unwrap());
    app
}
async fn setup(app: &Application) -> String {
    app.scope(async || {
        common::insert_rows(
            "m42_orders",
            vec![
                Values::new()
                    .set("id", 1_i64)
                    .set("title", "Box".to_owned())
                    .set("placed_on", TODAY.parse::<Date>().unwrap()),
            ],
        )
        .await
    })
    .await
    .unwrap();
    common::token(app, "user:admin", ActorKind::Human, &["admin"]).await
}

fn state<'a>(body: &'a Value, name: &str) -> &'a Value {
    body["conditions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["field"] == name)
        .unwrap()
}

#[laravel::test(app=app)]
async fn literal_days(app: Application) {
    let token = setup(&app).await;
    for (time, inside, after) in [
        ("2026-03-08T04:59:59.999999999Z", false, false),
        ("2026-03-08T05:00:00Z", true, false),
        ("2026-03-09T03:59:59.999999999Z", true, false),
        ("2026-03-09T04:00:00Z", false, true),
    ] {
        let r = backroom::testing::step_after_each_today(SignedDuration::from_mins(1), async {
            app.post(format!("{ROOT}/evaluate"))
                .token(&token)
                .json(json!({"data":{"placed_on":TODAY,"placed_local":"2026-03-08T23:59:59","placed_at":time}}))
                .await
        })
        .await;
        assert_eq!(r.status(), 200, "{}", r.text());
        let reply = r.json();
        assert_eq!(reply["today"], TODAY);
        assert_eq!(state(&reply, "cap")["visible"], inside, "{reply}");
        assert_eq!(state(&reply, "budget")["visible"], after);
        assert_eq!(state(&reply, "weight")["visible"], true);
        assert_eq!(state(&reply, "note")["visible"], true);
        assert_eq!(state(&reply, "risk")["readonly"], false);
        assert_eq!(state(&reply, "customer_id")["visible"], inside || after);
    }
    app.travel_to("2026-11-01T18:00:00Z".parse::<Timestamp>().unwrap());
    let token = common::token(&app, "user:fall", ActorKind::Human, &["admin"]).await;
    let r = app
        .post(format!("{ROOT}/evaluate"))
        .token(&token)
        .json(json!({"data":{"placed_at":"2026-11-02T04:59:59Z"}}))
        .await;
    assert_eq!(r.status(), 200, "{}", r.text());
    assert_eq!(state(&r.json(), "cap")["visible"], true);
}

#[laravel::test(app=app)]
async fn projected_schema(app: Application) {
    let token = setup(&app).await;
    let schema = || async { app.get(format!("{API}/schema")).token(&token).await };
    let (a, b) = backroom::testing::step_after_each_today(SignedDuration::from_mins(1), async {
        (schema().await, schema().await)
    })
    .await;
    assert_eq!(a.json()["today"], TODAY);
    assert_eq!(b.json()["today"], "2026-03-09");
    assert_ne!(a.header("etag"), b.header("etag"));
    assert!(!a.text().contains("\"today\":0"));
    assert!(a.text().contains("2026-03-09T04:00:00Z"));
}

#[laravel::test(app=app)]
async fn rollover(app: Application) {
    let token = setup(&app).await;
    let yesterday = "2026-03-07";
    for (day, anchor, status) in [
        (TODAY, yesterday, 409),
        (yesterday, yesterday, 409),
        ("2026-03-01", "1990-01-01", 409),
        ("1980-01-01", "1990-01-01", 201),
        (TODAY, "2026-02-29", 422),
        (TODAY, "2026-3-8", 422),
        (TODAY, "9999-12-31", 422),
        (TODAY, "-9999-01-01", 422),
        (TODAY, "9999-12-30", 422),
    ] {
        let r = app
            .post(ROOT)
            .token(&token)
            .header(HEADER, anchor)
            .json(json!({"title":"Date","placed_on":day}))
            .await;
        assert_eq!(r.status(), status, "{day}/{anchor}: {}", r.text());
        if status == 409 {
            let error = &r.json()["error"];
            assert_eq!(error["code"], "form_day_changed");
            assert_eq!(error["today"], TODAY);
            assert_eq!(state(error, "note")["visible"], day == TODAY);
        }
    }
    let path = format!("{API}/pages/desk/sections/one");
    let version = app.get(&path).token(&token).await.json()["version"]
        .as_str()
        .unwrap()
        .to_owned();
    let ordinary = app.get(format!("{ROOT}/records/1")).token(&token).await.json()["version"]
        .as_str()
        .unwrap()
        .to_owned();
    for (path, version) in [
        (path, &version),
        (format!("{ROOT}/records/1"), &ordinary),
        (format!("{ROOT}/records/1/dry-run"), &ordinary),
    ] {
        let r = app
            .patch(path)
            .token(&token)
            .header("If-Match", format!("\"{version}\""))
            .header(HEADER, yesterday)
            .json(json!({"title":"Changed"}))
            .await;
        assert_eq!(r.status(), 409, "{}", r.text());
        assert_eq!(r.json()["error"]["code"], "form_day_changed", "{}", r.text());
    }
    let r = app
        .patch(format!("{ROOT}/records/1"))
        .token(&token)
        .header(HEADER, TODAY)
        .json(json!({"note":"Valid"}))
        .await;
    assert_eq!(r.status(), 200, "{}", r.text());
}

#[laravel::test(app=app)]
async fn action_parity(app: Application) {
    let token = setup(&app).await;
    for suffix in ["", "/dry-run"] {
        let path = format!("{ROOT}/actions/check_day{suffix}");
        let day = "2024-06-19T15:22:45-04[America/New_York]";
        for input in [
            json!({"day":day,"detail":"yes"}),
            json!({"day":day,"detail":null}),
            json!({"day":day}),
        ] {
            let r = app
                .post(&path)
                .token(&token)
                .json(json!({"target_ids":["1"],"input":input}))
                .await;
            if input.get("detail").is_some() {
                assert_eq!(r.status(), 422, "{}", r.text());
                assert!(r.json()["error"]["fields"].get("detail").is_some(), "{}", r.text());
                assert!(r.json()["error"]["fields"].get("day").is_none());
            } else {
                assert_eq!(r.status(), 200, "{}", r.text());
            }
        }
        let r = app
            .post(&path)
            .token(&token)
            .header(HEADER, "2026-03-07")
            .json(json!({"target_ids":["1"],"input":{"day":TODAY}}))
            .await;
        assert_eq!(r.status(), 409, "{}", r.text());
        assert_eq!(state(&r.json()["error"], "detail")["visible"], true);
    }
}

#[laravel::test(app=app)]
async fn deferred_day(app: Application) {
    setup(&app).await;
    let admin = common::user(&app, "admin@example.com", "admin").await;
    app.scope(async move || {
        let panel = backroom::panel().await?;
        let bot = panel.mint(Token::agent("sender").role("worker")).await?.acting;
        let queue = laravel::queue::fake();
        let input = || Input {
            day: TODAY.into(),
            detail: Some("Details".into()),
        };
        let run = bot.run(send_later, Keys::<Parcel>(vec![1]), input()).await?.queued()?;
        let approval = bot.run(ask_first, Keys::<Parcel>(vec![1]), input()).await?.pending()?;
        drop(queue);
        backroom::testing::travel_to("2026-03-09T04:00:15Z".parse::<Timestamp>().unwrap(), async {
            runs::execute(&run.run_id).await?;
            let row = runs::find(&run.run_id).await?.unwrap();
            assert_eq!(row.status, RunStatus::Denied, "{:?}", row.error_json);
            assert!(row.error_json.unwrap().contains("An input is no longer valid."));
            let person = panel.user(admin.id).await?;
            let result = person.approve(approval.approval_id.as_str(), None).await;
            assert!(matches!(result, Err(BackroomError::Forbidden(_))), "{result:?}");
            let record = backroom::approvals::find(&approval.approval_id).await?.unwrap();
            assert_eq!(record.decision_reason.as_deref(), Some("An input is no longer valid."));
            Ok::<_, BackroomError>(())
        })
        .await
    })
    .await
    .unwrap();
}

#[laravel::test(app=app)]
async fn confirmation_rechecks_visibility_before_queueing(app: Application) {
    setup(&app).await;
    let owner = common::user(&app, "worker@example.com", "worker").await;
    let token = app
        .scope(async || {
            let minted = backroom::panel()
                .await?
                .mint(
                    Token::delegated(owner.id, "helper")
                        .role("worker")
                        .mode(backroom::AccessMode::Standard),
                )
                .await?;
            Ok::<_, BackroomError>(minted.secret.expose().to_owned())
        })
        .await
        .unwrap();
    let pending = app
        .post(format!("{ROOT}/actions/send_later"))
        .token(&token)
        .json(json!({"target_ids":["1"],"input":{"day":TODAY,"detail":"yes"}}))
        .await;
    assert_eq!(pending.status(), 202, "{}", pending.text());
    let id = pending.json()["approval_id"].as_str().unwrap().to_owned();
    app.travel_to("2026-03-09T04:00:15Z".parse::<Timestamp>().unwrap());
    let result = app
        .post(format!("/admin/api/v2/approvals/{id}/approve"))
        .acting_as(&owner)
        .json(json!({}))
        .await;
    assert_eq!(result.status(), 403, "{}", result.text());
    let record = app
        .scope(async || backroom::approvals::find(&id).await)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(record.decision_reason.as_deref(), Some("An input is no longer valid."));
}

#[laravel::test(app=app)]
async fn reviewed_day_is_local_to_the_outer_action(app: Application) {
    let token = setup(&app).await;
    let r = app
        .post(format!("{ROOT}/actions/rename"))
        .token(&token)
        .header(HEADER, "2026-03-07")
        .json(json!({"target_ids":["1"],"input":{}}))
        .await;
    assert_eq!(r.status(), 200, "{}", r.text());
    assert_eq!(
        app.get(format!("{ROOT}/records/1")).token(&token).await.json()["data"]["title"],
        "Renamed"
    );
}

#[laravel::test(app=app)]
async fn reviewed_day_is_local_to_the_outer_write(app: Application) {
    let token = setup(&app).await;
    // The outer parcel's gates agree on both days. The hook's action preview would differ.
    let path = format!("{ROOT}/records/1");
    app.patch(&path)
        .token(&token)
        .json(json!({"placed_on":"2026-03-01"}))
        .await
        .assert_ok();
    let r = app
        .patch(&path)
        .token(&token)
        .header(HEADER, "2026-03-07")
        .json(json!({"title":"Outer"}))
        .await;
    assert_eq!(r.status(), 200, "{}", r.text());
    assert_eq!(r.json()["data"]["title"], "Outer");
}

/// A part of the schema stands on one day, though midnight passes while it is put together: a day
/// read again would give one of its conditions tomorrow's date.
#[laravel::test(app = app)]
async fn a_part_of_the_schema_is_of_one_day(app: Application) {
    let admin = setup(&app).await;
    // The index names no condition, so the whole schema, which it is read from, stands for it.
    for path in ["/schema/resources/parcels", "/schema/pages/desk", "/schema"] {
        let read = async || {
            let response = app.get(format!("{API}{path}")).token(&admin).await;
            response.assert_ok();
            response.json()
        };
        let still = read().await;
        let moving = backroom::testing::step_after_each_today(SignedDuration::from_mins(1), read()).await;
        assert_eq!(moving, still, "{path}");
        assert!(still.to_string().contains(TODAY), "{path}: {still}");
    }
}
