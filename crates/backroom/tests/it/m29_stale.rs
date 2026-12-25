//! Pending input files and live artifacts keep their parent, so a deploy that moves
//! the namespace (or an input's or the artifacts' directory) while they are `attached` fails boot,
//! as file fields' files do.

use laravel::testing::prelude::*;

use crate::common;
use crate::m29_fixtures as fx;

async fn seed(app: &Application, id: &str, target: &str, purpose: &str, parent: &str) {
    let destination = crate::m17_files_fixtures::local_destination(app).await;
    let panel = app
        .resolve::<backroom::PanelRegistry>()
        .await
        .default_panel()
        .id()
        .to_owned();
    let sql = format!(
        "INSERT INTO backroom_uploads (id, panel, token_hash, actor_kind, actor_id, resource, target, purpose, disk, \
         destination, object_key, parent, object_hash, client_name, content_type, size, status, tombstone, claim, \
         record_key, created_at, deadline) VALUES ('{id}', '{panel}', 'token-{id}', 'human', 'user:1', 'items', \
         '{target}', '{purpose}', 'local', '{destination}', '{parent}/{id}.csv', '{parent}', 'hash-{id}', 'a.csv', \
         'text/csv', 10, 'attached', false, 0, 'approval:a-1', '2026-12-05 10:00:00', '2099-12-06 10:00:00')"
    );
    crate::m17_files_fixtures::execute(app, sql).await;
}

#[laravel::test]
async fn a_moved_namespace_with_live_inputs_or_artifacts_fails_boot() {
    let db = common::scratch().leave();
    let first = common::configure_on(fx::panel(|u| u), &db).create();
    first.command("migrate").await.assert_successful();
    seed(&first, "in-1", "@import_gated.file", "action_input", "backroom").await;
    seed(&first, "art-1", "@export#artifact", "artifact", "backroom/artifacts").await;

    let error = common::configure_on(fx::panel(|u| u.namespace("files")), &db)
        .create()
        .boot()
        .await
        .expect_err("a moved namespace fails boot")
        .to_string();
    assert!(
        error.contains("upload input `items@import_gated.file` has 1 live files under the old prefix `backroom/`"),
        "{error}"
    );
    assert!(
        error.contains("artifacts of `items@export` has 1 live files under the old prefix `backroom/artifacts/`"),
        "{error}"
    );
    common::configure_on(fx::panel(|u| u.namespace("files").allow_stale_destinations()), &db)
        .create()
        .boot()
        .await
        .expect("allow_stale_destinations() covers them");
}
