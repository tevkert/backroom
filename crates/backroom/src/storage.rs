//! MySQL-only DDL for backroom's tables.
//!
//! On MySQL and MariaDB the default collations compare text case- and accent-insensitively and
//! ignore trailing spaces, so actor IDs, recipient kinds and values (user IDs and roles),
//! idempotency keys and claim IDs get a binary NO PAD collation and compare exactly, as they do on
//! PostgreSQL and SQLite: `utf8mb4_0900_bin` on MySQL 8+, `utf8mb4_nopad_bin` on MariaDB
//! ([`exact_collation`], from `SELECT VERSION()`). MySQL before 8.0 has no NO PAD collation; there
//! the columns get `utf8mb4_bin`, which compares bytes but ignores trailing spaces. Per-target
//! hash columns (one hash per target, up to `max_targets`) are `LONGTEXT`, past `TEXT`'s 64 KiB.
//!
//! They are `VARCHAR`, not `VARBINARY`, because laravel-rust-database 0.2.0 decoded a `String`
//! through sqlx-mysql 0.9.1, which refused a column whose collation is `binary` (as every
//! `VARBINARY` column's is) as a `str`. 0.3.0's native MySQL driver accepts it; the columns stayed
//! `VARCHAR`.
//!
//! The changes are one `ALTER TABLE … MODIFY` per table, run by the migration right after it
//! creates the table, on MySQL and MariaDB only. They are raw SQL rather than
//! the schema builder's column `collation` / `long_text` so their text is tested here: the test
//! build has no MySQL driver to compile the builder's DDL with.

use laravel::db::{AssertSqlSafe, Driver, Transaction};

/// An exactly compared identity column of `length` characters.
const fn exact(length: u16, nullable: bool) -> Column {
    Column::Exact { length, nullable }
}

/// A `LONGTEXT NULL` column.
const LONG: Column = Column::Long;

/// The `panel` column, exact and `NOT NULL DEFAULT 'main'` (a `MODIFY` restates the
/// default, or it would drop it).
const PANEL: (&str, Column) = (
    "panel",
    Column::ExactDefault {
        length: 128,
        default: "main",
    },
);

