//! The sweeper: deletes the objects of expired uploads, let-go files and abandoned
//! writes, and then their ledger rows. Each pass makes two selections, both filtered in SQL to
//! the active `(disk, destination)` pairs and the fields' current prefixes, each with its own
//! limit: live work (oldest deadline first) and tombstones (oldest claim first).

use laravel::db::{self, Condition, col, values};
use laravel::time::{SignedDuration, Timestamp};

use super::dest::current_parents;
use super::hooks::{Point, point};
use super::ledger::{self, status};
use crate::PanelRuntime;
use crate::context::{BackroomError, BackroomResult};

/// How long a claim lasts before another pass may take the row over (a sweeper that died).
const CLAIM_TIMEOUT: SignedDuration = SignedDuration::from_mins(10);

/// What one pass did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Swept {
    /// Rows claimed.
    pub claimed: u64,
    /// Objects deleted (or found missing).
    pub deleted: u64,
    /// Ledger rows purged.
    pub purged: u64,
    /// Rows whose object couldn't be deleted (left for the next pass).
    pub failed: u64,
    /// Quota windows deleted (uploaded bytes and Explore requests hourly, guardrail counters
    /// after two days).
    pub windows: u64,
}

#[derive(Clone, Debug, laravel::db::FromRow)]
struct Due {
    id: String,
    disk: String,
    object_key: String,
    status: String,
    claim: i64,
    tombstone: bool,
}

/// The active pairs and current prefixes, as one SQL condition (`None`: no disk can hold files).
fn in_scope(rt: &PanelRuntime) -> Option<Condition> {
    let pairs = rt
        .files()
        .active_pairs()
        .into_iter()
        .map(|(disk, destination)| col("disk").eq(disk) & col("destination").eq(destination))
        .reduce(|a, b| a | b)?;
    let prefixes = current_parents(rt)
        .into_iter()
        .map(|((resource, target), parent)| {
            col("resource").ne(resource) | col("target").ne(target) | col("parent").eq(parent)
        })
        .reduce(|a, b| a & b);
    // One clause for every action's artifacts.
    let artifacts = col("purpose").ne(ledger::purpose::ARTIFACT) | col("parent").eq(super::dest::artifact_parent(rt));
    let prefixes = Some(match prefixes {
        Some(prefixes) => prefixes & artifacts,
        None => artifacts,
    });
    let pairs = col("panel").eq(rt.id().to_owned()) & pairs;
    Some(match prefixes {
        Some(prefixes) => pairs & prefixes,
        None => pairs,
    })
}

/// Live work: `writing`, `ready` and `discarding` rows past their deadline, `attached` rows that
/// are due ([`attached_due`]), and non-tombstone `sweeping` rows whose claim is older than 10
/// minutes.
fn live(now: Timestamp, cutoff: Timestamp) -> Condition {
    let due = col("status").is_in([status::WRITING, status::READY, status::DISCARDING]) & col("deadline").lt(now);
    let stuck = col("status").eq(status::SWEEPING) & col("claimed_at").lt(cutoff);
    col("tombstone").eq(false) & (due | attached_due(now) | stuck)
}

/// The `attached` rows the sweeper claims directly: an action input of an immediate run
/// that never released it (only those carry `purge_after`) past `purge_after`, and an artifact
/// past its deadline. A file field's `attached` row never matches.
pub(crate) fn attached_due(now: Timestamp) -> Condition {
    let inputs = col("purpose").eq(ledger::purpose::ACTION_INPUT)
        & col("purge_after").is_not_null()
        & col("purge_after").lt(now);
    let artifacts = col("purpose").eq(ledger::purpose::ARTIFACT) & col("deadline").lt(now);
    col("status").eq(status::ATTACHED) & (inputs | artifacts)
}

/// Tombstones whose claim is older than 10 minutes.
fn tombstones(cutoff: Timestamp) -> Condition {
    col("tombstone").eq(true) & col("status").eq(status::SWEEPING) & col("claimed_at").lt(cutoff)
}

/// The two selections' statements, for the test that pins the SQL filter.
///
/// # Errors
///
/// laravel's compile error.
#[doc(hidden)]
pub fn selection_sql(rt: &PanelRuntime, now: Timestamp, limit: u64) -> laravel::Result<Vec<String>> {
    let cutoff = now.checked_sub(CLAIM_TIMEOUT)?;
    let Some(scope) = in_scope(rt) else {
        return Ok(Vec::new());
    };
    let first = db::table(ledger::TABLE)
        .filter(scope.clone() & live(now, cutoff))
        .order_by(col("deadline").asc())
        .limit(limit)
        .to_sql()?;
    let second = db::table(ledger::TABLE)
        .filter(scope & tombstones(cutoff))
        .order_by(col("claimed_at").asc())
        .limit(limit)
        .to_sql()?;
    let render = |sql: &laravel::db::Sql| format!("{} -- {:?}", sql.text(), sql.bindings());
    Ok(vec![render(&first), render(&second)])
}

