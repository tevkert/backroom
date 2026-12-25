//! `GET {apiBase}/banner`: the provider's banner for the session's person, its checks
//! (each failure drops the banner or its link, never the reply), the 2-second bound, its own ETag
//! and the `404`s.

use std::time::{Duration, Instant};

use crate::common::{self, User};
use backroom::prelude::*;
use backroom::{Banner, Tone};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/admin/api/v2";

/// The banner each test role gets.
async fn banner(ctx: &AdminContext) -> backroom::Result<Option<Banner>> {
    let role = |name: &str| ctx.actor.has_role(name);
    Ok(if role("admin") {
        Some(
            Banner::new("maint-1", Tone::Warning, "Maintenance **Sunday**.")
                .link("Status page", "https://status.example.com"),
        )
    } else if role("pinned") {
        Some(Banner::new("pinned", Tone::Critical, "Read-only tonight.").persistent())
    } else if role("badid") {
        Some(Banner::new("not ok", Tone::Info, "Hello."))
    } else if role("longmsg") {
        Some(Banner::new("long", Tone::Info, "x".repeat(501)))
    } else if role("badlink") {
        Some(Banner::new("link", Tone::Info, "Hello.").link("Click", "javascript:alert(1)"))
    } else if role("slow") {
        tokio::time::sleep(Duration::from_secs(5)).await;
        Some(Banner::new("slow", Tone::Info, "Late."))
    } else if role("err") {
        return Err(BackroomError::Internal("the banner store is down".to_owned()));
    } else if role("panic") {
        panic!("a banner provider bug");
    } else {
        None
    })
}

fn app() -> Application {
    common::configure_with(common::panel().banner(banner)).create()
}

async fn get(app: &Application, user: &User) -> (u16, Value, Option<String>) {
    let response = app.get(format!("{API}/banner")).acting_as(user).await;
    let status = response.status().as_u16();
    let etag = response.header("etag").map(str::to_owned);
    let body = if status == 200 { response.json() } else { Value::Null };
    (status, body, etag)
}

/// The reply's shape, and `has_banner`.
#[laravel::test(app = app)]
async fn the_banner_has_its_own_endpoint(app: Application) {
    let admin = common::user(&app, "admin@example.com", "admin").await;
    let (status, body, etag) = get(&app, &admin).await;
    assert_eq!(status, 200);
    assert_eq!(
        body,
        json!({ "banner": {
            "id": "maint-1",
            "tone": "warning",
            "message": "Maintenance **Sunday**.",
            "link": { "label": "Status page", "href": "https://status.example.com" },
            "dismissible": true,
        } })
    );
    assert!(etag.is_some());
    let schema = app.get(format!("{API}/schema")).acting_as(&admin).await.json();
    assert_eq!(schema["panel"]["has_banner"], true);

    let pinned = common::user(&app, "pinned@example.com", "pinned").await;
    let (_, body, _) = get(&app, &pinned).await;
    assert_eq!(body["banner"]["dismissible"], false, "{body}");
    assert_eq!(body["banner"]["tone"], "critical", "{body}");
    let nobody = common::user(&app, "plain@example.com", "editor").await;
    assert_eq!(get(&app, &nobody).await.1, json!({ "banner": null }));
}

#[laravel::test(app = app)]
async fn an_unchanged_banner_is_not_modified(app: Application) {
    let admin = common::user(&app, "admin@example.com", "admin").await;
    let (_, _, etag) = get(&app, &admin).await;
    let etag = etag.expect("an ETag");
    let again = app
        .get(format!("{API}/banner"))
        .acting_as(&admin)
        .header("if-none-match", &etag)
        .await;
    assert_eq!(again.status(), 304);
    assert_eq!(again.header("cache-control"), Some("private, no-cache"));
    // The weak form a compressing proxy hands the browser, in a list: the same banner.
    let weak = app
        .get(format!("{API}/banner"))
        .acting_as(&admin)
        .header("if-none-match", format!("\"other\", W/{etag}"))
        .await;
    assert_eq!(weak.status(), 304);
    assert_eq!(weak.header("etag"), Some(etag.as_str()));
    // Another person's banner is another body.
    let pinned = common::user(&app, "pinned@example.com", "pinned").await;
    let other = app
        .get(format!("{API}/banner"))
        .acting_as(&pinned)
        .header("if-none-match", &etag)
        .await;
    assert_eq!(other.status(), 200);
}