/// How a column is redefined.
#[derive(Clone, Copy)]
enum Column {
    /// `VARCHAR(length) CHARACTER SET utf8mb4 COLLATE <the exact collation>`.
    Exact { length: u16, nullable: bool },
    /// `LONGTEXT NULL`.
    Long,
    /// `VARCHAR(length) CHARACTER SET utf8mb4 COLLATE <the exact collation> NOT NULL DEFAULT '<default>'`.
    ExactDefault { length: u16, default: &'static str },
}

/// The redefined columns of each table, in the order they are modified (each restates the builder's
/// type and nullability).
const COLUMNS: &[(&str, &[(&str, Column)])] = &[
    (
        "backroom_tokens",
        &[
            PANEL,
            ("actor_id", exact(128, false)),
            ("token_hash", exact(64, false)),
            ("on_behalf_of", exact(128, true)),
            ("oauth_client_id", exact(64, true)),
        ],
    ),
    (
        "backroom_approvals",
        &[
            PANEL,
            ("tenant", exact(64, true)),
            ("idempotency_key", exact(128, false)),
            ("requested_by_id", exact(128, false)),
            ("approved_by_id", exact(128, true)),
            ("on_behalf_of", exact(128, true)),
            ("confirm_by_id", exact(128, true)),
            ("target_hashes_json", LONG),
        ],
    ),
    (
        "backroom_audit_logs",
        &[
            PANEL,
            ("actor_id", exact(128, false)),
            ("record_id", exact(128, true)),
            ("subject_id", exact(128, true)),
            ("impersonator_id", exact(128, true)),
            ("on_behalf_of", exact(128, true)),
        ],
    ),
    (
        "backroom_runs",
        &[
            PANEL,
            ("tenant", exact(64, true)),
            ("idempotency_key", exact(128, false)),
            ("requested_by_id", exact(128, false)),
            ("on_behalf_of", exact(128, true)),
            ("approved_by_id", exact(128, true)),
            ("cancel_requested_by_id", exact(128, true)),
            ("target_hashes_json", LONG),
        ],
    ),
    (
        "backroom_action_keys",
        &[
            PANEL,
            ("actor_id", exact(128, false)),
            ("idempotency_key", exact(128, false)),
            ("tenant", exact(64, true)),
            ("on_behalf_of", exact(128, true)),
            ("claim_id", exact(64, true)),
        ],
    ),
    ("backroom_quotas", &[PANEL, ("actor_id", exact(128, false))]),
    (
        "backroom_notifications",
        &[
            PANEL,
            ("tenant", exact(64, true)),
            ("sender_id", exact(128, true)),
            ("approval_id", exact(64, true)),
            ("dedupe_key", exact(64, true)),
        ],
    ),
    (
        "backroom_notification_recipients",
        &[("kind", exact(8, false)), ("value", exact(128, false))],
    ),
    ("backroom_notification_reads", &[("actor_id", exact(128, false))]),
    (
        "backroom_uploads",
        &[
            PANEL,
            ("tenant", exact(64, true)),
            (
                "purpose",
                Column::ExactDefault {
                    length: 16,
                    default: "field",
                },
            ),
            ("token_hash", exact(64, false)),
            ("actor_id", exact(128, false)),
            ("impersonation_id", exact(64, true)),
            ("disk", exact(64, false)),
            ("destination", exact(32, false)),
            ("object_key", exact(1024, false)),
            ("parent", exact(255, false)),
            ("object_hash", exact(64, false)),
            ("record_key", exact(128, true)),
        ],
    ),
    (
        "backroom_artifacts",
        &[
            ("id", exact(64, false)),
            ("panel", exact(128, false)),
            ("requested_by_id", exact(128, false)),
            ("impersonation_id", exact(64, true)),
            ("tenant", exact(64, true)),
        ],
    ),
    (
        "backroom_impersonations",
        &[
            ("id", exact(64, false)),
            ("panel", exact(128, false)),
            ("tenant", exact(64, true)),
            ("target_tenant", exact(64, true)),
            ("session_hash", exact(64, false)),
            ("live_key", exact(200, true)),
            ("login_id", exact(128, false)),
            ("impersonator_id", exact(128, false)),
            ("target_id", exact(128, false)),
            ("target_key", exact(128, false)),
        ],
    ),
    (
        "backroom_oauth_flows",
        &[
            PANEL,
            ("id", exact(64, false)),
            ("secret_hash", exact(64, false)),
            ("client_id", exact(64, true)),
            ("code_challenge", exact(64, true)),
            ("owner_id", exact(128, true)),
            ("token_id", exact(64, true)),
        ],
    ),
    (
        "backroom_oauth_clients",
        &[PANEL, ("id", exact(64, false)), ("secret_hash", exact(64, true))],
    ),
    (
        "backroom_actor_tenants",
        &[
            PANEL,
            ("actor_kind", exact(16, false)),
            ("actor_id", exact(128, false)),
            ("tenant", exact(64, true)),
        ],
    ),
];

/// The collation that compares identity columns exactly on a MySQL-family server whose
/// `SELECT VERSION()` is `version` (`mariadb`: the connection's driver is MariaDB): binary and NO
/// PAD where the server has one.
pub(crate) fn exact_collation(version: &str, mariadb: bool) -> &'static str {
    if mariadb || version.to_ascii_lowercase().contains("mariadb") {
        return "utf8mb4_nopad_bin";
    }
    let major = version
        .split(|c: char| !c.is_ascii_digit())
        .next()
        .and_then(|major| major.parse::<u32>().ok())
        .unwrap_or(0);
    if major >= 8 {
        "utf8mb4_0900_bin"
    } else {
        // MySQL 5.7 has no NO PAD collation: bytes, but trailing spaces are ignored.
        "utf8mb4_bin"
    }
}

/// The `ALTER TABLE` MySQL and MariaDB run once `table` exists, if any, with identity columns in
/// `collation`.
fn mysql_alter(table: &str, collation: &str) -> Option<String> {
    let (_, columns) = COLUMNS.iter().find(|(name, _)| *name == table)?;
    let clauses: Vec<String> = columns
        .iter()
        .map(|(name, column)| {
            let definition = match column {
                Column::Exact { length, nullable } => format!(
                    "VARCHAR({length}) CHARACTER SET utf8mb4 COLLATE {collation} {}",
                    if *nullable { "NULL" } else { "NOT NULL" }
                ),
                Column::Long => "LONGTEXT NULL".to_owned(),
                Column::ExactDefault { length, default } => {
                    format!("VARCHAR({length}) CHARACTER SET utf8mb4 COLLATE {collation} NOT NULL DEFAULT '{default}'")
                }
            };
            format!("MODIFY `{name}` {definition}")
        })
        .collect();
    Some(format!("ALTER TABLE `{table}` {}", clauses.join(", ")))
}

