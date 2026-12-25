//! MySQL settings backroom depends on. Without strict mode MySQL truncates an
//! out-of-range value instead of refusing it, so boot (and backroom's migration) refuse to
//! run without it, naming the fix; a database that doesn't exist yet (a fresh install, before
//! `migrate`) is left to the migration.

use laravel::testing::prelude::*;

use crate::common;

fn without_strict_mode(url: &str) -> Application {
    common::configure_on(common::panel(), url)
        .with_config(|config, _| {
            let database = config.section_mut::<laravel::config::database::Database>();
            for connection in database.connections.values_mut() {
                *connection = connection
                    .clone()
                    .initialize("SET SESSION sql_mode = 'NO_ENGINE_SUBSTITUTION'");
            }
        })
        .create()
}

#[laravel::test]
async fn boot_refuses_mysql_without_strict_mode() {
    crate::only_on!(MySql, "MySQL's sql_mode");
    let scratch = common::scratch();
    let app = without_strict_mode(scratch.url());
    let error = app.boot().await.expect_err("no strict mode").to_string();
    assert!(error.contains("STRICT_TRANS_TABLES"), "{error}");
    drop(app);
    scratch.discard().await;
}

/// A fresh install: boot skips the check while the database doesn't exist, then `migrate`
/// creates it and backroom's migration refuses to run without strict mode.
#[laravel::test]
async fn a_fresh_install_is_checked_by_the_first_migration() {
    use laravel::testing::MakesConsoleRequests;
    crate::only_on!(MySql, "MySQL's sql_mode");
    let fresh = common::scratch::unborn();
    let app = without_strict_mode(fresh.url());
    // Boot recognises MySQL's "unknown database" (error 1049) and skips the check.
    let booted = app.boot().await.map_err(|error| error.to_string());
    assert!(booted.is_ok(), "{booted:?}");
    let refused = app.command("migrate").await;
    refused.assert_failed();
    assert!(
        refused.error_output().contains("STRICT_TRANS_TABLES"),
        "it names the fix: {}",
        refused.error_output()
    );
    let tables = app
        .scope(async || laravel::db::default_connection()?.schema().tables().await)
        .await
        .expect("tables");
    assert!(
        !tables.iter().any(|table| table.name.starts_with("backroom_")),
        "checked before the first table: {tables:?}"
    );
    fresh.drop(app).await;

    // The control: the same fresh install in strict mode migrates.
    let fresh = common::scratch::unborn();
    let app = common::configure_on(common::panel(), fresh.url()).create();
    app.command("migrate").await.assert_successful();
    fresh.drop(app).await;
}

#[test]
fn the_settings_check_names_each_fix() {
    use backroom::testing::mysql_requirements;
    assert_eq!(
        mysql_requirements("STRICT_TRANS_TABLES,NO_ENGINE_SUBSTITUTION", "8.4.3", false),
        Ok(())
    );
    assert_eq!(mysql_requirements("STRICT_ALL_TABLES", "8.0.19", false), Ok(()));
    let loose = mysql_requirements("NO_ENGINE_SUBSTITUTION", "8.4.3", false).unwrap_err();
    assert!(loose.contains("STRICT_TRANS_TABLES"), "{loose}");
    let old = mysql_requirements("STRICT_TRANS_TABLES", "8.0.18", false).unwrap_err();
    assert!(old.contains("8.0.19"), "{old}");
    let older = mysql_requirements("STRICT_TRANS_TABLES", "5.7.44-log", false).unwrap_err();
    assert!(older.contains("8.0.19"), "{older}");
    // MariaDB's versions are its own; strict mode still counts.
    assert_eq!(
        mysql_requirements("STRICT_TRANS_TABLES", "10.11.6-MariaDB", true),
        Ok(())
    );
    assert!(mysql_requirements("", "10.11.6-MariaDB", true).is_err());
}

/// The identity and key columns the runs tables missed compare exactly on MySQL, as they do on
/// PostgreSQL and SQLite: an actor `User:1` is not `user:1`.
#[laravel::test(app = app)]
async fn identity_columns_compare_exactly(app: Application) {
    let row = |id: &str, actor: &str| {
        laravel::db::Values::new()
            .set("id", id.to_owned())
            .set("trace_id", "t".to_owned())
            .set("surface", "api".to_owned())
            .set("actor_id", actor.to_owned())
            .set("actor_kind", "human".to_owned())
            .set("event", "update".to_owned())
            .set("outcome", "ok".to_owned())
            .set("created_at", laravel::time::Timestamp::UNIX_EPOCH)
    };
    let matched = app
        .scope(async || {
            laravel::db::table("backroom_audit_logs")
                .insert(vec![row("m20-a", "User:1"), row("m20-b", "user:1 ")])
                .await?;
            laravel::db::table("backroom_audit_logs")
                .filter(laravel::db::col("actor_id").eq("user:1"))
                .count()
                .await
        })
        .await
        .expect("audit rows");
    assert_eq!(matched, 0, "neither case nor a trailing space matches");
    if common::driver() != laravel::db::Driver::MySql {
        return;
    }
    let collations = app
        .scope(async || {
            laravel::db::default_connection()?
                .query(
                    "SELECT CONCAT(table_name, '.', column_name, ' ', collation_name) FROM information_schema.columns \
                     WHERE table_schema = DATABASE() AND (\
                     (table_name = 'backroom_approvals' AND column_name IN ('requested_by_id', 'approved_by_id', 'idempotency_key')) \
                     OR (table_name = 'backroom_audit_logs' AND column_name IN ('actor_id', 'record_id', 'subject_id')) \
                     OR (table_name = 'backroom_tokens' AND column_name IN ('actor_id', 'token_hash'))) \
                     ORDER BY 1",
                )
                .select()
                .await?
                .iter()
                .map(|row| row.try_get::<String>(0))
                .collect::<laravel::Result<Vec<String>>>()
        })
        .await
        .expect("collations");
    assert_eq!(collations.len(), 8, "{collations:?}");
    assert!(
        collations.iter().all(|column| column.ends_with(" utf8mb4_0900_bin")),
        "{collations:?}"
    );
}

fn app() -> Application {
    common::configure().create()
}

/// A database whose default collation is `utf8mb4_bin` (a server's `collation_server`) migrates:
/// the exact columns are `utf8mb4_0900_bin` all the same, and the others stay in the database's own.
#[laravel::test]
async fn a_database_in_utf8mb4_bin_migrates() {
    use laravel::testing::MakesConsoleRequests;
    crate::only_on!(MySql, "MySQL's collations");
    let scratch = common::scratch().with_sql(vec![
        "ALTER DATABASE CHARACTER SET utf8mb4 COLLATE utf8mb4_bin".to_owned(),
    ]);
    let app = common::configure_on(common::panel(), scratch.url()).create();
    app.command("migrate").await.assert_successful();
    let columns = app
        .scope(async || {
            laravel::db::default_connection()?
                .query(
                    "SELECT collation_name FROM information_schema.columns WHERE table_schema = DATABASE() AND \
                     (table_name, column_name) IN (('backroom_quotas', 'actor_id'), ('backroom_notifications', 'title')) \
                     ORDER BY column_name",
                )
                .select()
                .await?
                .iter()
                .map(|row| row.try_get::<String>(0))
                .collect::<laravel::Result<Vec<_>>>()
        })
        .await
        .expect("the collations");
    assert_eq!(columns, ["utf8mb4_0900_bin", "utf8mb4_bin"]);
    scratch.drop(app).await;
}
