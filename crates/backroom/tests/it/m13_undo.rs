//! An Undo restores its own deletion only. A soft `DELETE` answers an opaque
//! Undo marker (`Backroom-Trashed-At`: the stored `deleted_at` and the deletion's audit row);
//! `@restore` with `if_trashed_at` checks it under the row lock and answers `409 record_changed`
//! once the record was restored and trashed again, even within one clock tick, or re-trashed
//! outside backroom.

use crate::common;

use crate::common::token;
use backroom::prelude::*;
use laravel::model::model;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

#[model(table = "m13_orders")]
#[derive(Admin)]
pub struct Order {
    pub id: i64,
    pub number: String,
    pub status: String,
    pub vendor_id: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub deleted_at: Option<Timestamp>,
}

#[backroom::resource]
impl ModelResource for Order {
    fn fields(f: &mut Fields<Self>) {
        f.field(Order::id);
        f.field(Order::number);
        f.field(Order::status);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["trasher"], Ops::LIST | Ops::GET | Ops::DELETE)
            .allow(["picky"], Ops::LIST | Ops::GET | Ops::DELETE)
            .scope(["picky"], Ops::RESTORE, field(Order::status).eq("pending"))
    }
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

const API: &str = "/api/admin/v2";

async fn trash(app: &Application, raw: &str, id: &str) -> String {
    let response = app
        .delete(format!("{API}/resources/orders/records/{id}"))
        .token(raw)
        .await;
    response.assert_status(204);
    response
        .headers()
        .get("backroom-trashed-at")
        .and_then(|value| value.to_str().ok())
        .expect("a soft delete names its trash")
        .to_owned()
}

async fn restore(app: &Application, raw: &str, id: &str, marker: Option<&str>) -> TestResponse {
    let mut body = json!({ "target_ids": [id] });
    if let Some(marker) = marker {
        body["if_trashed_at"] = json!(marker);
    }
    app.post(format!("{API}/resources/orders/actions/@restore"))
        .token(raw)
        .json(body)
        .await
}

#[laravel::test(app = app)]
async fn an_undo_restores_its_own_deletion_only(app: Application) {
    let ada = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let bob = token(&app, "user:2", ActorKind::Human, &["admin"]).await;
    let created = app
        .post(format!("{API}/resources/orders"))
        .token(&ada)
        .json(json!({ "number": "U-1", "status": "pending" }))
        .await;
    created.assert_status(201);
    let id = created.json()["data"]["id"].to_string();

    let first = trash(&app, &ada, &id).await;
    // Someone else restores it and trashes it again while Ada's Undo is still on screen.
    restore(&app, &bob, &id, None).await.assert_ok();
    let second = trash(&app, &bob, &id).await;
    assert_ne!(first, second, "each deletion has its own marker");

    let stale = restore(&app, &ada, &id, Some(&first)).await;
    stale.assert_status(409);
    assert_eq!(stale.json()["error"]["code"], "record_changed", "{}", stale.text());
    let still = app
        .get(format!("{API}/resources/orders/records/{id}?trashed=with"))
        .token(&ada)
        .await;
    assert!(
        still.json()["trashed"].as_bool().unwrap_or(false),
        "Bob's deletion stands"
    );

    restore(&app, &ada, &id, Some(&second)).await.assert_ok();
    let back = app
        .get(format!("{API}/resources/orders/records/{id}"))
        .token(&ada)
        .await;
    back.assert_ok();

    // The precondition belongs to a one-record restore only.
    let marker = trash(&app, &ada, &id).await;
    let wrong = app
        .post(format!("{API}/resources/orders/actions/@force_delete"))
        .token(&ada)
        .json(json!({ "target_ids": [id], "if_trashed_at": marker }))
        .await;
    wrong.assert_status(422);
}