/// Runs [`mysql_alter`] for `table` on MySQL and MariaDB, in the server's
/// [`exact_collation`]; nothing on other databases. Running it again changes nothing.
///
/// # Errors
///
/// The database's error.
pub(crate) async fn exact_on_mysql(tx: &mut Transaction<'_>, table: &str) -> laravel::Result<()> {
    let driver = tx.driver();
    if !matches!(driver, Driver::MySql | Driver::MariaDb) {
        return Ok(());
    }
    let version = tx
        .query("SELECT VERSION()")
        .scalar::<String>()
        .await?
        .unwrap_or_default();
    let collation = exact_collation(&version, driver == Driver::MariaDb);
    if let Some(sql) = mysql_alter(table, collation) {
        tx.query(AssertSqlSafe(sql)).statement().await?;
    }
    Ok(())
}

// --- MySQL settings -------------------------------------------------------------------------

/// The oldest MySQL backroom runs on: `INSERT … AS` row aliases in upserts arrived in 8.0.19.
const MYSQL_MINIMUM: (u32, u32, u32) = (8, 0, 19);

/// What a MySQL-family server's `@@sql_mode` and `VERSION()` lack, as the sentence that names the
/// fix; `Ok` when nothing. Without strict mode MySQL truncates an out-of-range or too-long value
/// with a warning instead of refusing it. MariaDB's versions are its own, so only its strict mode
/// is checked.
///
/// # Errors
///
/// The missing setting, naming the fix.
pub fn mysql_requirements(sql_mode: &str, version: &str, mariadb: bool) -> Result<(), String> {
    let strict = sql_mode
        .split(',')
        .any(|mode| matches!(mode.trim(), "STRICT_TRANS_TABLES" | "STRICT_ALL_TABLES"));
    if !strict {
        return Err(format!(
            "backroom needs MySQL's strict mode: add STRICT_TRANS_TABLES to sql_mode (it is `{sql_mode}`), \
             or the server truncates values it should refuse"
        ));
    }
    let mariadb = mariadb || version.to_ascii_lowercase().contains("mariadb");
    if !mariadb {
        let mut parts = version
            .split(|c: char| !c.is_ascii_digit())
            .map(|part| part.parse::<u32>().unwrap_or(0));
        let found = (
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
        );
        if found < MYSQL_MINIMUM {
            return Err(format!(
                "backroom needs MySQL 8.0.19 or later (this server is {version})"
            ));
        }
    }
    Ok(())
}

/// Boot's check of [`mysql_requirements`] on the default connection, on MySQL and MariaDB only. A
/// database that doesn't exist yet (`1049`, a fresh install before `migrate`) is skipped: the
/// migration runs the check once it exists.
///
/// # Errors
///
/// A missing setting, or the database's error.
pub(crate) async fn check_mysql_settings() -> laravel::Result<()> {
    let connection = laravel::db::default_connection()?;
    let driver = connection.driver();
    if !matches!(driver, Driver::MySql | Driver::MariaDb) {
        return Ok(());
    }
    // On the writer: a replica's settings say nothing about what writes will do.
    let read = async {
        let mode = connection
            .query("SELECT @@sql_mode")
            .use_write_connection()
            .scalar::<String>()
            .await?;
        let version = connection
            .query("SELECT VERSION()")
            .use_write_connection()
            .scalar::<String>()
            .await?;
        laravel::Result::<_>::Ok((mode.unwrap_or_default(), version.unwrap_or_default()))
    };
    let (mode, version) = match read.await {
        Ok(read) => read,
        Err(error) if is_unknown_database(&error) => return Ok(()),
        Err(error) => return Err(error),
    };
    mysql_requirements(&mode, &version, driver == Driver::MariaDb).map_err(laravel::Error::msg)
}

/// The migration's check of [`mysql_requirements`], inside its transaction.
///
/// # Errors
///
/// A missing setting, or the database's error.
pub(crate) async fn check_mysql_settings_in(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    let driver = tx.driver();
    if !matches!(driver, Driver::MySql | Driver::MariaDb) {
        return Ok(());
    }
    let mode = tx
        .query("SELECT @@sql_mode")
        .scalar::<String>()
        .await?
        .unwrap_or_default();
    let version = tx
        .query("SELECT VERSION()")
        .scalar::<String>()
        .await?
        .unwrap_or_default();
    mysql_requirements(&mode, &version, driver == Driver::MariaDb).map_err(laravel::Error::msg)
}

