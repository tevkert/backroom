//! What Explore costs a caller: the hourly quota (charged only for admitted work, shared by every
//! surface and resource, keyed by whoever pays under view-as), its pruning, and the concurrency
//! permits.

use std::time::Duration;

use crate::common::{self, User};
use crate::m40_fixtures::{self as fx, API, aggregate, untraced};

use backroom::prelude::*;
use futures::future::{Either, select};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::{SignedDuration, Timestamp};
use serde_json::json;

/// Two calls an hour for people, one for agents.
fn tight() -> Application {
    common::configure_with(fx::panel().explore(|e| e.per_hour(2, 1))).create()
}

/// The panel's two calls an hour for people, and a resource that asks for more.
fn generous() -> Application {
    common::configure_with(
        common::panel()
            .discover(fx::MODULE)
            .resource(fx::probes(backroom::explore::AggregatesDef::new().per_hour(50)))
            .explore(|e| e.per_hour(2, 1)),
    )
    .create()
}

/// Two requests in flight in all.
fn narrow() -> Application {
    common::configure_with(fx::panel().explore(|e| e.concurrent(2))).create()
}

fn app() -> Application {
    common::configure_with(fx::panel()).create()
}

/// `actor`'s count in the current Explore window (0 without a row).
async fn charged(app: &Application, actor: &str) -> i64 {
    quota_sql(
        app,
        format!("SELECT COALESCE(SUM(count), 0) FROM backroom_quotas WHERE name = 'explore' AND actor_id = '{actor}'"),
    )
    .await
}

/// A count read where the charge is written: outside the test's transaction, which on PostgreSQL
/// and MySQL is another connection that this transaction can't see.
async fn quota_sql(app: &Application, sql: String) -> i64 {
    app.scope(async move || {
        laravel::db::default_connection()?
            .outside_transaction()
            .query(laravel::db::AssertSqlSafe(sql))
            .scalar::<i64>()
            .await
    })
    .await
    .expect("count query")
    .unwrap_or(0)
}

fn retry_after(reply: &TestResponse) -> u64 {
    reply
        .header("retry-after")
        .expect("a Retry-After header")
        .parse()
        .expect("seconds")
}

fn code(reply: &TestResponse) -> String {
    reply.json()["error"]["code"].as_str().unwrap_or_default().to_owned()
}

/// Ten minutes into the next clock hour.
fn ten_past() -> Timestamp {
    let now = Timestamp::now().as_second();
    Timestamp::from_second(now - now.rem_euclid(3600) + 3600 + 600).expect("in range")
}

// --- Quota --------------------------------------------------------------------------------------

/// The third call in an hour is refused until the hour ends; the next hour admits again.
#[laravel::test(app = tight)]
async fn the_hourly_quota_refuses_until_the_hour_ends(app: Application) {
    fx::seed(&app).await;
    let t = fx::tokens(&app).await;
    let at = ten_past();
    backroom::testing::travel_to(at, async {
        for _ in 0..2 {
            aggregate(&app, &t.staff, "orders", "measure=count").await.assert_ok();
        }
        let refused = aggregate(&app, &t.staff, "orders", "measure=count").await;
        refused.assert_status(429);
        assert_eq!(code(&refused), "quota_exceeded", "{}", refused.json());
        assert_eq!(retry_after(&refused), 3000);
        assert_eq!(charged(&app, "user:staff").await, 2);

        // An agent gets one call.
        aggregate(&app, &t.agent, "orders", "measure=count").await.assert_ok();
        let refused = aggregate(&app, &t.agent, "orders", "measure=count").await;
        refused.assert_status(429);
        assert_eq!(code(&refused), "quota_exceeded");

        // Others are still admitted.
        aggregate(&app, &t.admin, "orders", "measure=count").await.assert_ok();
    })
    .await;
    let later = at.checked_add(SignedDuration::from_mins(55)).expect("in range");
    backroom::testing::travel_to(later, async {
        aggregate(&app, &t.staff, "orders", "measure=count").await.assert_ok();
        aggregate(&app, &t.agent, "orders", "measure=count").await.assert_ok();
    })
    .await;
}

