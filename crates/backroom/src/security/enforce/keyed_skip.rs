//! A keyed create whose guard skips the write leaves its key free. No route pairs a key with a
//! guard that skips (only an import's typed guard skips, on unkeyed writes), so the skip is
//! reached here, through the crate.

use crate::prelude::*;
use laravel::testing::prelude::*;
use serde_json::json;

#[laravel::model::model(table = "keyed_skip_notes")]
#[derive(crate::Admin)]
pub struct KeyedSkipNote {
    pub id: i64,
    pub title: String,
}

async fn count(sql: &'static str) -> i64 {
    laravel::db::default_connection()
        .expect("a connection")
        .query(sql)
        .scalar::<i64>()
        .await
        .expect("a count")
        .unwrap_or(0)
}

#[laravel::test]
async fn a_keyed_create_that_skips_leaves_its_key_free() {
    let path = std::env::temp_dir().join(format!("backroom_keyed_skip_{}.sqlite", std::process::id()));
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
    let url = format!("sqlite://{}?mode=rwc", path.display());
    let app = laravel::Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", url.as_str())])
        .with_providers(|providers| {
            providers.add(
                crate::BackroomPanel::new("main")
                    .admin_roles(["admin"])
                    .discover(module_path!()),
            );
        })
        .create();
    app.command("migrate").await.assert_successful();
    let skipped = app
        .scope(async || {
            laravel::db::default_connection()?
                .query("CREATE TABLE keyed_skip_notes (id INTEGER PRIMARY KEY AUTOINCREMENT, title TEXT NOT NULL)")
                .unprepared()
                .await?;
            let rt = crate::panel().await?;
            let ctx = AdminContext::new(
                Actor::human("user:1").roles(["admin"]),
                Surface::Api,
                rt.container().clone(),
                "test",
            );
            let data = json!({ "title": "skipped" }).as_object().cloned().unwrap_or_default();
            let skipped = super::write::create_keyed_skipping(&rt, &ctx, "keyed-skip-notes", data, "k-skip").await?;
            crate::BackroomResult::Ok((
                skipped,
                count("SELECT COUNT(*) FROM backroom_action_keys").await,
                count("SELECT COUNT(*) FROM keyed_skip_notes").await,
            ))
        })
        .await;
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
    assert!(matches!(skipped, Ok((true, 0, 0))), "{skipped:?}");
}
