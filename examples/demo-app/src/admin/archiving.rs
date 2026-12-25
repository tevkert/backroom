//! One `archive` action, registered on orders and suppliers (`archive::<Self>()`).
//! Each model says which column stamps it and what keeps a record from being archived yet.

use backroom::prelude::*;
use laravel::model::{Column, Model};
use laravel::time::Timestamp;

/// A model the shared `archive` stamps.
pub trait Archivable: Model + Send + Sync + Sized + 'static {
    /// The singular and plural nouns of the message.
    const NOUNS: (&'static str, &'static str);
    /// The archive stamp.
    const ARCHIVED_AT: Column<Self, Option<Timestamp>>;
    /// The column [`not_yet`](Self::not_yet) reads (the stamp again when nothing else gates).
    type Gate;
    const GATE: Column<Self, Self::Gate>;

    /// Why this record can't be archived yet, from the row `can_run` reads.
    fn not_yet(_row: &Row) -> Option<String> {
        None
    }

    /// Stamps these records: the number changed.
    fn stamp(rows: Vec<Self>) -> impl Future<Output = laravel::Result<u64>> + Send;
}

/// Refuses records that are already archived, or not ready.
fn archivable<M: Archivable>(_: &AdminContext, row: &Row) -> Option<String> {
    let stamp = M::ARCHIVED_AT.name();
    if row.get(stamp).is_some_and(|at| !at.is_null()) {
        return Some("Already archived.".to_owned());
    }
    M::not_yet(row)
}

/// Archives the selected records, in the background. From the list, "Select all matching" runs it
/// on every matching record (up to 1,000); a dry run first counts what will run and what is
/// skipped.
#[backroom::action(
    mutating,
    roles("admin", "ops"),
    queued,
    max_targets = 1_000,
    button = "Archive",
    show(bulk),
    can_run(archivable::<M>, M::GATE, M::ARCHIVED_AT)
)]
pub async fn archive<M>(records: Targets<M>, progress: Progress) -> backroom::Result<ActionResponse>
where
    M: Archivable,
{
    // Chunks of 200, each in its own checked transaction, checkpointed.
    let archived = records
        .for_each_chunk(200, &progress, async |rows: Vec<M>| M::stamp(rows).await)
        .await?;
    let (one, many) = M::NOUNS;
    Ok(ActionResponse::message(format!(
        "Archived {archived} {}.",
        if archived == 1 { one } else { many }
    )))
}