/// Nothing refused before the work is admitted counts: a syntax error, an unknown resource, Explore
/// off, a refused field, a refused shape, or the list's own refusal.
#[laravel::test(app = tight)]
async fn refusals_cost_nothing(app: Application) {
    fx::seed(&app).await;
    let t = fx::tokens(&app).await;
    for (slug, query, status) in [
        ("orders", "measure=bogus", 422),
        ("nope", "measure=count", 404),
        ("off-orders", "measure=count", 403),
        ("orders", "measure=sum:secret", 403),
        ("orders", "measure=min:qty&by=status", 422),
        ("orders", "measure=count&filter[secret]=7", 403),
        ("orders", "measure=count&view=nope", 403),
        ("orders", "measure=count&format=csv", 400),
    ] {
        let reply = aggregate(&app, &t.staff, slug, query).await;
        assert_eq!(reply.status().as_u16(), status, "{slug}?{query}: {}", reply.json());
    }
    assert_eq!(charged(&app, "user:staff").await, 0);
    for _ in 0..2 {
        aggregate(&app, &t.staff, "orders", "measure=count").await.assert_ok();
    }
    aggregate(&app, &t.staff, "orders", "measure=count")
        .await
        .assert_status(429);
}

/// A resource's own `per_hour` is tighter than the panel's; the panel's counter is still shared.
#[laravel::test(app = tight)]
async fn a_resources_limit_is_checked_against_the_shared_counter(app: Application) {
    fx::seed(&app).await;
    let t = fx::tokens(&app).await;
    aggregate(&app, &t.admin, "narrow-orders", "measure=count")
        .await
        .assert_ok();
    let refused = aggregate(&app, &t.admin, "narrow-orders", "measure=count").await;
    refused.assert_status(429);
    assert_eq!(code(&refused), "quota_exceeded");
    aggregate(&app, &t.admin, "orders", "measure=count").await.assert_ok();
    aggregate(&app, &t.admin, "orders", "measure=count")
        .await
        .assert_status(429);
    assert_eq!(charged(&app, "user:admin").await, 2);
}

/// A resource's `per_hour` above the panel's doesn't raise it: the panel's still caps the caller.
#[laravel::test(app = generous)]
async fn a_resources_limit_above_the_panels_is_capped(app: Application) {
    let t = fx::tokens(&app).await;
    for _ in 0..2 {
        aggregate(&app, &t.admin, "probes", "measure=count").await.assert_ok();
    }
    let refused = aggregate(&app, &t.admin, "probes", "measure=count").await;
    refused.assert_status(429);
    assert_eq!(code(&refused), "quota_exceeded");
}

/// A `304` is computed before its ETag is compared, so it is charged.
#[laravel::test(app = app)]
async fn a_revalidation_is_charged(app: Application) {
    fx::seed(&app).await;
    let t = fx::tokens(&app).await;
    let first = aggregate(&app, &t.staff, "orders", "measure=count&by=status").await;
    first.assert_ok();
    assert_eq!(first.header("cache-control"), Some("private, no-store"));
    let etag = first.header("etag").expect("an ETag").to_owned();
    let again = app
        .get(format!("{API}/resources/orders/aggregate?measure=count&by=status"))
        .token(&t.staff)
        .header("if-none-match", &etag)
        .await;
    again.assert_status(304);
    assert_eq!(charged(&app, "user:staff").await, 2);
}

/// REST and MCP draw on one counter.
#[laravel::test(app = tight)]
async fn every_surface_shares_the_counter(app: Application) {
    fx::seed(&app).await;
    let t = fx::tokens(&app).await;
    aggregate(&app, &t.agent, "orders", "measure=count").await.assert_ok();
    let refused = common::mcp_call(&app, &t.agent, "orders_aggregate", json!({ "measure": "count" })).await;
    assert!(refused.to_string().contains("quota_exceeded"), "{refused}");
    assert_eq!(charged(&app, "agent:bot").await, 1);
}

