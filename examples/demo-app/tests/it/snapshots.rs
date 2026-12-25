//! The demo's capability snapshot. Any change to what these actors may see or do fails
//! here with one line per change; `UPDATE_SNAPSHOTS=1` rewrites the file to accept it (the same
//! as `backroom:inspect --all --actor … --write tests/snapshots/capabilities.json`).

use backroom::inspect::{self, ActorSpec};
use laravel::testing::prelude::*;
use serde_json::Value;

const SNAPSHOT: &str = "tests/snapshots/capabilities.json";
/// The writer and the customer show the owner and tenant rules symbolically.
const ACTORS: [&str; 5] = [
    "agent:moderator",
    "human:ops",
    "human:admin",
    "human:writer",
    "human:customer",
];

#[laravel::test(app = crate::common::create)]
async fn the_capability_snapshot_has_not_changed(app: Application) {
    let actors: Vec<ActorSpec> = ACTORS.iter().map(|spec| spec.parse().expect("actor")).collect();
    let now = app
        .scope(async move || {
            let rt = laravel::resolve::<backroom::PanelRegistry>()
                .await
                .map(|registry| registry.default_panel().clone())
                .expect("panel");
            inspect::snapshot(&rt, &actors).await
        })
        .await
        .expect("snapshot");
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(SNAPSHOT);
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
        let mut text = serde_json::to_string_pretty(&now).expect("JSON");
        text.push('\n');
        std::fs::write(&path, text).expect("snapshot written");
        return;
    }
    let stored: Value = serde_json::from_str(&std::fs::read_to_string(&path).expect("the snapshot file"))
        .expect("the snapshot is JSON");
    let lines = inspect::diff(&stored, &now);
    assert!(
        lines.is_empty(),
        "the demo's capabilities changed (rerun with UPDATE_SNAPSHOTS=1 to accept):\n{}",
        lines.join("\n")
    );
}

#[laravel::test(app = crate::common::create)]
async fn manifest_matrix(app: Application) {
    use backroom::{Actor, Claims, Surface, testing::check_manifest};
    app.scope(async || {
        for (case, actor, surface) in [
            ("admin", Actor::human("user:1").roles(["admin"]), Surface::Web),
            ("ops", Actor::agent("agent:ops").roles(["ops"]), Surface::Api),
            ("writer", Actor::human("user:2").roles(["writer"]), Surface::Api),
        ] {
            check_manifest("demo", "main", case, actor, surface).await;
        }
        let mut claims = Claims::new();
        claims.insert("email", "sam@example.net");
        let viewer = Actor::human("user:3").roles(["customer"]).claims(claims);
        check_manifest("demo", "portal", "customer", viewer, Surface::Web).await;
    })
    .await;
}

#[laravel::test(app=crate::common::create)]
async fn openapi_in_the_demo_checks_real_ownership_and_agent_access(app: Application) {
    for (actor, visible) in [("human --role writer", false), ("agent --role ops", true)] {
        let run = app
            .command(&format!("backroom:openapi --panel main --surface api --kind {actor}"))
            .await;
        run.assert_successful();
        let doc: Value = serde_json::from_str(run.output()).unwrap();
        let paths = &doc["paths"];
        // The synthetic writer has no user key to satisfy the owner policy.
        assert!(paths.get("/resources/articles").is_none());
        assert_eq!(paths.get("/resources/orders").is_some(), visible);
    }
}
