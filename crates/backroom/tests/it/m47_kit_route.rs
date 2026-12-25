//! The extension kit's route: the module every element imports, at a path that never moves.

use crate::common;
use laravel::testing::prelude::*;

const KIT: &str = "/vendor/backroom/kit/v1/kit.js";

/// Fails unless `ui/` built the kit: a test that needs it never passes without having run.
pub(crate) fn require_kit() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let built = dir.join("dist/kit/v1/kit.js").exists() && dir.join("dist-compressed/kit/v1/kit.js.br").exists();
    assert!(
        built,
        "the extension kit isn't built: run `npm run build` in ui/ before these tests"
    );
}

fn prod_app() -> Application {
    common::configure().with_envs([("APP_DEBUG", "false")]).create()
}

#[laravel::test(app = prod_app)]
async fn the_kit_is_served_revalidated_never_immutable(app: Application) {
    require_kit();
    let disk =
        std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("dist/kit/v1/kit.js")).expect("kit.js");
    let raw = app.get(KIT).await;
    raw.assert_ok()
        .assert_header("content-type", "text/javascript; charset=utf-8")
        .assert_header("x-content-type-options", "nosniff")
        .assert_header("cache-control", "public, no-cache")
        .assert_header("vary", "Accept-Encoding");
    assert_eq!(raw.header("content-encoding"), None);
    assert_eq!(raw.header("set-cookie"), None, "no session on the kit's route");
    assert_eq!(raw.text().as_bytes(), disk.as_slice());
    let etag = raw.header("etag").expect("etag").to_owned();
    assert!(
        etag.starts_with('"') && !etag.starts_with("W/"),
        "a strong ETag: {etag}"
    );

    let br = app.get(KIT).header("accept-encoding", "br").await;
    br.assert_ok()
        .assert_header("content-encoding", "br")
        .assert_header("cache-control", "public, no-cache");
    assert_ne!(
        br.header("etag").expect("br etag"),
        etag,
        "each representation has its own ETag"
    );

    app.get(KIT)
        .header("if-none-match", &etag)
        .await
        .assert_status(304)
        .assert_header("vary", "Accept-Encoding");
    let head = app.request(laravel::http::Method::HEAD, KIT).await;
    head.assert_ok();
    assert!(head.text().is_empty(), "HEAD has no body");

    // A `?id=` changes nothing: the path is the contract, so it never becomes immutable.
    let hash = etag.trim_matches('"');
    app.get(format!("{KIT}?id={hash}"))
        .await
        .assert_ok()
        .assert_header("cache-control", "public, no-cache");
    app.get(format!("{KIT}?id=anything"))
        .await
        .assert_ok()
        .assert_header("cache-control", "public, no-cache");

    app.get("/vendor/backroom/kit/v2/kit.js").await.assert_not_found();
    app.get("/vendor/backroom/kit/v1/other.js").await.assert_not_found();
}

#[laravel::test]
async fn an_override_in_public_vendor_wins_uncompressed() {
    require_kit();
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("public/vendor/backroom/kit/v1");
    std::fs::create_dir_all(&dir).expect("mkdir");
    let custom = "export const patched = true\n";
    std::fs::write(dir.join("kit.js"), custom).expect("write override");
    let base = tmp.path().to_str().expect("utf8 path").to_owned();
    let app = common::configure()
        .with_envs([("APP_BASE_PATH", base.as_str()), ("APP_DEBUG", "false")])
        .create();
    let res = app.get(KIT).header("accept-encoding", "br, gzip").await;
    res.assert_ok().assert_header("cache-control", "public, no-cache");
    assert_eq!(res.header("content-encoding"), None);
    assert_eq!(res.text(), custom);
}