// --- View-as ------------------------------------------------------------------------------------

/// The users resource the impersonation needs.
struct People {
    store: ModelStore<User>,
}

fn people_fields() -> Vec<FieldDef> {
    vec![
        FieldDef::new("id", FieldType::Integer),
        FieldDef::new("name", FieldType::String),
        FieldDef::new("role", FieldType::String),
    ]
}

impl Resource for People {
    type Store = ModelStore<User>;

    fn slug(&self) -> &'static str {
        "people"
    }
    fn label(&self) -> &'static str {
        "Person"
    }
    fn plural_label(&self) -> &'static str {
        "People"
    }
    fn title_field(&self) -> Option<&'static str> {
        Some("name")
    }
    fn fields(&self) -> Vec<FieldDef> {
        people_fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn aggregates(&self) -> backroom::explore::AggregatesDef {
        backroom::explore::AggregatesDef::off()
    }
    fn access<'a>(&'a self, ctx: &'a AdminContext, _op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        let allowed = ctx.actor.has_role("admin");
        Box::pin(async move { Ok(if allowed { Access::Allow } else { Access::Deny }) })
    }
}

fn viewing() -> Application {
    common::configure_with(
        fx::panel()
            .resource(People {
                store: ModelStore::read_only(people_fields()),
            })
            .impersonation::<User>(|i| i.auth_key(User::id).roles(["admin"])),
    )
    .create()
}

const IDENTITY: &str = "x-backroom-identity";
/// The session API, where the browser signs in.
const SESSION_API: &str = "/admin/api/v2";

/// A signed-in browser.
struct Browser {
    login: TestResponse,
    identity: String,
}

impl Browser {
    async fn sign_in(app: &Application, user: &User) -> Self {
        let login = app.post(format!("/test-login/{}", user.id)).await;
        login.assert_ok();
        let schema = app.get(format!("{SESSION_API}/schema")).with_cookies_from(&login).await;
        schema.assert_ok();
        let identity = schema.json()["identity"].as_str().expect("an identity").to_owned();
        Self { login, identity }
    }

    async fn get(&self, app: &Application, path: &str) -> TestResponse {
        app.get(format!("{SESSION_API}{path}"))
            .with_cookies_from(&self.login)
            .header(IDENTITY, &self.identity)
            .await
    }

    async fn view_as(&mut self, app: &Application, target: &User) {
        let started = app
            .post(format!("{SESSION_API}/impersonation"))
            .with_cookies_from(&self.login)
            .header("sec-fetch-site", "same-origin")
            .header(IDENTITY, &self.identity)
            .json(json!({ "record_id": target.id.to_string() }))
            .await;
        started.assert_ok();
        self.identity = started.json()["identity"].as_str().expect("an identity").to_owned();
    }
}

/// Viewing as a person explores with that person's fields and rows, and the admin viewing pays.
#[laravel::test(app = viewing)]
async fn view_as_explores_as_the_person_and_charges_the_admin(app: Application) {
    fx::seed(&app).await;
    let admin = common::user(&app, "admin@example.com", "admin").await;
    let rita = common::user(&app, "rita@example.com", "rusher").await;
    let mut browser = Browser::sign_in(&app, &admin).await;
    let own = browser
        .get(&app, "/resources/orders/aggregate?measure=sum:secret")
        .await;
    own.assert_ok();
    let all = browser.get(&app, "/resources/orders/aggregate?measure=count").await;
    assert_eq!(all.json()["data"]["data"]["value"], 7);

    browser.view_as(&app, &rita).await;
    let refused = browser
        .get(&app, "/resources/orders/aggregate?measure=sum:secret")
        .await;
    refused.assert_status(403);
    assert_eq!(refused.json()["error"]["key"], "explore.field_refused");
    let rushed = browser.get(&app, "/resources/orders/aggregate?measure=count").await;
    rushed.assert_ok();
    let listed = browser.get(&app, "/resources/orders").await;
    assert_eq!(rushed.json()["data"]["data"]["value"], listed.json()["total"]);
    assert_eq!(rushed.json()["data"]["data"]["value"], 3);
    // A download is an export, never made while viewing as someone, and refused before the charge.
    let download = browser
        .get(&app, "/resources/orders/aggregate?measure=count&by=status&format=csv")
        .await;
    download.assert_status(403);

    let admin_key = format!("user:{}", admin.id);
    assert_eq!(charged(&app, &admin_key).await, 3);
    assert_eq!(charged(&app, &format!("user:{}", rita.id)).await, 0);
    assert_eq!(
        quota_sql(
            &app,
            format!(
                "SELECT COUNT(*) FROM backroom_quotas WHERE name = 'explore' AND actor_id = 'user:{}'",
                rita.id
            )
        )
        .await,
        0
    );
}

