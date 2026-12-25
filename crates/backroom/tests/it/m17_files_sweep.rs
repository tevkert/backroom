//! The sweeper. Expired and let-go rows are deleted and purged, an
//! abandoned write becomes a tombstone that is purged only after its horizon, a stale claim can't
//! purge, a storage error leaves the row for the next pass, the selections are filtered in SQL so
//! stale rows can't starve live work, and `upload_bytes` windows are pruned. Also the claimed-row
//! case of the publication bound and `backroom:files:status`.

use std::sync::Arc;

use backroom::ActorKind;
use backroom::testing::{FilePoint, RaceWork, at_file_point};
use laravel::testing::prelude::*;
use laravel::time::{SignedDuration, Timestamp};

use crate::common;
use crate::m17_files_fixtures::{self as fx, Seed, upload_form};

fn work(
    f: impl Fn() -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> + Send + Sync + 'static,
) -> RaceWork {
    Arc::new(f)
}

fn at(now: Timestamp, minutes: i64) -> Timestamp {
    now.checked_add(SignedDuration::from_mins(minutes)).expect("in range")
}

async fn sweep(app: &Application, now: Timestamp, limit: u64) -> backroom::files::Swept {
    app.scope(async move || {
        let runtime = laravel::resolve::<backroom::PanelRegistry>()
            .await
            .map(|registry| registry.default_panel().clone())
            .expect("runtime");
        backroom::files::sweep(&runtime, now, limit).await
    })
    .await
    .expect("swept")
}

async fn put(disk: &laravel::storage::FakeDisk, app: &Application, key: &str) {
    let (disk, key) = (disk.clone(), key.to_owned());
    app.scope(async move || disk.put(&key, b"bytes".to_vec()).await)
        .await
        .expect("written");
}

async fn exists(disk: &laravel::storage::FakeDisk, app: &Application, key: &str) -> bool {
    let (disk, key) = (disk.clone(), key.to_owned());
    app.scope(async move || disk.exists(&key).await).await.expect("checked")
}

async fn count(app: &Application, sql: &str) -> i64 {
    common::count_sql(app, sql.to_owned()).await
}

async fn purge_after(app: &Application, id: &str) -> Timestamp {
    let id = id.to_owned();
    app.scope(async move || {
        laravel::db::table("backroom_uploads")
            .filter(laravel::db::col("id").eq(id))
            .value::<Option<Timestamp>>("purge_after")
            .await
    })
    .await
    .expect("read")
    .flatten()
    .expect("a purge_after")
}

#[laravel::test(app = fx::app)]
async fn expired_and_let_go_rows_are_deleted_and_purged(app: Application) {
    let disk = fx::fake_local(&app).await;
    let destination = fx::local_destination(&app).await;
    let now = Timestamp::now();
    let rows = [
        ("expired", "ready", -60),
        ("let-go", "discarding", -1),
        ("fresh", "ready", 60),
        ("attached", "attached", -60),
    ];
    for (id, status, minutes) in rows {
        let seed = Seed::new(id, status, &destination, at(now, minutes));
        put(&disk, &app, &seed.key).await;
        fx::seed(&app, seed).await;
    }

    let swept = sweep(&app, now, 500).await;
    assert_eq!((swept.claimed, swept.deleted, swept.purged, swept.failed), (2, 2, 2, 0));
    for gone in ["expired", "let-go"] {
        assert_eq!(fx::column(&app, gone, "status").await, None, "{gone} is purged");
        assert!(!exists(&disk, &app, &format!("backroom/products/{gone}.png")).await);
    }
    for kept in ["fresh", "attached"] {
        assert!(fx::column(&app, kept, "status").await.is_some(), "{kept} stays");
        assert!(exists(&disk, &app, &format!("backroom/products/{kept}.png")).await);
    }
    assert_eq!(
        sweep(&app, now, 500).await,
        backroom::files::Swept::default(),
        "a second pass is idle"
    );
}

