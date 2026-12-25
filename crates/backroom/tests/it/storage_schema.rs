//! The tables `migrate` makes: the same schema on every database as the recorded one, and a
//! `migrate` that completes whatever an interrupted one left.

use crate::common;

use laravel::Application;
use laravel::db::Driver;
use laravel::testing::MakesConsoleRequests;

/// Every table backroom makes.
const TABLES: [&str; 15] = [
    "backroom_action_keys",
    "backroom_actor_tenants",
    "backroom_approvals",
    "backroom_artifacts",
    "backroom_audit_logs",
    "backroom_impersonations",
    "backroom_notification_reads",
    "backroom_notification_recipients",
    "backroom_notifications",
    "backroom_oauth_clients",
    "backroom_oauth_flows",
    "backroom_quotas",
    "backroom_runs",
    "backroom_tokens",
    "backroom_uploads",
];

/// The schema of `app`'s database as text: each table's columns (type, nullability, default and, on
/// MySQL, collation) and indexes, in name order. The order columns were added in isn't part of it.
async fn described(app: &Application) -> String {
    let tables = app
        .scope(async || laravel::db::default_connection()?.schema().tables().await)
        .await
        .expect("tables");
    let mut names: Vec<String> = tables
        .into_iter()
        .map(|table| table.name)
        .filter(|name| name.starts_with("backroom_"))
        .collect();
    names.sort();
    assert_eq!(names, TABLES);
    let collations = collations(app).await;
    let mut text = String::new();
    for table in TABLES {
        text.push_str(&format!("{table}\n"));
        let mut columns = app
            .scope(async move || laravel::db::default_connection()?.schema().columns(table).await)
            .await
            .expect("columns");
        columns.sort_by(|a, b| a.name.cmp(&b.name));
        for column in columns {
            let null = if column.nullable { "null" } else { "not null" };
            let default = column.default.map_or_else(String::new, |sql| format!(" default {sql}"));
            let collation = collations
                .iter()
                .find(|(at, _)| *at == format!("{table}.{}", column.name))
                .map_or_else(String::new, |(_, collation)| format!(" {collation}"));
            text.push_str(&format!(
                "  {} {} {null}{default}{collation}\n",
                column.name, column.type_name
            ));
        }
        let mut indexes: Vec<String> = common::indexes(app, table)
            .await
            .into_iter()
            .map(|index| {
                let columns = index.columns.join(", ");
                match (index.primary, index.unique) {
                    (true, _) => format!("  primary ({columns})\n"),
                    (false, true) => format!("  unique {} ({columns})\n", index.name),
                    (false, false) => format!("  index {} ({columns})\n", index.name),
                }
            })
            .collect();
        indexes.sort();
        text.push_str(&indexes.concat());
    }
    text
}

/// Each text column's collation on MySQL, as `table.column` and its name; none elsewhere.
async fn collations(app: &Application) -> Vec<(String, String)> {
    if common::driver() != Driver::MySql {
        return Vec::new();
    }
    app.scope(async || {
        laravel::db::default_connection()?
            .query(
                "SELECT CONCAT(table_name, '.', column_name), collation_name FROM information_schema.columns \
                 WHERE table_schema = DATABASE() AND collation_name IS NOT NULL",
            )
            .select()
            .await?
            .iter()
            .map(|row| Ok((row.try_get::<String>(0)?, row.try_get::<String>(1)?)))
            .collect::<laravel::Result<Vec<_>>>()
    })
    .await
    .expect("collations")
}

/// Where the schema of `app`'s database is recorded, by what the server says it is: a MariaDB
/// server answers to a MySQL address too.
async fn recorded(app: &Application) -> std::path::PathBuf {
    let driver = app
        .scope(async || Ok::<_, laravel::Error>(laravel::db::default_connection()?.driver()))
        .await
        .expect("a connection");
    let database = match driver {
        Driver::Sqlite => "sqlite",
        Driver::Postgres => "postgres",
        Driver::MySql => "mysql",
        other => panic!("no schema is recorded for {other:?}"),
    };
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/golden/schema-{database}.txt"))
}

/// `app`'s schema is the recorded one.
async fn assert_complete(app: &Application, after: &str) {
    let text = described(app).await;
    let recorded = std::fs::read_to_string(recorded(app).await).unwrap_or_default();
    assert!(text == recorded, "{after}, the schema is\n{text}\nand not\n{recorded}");
}

/// A database of its own, in MySQL's default collation whatever the server's: the recording names
/// the collation of each text column.
fn scratch() -> common::scratch::Scratch {
    let scratch = common::scratch();
    if common::driver() != Driver::MySql {
        return scratch;
    }
    scratch.with_sql(vec![
        "ALTER DATABASE CHARACTER SET utf8mb4 COLLATE utf8mb4_0900_ai_ci".to_owned(),
    ])
}

fn on(scratch: &common::scratch::Scratch) -> Application {
    common::configure_on(common::panel(), scratch.url()).create()
}

/// A new database gets exactly the recorded schema (`UPDATE_GOLDEN=1` records it).
#[laravel::test]
async fn a_fresh_install_has_the_recorded_schema() {
    let scratch = scratch();
    let app = on(&scratch);
    app.command("migrate").await.assert_successful();
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(recorded(&app).await, described(&app).await).expect("written");
    }
    assert_complete(&app, "after a fresh install").await;
    scratch.drop(app).await;
}

