//! The distribution manifest the crate embeds describes exactly the embedded files, names the wire
//! contract and the kit ABI this backroom speaks, and its snippets' CSP hashes allow the scripts the
//! shell inlines.

use std::collections::BTreeSet;
use std::path::Path;

use backroom::__wire::distribution::FileEntry;
use base64::Engine;
use laravel::testing::prelude::*;
use sha2::Digest;

use crate::common;
use crate::m52_fixtures::{self as f, PREFIX};

/// Every file under `root`, relative to the crate directory with `/`.
fn walk(root: &Path, out: &mut BTreeSet<String>) {
    for entry in std::fs::read_dir(root).expect("a directory").flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk(&path, out);
        } else {
            let rel = path.strip_prefix(f::crate_dir()).expect("under the crate");
            out.insert(rel.to_str().expect("UTF-8").replace('\\', "/"));
        }
    }
}

#[track_caller]
fn assert_file(rel: &str, size: u64, sha256: &str) {
    let bytes = std::fs::read(f::crate_dir().join(rel)).unwrap_or_else(|_| panic!("{rel} is missing"));
    assert_eq!(bytes.len() as u64, size, "{rel}: size");
    assert_eq!(f::sha256_hex(&bytes), sha256, "{rel}: sha256");
}

/// Each public and authoring file is in `dist/` at its path and each encoding in
/// `dist-compressed/`, byte for byte; the embedding files whose source is in the crate match it;
/// and the two directories hold nothing else.
#[test]
fn the_manifest_describes_exactly_the_embedded_files() {
    let manifest = f::manifest();
    assert_eq!(manifest.format, 1);
    assert_eq!(manifest.asset_prefix, PREFIX);
    let mut expected = BTreeSet::from(["dist/distribution.json".to_owned()]);
    for file in &manifest.files {
        match file {
            FileEntry::Public {
                path,
                url,
                size,
                sha256,
                encodings,
                ..
            } => {
                let rel = path.strip_prefix("public/").expect("under public/");
                assert_eq!(url, &format!("{PREFIX}/{rel}"));
                assert_file(&format!("dist/{rel}"), *size, sha256);
                expected.insert(format!("dist/{rel}"));
                for encoding in encodings {
                    let sibling = encoding.path.strip_prefix("public/").expect("under public/");
                    assert_file(&format!("dist-compressed/{sibling}"), encoding.size, &encoding.sha256);
                    expected.insert(format!("dist-compressed/{sibling}"));
                }
            }
            FileEntry::Authoring { path, size, sha256, .. } => {
                let rel = path.strip_prefix("authoring/").expect("under authoring/");
                assert_file(&format!("dist/{rel}"), *size, sha256);
                expected.insert(format!("dist/{rel}"));
            }
            FileEntry::Embedding { path, size, sha256, .. } => {
                let source = match path.as_str() {
                    "embed/theme.js" => "src/http/shell/theme.js",
                    "embed/schema-prefetch.js" => "src/http/shell/schema-prefetch.js",
                    "embed/shell.example.html" => "src/http/shell/example.html",
                    "embed/lang/en.json" => "lang/panel/en.json",
                    _ => continue,
                };
                assert_file(source, *size, sha256);
            }
        }
    }
    let mut on_disk = BTreeSet::new();
    walk(&f::crate_dir().join("dist"), &mut on_disk);
    walk(&f::crate_dir().join("dist-compressed"), &mut on_disk);
    on_disk.retain(|rel| !rel.ends_with("/.gitkeep"));
    assert_eq!(
        on_disk, expected,
        "dist/ and dist-compressed/ hold the manifest's files and nothing else"
    );
}

/// The distribution was built against the wire contract this checkout describes.
#[test]
fn the_manifest_names_this_wire_contract() {
    let bundle = f::crate_dir().join("../../ui/src/api/contract.schema.json");
    let bytes = std::fs::read(&bundle).expect("the committed wire contract");
    assert!(
        f::manifest().protocol.contract == format!("sha256:{}", f::sha256_hex(&bytes)),
        "the distribution was built against another wire contract: run `npm run build` in `ui/`"
    );
}

