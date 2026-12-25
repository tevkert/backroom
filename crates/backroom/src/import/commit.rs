//! `@import`'s body: commits the check's file, a fenced chunk at a time, through the same kernel
//! as a single create or update. It always answers an [`ImportSummary`]; a stop it decides (too
//! many errors or denials, past the approved bound, a busy database, an unknown commit, a changed
//! file, a cancel) ends the run through the handle, with the summary and the errors file kept.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Instant;

use serde_json::{Value, json};

use super::config::{ImportConfig, mode_ops};
use super::errors_file::ErrorsFile;
use super::evidence::{Verification, Verified};
use super::mapping::{Fields, Header};
use super::pass::{Rows, scan};
use super::request::Ticket;
use super::rows::{self, Built, Failed, Plan, Ready};
use super::source::Copy;
use crate::action::ActionResponse;
use crate::audit::{self, AuditEntry, Outcome};
use crate::context::{AdminContext, BackroomError, WriteOrigin};
use crate::data::KeyValueData;
use crate::files::Upload;
use crate::i18n::{Text, msg};
use crate::resource::ErasedResource;
use crate::runs::{ChunkAudit, FailedTarget, ImportEnd, RowsChunk, RunHandle, RunStatus, SkippedTarget};
use crate::security::enforce::{self, ImportWrite, RowFailure};
use crate::wire::imports::{AfterImport, ImportErrorCode, ImportFile, ImportFormat, ImportStop, ImportSummary};

/// The most entries each outcome list keeps.
const OUTCOMES: usize = 100;

