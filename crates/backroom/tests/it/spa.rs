//! The embedded SPA — no Node at `cargo build` time; hashed, immutable, ETag'd assets.

use crate::common;

use crate::common::user;
use laravel::testing::prelude::*;

fn bundle_built() -> bool {
    let built = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("dist/app/app.js")
        .exists();
    if !built {
        eprintln!("skipping: build the SPA first (`npm ci && npm run build` in ui/)");
    }
    built
}

/// The app's core chunk, as the shell preloads it: the code `app.js` imports at once, by its
/// content-hashed name.
fn core_url(html: &str) -> String {
    let marker = "<link rel=\"modulepreload\" href=\"/vendor/backroom/app/core-";
    let start =
        html.find(marker).expect("the shell preloads the core chunk") + "<link rel=\"modulepreload\" href=\"".len();
    let end = html[start..].find('"').expect("closing quote");
    html[start..start + end].to_owned()
}

/// The `?id=` URL of `file` in the shell's HTML.
fn asset_url(html: &str, file: &str) -> String {
    let start = html
        .find(&format!("/vendor/backroom/app/{file}?id="))
        .expect("asset link");
    let end = html[start..].find('"').expect("closing quote");
    html[start..start + end].to_owned()
}

// Production settings: a debug app serves the bundle from disk, which the shell never preloads.
#[laravel::test(app = prod_debug_off_app)]
async fn the_built_spa_is_served_with_immutable_hashed_assets(app: Application) {
    if !bundle_built() {
        assert!(std::env::var_os("CI").is_none(), "CI must build ui/ before cargo test");
        eprintln!("skipped: ui/ is not built");
        return;
    }
    let admin = user(&app, "admin@example.com", "admin").await;
    let shell = app.get("/admin/resources/articles").acting_as(&admin).await;
    shell
        .assert_ok()
        .assert_header("cache-control", "private, no-store")
        .assert_see("<script type=\"application/json\" id=\"backroom-bootstrap\">")
        .assert_see("<meta name=\"robots\" content=\"noindex, nofollow\">")
        // A text-free spinner until the first render, named by `loadingLabel`.
        .assert_see("<div id=\"root\"><div class=\"br-boot\" role=\"status\" aria-label=\"Loading ")
        .assert_see("…\"><span class=\"br-boot-spinner\"></span></div></div>");
    let html = shell.text();
    common::bootstrap_of(&html);

    for (file, content_type) in [("app.js", "javascript"), ("app.css", "text/css")] {
        let url = asset_url(&html, file);
        let asset = app.get(&url).await;
        asset
            .assert_ok()
            .assert_header("cache-control", "public, max-age=31536000, immutable");
        assert!(
            asset.header("content-type").unwrap_or_default().contains(content_type),
            "{file}"
        );
        let etag = asset.header("etag").expect("etag").to_owned();
        app.get(&url).header("if-none-match", &etag).await.assert_status(304);
    }
    // `app.js` is the entry; the app itself is in the core chunk it imports, cached for good
    // under its content-hashed name whatever the query.
    let entry = app.get(asset_url(&html, "app.js")).await.text();
    let core = core_url(&html);
    let chunk = core.rsplit('/').next().expect("a file name");
    assert!(entry.contains(chunk), "the entry imports the preloaded core: {entry}");
    let js = app.get(&core).await;
    js.assert_ok()
        .assert_header("cache-control", "public, max-age=31536000, immutable");
    assert!(
        js.text().contains("backroom-bootstrap"),
        "the bundle reads the bootstrap element"
    );
}

/// The webfont: preloaded by the shell at the very URL the stylesheet loads it from, served as
/// `font/woff2` with `immutable` caching, as it is (a woff2 is compressed already), and only the
/// subsets the page's language needs are preloaded.
#[laravel::test(app = prod_debug_off_app)]
async fn the_webfont_is_preloaded_and_served_as_an_immutable_woff2(app: Application) {
    if !bundle_built() {
        assert!(std::env::var_os("CI").is_none(), "CI must build ui/ before cargo test");
        eprintln!("skipped: ui/ is not built");
        return;
    }
    let admin = user(&app, "admin@example.com", "admin").await;
    let html = app.get("/admin").acting_as(&admin).await.assert_ok().text();
    let latin = asset_url(&html, "inter-latin.woff2");
    assert!(
        html.contains(&format!(
            "<link rel=\"preload\" href=\"{latin}\" as=\"font\" type=\"font/woff2\" crossorigin>"
        )),
        "{html}"
    );
    assert!(
        !html.contains("inter-cyrillic.woff2"),
        "an English page doesn't preload the Cyrillic face: {html}"
    );
    let css = app.get(asset_url(&html, "app.css")).await.assert_ok().text();
    assert!(
        css.contains(&format!("url({latin})")),
        "the stylesheet loads the preloaded URL"
    );
    let start = css
        .find("/vendor/backroom/app/inter-cyrillic.woff2?id=")
        .expect("the Cyrillic face");
    let cyrillic = &css[start..start + css[start..].find(')').expect("url end")];

    for url in [latin.as_str(), cyrillic] {
        let font = app.get(url).header("accept-encoding", "gzip, br").await;
        font.assert_ok()
            .assert_header("content-type", "font/woff2")
            .assert_header("cache-control", "public, max-age=31536000, immutable");
        assert_eq!(font.header("content-encoding"), None, "{url}");
        // The woff2 signature (the rest is binary).
        assert!(font.text().starts_with("wOF2"), "{url} is a woff2");
        let etag = font.header("etag").expect("etag").to_owned();
        app.get(url).header("if-none-match", &etag).await.assert_status(304);
    }
}

