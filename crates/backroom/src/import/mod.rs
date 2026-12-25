//! Governed bulk imports (CSV and JSONL).
//!
//! A resource declares imports with `o.import(|i| …)` (or [`ImportConfig`] on a custom resource).
//! An import is two queued runs: `@import_check` reads the uploaded file and dry-runs every row
//! through the kernel, storing a report and an errors file without writing anything; `@import`
//! takes only that check's run id, may wait for an approval, and commits the rows in fenced
//! chunks through the same kernel as a single create or update.

mod action;
mod binding;
pub(crate) mod boot;
mod check;
mod claims;
mod commit;
mod config;
pub(crate) mod csv;
mod errors_file;
mod evidence;
mod mapping;
mod pass;
pub(crate) mod request;
mod resolve;
mod rows;
pub(crate) mod source;
pub(crate) mod template;
mod text;
pub(crate) mod typing;
pub(crate) mod unchanged;

pub use crate::wire::imports::{AfterImport, ImportFile, ImportFormat, ImportMode, ImportStop, ImportSummary};
pub use action::actions;
pub(crate) use claims::{admit_slot, file_target, keep_check_file, release_slot};
pub(crate) use config::FILE_INPUT;
pub use config::{CHECK, COMMIT, ImportColumn, ImportColumns, ImportConfig, ImportFormats, ImportModes, ImportStage};
pub(crate) use request::{policy_outgrown, stored_settings_changed};
pub(crate) use text::run_text;

/// The caps a file is read under (lowered by tests).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Caps {
    pub(crate) cell: usize,
    pub(crate) record: usize,
    pub(crate) chunk_bytes: usize,
    pub(crate) chunk_time: std::time::Duration,
}

/// The largest stored result of a check or a commit: `result_json` holds 64 KiB on MySQL.
pub(crate) const RESULT_MAX: usize = 56 * 1024;

/// The most columns a file may have.
pub(crate) const MAX_COLUMNS: usize = 256;

pub(crate) fn caps() -> Caps {
    #[cfg(feature = "testing")]
    if let Some(caps) = crate::testing::import_caps() {
        return Caps {
            cell: caps.cell,
            record: caps.record,
            chunk_bytes: caps.chunk_bytes,
            chunk_time: caps.chunk_time,
        };
    }
    Caps {
        cell: 64 * 1024,
        record: 1024 * 1024,
        chunk_bytes: 8 * 1024 * 1024,
        chunk_time: std::time::Duration::from_secs(15),
    }
}

/// When a check that finished at `finished` can no longer be committed.
pub(crate) fn commit_deadline(finished: laravel::time::Timestamp, config: &ImportConfig) -> laravel::time::Timestamp {
    let ttl = laravel::time::SignedDuration::try_from(config.check_ttl).unwrap_or(laravel::time::SignedDuration::MAX);
    finished.checked_add(ttl).unwrap_or(laravel::time::Timestamp::MAX)
}

/// A commit's claim, in the transaction that queues its run (`slot`: and takes the resource's
/// import slot) or stores its approval: the check's file moves to `to`.
///
/// # Errors
///
/// `409 import.check_consumed` / `import.busy`; `422` for an unreadable stored input; the
/// database's error.
pub(crate) async fn claim_commit(
    panel: &str,
    res: &dyn crate::resource::ErasedResource,
    input: &serde_json::Value,
    to: &str,
    slot: bool,
) -> crate::BackroomResult<()> {
    let (check, ticket) = request::Ticket::of_input(input)?;
    claims::claim_check_file(panel, res.slug(), &check, &ticket.file.id, to).await?;
    if slot {
        claims::admit_slot(panel, res.slug(), res.label()).await?;
    }
    Ok(())
}

/// A commit run's own start checks: it holds exactly its check's file (the ticket's), and the
/// database can still run an import.
///
/// # Errors
///
/// `403 refusal.input_gone`; `422 import.rollback_on_timeout`; the database's error.
pub(crate) async fn start_checks(
    rt: &crate::PanelRuntime,
    res: &dyn crate::resource::ErasedResource,
    input: &serde_json::Value,
    run_id: &str,
) -> crate::BackroomResult<()> {
    use laravel::db::{self, col};
    let (_, ticket) = request::Ticket::of_input(input)?;
    let held: Vec<String> = db::table(crate::files::ledger::TABLE)
        .filter(
            col("panel").eq(rt.id().to_owned())
                & col("purpose").eq(crate::files::ledger::purpose::ACTION_INPUT)
                & col("status").eq(crate::files::ledger::status::ATTACHED)
                & col("resource").eq(res.slug().to_owned())
                & col("record_key").eq(crate::files::action_upload::run_key(run_id))
                & col("target").eq(claims::file_target()),
        )
        .pluck("id")
        .await?;
    if held != [ticket.file.id] {
        return Err(crate::BackroomError::Forbidden(crate::i18n::msg!("refusal.input_gone")));
    }
    request::rollback_on_timeout_off().await
}

/// A commit whose errors file couldn't be stored: its summary says so, and the run keeps its
/// status (rows have committed, so a `failed` without a summary would invite a duplicate import).
pub(crate) fn errors_file_unavailable(response: &mut crate::ActionResponse) {
    if let Some(summary) = response.data.as_object_mut() {
        summary.insert("errors_file".to_owned(), serde_json::Value::Bool(false));
        summary.insert(
            "errors_file_error".to_owned(),
            serde_json::Value::String("unavailable".to_owned()),
        );
    }
    let note = crate::i18n::msg!("import.errors_file_unavailable").to_string();
    response.message = Some(match response.message.take() {
        Some(message) => format!("{message} {note}"),
        None => note,
    });
}