#[laravel::test(app = fx::app)]
async fn an_abandoned_write_is_a_tombstone_until_its_horizon(app: Application) {
    let disk = fx::fake_local(&app).await;
    let destination = fx::local_destination(&app).await;
    // SQL timestamps truncate to microseconds; Linux clocks carry nanoseconds, so pin `now` to whole seconds.
    let now = Timestamp::from_second(Timestamp::now().as_second()).expect("in range");
    let seed = Seed::new("abandoned", "writing", &destination, at(now, -1));
    let key = seed.key.clone();
    put(&disk, &app, &key).await;
    fx::seed(&app, seed).await;

    // The first pass turns it into a tombstone, deletes the object and keeps the row.
    let swept = sweep(&app, now, 500).await;
    assert_eq!((swept.claimed, swept.deleted, swept.purged), (1, 1, 0));
    assert!(!exists(&disk, &app, &key).await);
    assert_eq!(
        fx::column(&app, "abandoned", "status").await.as_deref(),
        Some("sweeping")
    );
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_uploads WHERE tombstone = TRUE AND claim = 1"
        )
        .await,
        1
    );
    let horizon = purge_after(&app, "abandoned").await;
    assert_eq!(horizon, at(now, 24 * 60), "the default horizon is a day");

    // Within 10 minutes of the claim, the tombstone isn't selected.
    assert_eq!(sweep(&app, at(now, 5), 500).await.claimed, 0);

    // A late write reappears: the next pass deletes it again and still keeps the row.
    put(&disk, &app, &key).await;
    let swept = sweep(&app, at(now, 11), 500).await;
    assert_eq!((swept.claimed, swept.deleted, swept.purged), (1, 1, 0));
    assert!(!exists(&disk, &app, &key).await);
    assert_eq!(
        purge_after(&app, "abandoned").await,
        horizon,
        "the horizon doesn't move"
    );

    // After the horizon, a pass that finds no object purges it.
    let swept = sweep(&app, at(horizon, 11), 500).await;
    assert_eq!((swept.claimed, swept.deleted, swept.purged), (1, 1, 1));
    assert_eq!(fx::column(&app, "abandoned", "status").await, None);
}

#[laravel::test(app = fx::app)]
async fn a_stale_claim_can_not_purge(app: Application) {
    let disk = fx::fake_local(&app).await;
    let destination = fx::local_destination(&app).await;
    let now = Timestamp::now();
    let seed = Seed::new("raced", "ready", &destination, at(now, -60));
    put(&disk, &app, &seed.key).await;
    fx::seed(&app, seed).await;

    // A newer pass claims the row while this one is between its claim and its purge.
    let app2 = app.clone();
    let newer = work(move || {
        let app = app2.clone();
        Box::pin(async move {
            fx::execute(&app, "UPDATE backroom_uploads SET claim = claim + 1".to_owned()).await;
        })
    });
    let swept = at_file_point(FilePoint::AfterClaim, newer, sweep(&app, now, 500)).await;
    assert_eq!((swept.claimed, swept.purged), (1, 0), "the stale claim purges nothing");
    assert_eq!(fx::column(&app, "raced", "status").await.as_deref(), Some("sweeping"));
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_uploads WHERE id = 'raced' AND claim = 2"
        )
        .await,
        1
    );
}

#[laravel::test(app = fx::app)]
async fn a_storage_error_leaves_the_row_for_the_next_pass(app: Application) {
    let disk = fx::fake_local(&app).await;
    let destination = fx::local_destination(&app).await;
    let now = Timestamp::now();
    let seed = Seed::new("stuck", "ready", &destination, at(now, -60));
    let key = seed.key.clone();
    // A directory where the object should be: deleting it fails.
    let (dir, path) = (disk.clone(), format!("{key}/inner"));
    app.scope(async move || dir.put(&path, b"x".to_vec()).await)
        .await
        .expect("written");
    fx::seed(&app, seed).await;

    let swept = sweep(&app, now, 500).await;
    assert_eq!((swept.claimed, swept.deleted, swept.purged, swept.failed), (1, 0, 0, 1));
    assert_eq!(fx::column(&app, "stuck", "status").await.as_deref(), Some("sweeping"));

    // Not before the claim times out; then again, and it succeeds once the object can go.
    assert_eq!(sweep(&app, at(now, 5), 500).await.claimed, 0);
    let (dir, path) = (disk.clone(), key.clone());
    app.scope(async move || dir.delete_directory(&path).await)
        .await
        .expect("removed");
    let swept = sweep(&app, at(now, 11), 500).await;
    assert_eq!((swept.claimed, swept.deleted, swept.purged), (1, 1, 1));
}