#[laravel::test(app = app)]
async fn a_delete_names_its_trash_only_to_an_actor_who_may_restore_that_record(app: Application) {
    let ada = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let trasher = token(&app, "user:3", ActorKind::Human, &["trasher"]).await;
    let picky = token(&app, "user:4", ActorKind::Human, &["picky"]).await;
    let mut ids = Vec::new();
    for (number, status) in [("N-1", "pending"), ("N-2", "paid"), ("N-3", "pending")] {
        let created = app
            .post(format!("{API}/resources/orders"))
            .token(&ada)
            .json(json!({ "number": number, "status": status }))
            .await;
        created.assert_status(201);
        ids.push(created.json()["data"]["id"].to_string());
    }

    // No `Restore` at all: the deletion stands, with no Undo to offer.
    let response = app
        .delete(format!("{API}/resources/orders/records/{}", ids[0]))
        .token(&trasher)
        .await;
    response.assert_status(204);
    assert!(
        response.headers().get("backroom-trashed-at").is_none(),
        "no Restore, no marker"
    );

    // `Restore` scoped to pending orders: a paid one gets no marker, a pending one does.
    let response = app
        .delete(format!("{API}/resources/orders/records/{}", ids[1]))
        .token(&picky)
        .await;
    response.assert_status(204);
    assert!(
        response.headers().get("backroom-trashed-at").is_none(),
        "outside the Restore scope"
    );
    let marker = trash(&app, &picky, &ids[2]).await;
    restore(&app, &picky, &ids[2], Some(&marker)).await.assert_ok();
}

/// The `deleted_at` part of an Undo marker (the last of its three `:`-separated parts).
fn deleted_at(marker: &str) -> &str {
    marker.splitn(3, ':').nth(2).expect("a marker has three parts")
}

#[laravel::test(app = app)]
async fn an_undo_tells_deletions_apart_within_one_clock_tick(app: Application) {
    let ada = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let created = app
        .post(format!("{API}/resources/orders"))
        .token(&ada)
        .json(json!({ "number": "F-1", "status": "pending" }))
        .await;
    created.assert_status(201);
    let id = created.json()["data"]["id"].to_string();

    // A low-precision schema stores both deletions at the same instant: here the clock stops.
    app.travel_to("2026-12-04T10:00:00Z".parse::<Timestamp>().expect("time"));
    let first = trash(&app, &ada, &id).await;
    restore(&app, &ada, &id, None).await.assert_ok();
    let second = trash(&app, &ada, &id).await;
    assert_eq!(deleted_at(&first), deleted_at(&second), "the same stored deleted_at");
    assert_ne!(first, second, "two deletions, two markers");

    let stale = restore(&app, &ada, &id, Some(&first)).await;
    stale.assert_status(409);
    assert_eq!(stale.json()["error"]["code"], "record_changed", "{}", stale.text());
    restore(&app, &ada, &id, Some(&second)).await.assert_ok();
}

#[laravel::test(app = app)]
async fn an_undo_refuses_a_record_re_trashed_outside_backroom(app: Application) {
    let ada = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let created = app
        .post(format!("{API}/resources/orders"))
        .token(&ada)
        .json(json!({ "number": "X-1", "status": "pending" }))
        .await;
    created.assert_status(201);
    let id = created.json()["data"]["id"].to_string();
    let marker = trash(&app, &ada, &id).await;

    // Restored and trashed again by app code that writes no audit row.
    let key: i64 = id.parse().expect("id");
    let later = laravel::now().timestamp() + laravel::time::SignedDuration::from_secs(60);
    Order::query()
        .filter(Order::id.eq(key))
        .update()
        .deleted_at(Some(later))
        .await
        .expect("re-trashed");

    let stale = restore(&app, &ada, &id, Some(&marker)).await;
    stale.assert_status(409);
    assert_eq!(stale.json()["error"]["code"], "record_changed", "{}", stale.text());
    // A malformed marker never matches either.
    restore(&app, &ada, &id, Some("not-a-marker")).await.assert_status(409);
}