pub(super) async fn run(
    ctx: &AdminContext,
    config: &ImportConfig,
    input: Value,
) -> Result<ActionResponse, BackroomError> {
    let rt = ctx.runtime().await?;
    let handle = ctx
        .run_handle()
        .cloned()
        .ok_or_else(|| BackroomError::Internal("an import commit runs only as a run".to_owned()))?;
    let slug = ctx
        .upload_binding()
        .map(|binding| binding.resource.clone())
        .ok_or_else(|| BackroomError::Internal("an import commit runs only as a run".to_owned()))?;
    let res = rt.resource(&slug).ok_or(BackroomError::NotFound)?.as_ref();
    let (check, ticket) = Ticket::of_input(&input)?;
    let progress = crate::action::progress_from(ctx)?;
    let mut summary = ImportSummary::new(check, ticket.format, ticket.mode);
    summary.match_on.clone_from(&ticket.match_on);
    summary.file = ImportFile::new(ticket.file.name.clone(), ticket.file.size, ticket.file.sha256.clone());
    summary.rows = ticket.rows;
    summary.allowed_writes = ticket.allowed_writes;
    progress.total(usize::try_from(ticket.rows).unwrap_or(usize::MAX));
    // The settings the check relied on come first, so a commit they make stale never reads the
    // file: it never falls back to the ticket's values, since the developer may have changed
    // them on purpose (a match column that wasn't unique).
    if let Some(mapping) = &ticket.mapping {
        mapping.validate(ticket.rows)?;
    }
    if super::request::settings_changed(&rt, res, config, ctx, &ticket) {
        Totals::default().fill(&mut summary, Some(ImportStop::Stale));
        handle.end_import(ImportEnd {
            status: RunStatus::Stale,
            code: "stale".to_owned(),
            message: msg!("run.error.import_settings_changed"),
            keeps_result: true,
        });
        return Ok(response(ctx, &summary, None));
    }
    // The commit's own pass 0: the file must be the bytes its check read.
    let upload = Upload::sealed(ticket.file.id.clone(), ticket.file.name.clone(), ticket.file.size);
    let mut copy = Copy::of(ctx, &upload).await?;
    if copy.sha256 != ticket.file.sha256 {
        Totals::default().fill(&mut summary, Some(ImportStop::Stale));
        handle.end_import(ImportEnd {
            status: RunStatus::Stale,
            code: "stale".to_owned(),
            message: msg!("run.error.import_changed"),
            keeps_result: true,
        });
        return Ok(response(ctx, &summary, None));
    }
    #[cfg(feature = "testing")]
    crate::testing::import_point(crate::testing::ImportPoint::Copied).await?;
    let delimiter = ticket.delimiter_byte();
    let fields = Fields::of(
        &rt,
        res,
        ctx,
        config,
        (ticket.mode, ticket.format),
        &ticket.columns,
        Some(&ticket),
    );
    let scanned = scan(&mut copy, &fields, ticket.format, delimiter, u64::MAX).await?;
    if scanned.rows != ticket.rows || !scanned.bindings.matches(&ticket)? {
        Totals::default().fill(&mut summary, Some(ImportStop::Stale));
        handle.end_import(ImportEnd {
            status: RunStatus::Stale,
            code: "stale".to_owned(),
            message: msg!("run.error.import_settings_changed"),
            keeps_result: true,
        });
        return Ok(response(ctx, &summary, None));
    }
    let mut verified = match Verified::read(ctx, &fields, &ticket, &scanned, &mut copy).await? {
        Verification::Complete(proof) => proof,
        Verification::TimedOut => return Ok(timed_out(ctx, &handle, config, &slug, summary, None).await),
    };
    let header = scanned.header.as_ref();
    let mut errors = ErrorsFile::new(ticket.format, delimiter, header, rt.files().uploads.max_artifact_size);
    let loop_state = Loop {
        file_hash: &ticket.file.sha256,
        rt: &rt,
        res,
        slug: &slug,
        config,
        fields: &fields,
        header,
        handle: &handle,
        allowed_writes: ticket.allowed_writes,
    };
    let mut totals = Totals::default();
    let mut reader = Rows::of(&mut copy, ticket.format, delimiter).await?;
    let mut pending: VecDeque<Built> = VecDeque::new();
    // The decoded bytes of each pending row: a chunk that stopped early leaves rows behind, and
    // the next read only tops the pending rows up to the cap.
    let mut weights: VecDeque<usize> = VecDeque::new();
    let caps = super::caps();
    let chunk_rows = usize::try_from(config.chunk).unwrap_or(usize::MAX);
    let end: Option<Stop> = loop {
        let held: usize = weights.iter().sum();
        if pending.len() < chunk_rows && (pending.is_empty() || held < caps.chunk_bytes) {
            let more = reader
                .weighed(
                    &fields,
                    header,
                    (chunk_rows - pending.len()) as u64,
                    caps.chunk_bytes.saturating_sub(held),
                )
                .await?;
            for (mut built, weight) in more {
                if let Some(proof) = verified.as_mut() {
                    proof.attach(&mut built).await?;
                }
                pending.push_back(built);
                weights.push_back(weight);
            }
        }
        #[cfg(feature = "testing")]
        crate::testing::note_import_pending(weights.iter().sum());
        if pending.is_empty() {
            break None;
        }
        if handle.deadline().is_some_and(|at| Instant::now() >= at) {
            return Ok(timed_out(ctx, &handle, config, &slug, summary, Some(&totals)).await);
        }
        let (state, rows_left, so_far, errors_file) = (&loop_state, &pending, &totals, &errors);
        let chunk = handle
            .fenced_rows(mode_ops(ticket.mode), move |chunk_ctx, audit| {
                Box::pin(async move {
                    state
                        .chunk(&chunk_ctx, &audit, rows_left, so_far, errors_file, caps.chunk_time)
                        .await
                })
            })
            .await;
        match chunk {
            Ok(mut chunk) => {
                pending.drain(..chunk.taken);
                weights.drain(..chunk.taken);
                errors.push(std::mem::take(&mut chunk.lines)).await?;
                let stop = chunk.stop.take();
                totals.merge(chunk);
                if let Some(stop) = stop {
                    break Some(stop);
                }
            }
            Err(failure) if failure.committing => break Some(Stop::OutcomeUnknown),
            Err(failure) => match failure.error {
                BackroomError::RunLost => return Err(BackroomError::RunLost),
                BackroomError::Cancelled => break Some(cancelled(&handle)),
                BackroomError::Busy => break Some(Stop::Busy),
                error => break Some(Stop::Failed(error)),
            },
        }
        match progress.checkpoint().await {
            Ok(()) => {}
            Err(BackroomError::RunLost) => return Err(BackroomError::RunLost),
            Err(BackroomError::Cancelled) => break Some(cancelled(&handle)),
            Err(error) => break Some(Stop::Failed(error)),
        }
    };
    drop(reader);
    totals.fill(&mut summary, end.as_ref().and_then(Stop::code));
    let errors_truncated = errors.truncated();
    let artifact = match errors.stage(ctx).await {
        Ok(artifact) => artifact,
        Err(error) => {
            tracing::warn!(error = %error, "backroom: an import's errors file couldn't be staged; the run keeps its status");
            summary.errors_file_error = Some("unavailable".to_owned());
            None
        }
    };
    summary.errors_file = artifact.is_some();
    summary.errors_truncated = errors_truncated;
    imported(ctx, &slug, &summary, &ticket.file.sha256, false).await;
    if end.as_ref().is_none_or(Stop::runs_after_import)
        && let Some(hook) = &config.after_import
    {
        summary.after_import = match tokio::time::timeout(
            config.after_import_timeout,
            hook(ctx.clone(), summary.clone()),
        )
        .await
        {
            Ok(Ok(())) => AfterImport::Ok,
            Ok(Err(error)) => {
                tracing::warn!(resource = %slug, error = %error, "backroom: an import's after_import failed; the import committed");
                AfterImport::Failed
            }
            Err(_) => {
                tracing::warn!(resource = %slug, "backroom: an import's after_import ran out of time; the import committed");
                AfterImport::TimedOut
            }
        };
    }
    if let Some(end) = &end {
        handle.end_import(end.end(config, totals.taken));
    }
    bound(ctx, &mut summary);
    Ok(response(ctx, &summary, artifact))
}

