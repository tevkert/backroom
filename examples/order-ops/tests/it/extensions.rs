//! The `ops` extension as the panel serves it: four lazy entry modules and a stylesheet, exactly
//! the five files in `extensions/ops/`, the committed declarations current, and nothing eager.

use std::path::PathBuf;

use laravel::testing::prelude::*;
use serde_json::Value;
use sha2::{Digest as _, Sha256};

use crate::common::{self, Browser};

const FILES: [&str; 5] = ["board.js", "composer.js", "ops.css", "pricing.js", "review.js"];

fn dir(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(path)
}

/// The page's bootstrap.
pub fn bootstrap(html: &str) -> Value {
    let marker = r#"id="backroom-bootstrap">"#;
    let start = html.find(marker).expect("the bootstrap") + marker.len();
    serde_json::from_str(&html[start..start + html[start..].find("</script>").expect("its end")]).expect("JSON")
}

/// The extension `id` in the bootstrap of the panel's page as `email` gets it.
pub async fn extension(app: &Application, email: &'static str, id: &str) -> Option<Value> {
    let browser = Browser::sign_in(app, email).await;
    let html = browser.send(app.get("/admin")).await.assert_ok().text();
    bootstrap(&html)["extensions"]
        .as_array()
        .expect("extensions")
        .iter()
        .find(|extension| extension["id"] == id)
        .cloned()
}

#[test]
fn the_extension_directory_holds_exactly_its_five_files() {
    // `embed!` skips dot files, as this listing does.
    let mut held: Vec<String> = std::fs::read_dir(dir("extensions/ops"))
        .expect("extensions/ops")
        .map(|entry| entry.expect("an entry").file_name().to_string_lossy().into_owned())
        .filter(|name| !name.starts_with('.'))
        .collect();
    held.sort();
    assert_eq!(held, FILES);
}

#[laravel::test(app = common::create)]
async fn the_committed_declarations_are_current(app: Application) {
    for slug in ["orders", "products"] {
        let run = app
            .command(&format!(
                "backroom:extension --types {slug} --panel main --check --dir extensions"
            ))
            .await;
        assert_eq!(
            run.exit_code(),
            0,
            "extensions/_types/main/{slug}.d.ts is stale; run `cargo run -- backroom:extension --types {slug} --panel main`:\n{}",
            run.output()
        );
    }
}

#[laravel::test(app = common::create)]
async fn the_ops_extension_is_lazy_only_and_serves_its_files(app: Application) {
    let ops = extension(&app, "ada@example.com", "ops")
        .await
        .expect("the ops extension");
    assert_eq!(ops["lazy_only"], true, "nothing eager: {ops}");
    assert!(
        ops["modules"].as_array().is_none_or(Vec::is_empty),
        "nothing eager: {ops}"
    );
    assert_eq!(ops["stylesheets"].as_array().map(Vec::len), Some(1), "{ops}");
    let lazy = ops["lazy"].as_array().expect("lazy entries");
    let entries: Vec<(String, Vec<String>)> = lazy
        .iter()
        .map(|entry| {
            let url = entry["url"].as_str().expect("a URL");
            let path = url.split_once('?').map_or(url, |(path, _)| path);
            let file = path[path.rfind('/').expect("a file") + 1..].to_owned();
            let tags = entry["elements"]
                .as_array()
                .expect("elements")
                .iter()
                .filter_map(|tag| tag.as_str().map(str::to_owned))
                .collect();
            (file, tags)
        })
        .collect();
    assert_eq!(
        entries,
        [
            ("pricing.js".to_owned(), vec!["ops-pricing".to_owned()]),
            ("board.js".to_owned(), vec!["ops-board".to_owned()]),
            ("review.js".to_owned(), vec!["ops-review".to_owned()]),
            ("composer.js".to_owned(), vec!["ops-compose".to_owned()]),
        ]
    );
    let url = lazy[0]["url"].as_str().expect("a URL");
    let base = &url[..url.rfind('/').expect("a directory")];
    for file in FILES {
        let served = app.get(format!("{base}/{file}")).await;
        assert_eq!(served.status(), 200, "{file}");
        let bytes = std::fs::read(dir("extensions/ops").join(file)).expect("the file");
        assert_eq!(
            Sha256::digest(served.text().as_bytes()),
            Sha256::digest(&bytes),
            "{file} is served as committed"
        );
    }
    for missing in ["../_types/main/orders.d.ts", "../jsconfig.json", "composer.js.map"] {
        assert_eq!(app.get(format!("{base}/{missing}")).await.status(), 404, "{missing}");
    }
}

/// Each Orders field's element binding in `email`'s manifest, by field name.
async fn bindings(app: &Application, email: &'static str) -> Vec<(String, String)> {
    let person = common::Person::sign_in(app, email).await;
    let manifest = person.get(app, "/schema").await.assert_ok().json();
    let orders = manifest["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == "orders")
        .expect("orders")
        .clone();
    orders["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .filter_map(|field| {
            let admin = &field["x-admin"];
            Some((
                admin["name"].as_str()?.to_owned(),
                admin["element"].as_str()?.to_owned(),
            ))
        })
        .collect()
}