/// MySQL's "unknown database" (`1049`).
fn is_unknown_database(error: &laravel::Error) -> bool {
    is_mysql_error(error, 1049)
}

/// Whether `error` is MySQL's (or MariaDB's) error `number` (`1193`: an unknown system
/// variable).
pub(crate) fn is_mysql_error(error: &laravel::Error, number: u16) -> bool {
    error
        .downcast_ref::<laravel::db::DatabaseError>()
        .and_then(laravel::db::DatabaseError::as_server_error)
        .is_some_and(|server| server.mysql_errno == Some(number))
}

// --- Inserts that may already exist ------------------------------------------------------

/// Inserts `row` into `table` as a claim: `true` when this call inserted it, `false` when a row
/// with the same unique key was already there. Every other error surfaces: `insert_or_ignore`
/// would turn a missing `NOT NULL` value or a truncation into a skipped row on MySQL and SQLite.
/// PostgreSQL keeps `ON CONFLICT DO NOTHING`, since a failed statement aborts its transaction;
/// MySQL and SQLite run a plain `INSERT` and read a unique violation as "already there" (neither
/// aborts the transaction on a constraint error). `table`'s only unique keys must be the claim's
/// own: a violation of another one would read as "already there" too.
///
/// # Errors
///
/// The database's error, other than a unique violation.
pub(crate) async fn claim_row(table: &str, row: laravel::db::Values) -> laravel::Result<bool> {
    let connection = laravel::db::default_connection()?;
    if connection.driver() == Driver::Postgres {
        return Ok(laravel::db::table(table).insert_or_ignore(row).await? > 0);
    }
    match laravel::db::table(table).insert(row).await {
        Ok(inserted) => Ok(inserted > 0),
        Err(error) if laravel::db::is_unique_violation(&error) => Ok(false),
        Err(error) => Err(error),
    }
}

/// Makes sure `row` exists in `table`, keyed by `unique_by`, leaving an existing row exactly as it
/// is: an upsert whose update sets `keep` to itself. Its affected-row count means nothing (MySQL's
/// depends on whether the row was inserted, changed or kept), so it isn't returned. A caught
/// duplicate wouldn't do here: on MySQL the failed insert leaves a shared lock on the row, and two
/// callers that then update it deadlock.
///
/// # Errors
///
/// The database's error.
pub(crate) async fn ensure_row(
    table: &str,
    row: laravel::db::Values,
    unique_by: &[&str],
    keep: &str,
) -> laravel::Result<()> {
    laravel::db::table(table)
        .upsert(
            row,
            unique_by.iter().copied(),
            // Qualified: beside the incoming row (`excluded`), a bare name is ambiguous.
            laravel::db::Values::new().set(keep, laravel::db::col(format!("{table}.{keep}"))),
        )
        .await?;
    Ok(())
}