/// Before the write loop there are no chunk totals. Verification can
/// report every row as unattempted. A timeout in the loop keeps the
/// existing progress board and audit counts without a partial result.
async fn timed_out(
    ctx: &AdminContext,
    handle: &RunHandle,
    config: &ImportConfig,
    slug: &str,
    mut summary: ImportSummary,
    totals: Option<&Totals>,
) -> ActionResponse {
    let verifying = totals.is_none();
    totals.unwrap_or(&Totals::default()).fill(&mut summary, None);
    imported(ctx, slug, &summary, &summary.file.sha256, true).await;
    let seconds = config.queue_spec().timeout_seconds;
    handle.end_import(ImportEnd {
        status: RunStatus::Failed,
        code: "timed_out".to_owned(),
        message: msg!("run.error.timed_out", count = seconds),
        keeps_result: verifying,
    });
    if verifying {
        bound(ctx, &mut summary);
        response(ctx, &summary, None)
    } else {
        ActionResponse::message(ctx.localize(&msg!("import.ran_out_of_time")))
    }
}

/// Keeps the stored summary inside its column: outcome entries go from the ends of the lists
/// (the longest list first) until it fits, and the lists say they were cut.
fn bound(ctx: &AdminContext, summary: &mut ImportSummary) {
    loop {
        let size = serde_json::to_string(&response(ctx, summary, None).stored()).map_or(usize::MAX, |text| text.len());
        let outcomes = &mut summary.outcomes;
        if size <= super::RESULT_MAX {
            return;
        }
        let lists = [
            outcomes.rejected.len(),
            outcomes.failed.len(),
            outcomes.not_attempted.len(),
        ];
        match lists.iter().enumerate().max_by_key(|(_, len)| **len) {
            Some((_, 0)) | None => return,
            Some((0, _)) => drop(outcomes.rejected.pop()),
            Some((1, _)) => drop(outcomes.failed.pop()),
            Some(_) => drop(outcomes.not_attempted.pop()),
        }
        outcomes.truncated = true;
    }
}

