//! The matcher on the vectors the SPA's matcher also runs (`ui/scripts/contract.mjs --self-test`).

use backroom_contract::{Expect, Matched, Mount, Routes, bundle};
use serde_json::Value;

#[test]
fn the_matcher_agrees_with_the_shared_vectors() {
    let routes = Routes::from_bundle(&bundle()).expect("the bundle's table parses");
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/route_vectors.json")).expect("vectors");
    let vectors: Vec<Value> = serde_json::from_str(&text).expect("vectors are JSON");
    assert!(vectors.len() >= 20, "the vectors went missing");
    let mut failures = Vec::new();
    for vector in &vectors {
        let method = vector["method"].as_str().expect("method");
        let path = vector["path"].as_str().expect("path");
        let mount = match vector["mount"].as_str() {
            Some("session") => Mount::Session,
            Some("bearer") => Mount::Bearer,
            other => panic!("a vector with mount {other:?}"),
        };
        let found = match routes.find(method, path, mount) {
            Matched::Skip => Value::from("skip"),
            Matched::Route(entry) => Value::from(entry.label()),
            Matched::MethodNotAllowed => Value::from("405"),
            Matched::NotFound => Value::Null,
        };
        if found != vector["expect"] {
            failures.push(format!(
                "{method} {path} ({}): expected {}, found {found}",
                mount.as_str(),
                vector["expect"]
            ));
        }
        // A vector with a status also says which `$def`s that status may answer.
        if let (Some(status), Matched::Route(entry)) = (vector["status"].as_u64(), routes.find(method, path, mount)) {
            let status = u16::try_from(status).expect("a status");
            let defs = match routes.expect(entry, status, mount) {
                Ok(Some(Expect::Defs(defs))) => Value::from(defs),
                other => Value::from(format!("{other:?}")),
            };
            if defs != vector["defs"] {
                failures.push(format!(
                    "{method} {path} ({}) {status}: expected {}, found {defs}",
                    mount.as_str(),
                    vector["defs"]
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "the matcher disagrees with route_vectors.json:\n{}",
        failures.join("\n")
    );
}
