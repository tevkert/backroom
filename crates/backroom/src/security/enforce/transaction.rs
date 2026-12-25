//! Transactions for kernel work, and how a transaction ended.

use super::*;

tokio::task_local! {
    /// Set by [`noting_lasting`]: whether [`may_last`] was said in the work it runs.
    static LASTING: Arc<AtomicBool>;
}

/// Says that from here on something may last whatever the call answers: an action passed its checks
/// (its body may reach other systems, its run or request is stored, its file kept), a store without
/// a database connection is written, or a transaction committed. A refusal that comes later doesn't
/// prove that nothing happened. The hooks of a write don't say it: a retried write runs them again,
/// so they already keep to the transaction.
pub(crate) fn may_last() {
    let _ = LASTING.try_with(|lasting| lasting.store(true, Ordering::SeqCst));
}

/// Runs bookkeeping of the panel's own, whose commit says nothing about the call it runs in.
pub(crate) async fn aside<F: std::future::Future>(work: F) -> F::Output {
    LASTING.scope(Arc::default(), work).await
}

/// Runs `work`, also telling whether [`may_last`] was said in it.
#[cfg(feature = "ai")]
pub(crate) async fn noting_lasting<F: std::future::Future>(work: F) -> (F::Output, bool) {
    let lasting = Arc::new(AtomicBool::new(false));
    let output = LASTING.scope(Arc::clone(&lasting), work).await;
    (output, lasting.load(Ordering::SeqCst))
}

/// Runs `work` in a transaction on `connection` (`Some(None)` = default connection), or directly
/// for non-database stores. Errors roll the transaction back.
pub async fn transaction<T>(
    connection: Option<Option<&'static str>>,
    work: impl AsyncFnOnce() -> BackroomResult<T>,
) -> BackroomResult<T> {
    let Some(connection) = connection else {
        may_last();
        return Box::pin(work()).await;
    };
    // Box `work()` so the two connection branches don't each embed a full copy of a large caller
    // closure on the stack in debug builds.
    let run = async move |_: &mut Transaction<'_>| Box::pin(work()).await.map_err(BackroomError::into_laravel);
    let result = match connection {
        None => db::transaction(run).await,
        Some(name) => match db::connection(name) {
            Ok(connection) => connection.transaction(run).await,
            Err(error) => Err(error),
        },
    };
    if result.is_ok() {
        may_last();
    }
    result.map_err(BackroomError::from_laravel)
}

/// How a [`transaction_ended`] transaction ended, as far as the database confirmed it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ended {
    /// The commit succeeded (its after-commit work may still have failed).
    Committed,
    /// Nothing ran: the transaction never began, so `work` never started.
    RolledBack,
    /// `work` started and no commit was confirmed: what the database kept is unknown.
    Unknown,
}

/// [`transaction`], also telling how it ended, for work that must know whether it committed (a
/// key-ledger reservation is released only when nothing ran).
///
/// Once `work` has started, any non-commit failure is [`Ended::Unknown`] (see [`classify`]): the
/// body may already have had effects outside the database, and Laravel's rollback path also
/// reports `RolledBack` when a connection is discarded without an explicit `ROLLBACK` reply.
pub(crate) async fn transaction_ended<T>(
    connection: Option<Option<&'static str>>,
    work: impl AsyncFnOnce() -> BackroomResult<T>,
) -> (BackroomResult<T>, Ended) {
    let Some(connection) = connection else {
        // No transaction: nothing undoes what `work` did.
        let result = Box::pin(work()).await;
        let ended = classify(result.as_ref().err().map(|_| Failure::Other), true);
        return (result, ended);
    };
    let started = AtomicBool::new(false);
    let run = async |_: &mut Transaction<'_>| {
        started.store(true, Ordering::SeqCst);
        Box::pin(work()).await.map_err(BackroomError::into_laravel)
    };
    let result = match connection {
        None => db::transaction(run).await,
        Some(name) => match db::connection(name) {
            Ok(connection) => connection.transaction(run).await,
            Err(error) => Err(error),
        },
    };
    let started = started.load(Ordering::SeqCst);
    match result {
        Ok(value) => (Ok(value), classify(None, started)),
        Err(error) => {
            let failure = if error.downcast_ref::<db::AfterCommitError>().is_some() {
                Failure::AfterCommit
            } else {
                Failure::Other
            };
            (
                Err(BackroomError::from_laravel(error)),
                classify(Some(failure), started),
            )
        }
    }
}

/// How a [`transaction_ended`] transaction failed, as laravel's runner reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Failure {
    /// An [`AfterCommitError`](laravel::db::AfterCommitError): the commit succeeded.
    AfterCommit,
    /// Any other error: the begin's, `work`'s, the commit's, or a rollback's.
    Other,
}

/// How a transaction ended, from how laravel-rust-database's runner failed (`failure`, `None` on
/// success) and whether `work` `started`. In 0.3.0's `db/transaction.rs` (unchanged from 0.2.0):
///
/// - `run_once` (line 87) begins, runs `work`, then commits on `Ok`; on `Err` it calls
///   `rollback_after_error` and returns `work`'s error whenever that call returns `Ok` (line 95).
/// - `roll_back` (line 361) sends `ROLLBACK` only on a usable connection. When a cursor holds the
///   connection (`lock_for_rollback`, line 514) or its state is no longer usable (a statement
///   dropped before the database answered, a lost connection, a MySQL deadlock: `record`, line
///   647), it returns `Ok` without sending anything (lines 364, 370) and the connection is
///   discarded. The caller can't tell this from a `ROLLBACK` that succeeded.
/// - A failed COMMIT (`finish_commit`, line 316) returns the commit's error, after a rollback or a
///   discard.
///
/// So the only confirmed "nothing committed" is a `work` that never started (the begin or the
/// connection lookup failed); any other error is [`Ended::Unknown`].
const fn classify(failure: Option<Failure>, started: bool) -> Ended {
    match failure {
        None | Some(Failure::AfterCommit) => Ended::Committed,
        Some(Failure::Other) if !started => Ended::RolledBack,
        Some(Failure::Other) => Ended::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_transaction_whose_work_never_started_is_rolled_back() {
        // A commit, and an after-commit error (the commit happened).
        assert_eq!(classify(None, true), Ended::Committed);
        assert_eq!(classify(Some(Failure::AfterCommit), true), Ended::Committed);
        // The begin or the connection lookup failed: `work` never ran.
        assert_eq!(classify(Some(Failure::Other), false), Ended::RolledBack);
        // `work`'s error after a `ROLLBACK`, `work`'s error after a discarded connection (no
        // `ROLLBACK`), a failed COMMIT, a failed rollback, and work outside a transaction: 0.3.0
        // reports the first two alike, so none of them is a confirmed rollback.
        assert_eq!(classify(Some(Failure::Other), true), Ended::Unknown);
    }
}