/// The run's response: the summary as its data, a sentence of counts, and a key-value view.
fn response(
    ctx: &AdminContext,
    summary: &ImportSummary,
    artifact: Option<crate::files::StagedArtifact>,
) -> ActionResponse {
    let mut message = ctx.localize(&msg!(
        "import.imported",
        count = summary.rows,
        created = summary.created,
        updated = summary.updated,
        unchanged = summary.unchanged,
        errors = summary.rejected + summary.failed
    ));
    if summary.errors_file_error.is_some() {
        message.push(' ');
        message.push_str(&ctx.localize(&msg!("import.errors_file_unavailable")));
    }
    if summary.after_import == AfterImport::Failed {
        message.push(' ');
        message.push_str(&ctx.localize(&msg!("import.after_import_failed")));
    }
    let view = KeyValueData::new()
        .entry(ctx.localize(&msg!("import.view.rows")), summary.rows, None)
        .entry(ctx.localize(&msg!("import.view.created")), summary.created, None)
        .entry(ctx.localize(&msg!("import.view.updated")), summary.updated, None)
        .entry(ctx.localize(&msg!("import.view.unchanged")), summary.unchanged, None)
        .entry(ctx.localize(&msg!("import.view.rejected")), summary.rejected, None)
        .entry(ctx.localize(&msg!("import.view.failed")), summary.failed, None)
        .entry(
            ctx.localize(&msg!("import.view.not_attempted")),
            summary.not_attempted,
            None,
        );
    let response = ActionResponse::message(message)
        .with_data(serde_json::to_value(summary).unwrap_or(Value::Null))
        .view(view);
    match artifact {
        Some(staged) => response.artifact(staged),
        None => response,
    }
}

/// The import's final audit row: counts and file metadata, never a cell. `timed_out`: the run
/// ran out of time before its last row.
async fn imported(ctx: &AdminContext, slug: &str, summary: &ImportSummary, sha256: &str, timed_out: bool) {
    let run_id = ctx
        .run_handle()
        .map(|handle| handle.run_id().to_owned())
        .unwrap_or_default();
    let outcome = if summary.stopped.is_some() || timed_out {
        Outcome::Error
    } else {
        Outcome::Ok
    };
    let entry = AuditEntry::new("resource.imported", outcome)
        .resource(slug.to_owned())
        .action(super::COMMIT)
        .record(run_id.clone())
        .after(json!({
            "run": run_id,
            "check": summary.check,
            "mode": summary.mode.as_str(),
            "format": summary.format.as_str(),
            "file_name": summary.file.name,
            "sha256": sha256,
            "rows": summary.rows,
            "created": summary.created,
            "updated": summary.updated,
            "unchanged": summary.unchanged,
            "rejected": summary.rejected,
            "failed": summary.failed,
            "not_attempted": summary.not_attempted,
            "denied": summary.denied,
            "stopped": if timed_out { Some("timed_out") } else { summary.stopped.map(ImportStop::as_str) },
        }));
    if let Err(error) = audit::record(ctx, entry).await {
        tracing::warn!(resource = %slug, error = %error, "backroom: an import's resource.imported row couldn't be written");
    }
}

/// The stop a cancel is: the requester's own, or a refusal of the requester at a fence.
fn cancelled(handle: &RunHandle) -> Stop {
    let reason = handle.stopped_because();
    let refused = reason
        .as_ref()
        .and_then(Text::key)
        .is_some_and(|key| key.key == "refusal.requester_unauthorized");
    if refused {
        Stop::Unauthorized(reason.unwrap_or_else(|| msg!("refusal.requester_unauthorized")))
    } else {
        Stop::Cancelled(reason.unwrap_or_else(|| msg!("run.error.cancelled")))
    }
}

/// Why the commit stopped before its last row.
#[derive(Debug)]
enum Stop {
    MaxErrors,
    MaxDenied,
    NeedsApproval,
    Busy,
    OutcomeUnknown,
    Cancelled(Text),
    Unauthorized(Text),
    /// A chunk error: the run fails with it.
    Failed(BackroomError),
}

impl Stop {
    const fn code(&self) -> Option<ImportStop> {
        Some(match self {
            Self::MaxErrors => ImportStop::MaxErrors,
            Self::MaxDenied => ImportStop::MaxDenied,
            Self::NeedsApproval => ImportStop::NeedsApproval,
            Self::Busy => ImportStop::Busy,
            Self::OutcomeUnknown => ImportStop::OutcomeUnknown,
            Self::Cancelled(_) => ImportStop::Cancelled,
            Self::Unauthorized(_) => ImportStop::Unauthorized,
            Self::Failed(_) => return None,
        })
    }