/// The eager extension modules of the panel's page as `email` gets it: the page loads each with
/// its own `<script type="module" async>` tag, outside the bootstrap.
async fn eager_modules(app: &Application, email: &'static str) -> Vec<String> {
    let browser = Browser::sign_in(app, email).await;
    let html = browser.send(app.get("/admin")).await.assert_ok().text();
    let marker = r#"<script type="module" async src=""#;
    html.match_indices(marker)
        .map(|(at, _)| {
            let rest = &html[at + marker.len()..];
            rest[..rest.find('"').expect("the URL's end")].replace("&amp;", "&")
        })
        .collect()
}

#[laravel::test(app = common::create)]
async fn the_current_mode_has_no_legacy_extension_or_binding(app: Application) {
    for id in ["note", "consumer"] {
        assert!(extension(&app, "ben@example.com", id).await.is_none(), "{id}");
    }
    assert_eq!(eager_modules(&app, "ben@example.com").await, Vec::<String>::new());
    assert_eq!(bindings(&app, "ben@example.com").await, []);
}

#[cfg(feature = "compat")]
mod frozen {
    use laravel::testing::prelude::*;
    use sha2::{Digest as _, Sha256};

    use super::{FILES, bindings, dir, eager_modules, extension};
    use crate::{common, golden};

    #[laravel::test(app = common::create_frozen)]
    async fn the_legacy_extensions_load_eagerly_and_bind_their_fields(app: Application) {
        let eager = eager_modules(&app, "ben@example.com").await;
        assert_eq!(eager.len(), 2, "{eager:?}");
        for (id, file) in [
            ("note", "legacy/note/note-field.js"),
            ("consumer", "legacy/consumer/consumer-field.js"),
        ] {
            let legacy = extension(&app, "ben@example.com", id)
                .await
                .unwrap_or_else(|| panic!("the {id} extension"));
            assert_eq!(legacy["lazy"].as_array().map(Vec::len).unwrap_or(0), 0, "{legacy}");
            let name = &file[file.rfind('/').expect("a file name")..];
            let url = eager
                .iter()
                .find(|url| url.split('?').next().is_some_and(|path| path.ends_with(name)))
                .unwrap_or_else(|| panic!("{name} among the eager modules {eager:?}"));
            let served = app.get(url.as_str()).await;
            assert_eq!(served.status(), 200, "{url}");
            let bytes = std::fs::read(dir("compat").join(file)).expect("the frozen file");
            assert_eq!(
                Sha256::digest(served.text().as_bytes()),
                Sha256::digest(&bytes),
                "{file}"
            );
        }
        assert_eq!(
            bindings(&app, "ben@example.com").await,
            [
                ("reference".to_owned(), "consumer-field".to_owned()),
                ("notes".to_owned(), "note-field".to_owned()),
            ]
        );
    }

    #[laravel::test(app = common::create_frozen)]
    async fn the_frozen_ops_extension_serves_the_recorded_copies(app: Application) {
        let ops = extension(&app, "ada@example.com", "ops")
            .await
            .expect("the ops extension");
        assert_eq!(ops["lazy_only"], true, "{ops}");
        let lazy = ops["lazy"].as_array().expect("lazy entries");
        assert_eq!(lazy.len(), 4, "{ops}");
        let url = lazy[0]["url"].as_str().expect("a URL");
        let base = &url[..url.rfind('/').expect("a directory")];
        for file in FILES {
            let served = app.get(format!("{base}/{file}")).await;
            assert_eq!(served.status(), 200, "{file}");
            let bytes = std::fs::read(dir("compat/ops").join(file)).expect("the frozen file");
            assert_eq!(
                Sha256::digest(served.text().as_bytes()),
                Sha256::digest(&bytes),
                "{file}"
            );
        }
    }

    /// The frozen Orders resource file delegates everything to the current one: each role's
    /// manifest is the pinned one but for the two legacy bindings.
    #[laravel::test(app = common::create_frozen)]
    async fn frozen_orders_differ_from_current_only_in_the_two_bindings(app: Application) {
        for (role, email) in [
            ("admin", "ada@example.com"),
            ("sales", "ben@example.com"),
            ("supervisor", "sam@example.com"),
            ("dispatcher", "dina@example.com"),
        ] {
            let person = common::Person::sign_in(&app, email).await;
            let mut manifest = golden::mask_schema(person.get(&app, "/schema").await.assert_ok().json());
            let orders = manifest["resources"]
                .as_array_mut()
                .expect("resources")
                .iter_mut()
                .find(|resource| resource["slug"] == "orders")
                .expect("orders");
            let mut unbound = 0;
            for field in orders["fields"].as_array_mut().expect("fields") {
                if let Some(admin) = field["x-admin"].as_object_mut()
                    && admin.remove("element").is_some()
                {
                    unbound += 1;
                }
            }
            assert_eq!(unbound, 2, "{role}");
            let pinned: serde_json::Value = serde_json::from_slice(
                &std::fs::read(dir(&format!("tests/golden/schema.{role}.json"))).expect("the golden"),
            )
            .expect("JSON");
            assert!(
                manifest == pinned,
                "{role}'s frozen manifest differs from schema.{role}.json beyond the bindings"
            );
        }
    }
}
