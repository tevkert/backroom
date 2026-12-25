//! `GET /schema`'s `endpoints` is the route table's advertised rows, on both mounts, and every
//! advertised row is a route the router serves.

use std::collections::BTreeSet;

use backroom::__wire::routes::{ROUTES, Visibility};
use backroom::panels::PanelRegistry;
use backroom::prelude::ActorKind;
use laravel::testing::prelude::*;
use serde_json::Value;

use crate::common;

/// `(method, path)` for every advertised row, its query template after the path.
fn advertised() -> BTreeSet<(String, String)> {
    ROUTES
        .iter()
        .filter_map(|route| match route.visibility {
            Visibility::Advertised { query, .. } => Some((
                route.method.to_owned(),
                query.map_or_else(|| route.path.to_owned(), |query| format!("{}?{query}", route.path)),
            )),
            Visibility::Internal { .. } => None,
        })
        .collect()
}

/// `(method, path)` for every entry of a schema's `endpoints` (one per method of an entry).
fn listed(schema: &Value) -> BTreeSet<(String, String)> {
    let mut listed = BTreeSet::new();
    for endpoint in schema["endpoints"].as_array().expect("endpoints") {
        let path = endpoint["path"].as_str().expect("a path");
        for method in endpoint["methods"].as_str().expect("methods").split(", ") {
            assert!(
                listed.insert((method.to_owned(), path.to_owned())),
                "{method} {path} is listed twice"
            );
        }
    }
    listed
}

#[laravel::test(app = common::create)]
async fn the_bearer_schema_lists_exactly_the_advertised_routes(app: Application) {
    let token = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let schema = app.get("/api/admin/v2/schema").token(&token).await;
    schema.assert_ok();
    let listed = listed(&schema.json());
    assert_eq!(listed, advertised());
    assert_eq!(listed.len(), 65, "the catalog's size moved: {listed:#?}");
}

#[laravel::test(app = common::create)]
async fn the_session_schema_lists_exactly_the_advertised_routes(app: Application) {
    let person = common::user(&app, "catalog@example.com", "admin").await;
    let login = app.post(format!("/test-login/{}", person.id)).await;
    login.assert_ok();
    let schema = app.get("/admin/api/v2/schema").with_cookies_from(&login).await;
    schema.assert_ok();
    assert_eq!(listed(&schema.json()), advertised());
}

/// A client that reads the catalog can call every route in it: each advertised row is a route
/// on the bearer mount, under the path it is listed with.
#[laravel::test(app = common::create)]
async fn every_advertised_route_is_served_on_the_bearer_mount(app: Application) {
    let registry = app.resolve::<PanelRegistry>().await;
    let api = registry.default_panel().api_path().expect("a bearer mount");
    let mut served = BTreeSet::new();
    for route in app.routes().iter() {
        let Some(path) = route.uri.strip_prefix(api.as_str()) else {
            continue;
        };
        for method in route.methods.iter() {
            served.insert((method.clone(), path.to_owned()));
        }
    }
    for route in ROUTES {
        if matches!(route.visibility, Visibility::Advertised { .. }) {
            assert!(
                served.contains(&(route.method.to_owned(), route.path.to_owned())),
                "{} {} is advertised but not served",
                route.method,
                route.path
            );
        }
    }
}