    /// Whether `after_import` still runs: after a limit or a cancel, not after a stop that leaves
    /// what committed unknown or the requester refused.
    const fn runs_after_import(&self) -> bool {
        matches!(
            self,
            Self::MaxErrors | Self::MaxDenied | Self::NeedsApproval | Self::Cancelled(_)
        )
    }

    /// How the run ends; `taken`: the rows of the committed chunks.
    fn end(&self, config: &ImportConfig, taken: u64) -> ImportEnd {
        let failed = |code: &str, message: Text| ImportEnd {
            status: RunStatus::Failed,
            code: code.to_owned(),
            message,
            keeps_result: true,
        };
        match self {
            Self::MaxErrors => failed(
                "too_many_errors",
                msg!("run.error.too_many_errors", count = config.max_errors),
            ),
            Self::MaxDenied => failed(
                "too_many_denials",
                msg!("run.error.too_many_denials", count = config.max_denied),
            ),
            Self::NeedsApproval => failed("needs_approval", msg!("run.error.needs_approval")),
            Self::Busy => failed("busy", msg!("run.error.import_busy", count = taken)),
            Self::OutcomeUnknown => failed("outcome_unknown", msg!("run.error.outcome_unknown", count = taken)),
            Self::Cancelled(message) | Self::Unauthorized(message) => ImportEnd {
                status: RunStatus::Cancelled,
                code: "cancelled".to_owned(),
                message: message.clone(),
                keeps_result: true,
            },
            Self::Failed(error) => failed(error.code(), error.public_text()),
        }
    }
}

/// The commit's counts over its committed chunks.
#[derive(Default)]
struct Totals {
    created: u64,
    updated: u64,
    unchanged: u64,
    rejected: u64,
    failed: u64,
    denied: u64,
    /// Rows created or updated (the approval's bound counts these).
    writes: u64,
    /// Rows the committed chunks took.
    taken: u64,
    rejected_list: Vec<SkippedTarget>,
    failed_list: Vec<FailedTarget>,
    truncated: bool,
}

impl Totals {
    fn errors(&self) -> u64 {
        self.rejected + self.failed
    }

    fn merge(&mut self, chunk: Chunk) {
        self.created += chunk.created;
        self.updated += chunk.updated;
        self.unchanged += chunk.unchanged;
        self.rejected += chunk.rejected;
        self.failed += chunk.failed;
        self.denied += chunk.denied;
        self.writes += chunk.created + chunk.updated;
        self.taken += chunk.taken as u64;
        for entry in chunk.rejected_list {
            if self.rejected_list.len() < OUTCOMES {
                self.rejected_list.push(entry);
            } else {
                self.truncated = true;
            }
        }
        for entry in chunk.failed_list {
            if self.failed_list.len() < OUTCOMES {
                self.failed_list.push(entry);
            } else {
                self.truncated = true;
            }
        }
    }

    /// The summary's counts and outcome lists.
    fn fill(&self, summary: &mut ImportSummary, stopped: Option<ImportStop>) {
        summary.created = self.created;
        summary.updated = self.updated;
        summary.unchanged = self.unchanged;
        summary.rejected = self.rejected;
        summary.failed = self.failed;
        summary.denied = self.denied;
        summary.not_attempted = summary.rows.saturating_sub(self.taken);
        summary.stopped = stopped;
        let outcomes = &mut summary.outcomes;
        outcomes.completed = self.created + self.updated + self.unchanged;
        outcomes.rejected.clone_from(&self.rejected_list);
        outcomes.failed.clone_from(&self.failed_list);
        let first = self.taken + 1;
        let last = summary.rows;
        outcomes.not_attempted = (first..=last).take(OUTCOMES).map(|row| format!("row:{row}")).collect();
        outcomes.truncated = self.truncated || last.saturating_sub(self.taken) > OUTCOMES as u64;
    }
}