/// Requests in flight are counted for whoever pays: an admin viewing as someone shares their own
/// permits, not the person's.
#[laravel::test(app = viewing)]
async fn view_as_holds_the_admins_permits(app: Application) {
    fx::seed(&app).await;
    let admin = common::user(&app, "admin@example.com", "admin").await;
    let rita = common::user(&app, "rita@example.com", "rusher").await;
    let plain = Browser::sign_in(&app, &admin).await;
    let mut viewing = Browser::sign_in(&app, &admin).await;
    viewing.view_as(&app, &rita).await;
    let pause = backroom::testing::explore_pause();
    let first = Box::pin(plain.get(&app, "/resources/orders/aggregate?measure=count"));
    let second = Box::pin(plain.get(&app, "/resources/orders/aggregate?measure=count"));
    let probe = Box::pin(async {
        pause.until_waiting(2).await;
        let third = viewing.get(&app, "/resources/orders/aggregate?measure=count").await;
        pause.release(2);
        third
    });
    let (first, second, third) = futures::join!(first, second, probe);
    first.assert_ok();
    second.assert_ok();
    third.assert_status(429);
    assert_eq!(code(&third), "rate_limited");
}

/// A download is an export: an actor who may list but not export is refused, before anything is
/// charged; an allowed download is audited.
#[laravel::test(app = app)]
async fn a_download_needs_the_export_right_and_is_audited(app: Application) {
    fx::seed(&app).await;
    let t = fx::tokens(&app).await;
    let lister = common::token(&app, "user:lena", ActorKind::Human, &["lister"]).await;
    aggregate(&app, &lister, "orders", "measure=count&by=status")
        .await
        .assert_ok();
    let refused = aggregate(&app, &lister, "orders", "measure=count&by=status&format=csv").await;
    refused.assert_status(403);
    assert_eq!(charged(&app, "user:lena").await, 1);

    aggregate(&app, &t.admin, "orders", "measure=count&by=status&format=csv")
        .await
        .assert_ok();
    let audit = app
        .get(format!("{API}/audit?event=widget.exported"))
        .token(&t.admin)
        .await;
    audit.assert_ok();
    let entries = audit.json()["data"].as_array().cloned().unwrap_or_default();
    assert_eq!(entries.len(), 1, "{}", audit.json());
    assert_eq!(entries[0]["resource_slug"], "orders");
    assert_eq!(entries[0]["after"]["format"], "csv");
    assert_eq!(entries[0]["after"]["rows"], 5);
}

// --- Prune --------------------------------------------------------------------------------------

async fn window(app: &Application, panel: &str, name: &str, start: i64) {
    let (panel, name) = (panel.to_owned(), name.to_owned());
    app.scope(async move || {
        common::insert_rows(
            "backroom_quotas",
            vec![
                laravel::db::Values::new()
                    .set("panel", panel)
                    .set("actor_kind", "human".to_owned())
                    .set("actor_id", "user:old".to_owned())
                    .set("name", name)
                    .set("window_start", start)
                    .set("count", 1_i64),
            ],
        )
        .await
    })
    .await
    .expect("a window");
}