fn prod_debug_off_app() -> Application {
    common::configure().with_envs([("APP_DEBUG", "false")]).create()
}

#[laravel::test(app = prod_debug_off_app)]
async fn built_spa_assets_negotiate_brotli_gzip_and_identity(app: Application) {
    if !bundle_built() {
        assert!(std::env::var_os("CI").is_none(), "CI must build ui/ before cargo test");
        eprintln!("skipped: ui/ is not built");
        return;
    }
    let admin = user(&app, "admin@example.com", "admin").await;
    let html = app.get("/admin").acting_as(&admin).await.assert_ok().text();
    // The core chunk: the bulk of the app, served like every precompressed file.
    let url = core_url(&html);
    let chunk = url.rsplit('/').next().expect("a file name").to_owned();

    let content_len = |res: &laravel::testing::TestResponse| -> usize {
        res.header("content-length")
            .expect("content-length")
            .parse()
            .expect("numeric content-length")
    };
    let compressed_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("dist-compressed/app");
    let br_path = compressed_dir.join(format!("{chunk}.br"));
    let gz_path = compressed_dir.join(format!("{chunk}.gz"));
    if !br_path.exists() || !gz_path.exists() {
        assert!(std::env::var_os("CI").is_none(), "CI must build compressed SPA assets");
        eprintln!("skipped: compressed SPA assets are not built");
        return;
    }
    let br_disk = std::fs::read(&br_path).expect("the chunk's .br");
    let gz_disk = std::fs::read(&gz_path).expect("the chunk's .gz");
    assert_eq!(&gz_disk[..2], &[0x1f, 0x8b], "valid gzip magic header");

    // Raw / identity (no Accept-Encoding header)
    let raw = app.get(&url).await;
    raw.assert_ok();
    assert_eq!(raw.header("content-encoding"), None);
    assert_eq!(raw.header("vary"), Some("Accept-Encoding"));
    let raw_etag = raw.header("etag").expect("raw etag").to_owned();
    let raw_len = content_len(&raw);
    app.get(&url)
        .header("if-none-match", &raw_etag)
        .await
        .assert_status(304)
        .assert_header("vary", "Accept-Encoding");

    // Brotli preferred when both br and gzip are accepted
    let br = app.get(&url).header("accept-encoding", "gzip, deflate, br").await;
    br.assert_ok();
    assert_eq!(br.header("content-encoding"), Some("br"));
    assert_eq!(br.header("vary"), Some("Accept-Encoding"));
    assert_eq!(br.header("cache-control"), Some("public, max-age=31536000, immutable"));
    let br_etag = br.header("etag").expect("br etag").to_owned();
    assert_ne!(br_etag, raw_etag, "ETag must vary per content-encoding");
    assert_eq!(content_len(&br), br_disk.len());
    assert!(
        br_disk.len() < raw_len / 2,
        "brotli ({}) should be well under half of raw ({raw_len})",
        br_disk.len()
    );
    app.get(&url)
        .header("accept-encoding", "br")
        .header("if-none-match", &br_etag)
        .await
        .assert_status(304)
        .assert_header("vary", "Accept-Encoding");

    // HEAD preserves negotiated headers with empty body
    let head = app
        .request(laravel::http::Method::HEAD, &url)
        .header("accept-encoding", "br")
        .await;
    head.assert_ok();
    assert_eq!(head.header("content-encoding"), Some("br"));
    assert_eq!(head.header("etag"), Some(br_etag.as_str()));
    assert_eq!(head.header("vary"), Some("Accept-Encoding"));
    assert_eq!(content_len(&head), br_disk.len());
    assert!(head.text().is_empty());

    // Gzip fallback when br is excluded, plus 304 on gzip
    let gz = app.get(&url).header("accept-encoding", "br;q=0, gzip").await;
    gz.assert_ok();
    assert_eq!(gz.header("content-encoding"), Some("gzip"));
    assert_eq!(gz.header("vary"), Some("Accept-Encoding"));
    let gz_etag = gz.header("etag").expect("gz etag").to_owned();
    assert_ne!(gz_etag, br_etag);
    assert_ne!(gz_etag, raw_etag);
    assert_eq!(content_len(&gz), gz_disk.len());
    assert!(gz_disk.len() < raw_len / 2);
    app.get(&url)
        .header("accept-encoding", "br;q=0, gzip")
        .header("if-none-match", &gz_etag)
        .await
        .assert_status(304)
        .assert_header("vary", "Accept-Encoding");

    // Explicit refusal of all encodings returns 406 Not Acceptable
    app.get(&url)
        .header("accept-encoding", "*;q=0")
        .await
        .assert_status(406)
        .assert_header("vary", "Accept-Encoding");

    // Compressed siblings are never exposed directly, even via percent-encoded paths
    app.get("/vendor/backroom/app/app.js.br").await.assert_not_found();
    app.get("/vendor/backroom/app/app.js.gz").await.assert_not_found();
    app.get("/vendor/backroom/%61pp/app.js.br").await.assert_not_found();
    app.get(format!("{url}.br")).await.assert_not_found();
    app.get(format!("{url}.gz")).await.assert_not_found();
}

