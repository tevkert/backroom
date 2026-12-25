//! `inspect --explain` agrees with the panel: for every actor below, on every resource, each
//! decision it explains grants exactly when the code requests run grants, and every subject it
//! should explain is there.

use backroom::context::{AccessMode, Actor, ActorKind, Surface};
use backroom::inspect::{Verdict, default_surface};
use backroom::{PanelRuntime, Token};
use backroom_test_support::explain::{Case, check, first_keys};
use laravel::testing::prelude::*;

/// The demo's roles, as its policies and actions name them (`src/admin/*.rs`). A role added
/// there belongs here too, so the property reaches it.
const ROLES: [&str; 8] = [
    "admin",
    "ops",
    "pricing",
    "moderator",
    "cleanup",
    "customer",
    "writer",
    "catalog",
];

/// The capability snapshot's actors (`snapshots.rs`).
const SNAPSHOT_ACTORS: [&str; 5] = [
    "agent:moderator",
    "human:ops",
    "human:admin",
    "human:writer",
    "human:customer",
];

fn hypothetical(kind: ActorKind, roles: &[&str]) -> Actor {
    let base = match kind {
        ActorKind::Agent => Actor::agent(format!("inspect:{kind}")),
        ActorKind::Service => Actor::service(format!("inspect:{kind}")),
        _ => Actor::human(format!("inspect:{kind}")),
    };
    base.roles(roles.iter().copied())
}

/// The hypothetical actors: each kind with no role and with each role, the snapshot's, a
/// read-only admin, a `standard` agent admin, and a customer with an `email` claim.
fn hypothetical_actors() -> Vec<Actor> {
    let mut actors = Vec::new();
    for kind in [ActorKind::Human, ActorKind::Agent, ActorKind::Service] {
        actors.push(hypothetical(kind, &[]));
        for role in ROLES {
            actors.push(hypothetical(kind, &[role]));
        }
    }
    for spec in SNAPSHOT_ACTORS {
        let (kind, role) = spec.split_once(':').expect("kind:role");
        let actor = hypothetical(ActorKind::parse(kind).expect("kind"), &[role]);
        if !actors
            .iter()
            .any(|known| known.kind == actor.kind && known.roles == actor.roles)
        {
            actors.push(actor);
        }
    }
    let mut read_only = hypothetical(ActorKind::Human, &["admin"]);
    read_only.access_mode = AccessMode::ReadOnly;
    actors.push(read_only);
    let mut standard = hypothetical(ActorKind::Agent, &["admin"]);
    standard.access_mode = AccessMode::Standard;
    actors.push(standard);
    let mut customer = hypothetical(ActorKind::Human, &["customer"]);
    customer.claims =
        backroom::claims::Claims::from_json(&serde_json::json!({ "email": "sam@example.net" })).expect("claims");
    actors.push(customer);
    actors
}

/// The surfaces a resource is checked on: all five where an `access` hook or a dynamic policy may
/// read the surface, else the actor's own (and `mcp` for the tools).
fn surfaces(rt: &PanelRuntime, slug: &str, actor: &Actor) -> Vec<Surface> {
    let hooked = rt.resource(slug).is_some_and(|res| res.has_access_hook());
    if hooked {
        return vec![Surface::Web, Surface::Api, Surface::Mcp, Surface::Cli, Surface::App];
    }
    let own = default_surface(actor);
    if own == Surface::Mcp {
        vec![own]
    } else {
        vec![own, Surface::Mcp]
    }
}

async fn concrete_actors(rt: &PanelRuntime) -> Vec<Actor> {
    let mut actors = Vec::new();
    // The seeded people (`database/seeders/essentials.rs`): every role a person has.
    for id in 1..=6 {
        actors.push(rt.resolve_human(id.into()).await.expect("seeded person"));
    }
    let panel = backroom::panel().await.expect("panel");
    for token in [
        Token::agent("parity-agent").role("moderator"),
        Token::service("parity-feed").role("catalog"),
    ] {
        let minted = panel.mint(token).await.expect("token minted");
        actors.push(
            backroom::testing::explain::live_actor(rt, &minted.record.id)
                .await
                .expect("live actor"),
        );
    }
    actors
}

/// The default panel.
async fn runtime() -> PanelRuntime {
    laravel::resolve::<backroom::PanelRegistry>()
        .await
        .map(|registry| registry.default_panel().clone())
        .expect("panel")
}

fn slugs(rt: &PanelRuntime) -> Vec<String> {
    backroom::testing::explain::slugs(rt)
}

