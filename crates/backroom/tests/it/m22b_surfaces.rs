//! The surfaces under tenancy. Audit needs an exempt admin; bound admins see their
//! tenant's tokens; impersonation stays inside the operator's tenant; a tenant move resets an open
//! screen. The fixture is `m22b_reads`' panel with a global people resource and impersonation.

use crate::common::{self, User};
use crate::m18b_impersonation::{Browser, key_of, rows, set_role};
use crate::m22b_reads::{agent, person};

use backroom::prelude::*;
use futures::future::BoxFuture;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";
const SESSION_API: &str = "/admin/api/v2";

/// The people over the test app's `users`, global reference data.
pub struct Staff {
    store: ModelStore<User>,
}

fn staff_fields() -> Vec<FieldDef> {
    vec![
        FieldDef::new("id", FieldType::Integer),
        FieldDef::new("name", FieldType::String),
        FieldDef::new("email", FieldType::String),
    ]
}

impl Resource for Staff {
    type Store = ModelStore<User>;

    fn slug(&self) -> &'static str {
        "staff"
    }
    fn label(&self) -> &'static str {
        "Person"
    }
    fn plural_label(&self) -> &'static str {
        "Staff"
    }
    fn title_field(&self) -> Option<&'static str> {
        Some("name")
    }
    fn fields(&self) -> Vec<FieldDef> {
        staff_fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn tenancy(&self) -> ResourceTenancy {
        ResourceTenancy::Global
    }
    fn access<'a>(&'a self, ctx: &'a AdminContext, _op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async move {
            Ok(if ctx.actor.has_role("admin") {
                Access::Allow
            } else {
                Access::Deny
            })
        })
    }
}

fn app() -> Application {
    let panel = crate::m22b_reads::panel()
        .resource(Staff {
            store: ModelStore::read_only(staff_fields()),
        })
        .impersonation::<User>(|i| i.auth_key(User::id).roles(["admin"]));
    common::configure_with(panel).create()
}

async fn token_ids(app: &Application, raw: &str) -> Vec<String> {
    let listed = app.get(format!("{API}/tokens")).token(raw).await;
    listed.assert_ok();
    let mut ids: Vec<String> = listed.json()["data"]
        .as_array()
        .expect("tokens")
        .iter()
        .map(|token| token["actor_id"].as_str().expect("an actor id").to_owned())
        .collect();
    ids.sort();
    ids
}

async fn token_id(app: &Application, actor_id: &'static str) -> String {
    app.scope(async move || {
        laravel::db::table("backroom_tokens")
            .filter(laravel::db::col("actor_id").eq(actor_id))
            .value::<String>("id")
            .await
    })
    .await
    .expect("query")
    .expect("a token")
}

#[laravel::test(app = app)]
async fn bound_admins_read_no_audit_and_only_their_tenants_tokens(app: Application) {
    let ann = common::user(&app, "ann@example.com", "admin,team:1").await;
    let one = common::token(
        &app,
        &format!("user:{}", ann.id),
        backroom::ActorKind::Human,
        &["admin"],
    )
    .await;
    let staff = person(&app, "staff@example.com", "admin,platform").await;
    person(&app, "two@example.com", "admin,team:2").await;
    agent(&app, "agent:one", &["member"], json!({ "team_id": 1 })).await;
    agent(&app, "agent:two", &["member"], json!({ "team_id": 2 })).await;
    agent(&app, "agent:ops", &["platform"], json!({})).await;

    let refused = app.get(format!("{API}/audit")).token(&one).await;
    refused.assert_status(403);
    assert_eq!(key_of(&refused), "refusal.tenancy_exempt");
    app.get(format!("{API}/audit")).token(&staff).await.assert_ok();

    // Their own human token and their tenant's bots; no exempt bot, no other person's token.
    assert_eq!(
        token_ids(&app, &one).await,
        vec!["agent:one".to_owned(), format!("user:{}", ann.id)]
    );
    let all = token_ids(&app, &staff).await;
    assert_eq!(all.len(), 6, "{all:?}");

    // A token the admin can't see is `404`, as if it didn't exist.
    let two = token_id(&app, "agent:two").await;
    app.delete(format!("{API}/tokens/{two}"))
        .token(&one)
        .await
        .assert_status(404);
    let own = token_id(&app, "agent:one").await;
    app.delete(format!("{API}/tokens/{own}")).token(&one).await.assert_ok();
}