#[laravel::test]
async fn app_override_in_public_vendor_wins_and_matches_shell_hash() {
    if !bundle_built() {
        return;
    }
    let tmp = tempfile::tempdir().expect("tempdir");
    let override_dir = tmp.path().join("public/vendor/backroom/app");
    std::fs::create_dir_all(&override_dir).expect("mkdir");
    let custom_css = "/* custom-override-css */ body { color: red; }";
    std::fs::write(override_dir.join("app.css"), custom_css).expect("write override");

    let base = tmp.path().to_str().expect("utf8 path").to_owned();
    let app = common::configure()
        .with_envs([("APP_BASE_PATH", base.as_str())])
        .create();
    let admin = user(&app, "admin@example.com", "admin").await;
    let html = app.get("/admin").acting_as(&admin).await.assert_ok().text();
    let css_url = asset_url(&html, "app.css");

    // Even when the client asks for br/gzip, the app override is served uncompressed with matching hash
    let res = app.get(&css_url).header("accept-encoding", "br, gzip").await;
    res.assert_ok()
        .assert_header("cache-control", "public, max-age=31536000, immutable")
        .assert_header("vary", "Accept-Encoding");
    assert_eq!(res.header("content-encoding"), None);
    assert_eq!(res.text(), custom_css);
}

/// Sets the request's CSP nonce, as an app with a strict policy does.
#[laravel::http::middleware]
async fn csp(request: laravel::http::Request, next: laravel::http::Next) -> laravel::http::Response {
    laravel::view::use_csp_nonce("t3stn0nce");
    next.run(request).await
}

fn csp_app() -> Application {
    common::configure()
        .with_middleware(|middleware, _| {
            middleware.append(csp);
        })
        .create()
}

#[laravel::test(app = csp_app)]
async fn every_script_in_the_shell_carries_the_apps_csp_nonce(app: Application) {
    let admin = user(&app, "admin@example.com", "admin").await;
    let html = app.get("/admin").acting_as(&admin).await.assert_ok().text();
    for (index, _) in html.match_indices("<script") {
        let tag = &html[index..index + html[index..].find('>').expect("tag end")];
        assert!(
            tag.contains("type=\"application/json\"") || tag.contains("nonce=\"t3stn0nce\""),
            "{tag}"
        );
    }
    assert!(html.contains("nonce=\"t3stn0nce\""), "{html}");
    if bundle_built() {
        let start = html.find("<link rel=\"stylesheet\"").expect("the stylesheet");
        let tag = &html[start..start + html[start..].find('>').expect("tag end")];
        assert!(tag.contains("nonce=\"t3stn0nce\""), "{tag}");
    }
}

fn at_the_root() -> Application {
    common::configure_with(common::panel().web_path("/")).create()
}

/// A panel at `/` answers every path: the address an Inertia visit is sent to stays on this site.
#[laravel::test(app = at_the_root)]
async fn an_inertia_visit_to_a_root_panel_stays_on_its_origin(app: Application) {
    for (path, location) in [
        ("/", "/"),
        ("/resources/articles?view=all", "/resources/articles?view=all"),
        ("//evil.example/x", "/evil.example/x"),
    ] {
        let reply = app.get(path).header("x-inertia", "true").await;
        assert_eq!(reply.status(), 409, "{path}");
        assert_eq!(reply.header("x-inertia-location"), Some(location), "{path}");
    }
    // What isn't a page stays `404`.
    let probe = app.get("/.well-known/x").header("x-inertia", "true").await;
    assert_eq!(probe.status(), 404);
}
