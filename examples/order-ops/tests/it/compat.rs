//! The frozen modules under `compat/`: each file has the bytes `compat.json` records, each tag is
//! still declared the way the frozen module expects, and (on request) each recorded commit holds
//! the source the file was copied from.
//!
//! A frozen file is never edited. A change to the showcase that a frozen module can't follow
//! comes with a new frozen set beside the old one, so a failure here is never an upgrade break
//! in disguise.

use std::path::{Path, PathBuf};
use std::process::Command;

use laravel::testing::prelude::*;
use serde_json::Value;
use sha2::{Digest as _, Sha256};

use crate::common::{self, Person};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// One `compat.json` entry.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Consumer {
    id: String,
    kind: String,
    abi: u32,
    source: String,
    #[serde(rename = "ref")]
    commit: String,
    file: String,
    sha256: String,
    label: String,
}

fn consumers() -> Vec<Consumer> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Manifest {
        consumers: Vec<Consumer>,
    }
    let text = std::fs::read_to_string(root().join("compat/compat.json")).expect("compat/compat.json");
    serde_json::from_str::<Manifest>(&text)
        .expect("compat.json parses")
        .consumers
}

fn sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

#[test]
fn compat_json_describes_every_frozen_file() {
    let consumers = consumers();
    let labels = ["previous consumer", "compatibility fixture (release candidate)"];
    for consumer in &consumers {
        assert_eq!(consumer.abi, 1, "{}", consumer.id);
        assert!(
            labels.contains(&consumer.label.as_str()),
            "{}: label {}",
            consumer.id,
            consumer.label
        );
        assert_eq!(consumer.commit.len(), 40, "{}: a full commit id", consumer.id);
        assert!(
            !Path::new(&consumer.file).is_absolute() && !consumer.file.contains(".."),
            "{}",
            consumer.file
        );
    }
    // Every file under `compat/` but the manifest and its attributes has an entry, once.
    let mut listed: Vec<&str> = consumers.iter().map(|consumer| consumer.file.as_str()).collect();
    listed.sort_unstable();
    let mut on_disk = Vec::new();
    for dir in ["ops", "legacy/note", "legacy/consumer"] {
        for entry in std::fs::read_dir(root().join("compat").join(dir)).expect(dir) {
            let name = entry.expect("an entry").file_name().to_string_lossy().into_owned();
            on_disk.push(format!("{dir}/{name}"));
        }
    }
    on_disk.sort_unstable();
    assert_eq!(listed, on_disk);
}

#[test]
fn every_frozen_file_has_its_recorded_bytes() {
    for consumer in consumers() {
        let bytes = std::fs::read(root().join("compat").join(&consumer.file)).expect(&consumer.file);
        assert_eq!(
            sha256(&bytes),
            consumer.sha256,
            "frozen {} ({}) differs from {} at {}: a frozen file is never edited",
            consumer.id,
            consumer.file,
            consumer.source,
            consumer.commit
        );
    }
}

/// `git show <ref>:<source>` for each entry has the recorded hash, so a ref lost in a rebase, or
/// one naming the wrong commit, fails. It needs the repository's history, so it runs when
/// `ORDER_OPS_CHECK_REFS=1` is set (the CI job and the release gate set it).
#[test]
fn compat_refs_resolve() {
    if std::env::var("ORDER_OPS_CHECK_REFS").as_deref() != Ok("1") {
        eprintln!("compat_refs_resolve: skipped; set ORDER_OPS_CHECK_REFS=1 in a git checkout to check each ref");
        return;
    }
    let workspace = root().join("../..");
    assert!(
        workspace.join(".git").exists(),
        "ORDER_OPS_CHECK_REFS=1 needs a git checkout at {}",
        workspace.display()
    );
    for consumer in consumers() {
        let shown = Command::new("git")
            .arg("-C")
            .arg(&workspace)
            .args(["show", &format!("{}:{}", consumer.commit, consumer.source)])
            .output()
            .expect("git");
        assert!(
            shown.status.success(),
            "{}: `git show {}:{}` failed: {}",
            consumer.id,
            consumer.commit,
            consumer.source,
            String::from_utf8_lossy(&shown.stderr)
        );
        assert_eq!(
            sha256(&shown.stdout),
            consumer.sha256,
            "{}: {} at {} isn't the frozen file",
            consumer.id,
            consumer.source,
            consumer.commit
        );
    }
}

