//! An approval of an action that skips what it can't run checks each target again at approve,
//! under row locks held until its run commits: a writer that changes a target after that check
//! waits for the run, so the body never runs on a target the check would now refuse. On its own
//! committing database, with the writer on a second connection.

use crate::common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use backroom::prelude::*;
use laravel::db::{col, values};
use laravel::model::model;
use laravel::testing::prelude::*;
use serde_json::json;

const API: &str = "/api/admin/v2";

#[model(table = "m38_parcels")]
#[derive(Admin)]
pub struct Parcel {
    pub id: i64,
    pub name: String,
    pub status: String,
    pub owner: String,
}

#[backroom::resource]
impl ModelResource for Parcel {
    fn options(o: &mut Options<Self>) {
        o.slug("held_parcels");
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["worker"], Ops::READ | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![dispatch]
    }
}

static SHIPPED: Mutex<Vec<(i64, String)>> = Mutex::new(Vec::new());

fn not_locked(_: &AdminContext, row: &Row) -> Option<String> {
    (row.get("status") == Some(&json!("locked"))).then(|| "This parcel is locked.".to_owned())
}

/// Ships what it can, once an admin agrees; notes each parcel's status as the body read it.
#[backroom::action(
    mutating,
    roles("admin", "worker"),
    on_refusal = skip_and_report,
    approval(by("admin")),
    can_run(not_locked, Parcel::status)
)]
async fn dispatch(parcels: Targets<Parcel>) -> backroom::Result<ActionResponse> {
    for parcel in parcels.models().await? {
        SHIPPED.lock().unwrap().push((parcel.id, parcel.status));
    }
    Ok(ActionResponse::message("Dispatched."))
}

fn app() -> Application {
    let url = common::scratch().leave();
    common::configure_on(common::panel().discover(module_path!()), &url).create()
}

#[laravel::test(app = app)]
async fn a_target_checked_at_approve_stays_locked_until_the_run_commits(app: Application) {
    crate::skip_on!(
        Sqlite,
        "SQLite has no row locks: its writer waits on the whole database"
    );
    app.command("migrate").await.assert_successful();
    let id: i64 = app
        .scope(async || {
            laravel::db::table("m38_parcels")
                .insert_get_id(values! { name: "held", status: "open", owner: "team" }, "id")
                .await
        })
        .await
        .expect("parcel");
    let worker = common::token(&app, "user:worker", ActorKind::Human, &["worker"]).await;
    let requested = app
        .post(format!("{API}/resources/held_parcels/actions/dispatch"))
        .token(&worker)
        .json(json!({ "target_ids": [id.to_string()] }))
        .await;
    requested.assert_status(202);
    let approval = requested.json()["approval_id"]
        .as_str()
        .expect("an approval")
        .to_owned();

    let waited = Arc::new(AtomicBool::new(false));
    let decided = app
        .scope({
            let waited = Arc::clone(&waited);
            async move || {
                let rt = backroom::panel().await?;
                let admin = rt.context(Actor::human("user:admin").roles(["admin"]), Surface::Api, "held");
                let (checked, wrote) = (Arc::new(tokio::sync::Notify::new()), Arc::new(AtomicBool::new(false)));
                let approve = backroom::testing::after_target_read(
                    {
                        let (checked, wrote, waited) = (Arc::clone(&checked), Arc::clone(&wrote), Arc::clone(&waited));
                        move || async move {
                            checked.notify_one();
                            tokio::time::sleep(Duration::from_millis(500)).await;
                            waited.store(!wrote.load(Ordering::SeqCst), Ordering::SeqCst);
                        }
                    },
                    Box::pin(backroom::approvals::approve(&rt, &admin, &approval, None)),
                );
                // Locks the parcel on another connection once the approval has checked it.
                let writer = async {
                    checked.notified().await;
                    let locked = laravel::db::table("m38_parcels")
                        .filter(col("id").eq(id))
                        .update(values! { status: "locked" })
                        .await;
                    wrote.store(true, Ordering::SeqCst);
                    locked
                };
                let (decided, locked) = tokio::join!(approve, writer);
                locked.map_err(BackroomError::from_laravel)?;
                decided
            }
        })
        .await
        .expect("approved");
    assert_eq!(decided.approval.status.as_str(), "executed", "{decided:?}");
    assert!(waited.load(Ordering::SeqCst), "the writer waited for the run's commit");
    let shipped: Vec<(i64, String)> = SHIPPED.lock().unwrap().clone();
    assert_eq!(shipped, vec![(id, "open".to_owned())], "the body read what was checked");
    let status = app
        .scope(async move || {
            laravel::db::table("m38_parcels")
                .filter(col("id").eq(id))
                .value::<String>("status")
                .await
        })
        .await
        .expect("read")
        .expect("parcel");
    assert_eq!(status, "locked", "the writer ran after the run");
}
