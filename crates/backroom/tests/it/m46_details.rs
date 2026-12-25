//! Every detail `inspect --explain` can write, reached on the fixture panels: a sweep over their
//! actors, resources, surfaces and records collects each check, and every documented detail must
//! turn up with its exact wording.

use std::collections::BTreeSet;

use backroom::context::{AccessMode, Actor, Surface};
use backroom::inspect::ExplainRequest;
use backroom_test_support::explain::{Reached, detail_gaps, detail_lines};
use laravel::testing::prelude::*;

const SURFACES: [Surface; 5] = [Surface::Web, Surface::Api, Surface::Mcp, Surface::Cli, Surface::App];

/// Explains `slugs` for each of `actors`, hypothetical and not, on every surface and against each
/// of `records`, live and in the trash; returns every check seen.
async fn sweep(app: &Application, actors: Vec<Actor>, slugs: &[&str], records: Vec<String>) -> BTreeSet<String> {
    let slugs: Vec<String> = slugs.iter().map(|slug| (*slug).to_owned()).collect();
    app.scope(async move || {
        let rt = crate::m46_fixtures::runtime().await;
        let mut seen = BTreeSet::new();
        for actor in &actors {
            for slug in &slugs {
                for surface in SURFACES {
                    for hypothetical in [true, false] {
                        // Each record live, and looked up in the trash (refused where there's none).
                        let mut wanted: Vec<(Option<String>, bool)> = vec![(None, false)];
                        for record in &records {
                            wanted.push((Some(record.clone()), false));
                            wanted.push((Some(record.clone()), true));
                        }
                        for (record, trashed) in wanted {
                            let mut request = if hypothetical {
                                ExplainRequest::hypothetical(actor.clone())
                            } else {
                                ExplainRequest::new(actor.clone())
                            }
                            .on(surface);
                            if let Some(record) = record {
                                request = request.record(record);
                            }
                            if trashed {
                                request = request.trashed();
                            }
                            // An owner who doesn't resolve fails the explanation, as it fails the request.
                            if let Ok(report) = backroom::inspect::explain(&rt, slug, &request).await {
                                detail_lines(&report, &mut seen);
                            }
                        }
                    }
                }
            }
        }
        Ok::<_, laravel::Error>(seen)
    })
    .await
    .expect("sweep")
}

fn actor(kind: &str, id: &str, roles: &[&str]) -> Actor {
    let actor = match kind {
        "agent" => Actor::agent(id),
        "service" => Actor::service(id),
        _ => Actor::human(id),
    };
    actor.roles(roles.iter().copied())
}

#[laravel::test(app = crate::m46_fixtures::app)]
async fn the_fixture_panel_writes_its_documented_details(app: Application) {
    let mut keys = crate::m46_fixtures::seed(
        &app,
        &[
            ("One", "open", "a", Some("user:7")),
            ("Two", "closed", "b", None),
            ("Three", "open", "open", None),
        ],
    )
    .await;
    // A ticket in the trash.
    let trashed = keys[1].clone();
    app.scope(async move || {
        laravel::db::table("m46_tickets")
            .filter(laravel::db::col("id").eq(trashed.parse::<i64>().expect("key")))
            .update(
                laravel::db::Values::new().set(
                    "deleted_at",
                    "2026-01-01T00:00:00Z"
                        .parse::<laravel::time::Timestamp>()
                        .expect("timestamp"),
                ),
            )
            .await
    })
    .await
    .expect("trashed");
    keys.push("999999".to_owned());
    // Shelves, the second in the trash (their keys are the tickets' first ones).
    app.scope(async || {
        let trashed: laravel::time::Timestamp = "2026-01-01T00:00:00Z".parse().expect("timestamp");
        crate::common::insert_rows(
            "m46_shelves",
            vec![
                laravel::db::Values::new().set("title", "Top".to_owned()),
                laravel::db::Values::new()
                    .set("title", "Gone".to_owned())
                    .set("deleted_at", trashed),
            ],
        )
        .await
    })
    .await
    .expect("shelves");
    let mut actors = Vec::new();
    // Delegated agents: an owner who may do it all, a read-only one, a narrower one, and one the
    // resolver doesn't know.
    let owners = [
        crate::common::user(&app, "full@example.com", "admin").await.id,
        crate::common::user(&app, "held@example.com", "admin,readonly").await.id,
        crate::common::user(&app, "sorts@example.com", "sorter").await.id,
        999_999,
    ];
    for owner in owners {
        for mode in [AccessMode::Full, AccessMode::Standard] {
            let mut helper = actor(
                "agent",
                &format!("agent:user:{owner}/helper"),
                &["admin", "sorter", "stacker"],
            )
            .on_behalf_of(format!("user:{owner}"));
            helper.access_mode = mode;
            actors.push(helper);
        }
    }
    // Hypothetical delegated agents, whose owner an inspection makes up with the same roles (and
    // who has no owner at all outside one).
    for mode in [AccessMode::Standard, AccessMode::ReadOnly] {
        let mut hypothetical =
            actor("agent", "inspect:agent", &["admin", "sorter", "stacker"]).on_behalf_of("inspect:owner");
        hypothetical.access_mode = mode;
        actors.push(hypothetical);
    }
    for role in [
        "admin",
        "banned",
        "viewer",
        "ops",
        "vetoed",
        "boom",
        "clerk",
        "blind",
        "writer",
        "hooked",
        "fieldwork",
        "sorter",
        "stacker",
        "picker",
        "runner",
        "related",
        "dated",
        "invalid",
    ] {
        for kind in ["human", "agent", "service"] {
            actors.push(actor(kind, &format!("{kind}:{role}"), &[role]));
        }
    }
    for kind in ["agent", "human"] {
        let mut standard = actor(kind, &format!("{kind}:standard"), &["admin", "stacker"]);
        standard.access_mode = AccessMode::Standard;
        actors.push(standard);
    }
    let mut read_only = actor("human", "user:read-only", &["admin"]);
    read_only.access_mode = AccessMode::ReadOnly;
    actors.push(read_only);
    let seen = sweep(
        &app,
        actors,
        &[
            "tickets",
            "memos",
            "untitled",
            "coded",
            "hidden",
            "skipped",
            "reports",
            "ledger",
            "offline",
            "racks",
            "teams",
            "assignments",
            "shelves",
            "labels",
            "bins",
            "page.shelving",
        ],
        keys,
    )
    .await;
    assert_documented(&seen, Reached::Fixture);
}

/// Every row `suite` must reach is in `seen`, and every line of `seen` is documented.
#[track_caller]
fn assert_documented(seen: &BTreeSet<String>, suite: Reached) {
    let (missing, undocumented) = detail_gaps(seen, suite);
    assert!(
        missing.is_empty() && undocumented.is_empty(),
        "never written: {missing:#?}\nnot documented: {undocumented:#?}"
    );
}

#[laravel::test(app = crate::m46_tenant::app)]
async fn the_tenant_panel_writes_its_documented_details(app: Application) {
    let claims =
        |team: i64| backroom::claims::Claims::from_json(&serde_json::json!({ "team_id": team })).expect("claims");
    let mut actors = Vec::new();
    for role in ["admin", "member", "stopped", "auditor"] {
        for kind in ["human", "agent"] {
            actors.push(actor(kind, &format!("{kind}:{role}"), &[role]));
            actors.push(actor(kind, &format!("{kind}:{role}:1"), &[role]).claims(claims(1)));
        }
    }
    let seen = sweep(&app, actors, &["tasks", "notices"], vec!["1".to_owned()]).await;
    assert_documented(&seen, Reached::Tenant);
}