/// The resource `slug` in `email`'s manifest.
async fn resource(app: &Application, email: &'static str, slug: &str) -> Value {
    let person = Person::sign_in(app, email).await;
    let manifest = person.get(app, "/schema").await.assert_ok().json();
    manifest["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == slug)
        .unwrap_or_else(|| panic!("{slug}"))
        .clone()
}

/// The tags each kind of binding declares, as Ada's manifest shows them.
async fn declared(app: &Application, kind: &str) -> Option<Vec<String>> {
    let tag = |value: &Value| value.as_str().map(str::to_owned);
    let orders = resource(app, "ada@example.com", "orders").await;
    let screens = &orders["screens"];
    Some(match kind {
        "form element (group)" => resource(app, "ada@example.com", "products").await["layout"]["panels"]
            .as_array()
            .expect("panels")
            .iter()
            .filter_map(|panel| tag(&panel["form_element"]))
            .collect(),
        "screen (index)" => tag(&screens["index"]["tag"]).into_iter().collect(),
        "screen (detail)" => tag(&screens["detail"]["tag"]).into_iter().collect(),
        // One element for both forms: it must be bound to each.
        "screen (create and edit, React bundle)" => {
            let both = (tag(&screens["create"]["tag"]), tag(&screens["edit"]["tag"]));
            match both {
                (Some(create), Some(edit)) if create == edit => vec![create],
                _ => Vec::new(),
            }
        }
        "field element (raw)" | "field element (kit)" => orders["fields"]
            .as_array()
            .expect("fields")
            .iter()
            .filter_map(|field| tag(&field["x-admin"]["element"]))
            .collect(),
        _ => return None,
    })
}

async fn check_declared(app: &Application, kinds: &[&str]) {
    for consumer in consumers() {
        if consumer.kind == "stylesheet" || !kinds.contains(&consumer.kind.as_str()) {
            continue;
        }
        let tags = declared(app, &consumer.kind)
            .await
            .unwrap_or_else(|| panic!("{}: no check for the kind `{}`", consumer.id, consumer.kind));
        assert!(
            tags.contains(&consumer.id),
            "frozen {} expects a {} with its tag; the showcase declares {tags:?}",
            consumer.id,
            consumer.kind
        );
    }
}

/// Every kind in `compat.json` is one this file knows how to check.
#[test]
fn every_frozen_kind_has_a_check() {
    let known = [
        "form element (group)",
        "screen (index)",
        "screen (detail)",
        "screen (create and edit, React bundle)",
        "field element (raw)",
        "field element (kit)",
        "stylesheet",
    ];
    for consumer in consumers() {
        assert!(
            known.contains(&consumer.kind.as_str()),
            "{}: kind `{}`",
            consumer.id,
            consumer.kind
        );
    }
}

#[laravel::test(app = common::create)]
async fn the_ops_tags_are_still_declared_as_the_frozen_modules_expect(app: Application) {
    check_declared(
        &app,
        &[
            "form element (group)",
            "screen (index)",
            "screen (detail)",
            "screen (create and edit, React bundle)",
        ],
    )
    .await;
}

#[cfg(feature = "compat")]
#[laravel::test(app = common::create_frozen)]
async fn the_legacy_tags_are_bound_in_frozen_mode(app: Application) {
    check_declared(&app, &["field element (raw)", "field element (kit)"]).await;
}
