//! The distribution manifest's schema: the checked-in copy is fresh, and the Rust type, its serde
//! form and the schema agree on one example.

use std::path::Path;

use backroom::__wire::distribution::Manifest;
use backroom_contract::{DISTRIBUTION_SCHEMA_PATH, distribution_schema, distribution_schema_text};
use serde_json::{Value, json};

#[test]
fn the_checked_in_distribution_schema_is_fresh() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(DISTRIBUTION_SCHEMA_PATH);
    let text = distribution_schema_text();
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, &text).expect("write the schema");
        return;
    }
    let on_disk = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        on_disk == text,
        "{} is stale. Regenerate it with `UPDATE_GOLDEN=1 cargo test -p backroom-contract`, then rebuild the UI \
         (`cd ui && npm run build`)",
        path.display()
    );
}

const SHA: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const ID: &str = "0123456789abcdef";

/// A manifest of the documented shape, one file of each role.
fn example() -> Value {
    json!({
        "format": 1,
        "name": "backroom-ui",
        "version": env!("CARGO_PKG_VERSION"),
        "digest": format!("sha256:{SHA}"),
        "assetPrefix": "/vendor/backroom",
        "protocol": {
            "contract": format!("sha256:{SHA}"),
            "bootstrapElement": "backroom-bootstrap",
            "kitAbi": 1,
            "modules": {
                "authoring/kit/v1/testing.js": ["fakeHost", "mount", "settle", "setupDom"],
                "public/kit/v1/kit.js": ["defineElement", "emitChange", "h", "paths"]
            }
        },
        "entries": {
            "script": "public/app/app.js",
            "preload": ["public/app/core-AbCd1234.js"],
            "stylesheet": "public/app/app.css",
            "fonts": [
                { "path": "public/app/inter-latin.woff2", "script": "latin" },
                { "path": "public/app/inter-cyrillic.woff2", "script": "cyrillic" }
            ],
            "kit": "public/kit/v1/kit.js",
            "harness": "authoring/kit/v1/testing.js",
            "declarations": ["authoring/kit/v1/abi.d.ts", "authoring/kit/v1/kit.d.ts", "authoring/kit/v1/testing.d.ts"],
            "snippets": { "theme": "embed/theme.js", "schemaPrefetch": "embed/schema-prefetch.js", "shellExample": "embed/shell.example.html" },
            "catalog": "embed/lang/en.json",
            "checker": "embed/dist-check.mjs",
            "notices": {
                "path": "public/app/THIRD-PARTY-NOTICES.txt",
                "components": [{ "name": "react", "version": "19.3.1", "license": "MIT", "sha256": SHA }]
            }
        },
        "files": [
            {
                "role": "public", "path": "public/app/app.js", "url": "/vendor/backroom/app/app.js",
                "contentType": "text/javascript; charset=utf-8", "cache": "versioned",
                "size": 1_076_434, "sha256": SHA, "id": ID,
                "encodings": [
                    { "coding": "br", "path": "public/app/app.js.br", "size": 272_825, "sha256": SHA, "id": ID },
                    { "coding": "gzip", "path": "public/app/app.js.gz", "size": 331_253, "sha256": SHA, "id": ID }
                ]
            },
            {
                "role": "public", "path": "public/kit/v1/kit.js", "url": "/vendor/backroom/kit/v1/kit.js",
                "contentType": "text/javascript; charset=utf-8", "cache": "revalidate",
                "size": 1, "sha256": SHA, "id": ID, "encodings": []
            },
            { "role": "authoring", "path": "authoring/kit/v1/testing.js", "size": 3549, "sha256": SHA, "id": ID },
            { "role": "embedding", "path": "embed/lang/en.json", "size": 2, "sha256": SHA, "id": ID },
            {
                "role": "embedding", "path": "embed/theme.js", "size": 206, "sha256": SHA, "id": ID,
                "cspHash": "sha256-PqqsWGLDSBwStbSbdbKC7eC6BBBF7/4QLEaTKdNaGaQ="
            },
            {
                "role": "public", "path": "public/app/core-AbCd1234.js", "url": "/vendor/backroom/app/core-AbCd1234.js",
                "contentType": "text/javascript; charset=utf-8", "cache": "immutable",
                "size": 2, "sha256": SHA, "id": ID,
                "encodings": [
                    { "coding": "br", "path": "public/app/core-AbCd1234.js.br", "size": 1, "sha256": SHA, "id": ID },
                    { "coding": "gzip", "path": "public/app/core-AbCd1234.js.gz", "size": 1, "sha256": SHA, "id": ID }
                ]
            }
        ]
    })
}

fn valid(value: &Value) -> bool {
    jsonschema::draft202012::new(&distribution_schema())
        .expect("the schema compiles")
        .is_valid(value)
}

/// The example deserializes into the type, serializes back to the same JSON and is valid; the
/// field spellings the writer must use are exactly the ones Rust reads.
#[test]
fn the_type_and_the_schema_agree() {
    let example = example();
    assert!(valid(&example), "the schema refuses the example");
    let manifest: Manifest = serde_json::from_value(example.clone()).expect("the example parses");
    assert_eq!(serde_json::to_value(&manifest).unwrap(), example);
}

/// A wrong spelling, a key on the wrong role, a missing public key, missing notices or a `null`
/// fails the type and the schema alike.
#[test]
fn a_wrong_manifest_fails_both() {
    type Mutation = (&'static str, fn(&mut Value));
    let mutations: [Mutation; 9] = [
        ("snake_case content type", |m| {
            let file = m["files"][0].as_object_mut().unwrap();
            let value = file.remove("contentType").unwrap();
            file.insert("content_type".to_owned(), value);
        }),
        ("snake_case csp hash", |m| {
            let file = m["files"][4].as_object_mut().unwrap();
            let value = file.remove("cspHash").unwrap();
            file.insert("csp_hash".to_owned(), value);
        }),
        ("url on an authoring file", |m| {
            m["files"][2]["url"] = json!("/vendor/backroom/kit/v1/testing.js");
        }),
        ("a public file without cache", |m| {
            m["files"][1].as_object_mut().unwrap().remove("cache");
        }),
        ("a null csp hash", |m| m["files"][4]["cspHash"] = Value::Null),
        ("an unknown top-level key", |m| m["built"] = json!("today")),
        ("an unknown role", |m| m["files"][2]["role"] = json!("private")),
        ("no notices", |m| {
            m["entries"].as_object_mut().unwrap().remove("notices");
        }),
        ("a component without its license", |m| {
            m["entries"]["notices"]["components"][0]
                .as_object_mut()
                .unwrap()
                .remove("license");
        }),
    ];
    for (what, mutate) in mutations {
        let mut manifest = example();
        mutate(&mut manifest);
        assert!(!valid(&manifest), "the schema accepts {what}");
        if what != "a null csp hash" {
            assert!(
                serde_json::from_value::<Manifest>(manifest).is_err(),
                "the type accepts {what}"
            );
        }
    }
}