fn assert_parity(failures: &[String], checked: usize, at_least: usize) {
    assert!(checked >= at_least, "only {checked} explanations checked");
    assert!(
        failures.is_empty(),
        "{} explained decisions differ from the panel:\n{}",
        failures.len(),
        failures.iter().take(80).cloned().collect::<Vec<_>>().join("\n")
    );
}

// Two tests, so each half stays well under a minute in a debug build.
#[laravel::test(app = crate::common::create)]
async fn hypothetical_actors_are_explained_as_the_panel_decides(app: Application) {
    let (failures, checked) = app
        .scope(async move || {
            let rt = runtime().await;
            let mut failures = Vec::new();
            let mut checked = 0;
            // A resource with an `access` hook is also checked against one of its rows: what the
            // hook says there for nobody in particular stays open.
            let admin = rt.context(Actor::human("user:1").roles(["admin"]), Surface::Web, "parity");
            let mut hooked_rows = std::collections::BTreeMap::new();
            for slug in slugs(&rt) {
                if rt.resource(&slug).is_some_and(|res| res.has_access_hook()) {
                    let first = first_keys(&rt, &admin, &slug, 1).await;
                    hooked_rows.insert(slug, first);
                }
            }
            for actor in hypothetical_actors() {
                for slug in &slugs(&rt) {
                    let mut records: Vec<Option<String>> = vec![None];
                    if let Some(rows) = hooked_rows.get(slug) {
                        records.extend(rows.iter().cloned().map(Some));
                    }
                    for surface in surfaces(&rt, slug, &actor) {
                        for record in &records {
                            let case = Case {
                                actor: actor.clone(),
                                hypothetical: true,
                                surface,
                                record: record.clone(),
                            };
                            failures.extend(check(&rt, slug, &case).await);
                            checked += 1;
                        }
                    }
                }
            }
            Ok::<_, laravel::Error>((failures, checked))
        })
        .await
        .expect("parity run");
    assert_parity(&failures, checked, 1000);
}

#[laravel::test(app = crate::common::create)]
async fn concrete_actors_are_explained_as_the_panel_decides(app: Application) {
    let (failures, checked) = app
        .scope(async move || {
            let rt = runtime().await;
            let mut failures = Vec::new();
            let mut checked = 0;
            for actor in concrete_actors(&rt).await {
                for slug in &slugs(&rt) {
                    let own = rt.context(actor.clone(), default_surface(&actor), "parity");
                    // Without a record, two rows the actor lists, and one key no row has.
                    let mut records: Vec<Option<String>> = vec![None];
                    records.extend(first_keys(&rt, &own, slug, 2).await.into_iter().map(Some));
                    records.push(Some("999999".to_owned()));
                    for surface in surfaces(&rt, slug, &actor) {
                        for record in &records {
                            let case = Case {
                                actor: actor.clone(),
                                hypothetical: false,
                                surface,
                                record: record.clone(),
                            };
                            failures.extend(check(&rt, slug, &case).await);
                            checked += 1;
                        }
                    }
                }
            }
            Ok::<_, laravel::Error>((failures, checked))
        })
        .await
        .expect("parity run");
    assert_parity(&failures, checked, 500);
}

/// The explanation of `slug` for a hypothetical `actor` on `surface`.
async fn explained(app: &Application, slug: &str, actor: Actor, surface: Surface) -> backroom::inspect::ExplainReport {
    let slug = slug.to_owned();
    app.scope(async move || {
        let rt = runtime().await;
        let request = backroom::inspect::ExplainRequest::hypothetical(actor).on(surface);
        Ok::<_, laravel::Error>(backroom::inspect::explain(&rt, &slug, &request).await?)
    })
    .await
    .expect("explained")
}

/// The decision about `subject` (its JSON, as the report holds it), its verdict and what decided it.
fn decided(report: &backroom::inspect::ExplainReport, subject: serde_json::Value) -> (Verdict, Option<String>) {
    let decision = report
        .decisions
        .iter()
        .find(|decision| serde_json::to_value(&decision.subject).expect("subject") == subject)
        .unwrap_or_else(|| panic!("no {subject} in {}", backroom::inspect::render_explain(report)));
    let reason = decision
        .reason
        .map(|index| decision.checks[index as usize].detail.clone());
    (decision.verdict, reason)
}

fn operation(op: &str) -> serde_json::Value {
    serde_json::json!({ "kind": "operation", "op": op })
}

