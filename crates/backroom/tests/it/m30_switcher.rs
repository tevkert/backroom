//! The panel switcher in the shell's bootstrap. It lists the panels whose resolver admits
//! the session's login (a refusal quietly, an error, a timeout or a panic with a warning), and is
//! hidden with one panel, while impersonating, and while a view of any panel is live.
//!
//! The panels are the view-as tests' `main` (impersonation, the portal as a target) and `portal`, plus a
//! `desk` whose resolver each test steers through the person's roles.
//!
//! It also holds the banner's impersonation test, which needs this binary's
//! impersonation fixture.

use std::time::{Duration, Instant};

use crate::common::{self, User};
use crate::m26b_view_as::{Session, main_panel, portal_panel};

use backroom::prelude::*;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// Admits people holding `desk`; fails for `desk_err`, takes 6 s for `desk_slow` and panics for
/// `desk_panic` (each also holding `desk`).
async fn desk_resolver(user_id: Value) -> laravel::Result<Option<ResolvedHuman>> {
    let Some(id) = user_id.as_i64() else {
        return Ok(None);
    };
    let Some(user) = User::find(id).await? else {
        return Ok(None);
    };
    let roles: Vec<&str> = user.role.split(',').collect();
    if roles.contains(&"desk_err") {
        return Err(laravel::Error::msg("the desk's user store is down"));
    }
    if roles.contains(&"desk_slow") {
        tokio::time::sleep(Duration::from_secs(6)).await;
    }
    assert!(!roles.contains(&"desk_panic"), "a desk resolver bug");
    Ok(roles.contains(&"desk").then(|| ResolvedHuman::new(["desk"])))
}

fn desk_panel() -> BackroomPanel {
    BackroomPanel::new("desk")
        .id("desk")
        .brand("Help desk")
        .web_path("/desk")
        .admin_roles(["desk_admin"])
        .actor_resolver(desk_resolver)
}

fn app() -> Application {
    common::configure_panels(vec![main_panel(None), portal_panel(), desk_panel()]).create()
}

fn single() -> Application {
    common::configure_with(common::panel()).create()
}

/// The bootstrap object of the shell at `path`, as `session` loads it.
async fn bootstrap(app: &Application, session: &Session, path: &str) -> Value {
    let shell = app.get(path).with_cookies_from(&session.login).await;
    shell.assert_ok();
    common::bootstrap_of(&shell.text())
}

fn ids(bootstrap: &Value) -> Vec<String> {
    bootstrap["panels"]
        .as_array()
        .map(|panels| {
            panels
                .iter()
                .map(|panel| panel["id"].as_str().expect("an id").to_owned())
                .collect()
        })
        .unwrap_or_default()
}

#[laravel::test(app = single)]
async fn one_panel_has_no_switcher(app: Application) {
    let admin = common::user(&app, "admin@example.com", "admin").await;
    let session = Session::sign_in(&app, &admin).await;
    let shell = bootstrap(&app, &session, "/admin").await;
    assert!(shell.get("panels").is_none(), "{shell}");
}

/// Several panels, one of which admits the person.
#[laravel::test(app = app)]
async fn a_person_admitted_to_one_panel_has_no_switcher(app: Application) {
    let admin = common::user(&app, "admin@example.com", "admin").await;
    let session = Session::sign_in(&app, &admin).await;
    let shell = bootstrap(&app, &session, "/admin").await;
    assert!(shell.get("panels").is_none(), "{shell}");
}

/// Every admitting panel, in id order, with its brand and path; the current one marked.
#[laravel::test(app = app)]
async fn the_switcher_lists_the_panels_that_admit_the_login(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin,customer,desk").await;
    let session = Session::sign_in(&app, &ada).await;
    let shell = bootstrap(&app, &session, "/admin").await;
    assert_eq!(
        shell["panels"],
        json!([
            { "id": "desk", "name": "Help desk", "webPath": "/desk", "current": false },
            { "id": "main", "name": "Test Ops", "webPath": "/admin", "current": true },
            { "id": "portal", "name": "Customer portal", "webPath": "/portal", "current": false },
        ])
    );
    let portal = bootstrap(&app, &session, "/portal").await;
    assert_eq!(ids(&portal), ["desk", "main", "portal"]);
    assert_eq!(portal["panels"][2]["current"], true, "{portal}");
}