/// The kit speaks the extension ABI this backroom checks extensions against.
#[test]
fn the_kit_speaks_this_abi() {
    assert_eq!(f::manifest().protocol.kit_abi, backroom::extension::ABI);
}

fn production() -> Application {
    f::production(f::web(), false)
}

/// The shell's inline scripts are the snippets the manifest records: a server pinning scripts by
/// the manifest's `cspHash` allows exactly what backroom inlines. The bootstrap's `assetsBase` is
/// the manifest's prefix.
#[laravel::test(app = production)]
async fn the_snippets_hashes_allow_the_inlined_scripts(app: Application) {
    let manifest = f::manifest();
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let html = app.get("/admin").acting_as(&ada).await.text();
    assert_eq!(common::bootstrap_of(&html)["assetsBase"], PREFIX);
    let inline: Vec<String> = html
        .match_indices("<script")
        .filter_map(|(at, _)| {
            let open_end = at + html[at..].find('>')?;
            let tag = &html[at..open_end];
            if tag.contains("src=") || tag.contains("type=") {
                return None;
            }
            let close = open_end + 1 + html[open_end + 1..].find("</script>")?;
            let digest = sha2::Sha256::digest(&html.as_bytes()[open_end + 1..close]);
            Some(format!(
                "sha256-{}",
                base64::engine::general_purpose::STANDARD.encode(digest)
            ))
        })
        .collect();
    let recorded: Vec<String> = [
        &manifest.entries.snippets.theme,
        &manifest.entries.snippets.schema_prefetch,
    ]
    .into_iter()
    .map(|path| {
        manifest
            .files
            .iter()
            .find_map(|file| match file {
                FileEntry::Embedding { path: at, csp_hash, .. } if at == path => csp_hash.clone(),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{path} has no cspHash"))
    })
    .collect();
    assert_eq!(inline, recorded, "the shell's inline scripts, in order");
}

/// The kit stays where every extension imports it from, revalidated (its URL never changes), on
/// ABI 1; the harness the authoring files hold has the states.
#[test]
fn the_kit_keeps_its_url_and_cache_and_the_harness_has_its_states() {
    let manifest = f::manifest();
    let kit = manifest
        .files
        .iter()
        .find_map(|file| match file {
            FileEntry::Public { path, url, cache, .. } if path == "public/kit/v1/kit.js" => Some((url, cache)),
            _ => None,
        })
        .expect("the kit's entry");
    assert_eq!(kit.0, "/vendor/backroom/kit/v1/kit.js");
    assert_eq!(serde_json::to_value(kit.1).expect("json"), "revalidate");
    assert_eq!(manifest.protocol.kit_abi, 1);
    let harness = &manifest.protocol.modules["authoring/kit/v1/testing.js"];
    assert!(harness.iter().any(|name| name == "scenario"), "{harness:?}");
}

/// The app's code beyond its entry comes as content-hashed chunks: each is cached for good and
/// precompressed, and the shell asks for the ones the entry imports at once (`entries.preload`)
/// beside the entry, so the first screen never waits on a second round trip.
#[laravel::test(app = production)]
async fn the_entrys_chunks_are_immutable_and_preloaded_by_the_shell(app: Application) {
    use backroom::__wire::distribution::CacheRule;
    let manifest = f::manifest();
    assert!(!manifest.entries.preload.is_empty(), "the entry imports its core chunk");
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let html = app.get("/admin").acting_as(&ada).await.text();
    let stylesheet = html.find("rel=\"stylesheet\"").expect("the stylesheet");
    for path in &manifest.entries.preload {
        let (url, cache, encodings) = manifest
            .files
            .iter()
            .find_map(|file| match file {
                FileEntry::Public {
                    path: at,
                    url,
                    cache,
                    encodings,
                    ..
                } if at == path => Some((url, cache, encodings)),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{path} is listed"));
        assert_eq!(*cache, CacheRule::Immutable, "{path}");
        assert_eq!(encodings.len(), 2, "{path}: br and gzip");
        let link = format!("<link rel=\"modulepreload\" href=\"{url}\"");
        let at = html
            .find(&link)
            .unwrap_or_else(|| panic!("the shell preloads {url}: {html}"));
        assert!(at < stylesheet, "{url} is preloaded before the stylesheet blocks");
    }
}

/// The third-party notices travel with the files: backroom serves them beside the app as plain
/// text, they are the manifest's record, and their components are exactly the reviewed inventory
/// (`ui/third-party.json`), each section holding the license text whose hash it reviewed. The
/// inventory covers every package the UI depends on at run time, Tailwind and the fonts' Inter.
#[laravel::test(app = production)]
async fn the_third_party_notices_are_served_and_cover_the_bundle(app: Application) {
    let manifest = f::manifest();
    let notices = &manifest.entries.notices;
    assert_eq!(notices.path, "public/app/THIRD-PARTY-NOTICES.txt");
    let (url, sha256) = manifest
        .files
        .iter()
        .find_map(|file| match file {
            FileEntry::Public { path, url, sha256, .. } if *path == notices.path => Some((url, sha256)),
            _ => None,
        })
        .expect("the notices are a public file");
    assert_eq!(url, "/vendor/backroom/app/THIRD-PARTY-NOTICES.txt");
    let reply = app.get(url).await;
    reply.assert_ok();
    assert_eq!(reply.header("content-type"), Some("text/plain; charset=utf-8"));
    let text = reply.text();
    assert_eq!(&f::sha256_hex(text.as_bytes()), sha256);

    let ui = f::crate_dir().join("../../ui");
    let read = |name: &str| -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(ui.join(name)).unwrap_or_else(|_| panic!("ui/{name}")))
            .unwrap_or_else(|_| panic!("ui/{name} parses"))
    };
    let inventory = read("third-party.json");
    let reviewed: Vec<(String, String, String, String)> = inventory["components"]
        .as_array()
        .expect("components")
        .iter()
        .map(|c| {
            let field = |key: &str| c[key].as_str().unwrap_or_default().to_owned();
            (field("name"), field("version"), field("license"), field("sha256"))
        })
        .collect();
    let listed: Vec<(String, String, String, String)> = notices
        .components
        .iter()
        .map(|c| (c.name.clone(), c.version.clone(), c.license.clone(), c.sha256.clone()))
        .collect();
    assert_eq!(
        listed, reviewed,
        "the notices' components are the reviewed inventory, in order"
    );

    // Each section holds the reviewed text.
    let rule = "=".repeat(80);
    for component in &notices.components {
        let heading = format!(
            "{rule}\n{} {} ({})\n{rule}\n",
            component.name, component.version, component.license
        );
        let at = text
            .find(&heading)
            .unwrap_or_else(|| panic!("no section for {heading}"))
            + heading.len();
        let body = text[at..]
            .split(&format!("\n{rule}\n"))
            .next()
            .unwrap_or_default()
            .trim();
        assert_eq!(
            f::sha256_hex(body.as_bytes()),
            component.sha256,
            "{}'s text",
            component.name
        );
    }
    let names: Vec<&str> = notices.components.iter().map(|c| c.name.as_str()).collect();
    for name in read("package.json")["dependencies"]
        .as_object()
        .expect("dependencies")
        .keys()
    {
        assert!(
            names.contains(&name.as_str()),
            "the notices leave out the UI's dependency {name}"
        );
    }
    assert!(names.contains(&"tailwindcss"), "the stylesheet is Tailwind's");
    assert!(
        notices
            .components
            .iter()
            .any(|c| c.name == "Inter" && c.license == "OFL-1.1"),
        "the fonts are Inter's"
    );
}
