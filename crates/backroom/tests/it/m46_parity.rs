//! The parity property over the fixture panel: every role it names, every kind, on all five
//! surfaces, with and without a record, hypothetical and concrete.

use backroom::context::{AccessMode, Actor, Surface};
use backroom_test_support::explain::{Case, check};
use laravel::testing::prelude::*;

use crate::m46_fixtures::{app, runtime, seed};

/// Every role the fixture's policies, hooks and actions name.
const ROLES: [&str; 15] = [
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
    "counted",
    "fieldwork",
    "sorter",
    "stacker",
    "picker",
];

/// The fixture's own resources, and its page's action owner.
const SLUGS: [&str; 14] = [
    "tickets",
    "memos",
    "untitled",
    "coded",
    "hidden",
    "skipped",
    "reports",
    "ledger",
    "teams",
    "assignments",
    "shelves",
    "labels",
    "bins",
    "page.shelving",
];

const SURFACES: [Surface; 5] = [Surface::Web, Surface::Api, Surface::Mcp, Surface::Cli, Surface::App];

/// `owners` are people the actor resolver knows (a read-only one among them): each gets a
/// delegated agent.
fn actors(owners: &[i64]) -> Vec<Actor> {
    let mut actors = Vec::new();
    for role in ROLES {
        actors.push(Actor::human(format!("user:{role}")).roles([role]));
        actors.push(Actor::agent(format!("agent:{role}")).roles([role]));
    }
    actors.push(Actor::service("service:admin").roles(["admin"]));
    actors.push(Actor::human("user:none"));
    let mut held = Actor::agent("agent:held").roles(["admin"]);
    held.access_mode = AccessMode::Standard;
    actors.push(held);
    let mut read_only = Actor::human("user:read-only").roles(["admin", "clerk"]);
    read_only.access_mode = AccessMode::ReadOnly;
    actors.push(read_only);
    for owner in owners {
        actors.push(
            Actor::agent(format!("agent:user:{owner}/helper"))
                .roles(["admin", "sorter"])
                .on_behalf_of(format!("user:{owner}")),
        );
    }
    actors
}

#[laravel::test(app = app)]
async fn every_explained_decision_matches_the_fixture_panel(app: Application) {
    let mut keys = seed(
        &app,
        &[
            ("One", "open", "a", Some("user:7")),
            ("Two", "closed", "b", None),
            ("Three", "open", "open", None),
        ],
    )
    .await;
    keys.push("999999".to_owned());
    let owners = vec![
        crate::common::user(&app, "full@example.com", "admin").await.id,
        crate::common::user(&app, "held@example.com", "admin,readonly").await.id,
        crate::common::user(&app, "sorts@example.com", "sorter").await.id,
    ];
    let failures = app
        .scope(async move || {
            let rt = runtime().await;
            let mut failures = Vec::new();
            let mut checked = 0;
            for actor in actors(&owners) {
                for slug in SLUGS {
                    for surface in SURFACES {
                        for hypothetical in [true, false] {
                            // Records only for the tickets' tables, which have rows.
                            let mut records = vec![None];
                            if matches!(slug, "tickets" | "memos") {
                                records.extend(keys.iter().cloned().map(Some));
                            }
                            for record in records {
                                let case = Case {
                                    actor: actor.clone(),
                                    hypothetical,
                                    surface,
                                    record,
                                };
                                failures.extend(check(&rt, slug, &case).await);
                                checked += 1;
                            }
                        }
                    }
                }
            }
            assert!(checked > 1000, "only {checked} explanations checked");
            Ok::<_, laravel::Error>(failures)
        })
        .await
        .expect("parity run");
    assert!(
        failures.is_empty(),
        "{} explained decisions differ from the panel:\n{}",
        failures.len(),
        failures.iter().take(60).cloned().collect::<Vec<_>>().join("\n")
    );
}
