//! Hooks: the write origin each hook sees, and `after_import`: when it runs, and what its error
//! or its slowness changes.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use backroom::import::{ImportModes, ImportSummary};
use backroom::prelude::*;
use backroom::testing::{ImportPoint, WriteWork};
use backroom::{BackroomResult, WriteOrigin};
use laravel::model::model;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common;
use crate::m39_fixtures::{self, API, admin, checked_on, commit_on, fake_local, id, request_commit, run, run_id, seed};

/// The orders, with every hook noting the write's origin.
#[model(table = "m39_orders")]
#[derive(Admin)]
pub struct HookedOrder {
    pub id: i64,
    pub number: String,
    pub status: String,
    pub quantity: i64,
    pub region: String,
}

/// `(number, hook, origin)` of every hook call.
static SEEN: Mutex<Vec<(String, &'static str, WriteOrigin)>> = Mutex::new(Vec::new());
/// The file names `after_import` was called for, with the origin it saw.
static AFTER: Mutex<Vec<(String, WriteOrigin)>> = Mutex::new(Vec::new());

fn seen(number: &str) -> Vec<(&'static str, WriteOrigin)> {
    SEEN.lock()
        .expect("seen")
        .iter()
        .filter(|(seen, _, _)| seen == number)
        .map(|(_, hook, origin)| (*hook, origin.clone()))
        .collect()
}

fn note(number: Option<String>, hook: &'static str, ctx: &AdminContext) {
    SEEN.lock()
        .expect("seen")
        .push((number.unwrap_or_default(), hook, ctx.write_origin().clone()));
}

fn after_import_calls(name: &str) -> usize {
    AFTER
        .lock()
        .expect("after")
        .iter()
        .filter(|(seen, _)| seen == name)
        .count()
}

async fn after_import(ctx: AdminContext, summary: ImportSummary) -> BackroomResult<()> {
    let name = summary.file.name.clone();
    AFTER
        .lock()
        .expect("after")
        .push((name.clone(), ctx.write_origin().clone()));
    match name.as_str() {
        "fail.csv" => Err(BackroomError::Internal("the digest mailer is down".to_owned())),
        "slow.csv" => {
            tokio::time::sleep(Duration::from_secs(3)).await;
            Ok(())
        }
        _ => Ok(()),
    }
}

#[backroom::resource]
impl ModelResource for HookedOrder {
    fn options(o: &mut Options<Self>) {
        o.slug("hooked_orders");
        o.import(|i| {
            i.modes(ImportModes::CREATE | ImportModes::UPSERT)
                .match_on(HookedOrder::number)
                .roles(["admin"])
                .chunk(10)
                .max_errors(2)
                .after_import(after_import)
                .after_import_timeout(Duration::from_secs(1));
        });
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(HookedOrder::number).filterable(true).rules(rules![unique]);
        f.field(HookedOrder::quantity).rules(rules![min(1)]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }

    fn actions() -> Actions<Self> {
        actions![note_origin]
    }

    async fn validate(ctx: &AdminContext, write: &Write<'_, Self>) -> BackroomResult<()> {
        let number = write.get(HookedOrder::number);
        note(number.clone(), "validate", ctx);
        // Demotes the requester mid-import: the next chunk's fence refuses them.
        if number.as_deref() == Some("Y-01") {
            laravel::db::table("token_users")
                .filter(laravel::db::col("actor_id").eq("user:1"))
                .update(laravel::db::values! { roles: "" })
                .await?;
            laravel::db::table("users")
                .filter(laravel::db::col("id").eq(1_i64))
                .update(laravel::db::values! { role: "" })
                .await?;
        }
        Ok(())
    }

    async fn before_save(ctx: &AdminContext, save: &mut Save<'_, Self>) -> BackroomResult<()> {
        note(save.get(HookedOrder::number), "before_save", ctx);
        Ok(())
    }

    async fn after_create(ctx: &AdminContext, record: &Self) -> BackroomResult<()> {
        note(Some(record.number.clone()), "after_create", ctx);
        Ok(())
    }

    async fn after_update(ctx: &AdminContext, _before: &Self, after: &Self) -> BackroomResult<()> {
        note(Some(after.number.clone()), "after_update", ctx);
        Ok(())
    }
}

/// Notes the origin its body sees.
#[backroom::action(mutating, roles("admin"))]
async fn note_origin(ctx: &AdminContext, order: One<HookedOrder>) -> backroom::Result<ActionResponse> {
    let order = order.model().await?;
    note(Some(order.number.clone()), "action", ctx);
    Ok(ActionResponse::message("Noted."))
}

fn app() -> Application {
    common::configure_with(m39_fixtures::panel().discover(module_path!())).create()
}

const SLUG: &str = "hooked_orders";

async fn import(app: &Application, token: &str, name: &str, file: &[u8]) -> Value {
    let check = checked_on(app, token, SLUG, name, file, json!({ "mode": "upsert" })).await;
    assert_eq!(check["status"], "succeeded", "{check}");
    commit_on(app, token, SLUG, id(&check)).await
}

#[laravel::test(app = app)]
async fn each_hook_sees_where_its_write_came_from(app: Application) {
    let _disk = fake_local(&app).await;
    let ids = seed(&app, &[("X-1", "open", 1, "n")]).await;
    let admin = admin(&app).await;
    let committed = import(
        &app,
        &admin,
        "origins.csv",
        b"number,status,quantity,region\nX-1,paid,1,n\nX-2,open,1,n\n",
    )
    .await;
    let run_id = id(&committed).to_owned();
    let import = |record| WriteOrigin::Import {
        run_id: run_id.clone(),
        record,
    };
    // The check's dry runs stop after `before_save`, inside its action body.
    let check = WriteOrigin::Action {
        name: "@import_check".to_owned(),
    };
    assert_eq!(
        seen("X-1"),
        vec![
            ("before_save", check.clone()),
            ("before_save", import(1)),
            ("validate", import(1)),
            ("after_update", import(1))
        ]
    );
    assert_eq!(
        seen("X-2"),
        vec![
            ("before_save", check),
            ("before_save", import(2)),
            ("validate", import(2)),
            ("after_create", import(2))
        ]
    );
    let created = app
        .post(format!("{API}/resources/{SLUG}"))
        .token(&admin)
        .json(json!({ "number": "X-3", "status": "open", "quantity": 1, "region": "n" }))
        .await;
    assert_eq!(created.status(), 201, "{}", created.json());
    assert!(
        seen("X-3").iter().all(|(_, origin)| *origin == WriteOrigin::Direct),
        "{:?}",
        seen("X-3")
    );
    let acted = app
        .post(format!("{API}/resources/{SLUG}/actions/note_origin"))
        .token(&admin)
        .json(json!({ "target_ids": [ids[0].to_string()] }))
        .await;
    assert!(acted.status().is_success(), "{}", acted.json());
    let action: Vec<WriteOrigin> = seen("X-1")
        .into_iter()
        .filter(|(hook, _)| *hook == "action")
        .map(|(_, origin)| origin)
        .collect();
    assert!(
        matches!(action.as_slice(), [WriteOrigin::Action { name }] if name == "note_origin"),
        "{action:?}"
    );
    assert_eq!(after_import_calls("origins.csv"), 1);
    let after = AFTER.lock().expect("after").clone();
    assert!(
        after.iter().any(|(name, origin)| name == "origins.csv"
            && *origin
                == WriteOrigin::Action {
                    name: "@import".to_owned()
                }),
        "{after:?}"
    );
    assert_eq!(committed["result"]["data"]["after_import"], "ok", "{committed}");
}

#[laravel::test(app = app)]
async fn after_import_runs_after_a_stop_on_a_limit(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    // Rows 1–3 fail the commit (their numbers are taken after the check); the cap is two.
    let file = b"number,status,quantity,region\nS-1,open,1,n\nS-2,open,1,n\nS-3,open,1,n\nS-4,open,1,n\n";
    let check = checked_on(&app, &admin, SLUG, "capped.csv", file, json!({ "mode": "create" })).await;
    seed(
        &app,
        &[
            ("S-1", "open", 1, "n"),
            ("S-2", "open", 1, "n"),
            ("S-3", "open", 1, "n"),
        ],
    )
    .await;
    let committed = commit_on(&app, &admin, SLUG, id(&check)).await;
    assert_eq!(committed["status"], "failed", "{committed}");
    assert_eq!(committed["result"]["data"]["stopped"], "max_errors", "{committed}");
    assert_eq!(committed["result"]["data"]["after_import"], "ok", "{committed}");
    assert_eq!(after_import_calls("capped.csv"), 1);
}

#[laravel::test(app = app)]
async fn after_import_is_skipped_when_the_outcome_is_unknown(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    let file = b"number,status,quantity,region\nU-1,open,1,n\n";
    let check = checked_on(&app, &admin, SLUG, "unknown.csv", file, json!({ "mode": "create" })).await;
    let fail: WriteWork = Arc::new(|| Box::pin(async { Err(BackroomError::Internal("the commit failed".to_owned())) }));
    let reply = backroom::testing::at_import_points(
        vec![(ImportPoint::Committing, fail)],
        request_commit(&app, &admin, SLUG, id(&check)),
    )
    .await;
    let committed = run(&app, &admin, &run_id(&reply)).await;
    assert_eq!(committed["error"]["code"], "outcome_unknown", "{committed}");
    assert_eq!(committed["result"]["data"]["after_import"], "not_run", "{committed}");
    assert_eq!(after_import_calls("unknown.csv"), 0);
}

#[laravel::test(app = app)]
async fn after_import_is_skipped_when_the_requester_lost_the_right(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    let mut file = String::from("number,status,quantity,region\n");
    for n in 1..=12 {
        file.push_str(&format!("Y-{n:02},open,1,n\n"));
    }
    let check = checked_on(
        &app,
        &admin,
        SLUG,
        "revoked.csv",
        file.as_bytes(),
        json!({ "mode": "create" }),
    )
    .await;
    let reply = request_commit(&app, &admin, SLUG, id(&check)).await;
    assert_eq!(reply.status(), 202, "{}", reply.json());
    let id = run_id(&reply);
    // Restored, to read the run back.
    common::register_token_user_in(&app, "user:1", &["admin"]).await;
    let committed = run(&app, &admin, &id).await;
    assert_eq!(committed["status"], "cancelled", "{committed}");
    assert_eq!(committed["result"]["data"]["stopped"], "unauthorized", "{committed}");
    assert_eq!(
        committed["result"]["data"]["created"], 10,
        "the first chunk committed: {committed}"
    );
    assert_eq!(committed["result"]["data"]["after_import"], "not_run", "{committed}");
    assert_eq!(after_import_calls("revoked.csv"), 0);
}

#[laravel::test(app = app)]
async fn an_after_import_error_or_timeout_leaves_the_run_status(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    let failed = import(
        &app,
        &admin,
        "fail.csv",
        b"number,status,quantity,region\nF-1,open,1,n\n",
    )
    .await;
    assert_eq!(failed["status"], "succeeded", "{failed}");
    assert_eq!(failed["result"]["data"]["after_import"], "failed", "{failed}");
    let slow = import(
        &app,
        &admin,
        "slow.csv",
        b"number,status,quantity,region\nF-2,open,1,n\n",
    )
    .await;
    assert_eq!(slow["status"], "succeeded", "{slow}");
    assert_eq!(slow["result"]["data"]["after_import"], "timed_out", "{slow}");
}