/// `ops` edits orders on every surface; the lines' `access` hook refuses a line written on its own.
#[laravel::test(app = crate::common::create)]
async fn ops_updates_orders_and_their_lines_only_through_them(app: Application) {
    let ops = hypothetical(ActorKind::Human, &["ops"]);
    for surface in [Surface::Web, Surface::Api] {
        let orders = explained(&app, "orders", ops.clone(), surface).await;
        assert_eq!(decided(&orders, operation("update")), (Verdict::Allowed, None));
    }
    let lines = explained(&app, "order-lines", ops, Surface::Web).await;
    assert_eq!(
        decided(&lines, operation("update")),
        (
            Verdict::Denied,
            Some("`access` returned `Deny` for `Update` (the policy decided `Allow`)".to_owned())
        )
    );
}

/// A password is written, never read: `read` is readability, not whether the form shows it.
#[laravel::test(app = crate::common::create)]
async fn an_admin_writes_a_password_and_never_reads_it(app: Application) {
    let report = explained(&app, "users", hypothetical(ActorKind::Human, &["admin"]), Surface::Web).await;
    let field = |access: &str| serde_json::json!({ "kind": "field", "field": "password", "access": access });
    assert_eq!(
        decided(&report, field("read")),
        (Verdict::Denied, Some("write-only".to_owned()))
    );
    assert_eq!(decided(&report, field("create")), (Verdict::Allowed, None));
}

/// A moderator's tags: set and attached per record (the moderator's scope), never on create; an
/// agent moderator has no owner key to create with, so no create tool either.
#[laravel::test(app = crate::common::create)]
async fn a_moderators_tags_follow_the_moderators_scope(app: Application) {
    let report = explained(
        &app,
        "articles",
        hypothetical(ActorKind::Agent, &["moderator"]),
        Surface::Mcp,
    )
    .await;
    let relation = |op: &str| serde_json::json!({ "kind": "relation", "field": "tags", "op": op });
    let scope = Some("`scope` for roles [moderator]: status != \"published\"".to_owned());
    assert_eq!(decided(&report, relation("set")), (Verdict::Conditional, scope.clone()));
    assert_eq!(decided(&report, relation("attach")), (Verdict::Conditional, scope));
    let owner_key = Some("`Create` on `articles` needs an owner key: the actor has none".to_owned());
    assert_eq!(
        decided(&report, relation("create")),
        (Verdict::Denied, owner_key.clone())
    );
    assert_eq!(
        decided(
            &report,
            serde_json::json!({ "kind": "tool", "tool": "articles_create" })
        ),
        (Verdict::Denied, owner_key)
    );
    assert_eq!(
        decided(
            &report,
            serde_json::json!({ "kind": "tool", "tool": "articles_attach" })
        ),
        (Verdict::Allowed, None)
    );
}

/// Every detail the demo is documented to reach turns up, with its exact wording, on its own
/// resources (the fixture panels in `backroom`'s tests reach the rest).
#[laravel::test(app = crate::common::create)]
async fn the_demo_writes_its_documented_details(app: Application) {
    let seen = app
        .scope(async move || {
            let rt = runtime().await;
            let mut seen = std::collections::BTreeSet::new();
            let mut actors = hypothetical_actors();
            actors.extend(concrete_actors(&rt).await);
            for actor in actors {
                for slug in &slugs(&rt) {
                    let own = rt.context(Actor::human("user:1").roles(["admin"]), Surface::Web, "parity");
                    let mut records: Vec<Option<String>> = vec![None];
                    records.extend(first_keys(&rt, &own, slug, 2).await.into_iter().map(Some));
                    for surface in [Surface::Web, Surface::Mcp, Surface::Api] {
                        for hypothetical in [true, false] {
                            for record in &records {
                                let mut request = if hypothetical {
                                    backroom::inspect::ExplainRequest::hypothetical(actor.clone())
                                } else {
                                    backroom::inspect::ExplainRequest::new(actor.clone())
                                }
                                .on(surface);
                                if let Some(record) = record {
                                    request = request.record(record.clone());
                                }
                                if let Ok(report) = backroom::inspect::explain(&rt, slug, &request).await {
                                    backroom_test_support::explain::detail_lines(&report, &mut seen);
                                }
                            }
                        }
                    }
                }
            }
            Ok::<_, laravel::Error>(seen)
        })
        .await
        .expect("sweep");
    let (missing, undocumented) =
        backroom_test_support::explain::detail_gaps(&seen, backroom_test_support::explain::Reached::Demo);
    assert!(
        missing.is_empty() && undocumented.is_empty(),
        "never written: {missing:#?}\nnot documented: {undocumented:#?}"
    );
}