#[laravel::test(app = fx::app)]
async fn stale_rows_and_tombstones_can_not_starve_live_work(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let destination = fx::local_destination(&app).await;
    let now = Timestamp::now();
    let old = at(now, -24 * 60);
    for n in 0..600 {
        // Rows on a destination that isn't active: never selected.
        let seed = Seed::new(
            &format!("stale-{n:03}"),
            "ready",
            "0123456789abcdef0123456789abcdef",
            old,
        );
        fx::seed(&app, seed).await;
    }
    for n in 0..5 {
        // Rows under a renamed prefix: never selected either.
        let mut seed = Seed::new(&format!("renamed-{n}"), "ready", &destination, old);
        seed.parent = "backroom/old".to_owned();
        seed.key = format!("backroom/old/renamed-{n}.png");
        fx::seed(&app, seed).await;
    }
    for n in 0..600 {
        // Tombstones whose horizon hasn't passed: claimed in their own selection.
        let mut seed = Seed::new(&format!("tomb-{n:03}"), "sweeping", &destination, old);
        seed.tombstone = true;
        seed.claim = 1;
        seed.claimed_at = Some(old);
        seed.purge_after = Some(at(now, 60));
        fx::seed(&app, seed).await;
    }
    // The newest due row: the last in deadline order.
    fx::seed(&app, Seed::new("live", "ready", &destination, at(now, -1))).await;

    let swept = sweep(&app, now, 500).await;
    assert_eq!(fx::column(&app, "live", "status").await, None, "the live row is purged");
    assert_eq!((swept.claimed, swept.purged), (501, 1));
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_uploads WHERE id LIKE 'stale-%' AND status = 'ready' AND claim = 0"
        )
        .await,
        600
    );
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_uploads WHERE id LIKE 'renamed-%' AND status = 'ready' AND claim = 0"
        )
        .await,
        5
    );
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_uploads WHERE id LIKE 'tomb-%' AND claim = 2"
        )
        .await,
        500
    );

    // The filter is in the SQL, with its own limit per selection.
    let statements = app
        .scope(async move || {
            let runtime = laravel::resolve::<backroom::PanelRegistry>()
                .await
                .map(|registry| registry.default_panel().clone())
                .expect("runtime");
            backroom::files::selection_sql(&runtime, now, 500)
        })
        .await
        .expect("compiled");
    assert_eq!(statements.len(), 2);
    // Identifiers as the database under test quotes them.
    let q = |name: &str| match common::driver() {
        laravel::db::Driver::Postgres => format!("\"{name}\""),
        _ => format!("`{name}`"),
    };
    for statement in &statements {
        for needle in [q("disk"), q("destination"), q("parent"), "limit 500".to_owned()] {
            assert!(statement.to_lowercase().contains(&needle), "{needle} in {statement}");
        }
        assert!(statement.contains(&destination), "{statement}");
        assert!(statement.contains("backroom/products"), "{statement}");
    }
    assert!(
        statements[0].contains(&format!("order by {} asc", q("deadline"))),
        "{}",
        statements[0]
    );
    assert!(
        statements[1].contains(&format!("order by {} asc", q("claimed_at"))),
        "{}",
        statements[1]
    );
}

async fn seed_window(app: &Application, actor: &str, window: i64) {
    let actor = actor.to_owned();
    app.scope(async move || {
        laravel::db::table("backroom_quotas")
            .insert(laravel::db::values! {
                actor_kind: "agent",
                actor_id: actor,
                name: "upload_bytes",
                window_start: window,
                count: 10_i64,
            })
            .await
    })
    .await
    .expect("seeded");
}

