//! A write that waits on another session's row lock past the server's lock timeout
//! (PostgreSQL `55P03`, MySQL `1205`) goes through the busy retry, then answers `503 busy`, never a
//! `500`. A real lock on a scratch database: a second session holds the row while the request
//! runs. SQLite's busy path has its own tests (`m9`).

use std::time::Duration;

use backroom::ActorKind;
use laravel::testing::MakesConsoleRequests;
use laravel::testing::prelude::*;
use serde_json::json;

use crate::common;

/// Holds `articles` row `id` locked from its own session until released.
struct Holder {
    tx: laravel::db::Transaction<'static>,
    connection: laravel::db::Connection,
}

impl Holder {
    async fn release(self) {
        let _ = self.tx.rollback().await;
        self.connection.close().await;
    }
}

async fn hold(url: &str, id: i64) -> Holder {
    let connection = common::scratch::connect(url);
    let mut tx = connection.begin().await.expect("begin");
    let lock = format!("SELECT id FROM articles WHERE id = {id} FOR UPDATE");
    tx.query(laravel::db::AssertSqlSafe(lock)).select().await.expect("lock");
    Holder { tx, connection }
}

#[laravel::test]
async fn a_lock_wait_timeout_is_busy() {
    crate::skip_on!(Sqlite, "SQLite's busy path has its own tests (m9)");
    let scratch = common::scratch();
    // Short lock waits, so the three tries stay quick.
    let app = common::configure_on(common::panel(), scratch.url())
        .with_config(|config, _| {
            let database = config.section_mut::<laravel::config::database::Database>();
            let init = match common::driver() {
                laravel::db::Driver::Postgres => "SET lock_timeout = '300ms'",
                _ => "SET SESSION innodb_lock_wait_timeout = 1",
            };
            for connection in database.connections.values_mut() {
                *connection = connection.clone().initialize(init);
            }
        })
        .create();
    app.command("migrate").await.assert_successful();
    let article = common::article(&app, "Locked", "draft").await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;

    let holder = hold(scratch.url(), article.id).await;
    let started = std::time::Instant::now();
    let response = app
        .patch(format!("/api/admin/v2/resources/articles/records/{}", article.id))
        .token(&admin)
        .json(json!({ "title": "Waited" }))
        .await;
    holder.release().await;
    response.assert_status(503);
    assert_eq!(response.json()["error"]["code"], "busy", "{}", response.text());
    assert!(started.elapsed() < Duration::from_secs(30));
    scratch.drop(app).await;
}
