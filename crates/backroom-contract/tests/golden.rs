//! The checked-in bundle is what `bundle()` builds.

use std::path::Path;

use backroom_contract::{GOLDEN_PATH, bundle, bundle_text, unchecked_count};

#[test]
fn the_checked_in_bundle_is_fresh() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(GOLDEN_PATH);
    let text = bundle_text();
    let built = bundle();
    let defs = built["$defs"].as_object().map_or(0, serde_json::Map::len);
    println!(
        "wire contract: {defs} $defs, {} unchecked reply values",
        unchecked_count(&built)
    );
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, &text).expect("write the bundle");
        return;
    }
    let on_disk = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        on_disk == text,
        "{} is stale. Regenerate it with `UPDATE_GOLDEN=1 cargo test -p backroom-contract`, then the \
         TypeScript with `cd ui && npm run contract:gen`",
        path.display()
    );
}

/// Every `$ref` names a definition of the bundle. A production part the contract describes with
/// a mirror is reached only by `$ref`, so a mirror left out of `defs()` would dangle.
#[test]
fn every_ref_names_a_definition() {
    fn walk(node: &serde_json::Value, defs: &serde_json::Map<String, serde_json::Value>, dangling: &mut Vec<String>) {
        match node {
            serde_json::Value::Object(map) => {
                if let Some(serde_json::Value::String(target)) = map.get("$ref") {
                    let known = target
                        .strip_prefix("#/$defs/")
                        .is_some_and(|name| defs.contains_key(name));
                    if !known {
                        dangling.push(target.clone());
                    }
                }
                map.values().for_each(|value| walk(value, defs, dangling));
            }
            serde_json::Value::Array(items) => items.iter().for_each(|item| walk(item, defs, dangling)),
            _ => {}
        }
    }
    let built = bundle();
    let defs = built["$defs"].as_object().expect("the bundle has $defs");
    let mut dangling = Vec::new();
    walk(&built, defs, &mut dangling);
    assert!(dangling.is_empty(), "dangling refs: {dangling:?}");
}
