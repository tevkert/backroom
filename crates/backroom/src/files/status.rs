//! `backroom:files:status`: stale pairs and old prefixes with their counts, the
//! tombstones, and the rows due for the sweeper.

use laravel::db::{self, col};
use laravel::time::Timestamp;

use super::dest::find_stale;
use super::ledger::{self, status};
use crate::PanelRuntime;
use crate::context::BackroomResult;

/// What `backroom:files:status` reports.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct FilesStatus {
    /// One line per stale pair and old prefix, with its counts.
    pub stale: Vec<String>,
    /// Tombstones (abandoned writes the sweeper still checks).
    pub tombstones: u64,
    /// Rows past their deadline, waiting for the sweeper.
    pub due: u64,
    /// Live rows: writing, ready, attached.
    pub live: u64,
}

impl FilesStatus {
    /// The report, one line each.
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![
            format!("Live files: {}", self.live),
            format!("Due for the sweeper: {}", self.due),
            format!("Tombstones: {}", self.tombstones),
        ];
        if self.stale.is_empty() {
            lines.push("Stale destinations and prefixes: none".to_owned());
        } else {
            lines.push("Stale destinations and prefixes (left untouched):".to_owned());
            lines.extend(self.stale.iter().map(|line| format!("  {line}")));
        }
        lines
    }
}

/// Reads the ledger's state at `now`.
///
/// # Errors
///
/// The database's error.
pub async fn status(rt: &PanelRuntime, now: Timestamp) -> BackroomResult<FilesStatus> {
    let Some(stale) = find_stale(rt).await? else {
        return Ok(FilesStatus::default());
    };
    let mine = || col("panel").eq(rt.id().to_owned());
    let tombstones = db::table(ledger::TABLE)
        .filter(mine() & col("tombstone").eq(true))
        .count()
        .await?;
    let due = db::table(ledger::TABLE)
        .filter(
            mine()
                & col("tombstone").eq(false)
                & ((col("status").is_in([status::WRITING, status::READY, status::DISCARDING])
                    & col("deadline").lt(now))
                    | super::sweep::attached_due(now)),
        )
        .count()
        .await?;
    let live = db::table(ledger::TABLE)
        .filter(mine() & col("status").is_in(super::dest::LIVE))
        .count()
        .await?;
    Ok(FilesStatus {
        stale: stale.lines(),
        tombstones,
        due,
        live,
    })
}