/// `migrate` once more has nothing to do, and `migrate:fresh` starts over.
#[laravel::test]
async fn migrating_again_or_afresh_ends_at_the_same_schema() {
    let scratch = scratch();
    let app = on(&scratch);
    app.command("migrate").await.assert_successful();
    app.command("migrate").await.assert_successful();
    assert_complete(&app, "after a second migrate").await;
    app.command("migrate:fresh").await.assert_successful();
    assert_complete(&app, "after migrate:fresh").await;
    scratch.drop(app).await;
}

const MIGRATION: &str = "2026_12_30_000001_create_backroom_tables";

async fn forget_the_migration(app: &Application) {
    let sql = format!("DELETE FROM migrations WHERE migration = '{MIGRATION}'");
    execute(app, vec![sql]).await;
}

async fn execute(app: &Application, statements: Vec<String>) {
    app.scope(async move || {
        for sql in statements {
            laravel::db::default_connection()?
                .query(laravel::db::AssertSqlSafe(sql))
                .statement()
                .await?;
        }
        Ok::<_, laravel::Error>(())
    })
    .await
    .expect("statement");
}

/// Drops every index of `table` but its primary key.
async fn drop_indexes(app: &Application, table: &'static str) {
    for index in common::indexes(app, table).await {
        if index.primary {
            continue;
        }
        app.scope(async move || {
            laravel::db::default_connection()?
                .schema()
                .alter(table, |blueprint| {
                    if index.unique {
                        blueprint.drop_unique(index.name.as_str());
                    } else {
                        blueprint.drop_index(index.name.as_str());
                    }
                })
                .await
        })
        .await
        .expect("dropped");
    }
}

/// How often the migration is recorded as run.
async fn recorded_runs(app: &Application) -> i64 {
    common::count_sql(
        app,
        format!("SELECT COUNT(*) FROM migrations WHERE migration = '{MIGRATION}'"),
    )
    .await
}

/// A database whose tables are all there but whose migration isn't recorded keeps its rows, and the
/// migration is recorded again. So does one an earlier build made in several migrations.
#[laravel::test]
async fn a_forgotten_migration_runs_again_over_its_own_tables() {
    let scratch = scratch();
    let app = on(&scratch);
    app.command("migrate").await.assert_successful();
    execute(&app, vec![quota_row()]).await;
    forget_the_migration(&app).await;
    execute(
        &app,
        vec![
            "INSERT INTO migrations (migration, batch) VALUES ('2026_12_01_000001_create_backroom_tokens_table', 1)"
                .into(),
        ],
    )
    .await;
    app.command("migrate").await.assert_successful();
    assert_eq!(recorded_runs(&app).await, 1);
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM backroom_quotas").await, 1);
    assert_complete(&app, "after the migration ran twice").await;
    scratch.drop(app).await;
}

fn quota_row() -> String {
    let count = if common::driver() == Driver::MySql {
        "`count`"
    } else {
        "count"
    };
    format!(
        "INSERT INTO backroom_quotas (actor_kind, actor_id, name, window_start, {count}) \
         VALUES ('human', 'user:1', 'runs', 0, 1)"
    )
}

/// MySQL commits each step of a migration that then fails. Wherever it stopped, the next
/// `migrate` makes what is missing and leaves what is there.
#[laravel::test]
async fn an_interrupted_install_is_completed() {
    // Between two tables, right after creating the first of them; and between two indexes.
    let between_tables = [
        "backroom_artifacts",
        "backroom_impersonations",
        "backroom_oauth_flows",
        "backroom_oauth_clients",
        "backroom_actor_tenants",
    ];
    for missing in [&between_tables[..], &[]] {
        let scratch = scratch();
        let app = on(&scratch);
        app.command("migrate").await.assert_successful();
        execute(&app, vec![quota_row()]).await;
        forget_the_migration(&app).await;
        execute(
            &app,
            missing.iter().map(|table| format!("DROP TABLE {table}")).collect(),
        )
        .await;
        let indexed = missing.is_empty();
        for table in TABLES.into_iter().filter(|table| !missing.contains(table)) {
            // The tokens' indexes come first, so a run that stopped among the indexes left those.
            if !(indexed && table == "backroom_tokens") {
                drop_indexes(&app, table).await;
            }
        }
        if !indexed && common::driver() == Driver::MySql {
            // The last table made is as the builder makes it: compared in the default collation.
            execute(
                &app,
                vec![
                    "ALTER TABLE backroom_uploads MODIFY actor_id VARCHAR(128) COLLATE utf8mb4_0900_ai_ci NOT NULL, \
                     MODIFY purpose VARCHAR(16) COLLATE utf8mb4_0900_ai_ci NOT NULL DEFAULT 'field'"
                        .into(),
                    "ALTER TABLE backroom_approvals MODIFY target_hashes_json TEXT NULL".into(),
                ],
            )
            .await;
        }
        app.command("migrate").await.assert_successful();
        assert_eq!(recorded_runs(&app).await, 1);
        assert_eq!(common::count(&app, "SELECT COUNT(*) FROM backroom_quotas").await, 1);
        assert_complete(&app, &format!("after an install stopped without {missing:?}")).await;
        scratch.drop(app).await;
    }
}
