//! The shell's `schema_etag`: the `ETag` `GET /schema` answers the same session with, so a tab
//! holding that manifest can skip the request. It follows the actor, their permissions and a
//! view-as session, as the manifest does.

use crate::common::{self, User};
use crate::m26b_view_as::{Session, main_panel, portal_panel};

use laravel::testing::prelude::*;
use serde_json::Value;

const MAIN: &str = "/admin/api/v2";

fn app() -> Application {
    common::configure_panels(vec![main_panel(None), portal_panel()]).create()
}

/// A panel whose manifest offers OAuth consent and personal tokens, both only to a verified session.
fn verified_app() -> Application {
    common::configure_panels(vec![
        main_panel(None).oauth(|o| o).personal_tokens(|p| p.roles(["editor"])),
        portal_panel(),
    ])
    .create()
}

/// The shell's bootstrap for `session`.
async fn shell(app: &Application, session: &Session) -> Value {
    let shell = app.get("/admin").with_cookies_from(&session.login).await;
    shell.assert_ok();
    common::bootstrap_of(&shell.text())
}

/// The shell's tag, and the `ETag` of `GET /schema` asked as the SPA asks it (with the shell's identity).
async fn tags(app: &Application, session: &Session) -> (String, String) {
    let bootstrap = shell(app, session).await;
    let tag = bootstrap["schema_etag"]
        .as_str()
        .unwrap_or_else(|| panic!("a tag: {bootstrap}"))
        .to_owned();
    let mut request = app.get(format!("{MAIN}/schema")).with_cookies_from(&session.login);
    if let Some(identity) = bootstrap["identity"].as_str() {
        request = request.header("x-backroom-identity", identity);
    }
    let schema = request.await;
    schema.assert_ok();
    let etag = schema.header("etag").expect("an etag").to_owned();
    (tag, etag)
}

/// The status `GET /schema` answers `session` (asked as the SPA asks it) for `If-None-Match: tag`.
async fn status_for(app: &Application, session: &Session, tag: &str) -> u16 {
    let bootstrap = shell(app, session).await;
    let mut request = app
        .get(format!("{MAIN}/schema"))
        .with_cookies_from(&session.login)
        .header("if-none-match", tag);
    if let Some(identity) = bootstrap["identity"].as_str() {
        request = request.header("x-backroom-identity", identity);
    }
    request.await.status().as_u16()
}

/// The shell's tag revalidates `GET /schema` to a `304`, and so does its weak form (the tag a
/// compressing proxy hands the browser).
async fn revalidates(app: &Application, session: &Session, tag: &str) {
    assert!(tag.starts_with('"'), "the shell's tag stays strong: {tag}");
    assert_eq!(status_for(app, session, tag).await, 304);
    assert_eq!(status_for(app, session, &format!("W/{tag}")).await, 304, "W/{tag}");
}

#[laravel::test(app = app)]
async fn the_shell_names_the_manifest_tag_its_session_gets(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin,customer").await;
    let session = Session::sign_in(&app, &ada).await;
    let (tag, etag) = tags(&app, &session).await;
    assert_eq!(tag, etag);
    revalidates(&app, &session, &tag).await;
}

#[laravel::test(app = app)]
async fn the_tag_follows_the_actor_and_their_permissions(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin,customer").await;
    let sam = common::user(&app, "sam@example.com", "editor,customer").await;
    let ada_session = Session::sign_in(&app, &ada).await;
    let sam_session = Session::sign_in(&app, &sam).await;
    let (ada_tag, ada_etag) = tags(&app, &ada_session).await;
    let (sam_tag, sam_etag) = tags(&app, &sam_session).await;
    assert_eq!(ada_tag, ada_etag);
    assert_eq!(sam_tag, sam_etag);
    assert_ne!(ada_tag, sam_tag, "another actor, another manifest");

    // The same person with other roles: the manifest and its tag move together.
    set_role(&app, &ada, "editor,customer").await;
    let (moved, moved_etag) = tags(&app, &ada_session).await;
    assert_eq!(moved, moved_etag);
    assert_ne!(moved, ada_tag, "other permissions, another tag");
    // A tab still holding the old manifest, in either form, gets the new one.
    for stale in [ada_tag.clone(), format!("W/{ada_tag}")] {
        assert_eq!(status_for(&app, &ada_session, &stale).await, 200, "{stale}");
    }
    revalidates(&app, &ada_session, &moved).await;
}

#[laravel::test(app = app)]
async fn a_view_as_session_gets_the_viewed_persons_tag(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin,customer").await;
    let sam = common::user(&app, "sam@example.com", "editor,customer").await;
    let session = Session::sign_in(&app, &ada).await;
    let (own, _) = tags(&app, &session).await;
    session.view_as_in(&app, &sam, Value::Null).await.assert_ok();
    let bootstrap = shell(&app, &session).await;
    assert!(bootstrap["identity"].is_string(), "a view-as identity: {bootstrap}");
    let (viewing, etag) = tags(&app, &session).await;
    assert_eq!(viewing, etag, "the manifest the view-as session gets");
    assert_ne!(viewing, own, "not the impersonator's");
    revalidates(&app, &session, &viewing).await;
    // The impersonator's own copy, in either form, is never the viewed person's manifest.
    for theirs in [own.clone(), format!("W/{own}")] {
        assert_eq!(status_for(&app, &session, &theirs).await, 200, "{theirs}");
    }
}

#[laravel::test(app = verified_app)]
async fn the_tag_matches_a_manifest_that_offers_oauth_consent(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin,customer").await;
    let session = Session::sign_in(&app, &ada).await;
    let schema = app
        .get(format!("{MAIN}/schema"))
        .with_cookies_from(&session.login)
        .await;
    assert_eq!(schema.json()["actor"]["oauth"], true, "{}", schema.text());
    let (tag, etag) = tags(&app, &session).await;
    assert_eq!(tag, etag);
    revalidates(&app, &session, &tag).await;
}

#[laravel::test(app = verified_app)]
async fn the_tag_matches_a_manifest_that_offers_personal_tokens(app: Application) {
    let sam = common::user(&app, "sam@example.com", "editor,customer").await;
    let session = Session::sign_in(&app, &sam).await;
    let schema = app
        .get(format!("{MAIN}/schema"))
        .with_cookies_from(&session.login)
        .await;
    assert!(
        schema.json()["actor"]["personal_tokens"].is_object(),
        "{}",
        schema.text()
    );
    let (tag, etag) = tags(&app, &session).await;
    assert_eq!(tag, etag);
    revalidates(&app, &session, &tag).await;
}

async fn set_role(app: &Application, user: &User, role: &str) {
    let id = user.id;
    let role = role.to_owned();
    app.scope(async move || {
        laravel::db::table("users")
            .filter(laravel::db::col("id").eq(id))
            .update(laravel::db::Values::new().set("role", role))
            .await
    })
    .await
    .expect("role changed");
}
