//! What answers under `/vendor/backroom`, per app shape: the manifest's public files with their
//! encodings, ETags and caching; `404` with no cookie for everything else, the namespace root
//! included and never the root panel's shell; the app's own files in `public/vendor/backroom/`
//! still served.

use backroom::__wire::distribution::{CacheRule, Coding, FileEntry};
use laravel::http::Method;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

use crate::common;
use crate::m52_fixtures::{self as f, OVERRIDE_KIT, OVERRIDE_TXT, PREFIX, Shape};

const IMMUTABLE: &str = "public, max-age=31536000, immutable";

/// A `404` that sets no cookie and isn't a panel's shell.
#[track_caller]
fn assert_plain_404(reply: &TestResponse, what: &str) {
    assert_eq!(reply.status(), 404, "{what}: {}", reply.text());
    assert!(
        reply.header("set-cookie").is_none(),
        "{what} sets a cookie: {:?}",
        reply.headers()
    );
    assert!(
        !reply.text().contains("backroom-bootstrap"),
        "{what} is a shell: {}",
        reply.text()
    );
}

/// Each public file of the manifest, as the router serves it: every representation with its
/// type, ETag, length and caching, `HEAD`, `304`, and `immutable` only for a versioned file with
/// its own `?id=` or a content-hashed chunk, whatever its query. With `app_kit`, the kit is the app's own and is checked by [`app_kit_served`].
async fn public_files_served(app: &Application, app_kit: bool) {
    let manifest = f::manifest();
    for (url, file) in f::public_files(&manifest) {
        let FileEntry::Public {
            content_type,
            cache,
            size,
            sha256,
            id,
            encodings,
            ..
        } = &file
        else {
            unreachable!()
        };
        if app_kit && url == format!("{PREFIX}/kit/v1/kit.js") {
            continue;
        }
        let plain = match cache {
            CacheRule::Versioned => "no-cache",
            CacheRule::Revalidate => "public, no-cache",
            CacheRule::Immutable => IMMUTABLE,
        };
        let identity = app.get(&url).header("accept-encoding", "identity").await;
        assert_eq!(identity.status(), 200, "{url}: {}", identity.text());
        assert_eq!(identity.header("content-type"), Some(content_type.as_str()), "{url}");
        assert_eq!(identity.header("etag"), Some(format!("\"{id}\"").as_str()), "{url}");
        assert_eq!(
            identity.header("content-length"),
            Some(size.to_string().as_str()),
            "{url}"
        );
        assert_eq!(identity.header("content-encoding"), None, "{url}");
        assert_eq!(identity.header("cache-control"), Some(plain), "{url}");
        assert_eq!(identity.header("vary"), Some("Accept-Encoding"), "{url}");
        if content_type.starts_with("text/") {
            assert_eq!(&f::sha256_hex(identity.text().as_bytes()), sha256, "{url}: the body");
        }
        if *cache == CacheRule::Revalidate {
            assert_eq!(identity.header("x-content-type-options"), Some("nosniff"), "{url}");
        }
        for encoding in encodings {
            let coding = match encoding.coding {
                Coding::Br => "br",
                Coding::Gzip => "gzip",
            };
            let reply = app.get(&url).header("accept-encoding", coding).await;
            assert_eq!(reply.status(), 200, "{url} ({coding})");
            assert_eq!(reply.header("content-encoding"), Some(coding), "{url}");
            assert_eq!(
                reply.header("etag"),
                Some(format!("\"{}\"", encoding.id).as_str()),
                "{url} ({coding})"
            );
            assert_eq!(
                reply.header("content-length"),
                Some(encoding.size.to_string().as_str()),
                "{url} ({coding})"
            );
            assert_eq!(reply.header("content-type"), Some(content_type.as_str()), "{url}");
        }
        let head = app.request(Method::HEAD, &url).await;
        assert_eq!(head.status(), 200, "HEAD {url}");
        assert!(head.text().is_empty(), "HEAD {url} has a body");
        let fresh = app.get(&url).header("if-none-match", format!("\"{id}\"")).await;
        assert_eq!(fresh.status(), 304, "{url} revalidated");
        assert_eq!(fresh.header("etag"), Some(format!("\"{id}\"").as_str()), "{url}");
        let versioned = app.get(format!("{url}?id={id}")).await;
        assert_eq!(versioned.status(), 200, "{url}?id=");
        let expected = match cache {
            CacheRule::Versioned | CacheRule::Immutable => IMMUTABLE,
            CacheRule::Revalidate => "public, no-cache",
        };
        assert_eq!(versioned.header("cache-control"), Some(expected), "{url}?id=");
        let other = app.get(format!("{url}?id=0000000000000000")).await;
        assert_eq!(other.header("cache-control"), Some(plain), "{url} with another id");
    }
}

