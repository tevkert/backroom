//! Every URL the real shell and the stylesheet name under `/vendor/backroom` resolves through the
//! router, with the manifest's id; an app's own `app.js` is linked by its hash and served as it is;
//! the generated extension config imports the kit by the manifest's URL.

use std::collections::BTreeMap;

use backroom::__wire::distribution::FileEntry;
use laravel::testing::prelude::*;

use crate::common;
use crate::m52_fixtures::{self as f, PREFIX};

fn production() -> Application {
    f::production(f::web(), false)
}

/// The manifest's public files' ids by URL.
fn ids() -> BTreeMap<String, String> {
    f::public_files(&f::manifest())
        .into_iter()
        .map(|(url, file)| match file {
            FileEntry::Public { id, .. } => (url, id),
            _ => unreachable!(),
        })
        .collect()
}

/// `target` resolves through the router, and its `?id=` (if any) is the manifest's for that file.
async fn resolves(app: &Application, from: &str, target: &str, ids: &BTreeMap<String, String>) {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let id = ids
        .get(path)
        .unwrap_or_else(|| panic!("{from} names {target}, which the manifest doesn't list"));
    if let Some(given) = query.split('&').find_map(|pair| pair.strip_prefix("id=")) {
        assert_eq!(given, id, "{from} names {target} with another file's id");
    }
    let reply = app.get(target).await;
    assert_eq!(reply.status(), 200, "{from} names {target}: {}", reply.text());
}

/// `name="…"` values in `html` that start with the prefix.
fn attributes(html: &str, name: &str) -> Vec<String> {
    let marker = format!(" {name}=\"");
    html.match_indices(&marker)
        .filter_map(|(at, _)| {
            let start = at + marker.len();
            let end = start + html[start..].find('"')?;
            Some(html[start..end].replace("&amp;", "&"))
        })
        .filter(|value| value.starts_with(&format!("{PREFIX}/")))
        .collect()
}

#[laravel::test(app = production)]
async fn every_shell_and_stylesheet_reference_resolves(app: Application) {
    let manifest = f::manifest();
    let ids = ids();
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let html = app.get("/admin").acting_as(&ada).await.text();
    let mut named = attributes(&html, "href");
    named.extend(attributes(&html, "src"));
    for entry in [&manifest.entries.script, &manifest.entries.stylesheet] {
        let url = format!("{PREFIX}/{}", entry.trim_start_matches("public/"));
        assert!(
            named.iter().any(|target| target.starts_with(&format!("{url}?id="))),
            "the shell doesn't link {url}: {html}"
        );
    }
    for target in &named {
        resolves(&app, "the shell", target, &ids).await;
    }
    let css_url = format!("{PREFIX}/{}", manifest.entries.stylesheet.trim_start_matches("public/"));
    let css = app.get(&css_url).header("accept-encoding", "identity").await.text();
    let fonts: Vec<&str> = css
        .match_indices("url(")
        .filter_map(|(at, _)| {
            let start = at + "url(".len();
            let end = start + css[start..].find(')')?;
            Some(css[start..end].trim_matches(['"', '\'']))
        })
        .filter(|target| !target.starts_with("data:"))
        .collect();
    assert!(!fonts.is_empty(), "app.css names no font");
    for target in fonts {
        assert!(target.starts_with(&format!("{PREFIX}/")), "app.css names {target}");
        resolves(&app, "app.css", target, &ids).await;
    }
}

/// An `app.js` of the app's own is linked by its own hash and served as it is, uncompressed even
/// when the browser asks for Brotli.
#[laravel::test]
async fn an_apps_own_bundle_is_linked_by_its_hash() {
    f::manifest();
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("public/vendor/backroom/app");
    std::fs::create_dir_all(&dir).expect("mkdir");
    let own = "console.log('the app\\'s own bundle')\n";
    std::fs::write(dir.join("app.js"), own).expect("write");
    let base = tmp.path().to_str().expect("UTF-8").to_owned();
    let app = common::configure_panels(vec![common::panel()])
        .with_envs([("APP_BASE_PATH", base.as_str()), ("APP_DEBUG", "false")])
        .create();
    let admin = common::user(&app, "admin@example.com", "admin").await;
    let html = app.get("/admin").acting_as(&admin).await.text();
    let hash = &f::sha256_hex(own.as_bytes())[..16];
    let url = format!("{PREFIX}/app/app.js?id={hash}");
    assert!(html.contains(&format!("src=\"{url}\"")), "{html}");
    let reply = app.get(&url).header("accept-encoding", "br, gzip").await;
    assert_eq!(reply.status(), 200);
    assert_eq!(reply.header("content-encoding"), None);
    assert_eq!(
        reply.header("cache-control"),
        Some("public, max-age=31536000, immutable")
    );
    assert_eq!(reply.text(), own);
}

/// The extension config the generator writes maps the kit's URL, which is the manifest's.
#[test]
fn the_generated_config_maps_the_kits_url() {
    let manifest = f::manifest();
    let kit = format!("{PREFIX}/{}", manifest.entries.kit.trim_start_matches("public/"));
    let template = std::fs::read_to_string(f::crate_dir().join("src/generate/templates/jsconfig.json"))
        .expect("the jsconfig template");
    assert!(template.contains(&format!("\"{kit}\"")), "{template}");
}