/// The files sweep deletes this panel's Explore and upload windows past the hour, keeps current
/// ones and other panels', and `backroom:prune` still deletes notice windows.
#[laravel::test(app = app)]
async fn the_sweep_prunes_old_explore_windows(app: Application) {
    let now = Timestamp::now().as_second();
    let current = now - now.rem_euclid(3600);
    let old = current - 2 * 3600;
    window(&app, "main", "explore", old).await;
    window(&app, "main", "upload_bytes", old).await;
    window(&app, "main", "explore", current).await;
    window(&app, "other", "explore", old).await;
    window(&app, "main", "notices", 0).await;
    let rt = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let swept = app
        .scope(async move || backroom::files::sweep(&rt, Timestamp::now(), 100).await)
        .await
        .expect("swept");
    assert_eq!(swept.windows, 2);
    let left = |sql: &str| common::count_sql(&app, sql.to_owned());
    assert_eq!(
        left("SELECT COUNT(*) FROM backroom_quotas WHERE panel = 'main' AND name IN ('explore', 'upload_bytes')").await,
        1
    );
    assert_eq!(
        left("SELECT COUNT(*) FROM backroom_quotas WHERE panel = 'other'").await,
        1
    );
    assert_eq!(
        left("SELECT COUNT(*) FROM backroom_quotas WHERE name = 'notices'").await,
        1
    );
    app.command("backroom:prune").await.assert_successful();
    assert_eq!(
        left("SELECT COUNT(*) FROM backroom_quotas WHERE name = 'notices'").await,
        0
    );
}

/// The sweep prunes the Explore windows even while the files can't be swept: here the upload
/// ledger can't be read, so the files answer `503`, but the old window is gone.
#[laravel::test]
async fn the_sweep_prunes_explore_windows_while_files_are_unavailable() {
    let scratch = common::scratch();
    let first = common::configure_on(common::panel(), scratch.url()).create();
    first.command("migrate").await.assert_successful();
    let now = Timestamp::now().as_second();
    window(&first, "main", "explore", now - now.rem_euclid(3600) - 2 * 3600).await;
    // The ledger can't be read any more: the next process boots without its stale check.
    first
        .scope(async || {
            let connection = laravel::db::default_connection()?;
            connection
                .query(laravel::db::AssertSqlSafe(
                    "ALTER TABLE backroom_uploads RENAME COLUMN parent TO parent_was".to_owned(),
                ))
                .statement()
                .await?;
            connection.close().await;
            Ok::<_, laravel::Error>(())
        })
        .await
        .expect("renamed");
    drop(first);

    let app = common::configure_on(common::panel(), scratch.url()).create();
    app.boot().await.expect("an unreadable ledger doesn't fail boot");
    let rt = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let swept = app
        .scope(async move || Ok::<_, laravel::Error>(backroom::files::sweep(&rt, Timestamp::now(), 100).await))
        .await
        .expect("scoped");
    let refused = swept.expect_err("the files aren't ready");
    assert_eq!(refused.code(), "unavailable", "{refused:?}");
    assert_eq!(
        common::count_sql(
            &app,
            "SELECT COUNT(*) FROM backroom_quotas WHERE name = 'explore'".to_owned()
        )
        .await,
        0
    );
    scratch.drop(app).await;
}

// --- Concurrency --------------------------------------------------------------------------------

/// An agent has one request in flight; a refused second isn't charged. A person has two.
#[laravel::test(app = app)]
async fn each_actor_has_its_own_permits(app: Application) {
    fx::seed(&app).await;
    let t = fx::tokens(&app).await;
    let pause = backroom::testing::explore_pause();

    let held = Box::pin(aggregate(&app, &t.agent, "orders", "measure=count").into_future());
    let probe = Box::pin(async {
        pause.until_waiting(1).await;
        let second = aggregate(&app, &t.agent, "orders", "measure=count").await;
        pause.release(1);
        second
    });
    let (first, second) = futures::join!(held, probe);
    first.assert_ok();
    second.assert_status(429);
    assert_eq!(code(&second), "rate_limited");
    assert_eq!(retry_after(&second), 1);
    assert_eq!(charged(&app, "agent:bot").await, 1);

    let held = Box::pin(aggregate(&app, &t.staff, "orders", "measure=count").into_future());
    let probe = Box::pin(async {
        pause.until_waiting(1).await;
        let second = Box::pin(aggregate(&app, &t.staff, "orders", "measure=count").into_future());
        let third = Box::pin(async {
            pause.until_waiting(2).await;
            let third = aggregate(&app, &t.staff, "orders", "measure=count").await;
            pause.release(2);
            third
        });
        futures::join!(second, third)
    });
    let (first, (second, third)) = futures::join!(held, probe);
    first.assert_ok();
    second.assert_ok();
    third.assert_status(429);
    assert_eq!(code(&third), "rate_limited");
    assert_eq!(charged(&app, "user:staff").await, 2);
}