/// The app's kit in `public/vendor/backroom/kit/v1/kit.js` comes from backroom's kit route when it
/// is registered (its caching, `nosniff` and strong ETag), and from the static files otherwise.
async fn app_kit_served(app: &Application, by_backroom: bool) {
    let reply = app.get(format!("{PREFIX}/kit/v1/kit.js")).await;
    assert_eq!(reply.status(), 200, "{}", reply.text());
    assert_eq!(reply.text(), OVERRIDE_KIT);
    let etag = format!("\"{}\"", &f::sha256_hex(OVERRIDE_KIT.as_bytes())[..16]);
    let backroom = reply.header("cache-control") == Some("public, no-cache")
        && reply.header("x-content-type-options") == Some("nosniff")
        && reply.header("vary") == Some("Accept-Encoding")
        && reply.header("etag") == Some(etag.as_str());
    assert_eq!(backroom, by_backroom, "the kit's headers: {:?}", reply.headers());
}

/// Every path under the prefix that isn't a public file: the authoring files, the manifest, the
/// old stub, the raw siblings, unknown paths. With the override directory, `kit` is a directory of
/// the app's own, which the static files redirect to its slash form, as for any of the app's
/// directories.
fn hidden_paths(overrides: bool) -> Vec<String> {
    let manifest = f::manifest();
    let mut paths: Vec<String> = manifest
        .files
        .iter()
        .filter_map(|file| match file {
            FileEntry::Authoring { path, .. } => Some(format!("{PREFIX}/{}", path.trim_start_matches("authoring/"))),
            _ => None,
        })
        .collect();
    for (url, file) in f::public_files(&manifest) {
        if let FileEntry::Public { encodings, .. } = file {
            paths.extend(encodings.iter().map(|encoding| {
                let suffix = match encoding.coding {
                    Coding::Br => ".br",
                    Coding::Gzip => ".gz",
                };
                format!("{url}{suffix}")
            }));
        }
    }
    paths.extend(
        [
            "/index.html",
            "/distribution.json",
            "/unknown",
            "/app",
            "/app/",
            "/app/nested/app.js",
            "/kit/",
            "/kit/v2/kit.js",
            "/kit/v1/other.js",
            "/ext",
        ]
        .map(|path| format!("{PREFIX}{path}")),
    );
    if !overrides {
        paths.push(format!("{PREFIX}/kit"));
    }
    paths
}

/// What answers under the prefix for one app shape, with or without the app's own files there.
async fn paths_answer(app: &Application, shape: Shape, overrides: bool) {
    let ada = common::user(app, "ada@example.com", "admin").await;
    if shape.serves_the_browser() {
        public_files_served(app, overrides).await;
    } else {
        for (url, _) in f::public_files(&f::manifest()) {
            if overrides && url == format!("{PREFIX}/kit/v1/kit.js") {
                continue;
            }
            assert_plain_404(&app.get(&url).await, &url);
        }
    }
    for path in hidden_paths(overrides) {
        assert_plain_404(&app.get(&path).await, &path);
        assert_plain_404(&app.get(&path).acting_as(&ada).await, &format!("{path}, signed in"));
    }
    // The namespace root: never the shell, and never the static files' directory redirect.
    for path in [PREFIX.to_owned(), format!("{PREFIX}/")] {
        if shape.serves_the_browser() || !overrides {
            assert_plain_404(&app.get(&path).await, &path);
            assert_plain_404(&app.get(&path).acting_as(&ada).await, &format!("{path}, signed in"));
        } else {
            let reply = app.get(&path).acting_as(&ada).await;
            assert!(!reply.text().contains("backroom-bootstrap"), "{path}: {}", reply.text());
        }
    }
    if overrides {
        let own = app.get(format!("{PREFIX}/x.txt")).await;
        assert_eq!(own.status(), 200, "the app's own file: {}", own.text());
        assert_eq!(own.text(), OVERRIDE_TXT);
        app_kit_served(app, shape.serves_the_browser()).await;
        if !shape.serves_the_browser() {
            // Without backroom's routes, the static files answer the directory with a redirect.
            assert_eq!(app.get(PREFIX).await.status(), 307);
        }
    }
    if shape == Shape::Root {
        // The root panel's shell still answers every other path.
        let shell = app.get("/elsewhere").acting_as(&ada).await;
        assert_eq!(shell.status(), 200, "{}", shell.text());
        assert!(shell.text().contains("backroom-bootstrap"), "{}", shell.text());
    }
}

fn web() -> Application {
    f::production(f::web(), false)
}
fn web_overrides() -> Application {
    f::production(f::web(), true)
}
fn root() -> Application {
    f::production(f::root(), false)
}
fn root_overrides() -> Application {
    f::production(f::root(), true)
}
fn mixed_web_first() -> Application {
    f::production(f::mixed_web_first(), false)
}
fn mixed_web_first_overrides() -> Application {
    f::production(f::mixed_web_first(), true)
}
fn mixed_ops_first() -> Application {
    f::production(f::mixed_ops_first(), false)
}
fn mixed_ops_first_overrides() -> Application {
    f::production(f::mixed_ops_first(), true)
}
fn headless() -> Application {
    f::production(f::headless(), false)
}
fn headless_overrides() -> Application {
    f::production(f::headless(), true)
}

