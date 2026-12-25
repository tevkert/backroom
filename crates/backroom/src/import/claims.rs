//! What an import holds between its runs: the check's file (bound to one owner at a time: the
//! check, then its commit's approval or run), and the resource's one import slot.

use laravel::db::{self, col, values};

use super::config::{CHECK, COMMIT, FILE_INPUT};
use crate::context::{BackroomError, BackroomResult};
use crate::files::ledger::{self, purpose, status};
use crate::i18n::msg;

/// The check file's ledger target (`@import_check.file`).
pub(crate) fn file_target() -> String {
    crate::files::action_upload::target_of(CHECK, FILE_INPUT)
}

/// Moves check `check`'s file `file_id` to `to` (`run:<id>` or `approval:<id>`), and keeps it
/// there for as long as that owner holds it: one row, still bound to the check and not past its
/// TTL. Inside the caller's claim transaction.
///
/// # Errors
///
/// `409 import.check_consumed` when another commit holds it or it expired; the database's error.
pub(crate) async fn claim_check_file(
    panel: &str,
    slug: &str,
    check: &str,
    file_id: &str,
    to: &str,
) -> BackroomResult<()> {
    let now = crate::clock::timestamp();
    let moved = db::table(ledger::TABLE)
        .filter(
            col("id").eq(file_id.to_owned())
                & col("panel").eq(panel.to_owned())
                & col("purpose").eq(purpose::ACTION_INPUT)
                & col("status").eq(status::ATTACHED)
                & col("resource").eq(slug.to_owned())
                & col("record_key").eq(crate::files::action_upload::run_key(check))
                & col("target").eq(file_target())
                & col("purge_after").gt(now),
        )
        .update(values! { record_key: to.to_owned(), purge_after: None::<laravel::time::Timestamp> })
        .await?;
    if moved != 1 {
        return Err(BackroomError::Conflict(msg!("import.check_consumed")));
    }
    Ok(())
}

/// A succeeded check keeps its file until `until` (the commit's deadline): the sweeper deletes it
/// after that unless a commit claimed it first. Inside `finish`'s transaction.
///
/// # Errors
///
/// The database's error.
pub(crate) async fn keep_check_file(panel: &str, run_id: &str, until: laravel::time::Timestamp) -> BackroomResult<()> {
    db::table(ledger::TABLE)
        .filter(
            col("panel").eq(panel.to_owned())
                & col("purpose").eq(purpose::ACTION_INPUT)
                & col("status").eq(status::ATTACHED)
                & col("record_key").eq(crate::files::action_upload::run_key(run_id)),
        )
        .update(values! { purge_after: until })
        .await?;
    Ok(())
}

/// The quota row that is a resource's import slot.
fn slot_row(panel: &str, slug: &str) -> db::Condition {
    col("panel").eq(panel.to_owned())
        & col("actor_kind").eq("kernel")
        & col("actor_id").eq(slug.to_owned())
        & col("name").eq("import")
        & col("window_start").eq(0_i64)
}

/// Takes resource `slug`'s import slot for a commit run about to be queued, inside its insert
/// transaction. A slot held by no queued or running commit (a counter left high by a manual fix
/// or a restore) is recounted and taken.
///
/// # Errors
///
/// `409 import.busy` while another commit is queued or running; the database's error.
pub(crate) async fn admit_slot(panel: &str, slug: &str, label: &str) -> BackroomResult<()> {
    #[cfg(feature = "testing")]
    crate::testing::import_point(crate::testing::ImportPoint::Admitting).await?;
    crate::storage::ensure_row(
        crate::runs::QUOTAS_TABLE,
        values! {
            panel: panel.to_owned(),
            actor_kind: "kernel",
            actor_id: slug.to_owned(),
            name: "import",
            window_start: 0_i64,
            count: 0_i64,
        },
        &crate::runs::QUOTA_KEY,
        "count",
    )
    .await?;
    if take(panel, slug).await? {
        return Ok(());
    }
    recount(panel, slug).await?;
    if take(panel, slug).await? {
        return Ok(());
    }
    Err(BackroomError::Conflict(msg!("import.busy", resource = label)))
}

/// Sets the slot's counter to the commits queued or running now, in one statement: its count is
/// a locking read, so on MySQL it sees a run another session queued or started after this
/// transaction's snapshot, which a plain `COUNT` before the `UPDATE` would miss.
async fn recount(panel: &str, slug: &str) -> BackroomResult<()> {
    let connection = db::default_connection()?;
    let driver = connection.driver();
    let at = |n: usize| {
        if driver == db::Driver::Postgres {
            format!("${n}")
        } else {
            "?".to_owned()
        }
    };
    let count = if matches!(driver, db::Driver::MySql | db::Driver::MariaDb) {
        "`count`"
    } else {
        "\"count\""
    };
    let sql = format!(
        "UPDATE {quotas} SET {count} = (SELECT COUNT(*) FROM {runs} r WHERE r.panel = {p1} \
         AND r.resource_slug = {p2} AND r.action_name = '{COMMIT}' AND r.status IN ('queued', 'running')) \
         WHERE panel = {p3} AND actor_kind = 'kernel' AND actor_id = {p4} AND name = 'import' \
         AND window_start = 0",
        quotas = crate::runs::QUOTAS_TABLE,
        runs = crate::runs::TABLE,
        p1 = at(1),
        p2 = at(2),
        p3 = at(3),
        p4 = at(4),
    );
    connection
        .query(db::AssertSqlSafe(sql))
        .bind(panel.to_owned())
        .bind(slug.to_owned())
        .bind(panel.to_owned())
        .bind(slug.to_owned())
        .statement()
        .await?;
    Ok(())
}

async fn take(panel: &str, slug: &str) -> BackroomResult<bool> {
    let taken = db::table(crate::runs::QUOTAS_TABLE)
        .filter(slot_row(panel, slug) & col("count").lt(1_i64))
        .update(values! { count: col("count") + 1 })
        .await?;
    Ok(taken == 1)
}

/// Gives resource `slug`'s import slot back, inside a commit run's terminal transaction.
///
/// # Errors
///
/// The database's error.
pub(crate) async fn release_slot(panel: &str, slug: &str) -> BackroomResult<()> {
    db::table(crate::runs::QUOTAS_TABLE)
        .filter(slot_row(panel, slug) & col("count").gt(0_i64))
        .update(values! { count: col("count") - 1 })
        .await?;
    Ok(())
}