/// What one attempt of a chunk did.
#[derive(Default)]
struct Chunk {
    created: u64,
    updated: u64,
    unchanged: u64,
    rejected: u64,
    failed: u64,
    denied: u64,
    /// The rows it took from the front of the pending rows.
    taken: usize,
    lines: Vec<String>,
    rejected_list: Vec<SkippedTarget>,
    failed_list: Vec<FailedTarget>,
    stop: Option<Stop>,
}

impl Chunk {
    fn writes(&self) -> u64 {
        self.created + self.updated
    }

    fn errors(&self) -> u64 {
        self.rejected + self.failed
    }
}

/// What every chunk of one commit shares.
struct Loop<'a> {
    file_hash: &'a str,
    rt: &'a crate::PanelRuntime,
    res: &'a dyn ErasedResource,
    slug: &'a str,
    config: &'a ImportConfig,
    fields: &'a Fields<'a>,
    header: Option<&'a Header>,
    handle: &'a RunHandle,
    allowed_writes: u64,
}

impl Loop<'_> {
    /// One attempt of a chunk, inside its transaction: the lookup, then the pending rows in
    /// order, until the chunk's rows or time run out or a limit stops the import.
    async fn chunk(
        &self,
        ctx: &AdminContext,
        audit: &ChunkAudit,
        pending: &VecDeque<Built>,
        totals: &Totals,
        errors: &ErrorsFile,
        time: std::time::Duration,
    ) -> crate::BackroomResult<RowsChunk<Chunk>> {
        let started = Instant::now();
        let ready: Vec<&Ready> = pending
            .iter()
            .filter_map(|built| match built {
                Built::Ready(ready) => Some(ready.as_ref()),
                _ => None,
            })
            .collect();
        let mut found = self.lookup(ctx, &ready).await?;
        let mut resolutions = super::resolve::batch(ctx, self.fields, &ready, &found).await?;
        // The match values a row of this attempt wrote: a later row with one is looked up again,
        // so it updates the record that row created or sees what it changed.
        let mut wrote = HashSet::new();
        let match_field = self.fields.match_on.as_deref().and_then(|name| self.fields.field(name));
        let mut chunk = Chunk::default();
        for built in pending {
            if chunk.taken > 0 && started.elapsed() >= time {
                break;
            }
            match built {
                Built::Failed(failed) => self.reject(ctx, errors, &mut chunk, failed.clone()),
                Built::Skip => {}
                Built::Ready(ready) => {
                    let text = ready
                        .matched_by
                        .as_ref()
                        .and_then(|value| rows::match_text(match_field, value));
                    if let Some(text) = text.as_ref().filter(|text| wrote.contains(*text)) {
                        found.remove(text);
                        found.extend(self.lookup(ctx, &[ready]).await?);
                        resolutions.extend(super::resolve::batch(ctx, self.fields, &[ready], &found).await?);
                    }
                    let plan = rows::plan(self.res, self.fields, &found, ready);
                    let resolved = resolutions.remove(&ready.row).unwrap_or_default();
                    let drift = match ready.expected {
                        Some(Ok(expected)) => resolved.digest(self.file_hash, ready.row, false)? != expected,
                        Some(Err(())) => true,
                        None => false,
                    };
                    let applied =
                        if let Some(error) = drift.then(|| super::resolve::changed(self.fields, ready)).flatten() {
                            Err(Box::new(error))
                        } else if let Plan::Failed(failed) = &plan {
                            Err(Box::new(failed.clone()))
                        } else {
                            resolved.apply(self.fields, ready, &plan, None)
                        };
                    if let Err(failed) = applied {
                        self.reject(ctx, errors, &mut chunk, *failed);
                    } else if let Ok(ready) = applied {
                        if totals.writes + chunk.writes() >= self.allowed_writes {
                            chunk.stop = Some(Stop::NeedsApproval);
                            break;
                        }
                        let before = chunk.writes();
                        self.write(ctx, audit, errors, &mut chunk, &ready, plan).await?;
                        if chunk.writes() > before
                            && let Some(text) = text
                        {
                            wrote.insert(text);
                        }
                    }
                }
            }
            chunk.taken += 1;
            if totals.errors() + chunk.errors() >= self.config.max_errors {
                chunk.stop = Some(Stop::MaxErrors);
                break;
            }
            if totals.denied + chunk.denied >= self.config.max_denied {
                chunk.stop = Some(Stop::MaxDenied);
                break;
            }
        }
        let done = i64::try_from(chunk.created + chunk.updated + chunk.unchanged).unwrap_or(i64::MAX);
        let skipped = i64::try_from(chunk.rejected).unwrap_or(i64::MAX);
        let failed = i64::try_from(chunk.failed).unwrap_or(i64::MAX);
        Ok(RowsChunk {
            value: chunk,
            done,
            skipped,
            failed,
        })
    }

    /// The stored records `ready`'s match values name, in its own savepoint: a database error in
    /// the lookup can't leave the chunk unusable.
    async fn lookup(
        &self,
        ctx: &AdminContext,
        ready: &[&Ready],
    ) -> crate::BackroomResult<HashMap<String, rows::Found>> {
        let limit = 2 * self.config.chunk + 1;
        let lookup = rows::lookup(self.res, ctx, self.fields, ready, limit);
        enforce::transaction(Some(None), async move || lookup.await).await
    }

    /// Writes one row through the kernel, as its own savepoint.
    async fn write(
        &self,
        ctx: &AdminContext,
        audit: &ChunkAudit,
        errors: &ErrorsFile,
        chunk: &mut Chunk,
        ready: &Ready,
        plan: Plan,
    ) -> crate::BackroomResult<()> {
        let row_ctx = ctx.with_origin(WriteOrigin::Import {
            run_id: self.handle.run_id().to_owned(),
            record: ready.row,
        });
        #[cfg(feature = "testing")]
        if !matches!(plan, Plan::Failed(_)) {
            crate::testing::import_point(crate::testing::ImportPoint::Row).await?;
        }
        let (written, created) = match plan {
            Plan::Create => {
                let body = rows::body(self.fields, ready, None);
                (
                    enforce::create_for_import(self.rt, &row_ctx, self.slug, body).await,
                    true,
                )
            }
            Plan::Update { id, stored } => {
                let body = rows::body(self.fields, ready, Some(&stored));
                let guard = super::unchanged::guard(
                    self.res,
                    &body,
                    self.fields.format == ImportFormat::Csv,
                    &ready.inherited,
                );
                let target = (id.as_str(), ready.version.as_deref());
                (
                    enforce::update_for_import(self.rt, &row_ctx, self.slug, target, body.clone(), &guard).await,
                    false,
                )
            }
            Plan::Failed(failed) => {
                self.reject(ctx, errors, chunk, failed);
                return Ok(());
            }
        };
        match written {
            Ok(ImportWrite::Written) if created => chunk.created += 1,
            Ok(ImportWrite::Written) => chunk.updated += 1,
            Ok(ImportWrite::Unchanged) => chunk.unchanged += 1,
            Err(RowFailure {
                error,
                denied,
                reached_write,
            }) => match rows::kernel_error(self.res, ready, &error, reached_write) {
                Some(failed) => {
                    if let Some(entry) = denied {
                        audit.push(*entry);
                    }
                    self.reject(ctx, errors, chunk, failed);
                }
                // Not a row's error: it ends the chunk.
                None => return Err(error),
            },
        }
        Ok(())
    }

    /// Counts a row error: `failed` when it reached the write (the hook's, a relation's),
    /// `rejected` otherwise; its errors line is written with the chunk's commit.
    fn reject(&self, ctx: &AdminContext, errors: &ErrorsFile, chunk: &mut Chunk, failed: Failed) {
        chunk.lines.push(errors.line(ctx, self.fields, self.header, &failed));
        let id = format!("row:{}", failed.error.row);
        let reason = Some(failed.reason());
        if failed.error.code == ImportErrorCode::Denied {
            chunk.denied += 1;
        }
        if failed.error.code.reached_write() {
            chunk.failed += 1;
            chunk.failed_list.push(FailedTarget { id, reason });
        } else {
            chunk.rejected += 1;
            chunk
                .rejected_list
                .push(SkippedTarget::new(id, failed.error.code.as_str(), reason));
        }
    }
}