/// One sweeper pass at `now`, with `limit` rows per selection. A crash between any two steps
/// repeats harmlessly; storage errors are logged and left for the next pass. Writes no audit rows.
///
/// # Errors
///
/// The database's error, or `503` while the stale check can't run.
pub async fn sweep(rt: &PanelRuntime, now: Timestamp, limit: u64) -> BackroomResult<Swept> {
    // The quota windows don't depend on the files, so they're pruned even while files can't be.
    let windows = prune_windows(rt, now).await? + crate::guardrails::prune(rt, now).await?;
    super::dest::ready(rt).await?;
    let mut swept = Swept {
        windows,
        ..Swept::default()
    };
    let cutoff = now
        .checked_sub(CLAIM_TIMEOUT)
        .map_err(|error| BackroomError::Internal(error.to_string()))?;
    let Some(scope) = in_scope(rt) else {
        return Ok(swept);
    };
    let live_rows: Vec<Due> = db::table(ledger::TABLE)
        .filter(scope.clone() & live(now, cutoff))
        .order_by(col("deadline").asc())
        .limit(limit)
        .get()
        .await?;
    let tombstone_rows: Vec<Due> = db::table(ledger::TABLE)
        .filter(scope & tombstones(cutoff))
        .order_by(col("claimed_at").asc())
        .limit(limit)
        .get()
        .await?;
    for row in live_rows {
        let selected = if row.status == status::SWEEPING {
            col("claimed_at").lt(cutoff)
        } else if row.status == status::ATTACHED {
            attached_due(now)
        } else {
            col("deadline").lt(now)
        };
        one(rt, now, row, selected, &mut swept).await?;
    }
    for row in tombstone_rows {
        one(rt, now, row, col("claimed_at").lt(cutoff), &mut swept).await?;
    }
    tracing::info!(
        claimed = swept.claimed,
        deleted = swept.deleted,
        purged = swept.purged,
        failed = swept.failed,
        "backroom: files swept"
    );
    Ok(swept)
}

/// Claims, deletes and purges one row.
async fn one(
    rt: &PanelRuntime,
    now: Timestamp,
    row: Due,
    selected: Condition,
    swept: &mut Swept,
) -> BackroomResult<()> {
    let claim = row.claim + 1;
    let writing = row.status == status::WRITING;
    let tombstone = row.tombstone || writing;
    let condition = col("id").eq(row.id.clone())
        & col("claim").eq(row.claim)
        & col("status").eq(row.status.clone())
        & col("tombstone").eq(row.tombstone)
        & selected;
    let claimed = if writing {
        let purge_after = now.checked_add(rt.files().uploads.horizon).unwrap_or(Timestamp::MAX);
        db::table(ledger::TABLE)
            .filter(condition)
            .update(values! {
                status: status::SWEEPING,
                claim: claim,
                claimed_at: now,
                tombstone: true,
                purge_after: purge_after,
            })
            .await?
    } else {
        db::table(ledger::TABLE)
            .filter(condition)
            .update(values! { status: status::SWEEPING, claim: claim, claimed_at: now })
            .await?
    };
    if claimed == 0 {
        // A write consumed it, the uploader published it, or another sweeper claimed it.
        return Ok(());
    }
    swept.claimed += 1;
    point(Point::AfterClaim).await;
    let disk = match laravel::storage::disk(&row.disk) {
        Ok(disk) => disk,
        Err(error) => {
            tracing::error!(error = %error, disk = %row.disk, "backroom: the sweeper can't open a disk");
            swept.failed += 1;
            return Ok(());
        }
    };
    if !super::is_canonical(&row.object_key) {
        tracing::error!(id = %row.id, "backroom: a ledger row holds a non-canonical key; left alone");
        swept.failed += 1;
        return Ok(());
    }
    if let Err(error) = disk.delete(&row.object_key).await
        && !error.is::<laravel::storage::NotFound>()
    {
        tracing::warn!(error = %error, id = %row.id, "backroom: deleting a swept object failed; retried next pass");
        swept.failed += 1;
        return Ok(());
    }
    swept.deleted += 1;
    let mine = col("id").eq(row.id.clone()) & col("claim").eq(claim);
    if tombstone {
        let purge_after: Option<Timestamp> = db::table(ledger::TABLE)
            .filter(mine.clone())
            .value("purge_after")
            .await?
            .flatten();
        let due = purge_after.is_some_and(|purge_after| now >= purge_after);
        if !due {
            return Ok(());
        }
        match disk.exists(&row.object_key).await {
            Ok(false) => {}
            Ok(true) => return Ok(()),
            Err(error) => {
                tracing::warn!(error = %error, id = %row.id, "backroom: a tombstone's final check failed");
                return Ok(());
            }
        }
    }
    swept.purged += db::table(ledger::TABLE).filter(mine).delete().await?;
    Ok(())
}

/// Deletes this panel's hourly quota windows (uploaded bytes, Explore requests and prompts) older than an
/// hour, in one statement.
async fn prune_windows(rt: &PanelRuntime, now: Timestamp) -> BackroomResult<u64> {
    let before = now.as_second() - 3600;
    Ok(db::table(crate::runs::QUOTAS_TABLE)
        .filter(
            col("panel").eq(rt.id().to_owned())
                & col("name").is_in(vec![
                    super::ingest::QUOTA,
                    crate::explore::quota::QUOTA,
                    crate::assistant::QUOTA,
                ])
                & col("window_start").le(before),
        )
        .delete()
        .await?)
}
