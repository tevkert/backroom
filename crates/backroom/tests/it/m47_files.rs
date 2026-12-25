//! A preview's file values: a stored key on the written side shows as a read would show it, and
//! a writer that can't read the row sees its own upload as the metadata the check read.

use backroom::prelude::*;
use backroom::{ActorKind, Surface};
use laravel::model::model;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common;
use crate::m17_files_fixtures::{self as fx, API, png};

/// `blind` updates these products but reads none named `Mug`.
#[model(table = "m17_products")]
#[derive(Admin)]
pub struct BlindProduct {
    pub id: i64,
    pub name: String,
    pub image: Option<String>,
}

#[backroom::resource]
impl ModelResource for BlindProduct {
    fn fields(f: &mut Fields<Self>) {
        f.field(BlindProduct::id);
        f.field(BlindProduct::name);
        f.field(BlindProduct::image).image().directory("products");
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .scope(["blind"], Ops::READ, field(BlindProduct::name).ne("Mug"))
            .allow(["blind"], Ops::UPDATE)
    }
}

fn app() -> Application {
    common::configure_with(fx::panel(|u| u).discover(module_path!())).create()
}

async fn admin(app: &Application) -> String {
    common::token(app, "user:1", ActorKind::Human, &["admin"]).await
}

/// The upload token for `bytes` as `name`, sent to `resource.field` by `token`.
async fn upload(app: &Application, token: &str, resource: &str, field: &str, name: &str, bytes: &[u8]) -> String {
    let response = fx::post(app, token, fx::upload_form(resource, field, name, bytes)).await;
    response.assert_status(201);
    response.json()["upload"].as_str().unwrap_or_default().to_owned()
}

#[laravel::test(app = app)]
async fn a_stored_key_on_the_written_side_shows_as_a_read_shows_it(app: Application) {
    let _disk = fx::fake_local(&app).await;
    fx::products(&app).await;
    let admin = admin(&app).await;
    let own = fx::attach(&app, &admin, 1, "image", "own.png", &png(64)).await;
    let other = fx::attach(&app, &admin, 2, "image", "other.png", &png(80)).await;
    let changes = app
        .scope(async move || {
            let rt = backroom::panel().await?;
            let actor = Actor::new("user:1", ActorKind::Human).roles(["admin"]);
            let ctx = rt.context(actor, Surface::Api, "t");
            let before = json!({ "id": 1, "name": "Mug", "image": null });
            let mut shown = Vec::new();
            for key in [&own, &other] {
                let after = json!({ "id": 1, "image": key });
                shown.push(backroom::testing::dry_run_changes(&rt, &ctx, "products", before.clone(), after).await?);
            }
            let kept = json!({ "id": 1, "name": "Mug", "image": own });
            shown.push(backroom::testing::dry_run_changes(&rt, &ctx, "products", kept.clone(), kept).await?);
            Ok::<_, backroom::BackroomError>(shown)
        })
        .await
        .expect("shown");
    // The record's own file: its ledger metadata.
    assert_eq!(
        changes[0],
        vec![json!({
            "field": "image",
            "before": null,
            "after": { "name": "own.png", "type": "image/png", "size": 64 },
        })]
    );
    // Another record's file: described as a read of this record would describe it, never its key.
    assert_eq!(
        changes[1],
        vec![json!({
            "field": "image",
            "before": null,
            "after": { "name": "Image", "type": "application/octet-stream", "size": null },
        })]
    );
    // The stored key written back: no change.
    assert_eq!(changes[2], Vec::<Value>::new());
}

#[laravel::test(app = app)]
async fn a_blind_writer_sees_its_upload_as_the_metadata_the_check_read(app: Application) {
    let _disk = fx::fake_local(&app).await;
    fx::products(&app).await;
    let blind = common::token(&app, "agent:m47-blind", ActorKind::Agent, &["blind"]).await;
    let read = app
        .get(format!("{API}/resources/blind-products/records/1"))
        .token(&blind)
        .await;
    assert_eq!(read.status(), 404, "the row is unreadable");
    let token = upload(&app, &blind, "blind-products", "image", "mine.png", &png(96)).await;
    let response = app
        .patch(format!("{API}/resources/blind-products/records/1/dry-run"))
        .token(&blind)
        .json(json!({ "name": "Cup", "image": { "upload": token } }))
        .await;
    let body: Value = response.json();
    assert_eq!(response.status(), 200, "{body}");
    let mut changes = body["changes"].as_array().cloned().unwrap_or_default();
    changes.sort_by(|a, b| a["field"].as_str().cmp(&b["field"].as_str()));
    assert_eq!(
        changes,
        vec![
            json!({ "field": "image", "after": { "name": "mine.png", "type": "image/png", "size": 96 } }),
            json!({ "field": "name", "after": "Cup" }),
        ],
        "{body}"
    );
}

#[laravel::test(app = app)]
async fn an_upload_shows_as_its_metadata_beside_the_stored_file(app: Application) {
    let _disk = fx::fake_local(&app).await;
    fx::products(&app).await;
    let admin = admin(&app).await;
    fx::attach(&app, &admin, 1, "image", "old.png", &png(64)).await;
    let token = upload(&app, &admin, "products", "image", "new.png", &png(72)).await;
    let response = app
        .patch(format!("{API}/resources/products/records/1/dry-run"))
        .token(&admin)
        .json(json!({ "image": { "upload": token } }))
        .await;
    let body: Value = response.json();
    assert_eq!(response.status(), 200, "{body}");
    assert_eq!(
        body["changes"],
        json!([{
            "field": "image",
            "before": { "name": "old.png", "type": "image/png", "size": 64 },
            "after": { "name": "new.png", "type": "image/png", "size": 72 },
        }]),
        "{body}"
    );
}