/// Past the panel's limit on requests in flight, another actor is refused too.
#[laravel::test(app = narrow)]
async fn the_panel_limits_requests_in_flight(app: Application) {
    fx::seed(&app).await;
    let t = fx::tokens(&app).await;
    let pause = backroom::testing::explore_pause();
    let a = Box::pin(aggregate(&app, &t.admin, "orders", "measure=count").into_future());
    let b = Box::pin(aggregate(&app, &t.staff, "orders", "measure=count").into_future());
    let probe = Box::pin(async {
        pause.until_waiting(2).await;
        let third = aggregate(&app, &t.clerk, "orders", "measure=count").await;
        pause.release(2);
        third
    });
    let (a, b, third) = futures::join!(a, b, probe);
    a.assert_ok();
    b.assert_ok();
    third.assert_status(429);
    assert_eq!(code(&third), "rate_limited");
    assert_eq!(charged(&app, "user:carol").await, 0);
}

/// A held request that fails or is dropped gives its permits back.
#[laravel::test(app = app)]
async fn permits_come_back_however_a_request_ends(app: Application) {
    fx::seed(&app).await;
    let t = fx::tokens(&app).await;

    // It fails.
    {
        let pause = backroom::testing::explore_pause();
        let held = Box::pin(aggregate(&app, &t.agent, "orders", "measure=count&by=country").into_future());
        let release = Box::pin(async {
            pause.until_waiting(1).await;
            let caps = backroom::testing::lower_group_caps(1, 1);
            pause.release(1);
            caps
        });
        let (failed, caps) = futures::join!(held, release);
        drop(caps);
        failed.assert_status(422);
    }
    aggregate(&app, &t.agent, "orders", "measure=count").await.assert_ok();

    // It is dropped mid-flight.
    {
        let pause = backroom::testing::explore_pause();
        let held = Box::pin(aggregate(&app, &t.agent, "orders", "measure=count").into_future());
        let waited = Box::pin(async {
            pause.until_waiting(1).await;
            tokio::time::sleep(Duration::from_millis(5)).await;
        });
        match select(held, waited).await {
            Either::Left(_) => panic!("the held request finished"),
            Either::Right(((), held)) => drop(held),
        }
        assert_eq!(pause.waiting(), 0);
    }
    aggregate(&app, &t.agent, "orders", "measure=count").await.assert_ok();
}

/// The two `429`s differ, and both bodies are in the contract.
#[laravel::test(app = tight)]
async fn the_two_429s_differ(app: Application) {
    fx::seed(&app).await;
    let t = fx::tokens(&app).await;
    let pause = backroom::testing::explore_pause();
    let held = Box::pin(aggregate(&app, &t.agent, "orders", "measure=count").into_future());
    let probe = Box::pin(async {
        pause.until_waiting(1).await;
        let busy = aggregate(&app, &t.agent, "orders", "measure=count").await;
        pause.release(1);
        busy
    });
    let (first, busy) = futures::join!(held, probe);
    first.assert_ok();
    drop(pause);
    let spent = aggregate(&app, &t.agent, "orders", "measure=count").await;
    busy.assert_status(429);
    spent.assert_status(429);
    assert_eq!(code(&busy), "rate_limited");
    assert_eq!(code(&spent), "quota_exceeded");
    assert_ne!(untraced(&busy.json()), untraced(&spent.json()));
}
