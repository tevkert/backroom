//! `inspect --record <id> --trashed`: the record looked up in the trash, the hint when it is only
//! there, and a record the actor can't see there reading as one that doesn't exist.

use backroom::context::{Actor, Surface};
use backroom::inspect::{ExplainReport, ExplainRequest, SurfacesReport};
use backroom::prelude::*;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::m46_fixtures::runtime;
use crate::m63_inspect_mode::app;

/// An order `(status, trashed)`, with `id` when given; its key.
pub async fn order(app: &Application, id: Option<i64>, status: &str, trashed: bool) -> String {
    let status = status.to_owned();
    app.scope(async move || {
        let now = laravel::now().timestamp();
        let mut row = laravel::db::Values::new()
            .set("number", format!("ORD-{}", id.unwrap_or_default()))
            .set("status", status)
            .set("created_at", now)
            .set("updated_at", now);
        if let Some(id) = id {
            row = row.set("id", id);
        }
        if trashed {
            row = row.set("deleted_at", now);
        }
        crate::common::insert_rows("m13_orders", vec![row]).await?;
        let key: Option<i64> = laravel::db::table("m13_orders").max("id").await?;
        Ok::<_, laravel::Error>(id.or(key).expect("a key").to_string())
    })
    .await
    .expect("order")
}

/// A key no order has yet.
async fn free_key(app: &Application) -> i64 {
    app.scope(async || laravel::db::table("m13_orders").max::<i64>("id").await)
        .await
        .expect("max")
        .unwrap_or(0)
        + 500
}

fn editor() -> Actor {
    Actor::human("user:63").roles(["editor"])
}

fn viewer() -> Actor {
    Actor::human("user:64").roles(["viewer"])
}

async fn explained(app: &Application, request: ExplainRequest) -> backroom::Result<ExplainReport> {
    app.scope(async || backroom::inspect::explain(&runtime().await, "m63-orders", &request).await)
        .await
}

async fn surfaces(app: &Application, request: ExplainRequest) -> backroom::Result<SurfacesReport> {
    app.scope(async || backroom::inspect::explain_surfaces(&runtime().await, "m63-orders", &request).await)
        .await
}

/// The `get` decision's verdict and deciding detail.
fn get(report: &ExplainReport) -> (String, String) {
    let decision = report
        .decisions
        .iter()
        .find(|decision| format!("{:?}", decision.subject) == "Operation { op: Get }")
        .expect("get");
    let reason = decision
        .reason
        .and_then(|index| decision.checks.get(index as usize))
        .map(|check| check.detail.clone())
        .unwrap_or_default();
    (format!("{:?}", decision.verdict), reason)
}

#[laravel::test(app = app)]
async fn a_trashed_record_is_explained_where_it_is(app: Application) {
    let key = order(&app, None, "open", true).await;
    let report = explained(&app, ExplainRequest::new(editor()).record(&key).trashed())
        .await
        .expect("explained");
    assert_eq!(get(&report).0, "Allowed", "{report:?}");
    assert!(report.trashed);
    let live = explained(&app, ExplainRequest::new(editor()).record(&key))
        .await
        .expect("explained");
    assert_eq!(
        get(&live),
        (
            "Denied".to_owned(),
            format!("record `{key}` is in the trash (`--trashed` checks it there)")
        )
    );
    assert!(!live.trashed);
    // The writes read the live row, as their routes do.
    let update = report
        .decisions
        .iter()
        .find(|decision| format!("{:?}", decision.subject) == "Operation { op: Update }")
        .expect("update");
    assert_eq!(format!("{:?}", update.verdict), "Denied", "{update:?}");
}