/// Runs `UPDATE table SET values WHERE condition` and reports whether a row matched.
///
/// `laravel-rust` 0.5.0's `mysql_async` driver doesn't set `CLIENT_FOUND_ROWS`, so MySQL and
/// MariaDB report *changed* rows instead of *matched* rows: an update that writes the values a
/// matching row already holds (such as a heartbeat within the same second) returns `0` even
/// though InnoDB matched and locked the row. When `0` comes back on
/// MySQL/MariaDB, a locking read (`SELECT … FOR UPDATE`) of the same condition tells a matched
/// no-op apart from a miss. It must lock: under InnoDB's `REPEATABLE READ` a plain read sees the
/// transaction's snapshot, which can still hold a row the `UPDATE` (reading current data) didn't
/// match, and outside a transaction a plain read may go to a lagging replica; a locked read sees
/// the latest committed row on the writer, and costs nothing extra on a matched no-op, whose row
/// the `UPDATE` already locked.
///
/// # Errors
///
/// The database's error.
pub(crate) async fn update_matched(
    table: &str,
    condition: impl Fn() -> laravel::db::Condition,
    values: laravel::db::Values,
) -> laravel::Result<bool> {
    if laravel::db::table(table).filter(condition()).update(values).await? > 0 {
        return Ok(true);
    }
    if matches!(
        laravel::db::default_connection()?.driver(),
        Driver::MySql | Driver::MariaDb
    ) {
        return laravel::db::table(table)
            .filter(condition())
            .lock_for_update()
            .exists()
            .await;
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::{COLUMNS, exact_collation, mysql_alter};

    #[test]
    fn the_exact_collation_is_binary_and_no_pad_where_the_server_has_one() {
        assert_eq!(exact_collation("8.0.36", false), "utf8mb4_0900_bin");
        assert_eq!(exact_collation("8.4.3-commercial", false), "utf8mb4_0900_bin");
        assert_eq!(exact_collation("9.1.0", false), "utf8mb4_0900_bin");
        assert_eq!(
            exact_collation("10.11.6-MariaDB-1:10.11.6+maria~ubu2204", false),
            "utf8mb4_nopad_bin"
        );
        assert_eq!(exact_collation("5.5.5-10.6.16-MariaDB", false), "utf8mb4_nopad_bin");
        assert_eq!(exact_collation("11.4.2", true), "utf8mb4_nopad_bin");
        assert_eq!(
            exact_collation("5.7.44-log", false),
            "utf8mb4_bin",
            "no NO PAD collation"
        );
    }

    #[test]
    fn identity_columns_are_exact_and_hashes_long_on_mysql() {
        for collation in ["utf8mb4_0900_bin", "utf8mb4_nopad_bin", "utf8mb4_bin"] {
            let exact = format!("CHARACTER SET utf8mb4 COLLATE {collation}");
            assert_eq!(
                mysql_alter("backroom_runs", collation),
                Some(format!(
                    "ALTER TABLE `backroom_runs` \
                     MODIFY `panel` VARCHAR(128) {exact} NOT NULL DEFAULT 'main', \
                     MODIFY `tenant` VARCHAR(64) {exact} NULL, \
                     MODIFY `idempotency_key` VARCHAR(128) {exact} NOT NULL, \
                     MODIFY `requested_by_id` VARCHAR(128) {exact} NOT NULL, \
                     MODIFY `on_behalf_of` VARCHAR(128) {exact} NULL, \
                     MODIFY `approved_by_id` VARCHAR(128) {exact} NULL, \
                     MODIFY `cancel_requested_by_id` VARCHAR(128) {exact} NULL, \
                     MODIFY `target_hashes_json` LONGTEXT NULL"
                )),
                "identity columns compare exactly (NO PAD); per-target hashes are long"
            );
            assert_eq!(
                mysql_alter("backroom_uploads", collation),
                Some(format!(
                    "ALTER TABLE `backroom_uploads` \
                     MODIFY `panel` VARCHAR(128) {exact} NOT NULL DEFAULT 'main', \
                     MODIFY `tenant` VARCHAR(64) {exact} NULL, \
                     MODIFY `purpose` VARCHAR(16) {exact} NOT NULL DEFAULT 'field', \
                     MODIFY `token_hash` VARCHAR(64) {exact} NOT NULL, \
                     MODIFY `actor_id` VARCHAR(128) {exact} NOT NULL, \
                     MODIFY `impersonation_id` VARCHAR(64) {exact} NULL, \
                     MODIFY `disk` VARCHAR(64) {exact} NOT NULL, \
                     MODIFY `destination` VARCHAR(32) {exact} NOT NULL, \
                     MODIFY `object_key` VARCHAR(1024) {exact} NOT NULL, \
                     MODIFY `parent` VARCHAR(255) {exact} NOT NULL, \
                     MODIFY `object_hash` VARCHAR(64) {exact} NOT NULL, \
                     MODIFY `record_key` VARCHAR(128) {exact} NULL"
                ))
            );
            assert_eq!(
                mysql_alter("backroom_notification_recipients", collation),
                Some(format!(
                    "ALTER TABLE `backroom_notification_recipients` \
                     MODIFY `kind` VARCHAR(8) {exact} NOT NULL, \
                     MODIFY `value` VARCHAR(128) {exact} NOT NULL"
                ))
            );
        }
        assert_eq!(mysql_alter("users", "utf8mb4_0900_bin"), None, "not one of ours");
    }

    /// A second entry for a table would never be read.
    #[test]
    fn each_table_is_redefined_once() {
        let mut names: Vec<_> = COLUMNS.iter().map(|(table, _)| *table).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), COLUMNS.len());
    }
}
