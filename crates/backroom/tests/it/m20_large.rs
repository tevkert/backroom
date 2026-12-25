//! Backroom's own tables on large data. The audit list counts like a list does, up to
//! 100,000 (`null` above, so a large log's count never scans it all), and the audit, runs and
//! approvals lists have the indexes their order reads.

use crate::common;

use backroom::ActorKind;
use laravel::db::Values;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};

const API: &str = "/api/admin/v2";

fn app() -> Application {
    common::configure_with(common::panel()).create()
}

/// `count` audit rows by `actor`, a second apart.
async fn audit_rows(app: &Application, actor: &'static str, from: u64, count: u64) {
    app.scope(async move || -> laravel::Result<()> {
        let now: Timestamp = "2026-12-01T00:00:00Z".parse().expect("time");
        let mut start = from;
        while start < from + count {
            let end = (start + 2_000).min(from + count);
            let rows = (start..end)
                .map(|i| -> laravel::Result<Values> {
                    Ok(Values::new()
                        .set("id", format!("large-{i}"))
                        .set("trace_id", format!("trace-{i}"))
                        .set("surface", "web")
                        .set("actor_id", actor)
                        .set("actor_kind", "human")
                        .set("event", "resource.updated")
                        .set("outcome", "ok")
                        .set("created_at", now.checked_sub(i64::try_from(i)?.seconds())?))
                })
                .collect::<laravel::Result<Vec<_>>>()?;
            laravel::db::table("backroom_audit_logs").insert(rows).await?;
            start = end;
        }
        Ok(())
    })
    .await
    .expect("audit rows");
}

#[laravel::test(app = app)]
async fn the_audit_list_counts_up_to_its_cap(app: Application) {
    audit_rows(&app, "user:many", 0, 100_001).await;
    audit_rows(&app, "user:few", 100_001, 3).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;

    let all = app.get(format!("{API}/audit?per_page=5")).token(&admin).await;
    all.assert_ok();
    assert!(all.json()["total"].is_null(), "above the cap: {}", all.json()["total"]);
    assert_eq!(
        all.json()["data"].as_array().map(Vec::len),
        Some(5),
        "the page still loads"
    );

    let few = app.get(format!("{API}/audit?actor=user:few")).token(&admin).await;
    few.assert_ok();
    assert_eq!(few.json()["total"], 3, "below the cap, an exact total");
}

#[laravel::test(app = app)]
async fn the_own_lists_have_their_order_indexes(app: Application) {
    let _ = &app;
    for (table, index) in [
        ("backroom_audit_logs", "idx_backroom_audit_logs_newest"),
        ("backroom_audit_logs", "idx_backroom_audit_logs_actor_newest"),
        ("backroom_audit_logs", "idx_backroom_audit_logs_resource_newest"),
        ("backroom_runs", "idx_backroom_runs_newest"),
        ("backroom_approvals", "idx_backroom_approvals_newest"),
    ] {
        let names = common::index_names(&app, table).await;
        assert!(names.iter().any(|name| name == index), "{table}: {names:?}");
    }
}