#[laravel::test(app = app)]
async fn a_banner_out_of_bounds_is_dropped(app: Application) {
    for role in ["badid", "longmsg"] {
        let user = common::user(&app, &format!("{role}@example.com"), role).await;
        assert_eq!(get(&app, &user).await.1, json!({ "banner": null }), "{role}");
    }
    let user = common::user(&app, "badlink@example.com", "badlink").await;
    let (_, body, _) = get(&app, &user).await;
    assert_eq!(body["banner"]["id"], "link", "{body}");
    assert_eq!(body["banner"]["link"], Value::Null, "{body}");
}

/// A slow, failing or panicking provider gives no banner, within the bound.
#[laravel::test(app = app)]
async fn a_failing_provider_never_fails_the_reply(app: Application) {
    for role in ["err", "panic", "slow"] {
        let user = common::user(&app, &format!("{role}@example.com"), role).await;
        let started = Instant::now();
        let (status, body, _) = get(&app, &user).await;
        assert_eq!(status, 200, "{role}");
        assert_eq!(body, json!({ "banner": null }), "{role}");
        assert!(
            started.elapsed() < Duration::from_secs(4),
            "{role}: {:?}",
            started.elapsed()
        );
    }
}

/// No provider, and never on the Bearer API.
#[laravel::test(app = common::create)]
async fn without_a_provider_there_is_no_banner(app: Application) {
    let admin = common::user(&app, "admin@example.com", "admin").await;
    let (status, _, _) = get(&app, &admin).await;
    assert_eq!(status, 404);
    let schema = app.get(format!("{API}/schema")).acting_as(&admin).await.json();
    assert_eq!(schema["panel"]["has_banner"], false);
}

#[laravel::test(app = app)]
async fn the_bearer_api_has_no_banner(app: Application) {
    let raw = common::token(&app, "user:ops", ActorKind::Human, &["admin"]).await;
    app.get("/api/admin/v2/banner").token(&raw).await.assert_not_found();
}

/// The shell page's bootstrap, as `user` loads it.
async fn shell_bootstrap(app: &Application, user: &User) -> Value {
    let login = app.post(format!("/test-login/{}", user.id)).await;
    login.assert_ok();
    let shell = app.get("/admin").with_cookies_from(&login).await;
    shell.assert_ok();
    let html = shell.text();
    let marker = "id=\"backroom-bootstrap\">";
    let start = html.find(marker).expect("the bootstrap") + marker.len();
    let end = start + html[start..].find("</script>").expect("its end");
    serde_json::from_str(&html[start..end]).expect("bootstrap JSON")
}

/// The page carries the banner `GET /banner` would answer, with its `ETag`, so the SPA paints it
/// in its first frame instead of pushing the page down when the read answers.
#[laravel::test(app = app)]
async fn the_shell_page_carries_the_first_banner(app: Application) {
    let admin = common::user(&app, "admin@example.com", "admin").await;
    let (_, body, etag) = get(&app, &admin).await;
    let bootstrap = shell_bootstrap(&app, &admin).await;
    assert_eq!(bootstrap["banner"]["body"], body, "{bootstrap}");
    assert_eq!(
        bootstrap["banner"]["etag"].as_str(),
        etag.as_deref(),
        "the endpoint's own ETag"
    );

    let nobody = common::user(&app, "plain@example.com", "editor").await;
    let bootstrap = shell_bootstrap(&app, &nobody).await;
    assert_eq!(bootstrap["banner"]["body"], json!({ "banner": null }), "{bootstrap}");
}

#[laravel::test(app = common::create)]
async fn without_a_provider_the_shell_page_has_no_banner(app: Application) {
    let admin = common::user(&app, "admin@example.com", "admin").await;
    let bootstrap = shell_bootstrap(&app, &admin).await;
    assert!(bootstrap.get("banner").is_none(), "{bootstrap}");
}