#[laravel::test(app = app)]
async fn impersonation_stays_in_the_operators_tenant(app: Application) {
    let ann = common::user(&app, "ann@example.com", "admin,team:1").await;
    let bob = common::user(&app, "bob@example.com", "member,team:1").await;
    let cat = common::user(&app, "cat@example.com", "member,team:2").await;
    let pat = common::user(&app, "pat@example.com", "member,platform,team:1").await;
    let nil = common::user(&app, "nil@example.com", "admin").await;
    let sam = common::user(&app, "sam@example.com", "admin,platform").await;

    let mut browser = Browser::sign_in(&app, &ann).await;
    let schema = browser.refresh(&app).await;
    assert_eq!(schema["actor"]["can_impersonate"], true);
    for target in [&cat, &pat] {
        let refused = browser.view_as(&app, target).await;
        refused.assert_status(403);
        assert_eq!(key_of(&refused), "impersonation.target_not_allowed");
    }
    browser.view_as(&app, &bob).await.assert_ok();
    browser.stop(&app).await.assert_ok();

    // A bound operator without a tenant can't impersonate at all.
    let mut claimless = Browser::sign_in(&app, &nil).await;
    assert_eq!(claimless.refresh(&app).await["actor"]["can_impersonate"], false);
    claimless.view_as(&app, &bob).await.assert_status(403);

    // An exempt operator is unchanged, and its session stores no tenant.
    let mut platform = Browser::sign_in(&app, &sam).await;
    platform.view_as(&app, &cat).await.assert_ok();
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_impersonations WHERE live_key IS NOT NULL AND tenant IS NULL"
        )
        .await,
        1
    );

    // An exempt operator's session ends too when its target moves: a page open as them would
    // write in the new tenant.
    set_role(&app, &cat, "member,team:1").await;
    platform.get(&app, "/resources/projects").await.assert_status(409);
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_impersonations WHERE end_reason = 'target_unavailable'"
        )
        .await,
        1
    );

    // A target who moves tenant mid-session ends it.
    browser.refresh(&app).await;
    browser.view_as(&app, &bob).await.assert_ok();
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_impersonations WHERE live_key IS NOT NULL AND tenant = 'i:1'"
        )
        .await,
        1
    );
    set_role(&app, &bob, "member,team:2").await;
    browser.get(&app, "/resources/projects").await.assert_status(409);
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_impersonations WHERE end_reason = 'target_unavailable'"
        )
        .await,
        2
    );

    // Operator and target moving together end it too.
    set_role(&app, &bob, "member,team:1").await;
    browser.refresh(&app).await;
    browser.view_as(&app, &bob).await.assert_ok();
    set_role(&app, &bob, "member,team:2").await;
    set_role(&app, &ann, "admin,team:2").await;
    browser.get(&app, "/resources/projects").await.assert_status(409);
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_impersonations WHERE end_reason = 'target_unavailable'"
        )
        .await,
        3
    );
}

#[laravel::test(app = app)]
async fn a_tenant_move_resets_an_open_screen(app: Application) {
    let ann = common::user(&app, "ann@example.com", "admin,team:1").await;
    let mut browser = Browser::sign_in(&app, &ann).await;
    let before = browser.identity.clone();
    let schema = browser.refresh(&app).await;
    assert_eq!(schema["actor"]["can_read_audit"], false);
    assert_eq!(schema["tenancy"], json!({ "bound": true, "tenant": "1" }));
    let etag = app
        .get(format!("{SESSION_API}/schema"))
        .with_cookies_from(&browser.login)
        .await
        .header("etag")
        .map(str::to_owned);

    set_role(&app, &ann, "admin,team:2").await;
    // A page built for team 1 can't write under team 2.
    let stale = browser
        .post(&app, "/resources/projects", json!({ "title": "New", "code": "N1" }))
        .await;
    stale.assert_status(409);
    assert_eq!(stale.json()["error"]["key"], "error.identity_changed");
    let schema = browser.refresh(&app).await;
    assert_ne!(browser.identity, before);
    assert_eq!(schema["tenancy"], json!({ "bound": true, "tenant": "2" }));
    let moved = app
        .get(format!("{SESSION_API}/schema"))
        .with_cookies_from(&browser.login)
        .await
        .header("etag")
        .map(str::to_owned);
    assert_ne!(etag, moved);
    let _: Value = schema;
}

#[laravel::test(app = app)]
async fn a_trip_is_cleared_only_in_the_admins_tenant_and_never_while_viewing_as(app: Application) {
    let ann = common::user(&app, "ann@example.com", "admin,team:1").await;
    let one = common::token(
        &app,
        &format!("user:{}", ann.id),
        backroom::ActorKind::Human,
        &["admin"],
    )
    .await;
    let bob = common::user(&app, "bob@example.com", "member,team:1").await;
    let sam = common::user(&app, "sam@example.com", "admin,platform").await;
    agent(&app, "agent:one", &["member"], json!({ "team_id": 1 })).await;
    agent(&app, "agent:two", &["member"], json!({ "team_id": 2 })).await;
    let (own, two) = (token_id(&app, "agent:one").await, token_id(&app, "agent:two").await);
    app.scope(async || {
        laravel::db::table("backroom_tokens")
            .filter(laravel::db::col("actor_kind").eq("agent"))
            .update(laravel::db::values! { tripped_mode: "read_only", tripped_reason: "denied_burst" })
            .await
    })
    .await
    .expect("tripped");

    // Another tenant's token is `404`, as if it didn't exist.
    let clear = |id: &str| {
        app.post(format!("{API}/tokens/{id}/clear-trip"))
            .token(&one)
            .json(json!({}))
    };
    clear(&two).await.assert_status(404);
    // Viewing as someone, even an exempt operator clears nothing.
    let mut platform = Browser::sign_in(&app, &sam).await;
    platform.view_as(&app, &bob).await.assert_ok();
    let refused = platform
        .post(&app, &format!("/tokens/{two}/clear-trip"), json!({}))
        .await;
    refused.assert_status(403);
    platform.stop(&app).await.assert_ok();
    // In their own name, the operator clears any tenant's; the bound admin their own tenant's.
    platform
        .post(&app, &format!("/tokens/{two}/clear-trip"), json!({}))
        .await
        .assert_ok();
    clear(&own).await.assert_ok();
}