/// The router probe: with a root panel and the app's own files under the prefix, the prefix's
/// fallback answers only what neither a route nor a static file does, both forms of the
/// namespace root are `404` (not the static files' redirect, not the shell), the app's kit comes
/// from backroom's kit route, and every other path is still the root panel's.
#[laravel::test(app = root_overrides)]
async fn the_prefix_fallback_runs_after_routes_and_public_files(app: Application) {
    paths_answer(&app, Shape::Root, true).await;
}

#[laravel::test(app = root)]
async fn a_root_panel_never_answers_under_the_prefix(app: Application) {
    paths_answer(&app, Shape::Root, false).await;
}

#[laravel::test(app = web)]
async fn a_web_panel_serves_only_the_browser_files(app: Application) {
    paths_answer(&app, Shape::Web, false).await;
}

#[laravel::test(app = web_overrides)]
async fn a_web_panel_leaves_the_apps_own_files(app: Application) {
    paths_answer(&app, Shape::Web, true).await;
}

#[laravel::test(app = mixed_web_first)]
async fn a_mixed_app_web_first_serves_only_the_browser_files(app: Application) {
    paths_answer(&app, Shape::Mixed, false).await;
}

#[laravel::test(app = mixed_web_first_overrides)]
async fn a_mixed_app_web_first_leaves_the_apps_own_files(app: Application) {
    paths_answer(&app, Shape::Mixed, true).await;
}

#[laravel::test(app = mixed_ops_first)]
async fn a_mixed_app_ops_first_serves_only_the_browser_files(app: Application) {
    paths_answer(&app, Shape::Mixed, false).await;
}

#[laravel::test(app = mixed_ops_first_overrides)]
async fn a_mixed_app_ops_first_leaves_the_apps_own_files(app: Application) {
    paths_answer(&app, Shape::Mixed, true).await;
}

#[laravel::test(app = headless)]
async fn a_headless_app_serves_nothing_under_the_prefix(app: Application) {
    paths_answer(&app, Shape::Headless, false).await;
}

#[laravel::test(app = headless_overrides)]
async fn a_headless_app_leaves_the_prefix_to_the_static_files(app: Application) {
    paths_answer(&app, Shape::Headless, true).await;
}

/// Other spellings of the namespace root, and spellings of a path below it that the prefix's
/// routes can't see (an encoded letter or slash, doubled slashes, dot segments), signed in or not.
const ROOT_SPELLINGS: &[&str] = &[
    "/vendor/backroom//",
    "/vendor/backroom///",
    "/vendor/backroom/.",
    "/vendor/backroom/./",
    "/vendor/backroom/%2E",
    "/vendor/%62ackroom",
    "/vendor/%62ackroom/",
    "/vendor//backroom/",
    "/vendor/backroom%2F",
    "/vendor/backroom%2Fx",
    "/vendor/%62ackroom/x.txt",
    "//vendor/backroom/",
    "//vendor/backroom/x",
];

async fn root_spellings_answer(app: &Application, overrides: bool) {
    let ada = common::user(app, "ada@example.com", "admin").await;
    for path in ROOT_SPELLINGS.iter().copied().chain(["/vendor/backroom//x"]) {
        assert_plain_404(&app.get(path).await, path);
        assert_plain_404(&app.get(path).acting_as(&ada).await, &format!("{path}, signed in"));
    }
    if overrides {
        // The app's own files below the directory still win, as written and with an encoded name.
        for path in [format!("{PREFIX}/x.txt"), format!("{PREFIX}/x%2Etxt")] {
            let own = app.get(&path).await;
            assert_eq!(own.status(), 200, "{path}: {}", own.text());
            assert_eq!(own.text(), OVERRIDE_TXT, "{path}");
        }
        app_kit_served(app, true).await;
    }
}

#[laravel::test(app = root_overrides)]
async fn a_root_panel_answers_every_spelling_of_the_prefix_with_its_files(app: Application) {
    root_spellings_answer(&app, true).await;
}

#[laravel::test(app = root)]
async fn a_root_panel_answers_every_spelling_of_the_prefix(app: Application) {
    root_spellings_answer(&app, false).await;
}

#[laravel::test(app = web_overrides)]
async fn a_web_panel_answers_every_spelling_of_the_prefix(app: Application) {
    root_spellings_answer(&app, true).await;
}

/// Without a root panel or the app's own directory there is no guard, and the prefix's fallback
/// and laravel's own `404` answer every spelling alike.
#[laravel::test(app = web)]
async fn a_web_panel_without_its_own_files_answers_every_spelling_of_the_prefix(app: Application) {
    root_spellings_answer(&app, false).await;
}