/// A trashed record the actor's lifecycle scope leaves out, or any trashed record for an actor
/// without trash access, gives exactly what a record that doesn't exist gives, looked up in the
/// trash or not, explained or compared across surfaces.
#[laravel::test(app = app)]
async fn a_trashed_record_out_of_reach_reads_as_none(app: Application) {
    let key = free_key(&app).await;
    let id = key.to_string();
    let requests = |actor: Actor| {
        [
            ExplainRequest::new(actor.clone()).record(&id).trashed(),
            ExplainRequest::new(actor.clone()).record(&id),
            ExplainRequest::hypothetical(actor.clone()).record(&id).trashed(),
            ExplainRequest::hypothetical(actor).record(&id),
        ]
    };
    let mut before = Vec::new();
    for actor in [editor(), viewer()] {
        for request in requests(actor) {
            before.push((
                serde_json::to_value(explained(&app, request.clone()).await.expect("explained")).expect("json"),
                serde_json::to_value(surfaces(&app, request).await.expect("surfaces")).expect("json"),
            ));
        }
    }
    // Closed: outside the editor's lifecycle scope; the viewer has no trash at all.
    order(&app, Some(key), "closed", true).await;
    let mut after = Vec::new();
    for actor in [editor(), viewer()] {
        for request in requests(actor) {
            after.push((
                serde_json::to_value(explained(&app, request.clone()).await.expect("explained")).expect("json"),
                serde_json::to_value(surfaces(&app, request).await.expect("surfaces")).expect("json"),
            ));
        }
    }
    assert_eq!(before, after);
    // The same row, open, is the editor's to see in the trash.
    let open = order(&app, None, "open", true).await;
    let report = explained(&app, ExplainRequest::new(viewer()).record(&open).trashed())
        .await
        .expect("explained");
    assert_eq!(
        get(&report),
        ("Denied".to_owned(), "the actor can't see deleted records".to_owned())
    );
}

#[laravel::test(app = app)]
async fn trashed_goes_with_a_record_on_a_resource_with_a_trash(app: Application) {
    let key = order(&app, None, "open", true).await;
    let refused = |result: &backroom::Result<ExplainReport>| match result {
        Err(BackroomError::Validation { fields, .. }) => fields.keys().cloned().collect::<Vec<_>>(),
        other => panic!("not a 422: {other:?}"),
    };
    assert_eq!(
        refused(&explained(&app, ExplainRequest::new(editor()).trashed()).await),
        ["trashed"]
    );
    for slug in ["m63-drafts", "page.m63desk"] {
        let request = ExplainRequest::new(editor()).record(&key).trashed();
        let answer = app
            .scope(async || backroom::inspect::explain(&runtime().await, slug, &request).await)
            .await;
        assert_eq!(refused(&answer), ["trashed"], "{slug}");
        let compared = app
            .scope(async || backroom::inspect::explain_surfaces(&runtime().await, slug, &request).await)
            .await;
        assert!(matches!(compared, Err(BackroomError::Validation { .. })), "{slug}");
    }
}

/// Both reports say `trashed` only when the record was looked up in the trash, and a report
/// written before the key reads as not.
#[laravel::test(app = app)]
async fn the_reports_say_trashed_only_when_it_was(app: Application) {
    let key = order(&app, None, "open", true).await;
    for (request, trashed) in [
        (ExplainRequest::new(editor()).record(&key).trashed(), true),
        (ExplainRequest::new(editor()).record(&key), false),
    ] {
        let report = serde_json::to_value(explained(&app, request.clone()).await.expect("explained")).expect("json");
        let compared = serde_json::to_value(surfaces(&app, request).await.expect("surfaces")).expect("json");
        for value in [&report, &compared] {
            assert_eq!(value.get("trashed"), trashed.then_some(&Value::Bool(true)), "{value}");
        }
    }
    let old = json!({
        "version": 1, "resource": "m63-orders",
        "actor": { "kind": "human", "roles": [], "access_mode": "full", "hypothetical": false, "claims": [] },
        "surface": "web", "decisions": []
    });
    let report: ExplainReport = serde_json::from_value(old).expect("an older report reads");
    assert!(!report.trashed);
    let ada = crate::common::user(&app, "ada-trashed@example.com", "editor").await;
    let text = app
        .command(&format!(
            "backroom:inspect m63-orders --user {} --explain --record {key} --trashed --surface {}",
            ada.id,
            Surface::Api.as_str()
        ))
        .await;
    text.assert_exit_code(0);
    assert!(
        text.output().contains(&format!("record {key} (in the trash)")),
        "{}",
        text.output()
    );
}
