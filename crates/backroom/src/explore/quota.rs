//! The hourly Explore quota: one counter per actor and clock hour, shared by every resource and
//! surface of the panel, in `backroom_quotas`.

use std::time::Duration;

use laravel::db::{self, col, values};

use crate::PanelRuntime;
use crate::context::{Actor, BackroomError, BackroomResult};

/// The quota's `name` in `backroom_quotas`.
pub(crate) const QUOTA: &str = "explore";

/// One hourly quota.
pub(crate) struct Charge {
    /// Its `name` in `backroom_quotas`.
    pub(crate) name: &'static str,
    /// What is refused inside an open transaction: on SQLite, and with a one-connection pool.
    pub(crate) in_transaction: [&'static str; 2],
}

/// Explore's.
pub(crate) const EXPLORE: Charge = Charge {
    name: QUOTA,
    in_transaction: [
        "Explore inside an open transaction on SQLite",
        "Explore inside an open transaction with a one-connection pool",
    ],
};

/// One request admitted to `actor`'s hourly quota `what`, under `limit`, in its own root transaction
/// (retried up to 3 times when the database is busy). `Ok(Err(seconds))` is a refusal with the
/// seconds to the window's end.
///
/// The charge never joins an application's open transaction, whose rollback would refund it and
/// whose lock on the row would hold the payer's other requests: on PostgreSQL and MySQL it is
/// written on another connection from the pool, waited for at most `wait` (then `RateLimited`,
/// nothing charged), and refused up front inside a transaction when the pool has only the one
/// connection the transaction holds.
/// SQLite has one writer, so a write beside an open transaction would wait for it; there an
/// Explore request inside an application's transaction is refused before anything is charged.
///
/// The admission is the conditional update's changed-row count: the row is never read back, so a
/// replica that hasn't seen the increment can't admit twice.
pub(crate) async fn charge(
    rt: &PanelRuntime,
    actor: &Actor,
    what: &Charge,
    limit: u32,
    wait: Duration,
) -> BackroomResult<Result<(), u64>> {
    let now = crate::clock::timestamp();
    let seconds = now.as_second();
    let window = seconds - seconds.rem_euclid(3600);
    let retry_after = u64::try_from(window + 3600 - seconds).unwrap_or(1).max(1);
    if limit == 0 {
        return Ok(Err(retry_after));
    }
    let limit = i64::from(limit);
    let connection = db::default_connection().map_err(BackroomError::from_laravel)?;
    let sqlite = connection.driver() == db::Driver::Sqlite;
    // Probed only where the answer refuses the call, so other requests don't pay a round trip.
    let alone = connection.configuration().max_connections < 2;
    if (sqlite || alone) && inside_transaction(&connection).await? {
        let [on_sqlite, on_one_connection] = what.in_transaction;
        return Err(BackroomError::Unsupported(if sqlite {
            on_sqlite
        } else {
            on_one_connection
        }));
    }
    // The charge waits for a connection no longer than the request's budget: inside the
    // application's transaction, which holds one, the pool's others may all be busy.
    let deadline = (!sqlite).then(|| tokio::time::Instant::now() + wait);
    let connection = connection.outside_transaction();
    let mut left = 3;
    loop {
        left -= 1;
        let run = async |_: &mut db::Transaction<'_>| {
            crate::storage::ensure_row(
                crate::runs::QUOTAS_TABLE,
                values! {
                    panel: rt.id().to_owned(),
                    actor_kind: actor.kind.as_str(),
                    actor_id: actor.id.clone(),
                    name: what.name,
                    window_start: window,
                    count: 0_i64,
                },
                &crate::runs::QUOTA_KEY,
                "count",
            )
            .await?;
            // `count + 1` always changes a matching row, so MySQL's changed-row count is its
            // matched-row count.
            let admitted = db::table(crate::runs::QUOTAS_TABLE)
                .filter(
                    col("panel").eq(rt.id().to_owned())
                        & col("actor_kind").eq(actor.kind.as_str())
                        & col("actor_id").eq(actor.id.clone())
                        & col("name").eq(what.name)
                        & col("window_start").eq(window)
                        & col("count").lt(limit),
                )
                .update(values! { count: col("count") + 1_i64 })
                .await?;
            Ok(admitted > 0)
        };
        let attempt = connection.transaction(run);
        let result = match deadline {
            Some(deadline) => match tokio::time::timeout_at(deadline, attempt).await {
                Ok(result) => result,
                Err(_) => return Err(BackroomError::RateLimited),
            },
            None => attempt.await,
        }
        .map_err(BackroomError::from_laravel);
        match result {
            Ok(true) => return Ok(Ok(())),
            Ok(false) => return Ok(Err(retry_after)),
            Err(BackroomError::Busy) if left > 0 => {}
            Err(error) => return Err(error),
        }
    }
}

/// Whether this task's queries on `connection` join an open transaction: beginning one there
/// opens a savepoint instead of a transaction. The probe is rolled back at once.
pub(crate) async fn inside_transaction(connection: &db::Connection) -> BackroomResult<bool> {
    let probe = connection.begin().await.map_err(BackroomError::from_laravel)?;
    let nested = probe.level() > 1;
    probe.rollback().await.map_err(BackroomError::from_laravel)?;
    Ok(nested)
}
