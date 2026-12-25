//! The contract's `x-routes` lists exactly the JSON API routes the app registers, on the mounts it
//! registers them on.

use std::collections::BTreeSet;

use crate::common::contract::{MountRule, Routes};
use backroom::panels::PanelRegistry;
use laravel::testing::prelude::*;

use crate::common;

/// `(method, path, mount)` for every API route the app registers. `HEAD` is the `GET` route's.
async fn registered(app: &Application) -> BTreeSet<(String, String, &'static str)> {
    let registry = app.resolve::<PanelRegistry>().await;
    let mut mounts = Vec::new();
    for panel in registry.iter() {
        if let Some(web) = panel.web_path() {
            mounts.push((backroom::http::session_api_path(web), "session"));
        }
        if let Some(api) = panel.api_path() {
            mounts.push((api, "bearer"));
        }
    }
    let mut found = BTreeSet::new();
    for route in app.routes().iter() {
        for (prefix, mount) in &mounts {
            let Some(path) = route.uri.strip_prefix(prefix.as_str()) else {
                continue;
            };
            if !path.starts_with('/') {
                continue;
            }
            for method in route.methods.iter().filter(|method| *method != "HEAD") {
                found.insert((method.clone(), path.to_owned(), *mount));
            }
        }
    }
    found
}

/// `(method, path, mount)` for every `x-routes` entry, on each mount it names.
fn listed() -> BTreeSet<(String, String, &'static str)> {
    let routes = Routes::from_bundle(&crate::common::contract::bundle()).expect("the table parses");
    let mut listed = BTreeSet::new();
    for entry in routes.entries() {
        listed.insert((entry.method.clone(), entry.path.clone(), "session"));
        if entry.mount == MountRule::Both {
            listed.insert((entry.method.clone(), entry.path.clone(), "bearer"));
        }
    }
    listed
}

#[laravel::test(app = common::create)]
async fn every_api_route_has_an_entry_and_every_entry_a_route(app: Application) {
    let registered = registered(&app).await;
    let listed = listed();
    assert!(
        registered.len() > 120,
        "the app registered {} API routes; the mounts went missing",
        registered.len()
    );
    let missing: Vec<_> = registered.difference(&listed).collect();
    let stale: Vec<_> = listed.difference(&registered).collect();
    assert!(
        missing.is_empty() && stale.is_empty(),
        "x-routes and the router disagree.\nRoutes without an entry: {missing:#?}\nEntries without a route: {stale:#?}\n\
         Edit crates/backroom/src/wire/routes.rs, then regenerate with \
         `UPDATE_GOLDEN=1 cargo test -p backroom-contract` and `cd ui && npm run contract:gen`."
    );
}

/// Every route's replies are described: no reply value is still the burn-down's `"unchecked"`
/// marker, on either mount or in the bundle-wide errors.
#[test]
fn no_reply_is_left_unchecked() {
    let bundle = crate::common::contract::bundle();
    let marker = crate::common::contract::UNCHECKED;
    let mut left = Vec::new();
    for route in bundle["x-routes"].as_array().expect("x-routes") {
        for key in ["replies", "session"] {
            for (status, value) in route[key].as_object().into_iter().flatten() {
                if value == marker {
                    left.push(format!("{} {} ({key} {status})", route["method"], route["path"]));
                }
            }
        }
    }
    for (status, value) in bundle["x-errors"].as_object().expect("x-errors") {
        if value == marker {
            left.push(format!("x-errors {status}"));
        }
    }
    assert!(left.is_empty(), "replies still unchecked: {left:#?}");
}