/// A refusal, an error, a timeout and a panic each leave the panel out; the shell loads.
#[laravel::test(app = app)]
async fn a_refusing_or_broken_resolver_leaves_its_panel_out(app: Application) {
    for role in [
        "admin,customer",
        "admin,customer,desk,desk_err",
        "admin,customer,desk,desk_panic",
    ] {
        let person = common::user(&app, &format!("{}@example.com", role.replace(',', ".")), role).await;
        let session = Session::sign_in(&app, &person).await;
        let shell = bootstrap(&app, &session, "/admin").await;
        assert_eq!(ids(&shell), ["main", "portal"], "{role}: {shell}");
    }
    let slow = common::user(&app, "slow@example.com", "admin,customer,desk,desk_slow").await;
    let session = Session::sign_in(&app, &slow).await;
    let started = Instant::now();
    let shell = bootstrap(&app, &session, "/admin").await;
    assert_eq!(ids(&shell), ["main", "portal"], "{shell}");
    // The 2 s bound, with room for a loaded database server, and well under the 6 s resolver.
    assert!(
        started.elapsed() < Duration::from_millis(4500),
        "{:?}",
        started.elapsed()
    );
    // Only the current panel left: no switcher at all.
    let lone = common::user(&app, "lone@example.com", "admin,desk,desk_err").await;
    let session = Session::sign_in(&app, &lone).await;
    let shell = bootstrap(&app, &session, "/admin").await;
    assert!(shell.get("panels").is_none(), "{shell}");
}

/// Impersonating on this panel.
#[laravel::test(app = app)]
async fn impersonating_hides_the_switcher(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin,customer,desk").await;
    let sam = common::user(&app, "sam@example.com", "editor,customer").await;
    let session = Session::sign_in(&app, &ada).await;
    assert_eq!(ids(&bootstrap(&app, &session, "/admin").await).len(), 3);
    session.view_as_in(&app, &sam, Value::Null).await.assert_ok();
    // Here through `ctx.impersonating()`; on the other panels through `main`'s live row.
    for path in ["/admin", "/portal", "/desk"] {
        let shell = bootstrap(&app, &session, path).await;
        assert!(shell.get("panels").is_none(), "{path}: {shell}");
    }
}

/// A live row past its `expires_at` no longer holds the session, even before
/// `main`'s next request ends it.
#[laravel::test(app = app)]
async fn an_expired_view_no_longer_hides_the_switcher(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin,customer,desk").await;
    let sam = common::user(&app, "sam@example.com", "editor,customer").await;
    let session = Session::sign_in(&app, &ada).await;
    session.view_as_in(&app, &sam, Value::Null).await.assert_ok();
    assert!(bootstrap(&app, &session, "/desk").await.get("panels").is_none());
    app.scope(async || {
        laravel::db::table("backroom_impersonations")
            .filter(laravel::db::col("live_key").is_not_null())
            .update(laravel::db::Values::new().set("expires_at", laravel::time::Timestamp::UNIX_EPOCH))
            .await
    })
    .await
    .expect("backdated");
    assert_eq!(
        ids(&bootstrap(&app, &session, "/desk").await),
        ["desk", "main", "portal"]
    );
}

/// A live view of the portal hides it on the portal and on `main`.
#[laravel::test(app = app)]
async fn a_live_view_of_another_panel_hides_the_switcher(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin,customer,desk").await;
    let sam = common::user(&app, "sam@example.com", "customer").await;
    let session = Session::sign_in(&app, &ada).await;
    session.view_portal_as(&app, &sam).await;
    for path in ["/portal", "/admin", "/desk"] {
        let shell = bootstrap(&app, &session, path).await;
        assert!(shell.get("panels").is_none(), "{path}: {shell}");
    }
}

/// The banner admins get.
async fn admins_banner(ctx: &AdminContext) -> backroom::Result<Option<backroom::Banner>> {
    Ok(ctx
        .actor
        .has_role("admin")
        .then(|| backroom::Banner::new("admins", Tone::Info, "For admins.")))
}

fn banner_app() -> Application {
    common::configure_with(crate::m18b_impersonation::panel(false).banner(admins_banner)).create()
}

/// While impersonating, the provider gets the impersonated person's context.
#[laravel::test(app = banner_app)]
async fn the_banner_is_the_impersonated_persons(app: Application) {
    use crate::m18b_impersonation::Browser;
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let sam = common::user(&app, "sam@example.com", "editor").await;
    let mut browser = Browser::sign_in(&app, &ada).await;
    let own = browser.get(&app, "/banner").await;
    own.assert_ok();
    assert_eq!(own.json()["banner"]["id"], "admins");
    browser.view_as(&app, &sam).await.assert_ok();
    let viewed = browser.get(&app, "/banner").await;
    viewed.assert_ok();
    assert_eq!(viewed.json(), json!({ "banner": null }), "Sam's banner, not Ada's");
}