#[laravel::test(app = fx::app)]
async fn old_upload_windows_are_pruned_by_the_sweeper_and_by_prune(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let now = Timestamp::now();
    let hour = now.as_second() - now.as_second() % 3600;
    seed_window(&app, "agent:old", hour - 7200).await;
    seed_window(&app, "agent:last", hour - 3600).await;
    seed_window(&app, "agent:now", hour).await;
    let swept = sweep(&app, now, 500).await;
    assert_eq!(swept.windows, 2, "windows that started an hour ago or more");
    assert_eq!(
        count(&app, "SELECT COUNT(*) FROM backroom_quotas WHERE name = 'upload_bytes'").await,
        1
    );

    seed_window(&app, "agent:old", hour - 7200).await;
    app.command("backroom:prune --days 30").await.assert_successful();
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_quotas WHERE name = 'upload_bytes' AND actor_id = 'agent:old'"
        )
        .await,
        0
    );
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_quotas WHERE name = 'upload_bytes' AND actor_id = 'agent:now'"
        )
        .await,
        1
    );
}

#[laravel::test(app = fx::app)]
async fn files_status_reports_stale_rows_tombstones_and_due_rows(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let destination = fx::local_destination(&app).await;
    let now = Timestamp::now();
    for (id, status) in [("s1", "attached"), ("s2", "attached"), ("s3", "ready")] {
        let seed = Seed::new(id, status, "fedcba9876543210fedcba9876543210", at(now, 60));
        fx::seed(&app, seed).await;
    }
    let mut renamed = Seed::new("renamed", "attached", &destination, at(now, 60));
    renamed.parent = "backroom/old".to_owned();
    renamed.key = "backroom/old/renamed.png".to_owned();
    fx::seed(&app, renamed).await;
    let mut tomb = Seed::new("tomb", "sweeping", &destination, at(now, -60));
    tomb.tombstone = true;
    tomb.claimed_at = Some(now);
    tomb.purge_after = Some(at(now, 60));
    fx::seed(&app, tomb).await;
    fx::seed(&app, Seed::new("due", "ready", &destination, at(now, -60))).await;

    app.command("backroom:files:status")
        .await
        .assert_successful()
        .assert_output_contains("Tombstones: 1")
        .assert_output_contains("Due for the sweeper: 1")
        .assert_output_contains(
            "disk `local` was bound to fingerprint fedcba9876543210fedcba9876543210; 2 attached, 1 ready",
        )
        .assert_output_contains("file field `products.image` has 1 live files under the old prefix `backroom/old/`");

    // The sweeper leaves both alone; `backroom:files:sweep` runs one pass.
    app.command("backroom:files:sweep").await.assert_successful();
    assert_eq!(fx::column(&app, "due", "status").await, None);
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_uploads WHERE id IN ('s1', 's2', 's3', 'renamed')"
        )
        .await,
        4
    );
}

#[laravel::test(app = fx::app)]
async fn a_write_the_sweeper_claimed_answers_503_and_deletes_its_object(app: Application) {
    let disk = fx::fake_local(&app).await;
    let token = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let app2 = app.clone();
    let expire_and_sweep = work(move || {
        let app = app2.clone();
        Box::pin(async move {
            fx::execute(
                &app,
                "UPDATE backroom_uploads SET deadline = '2000-01-01 00:00:00'".to_owned(),
            )
            .await;
            let swept = sweep(&app, Timestamp::now(), 500).await;
            assert_eq!(swept.claimed, 1, "the sweeper claims the abandoned write");
        })
    });
    let response = at_file_point(
        FilePoint::AfterReserve,
        expire_and_sweep,
        fx::post(&app, &token, upload_form("products", "image", "a.png", &fx::png(64))),
    )
    .await;
    response.assert_status(503);
    assert!(
        response.json()["error"]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("took too long"),
        "{}",
        response.json()
    );
    let rows = fx::ledger(&app).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, "sweeping", "a tombstone");
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_uploads WHERE tombstone = TRUE AND purge_after IS NOT NULL"
        )
        .await,
        1
    );
    disk.assert_missing(&rows[0].3).await;
}
