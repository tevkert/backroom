//! `@import_check`'s body: reads the file and dry-runs every row through the kernel, writing
//! nothing. It stores an [`ImportReport`] and offers the row errors as its artifact.

use std::collections::{BTreeSet, HashMap, HashSet};

use serde_json::{Map, Value, json};

use super::config::ImportConfig;
use super::errors_file::ErrorsFile;
use super::mapping::Fields;
use super::pass::{Rows, scan};
use super::request::CheckParams;
use super::rows::{self, Built, Failed, Plan, Ready};
use super::source::Copy;
use crate::action::ActionResponse;
use crate::context::{AdminContext, BackroomError};
use crate::data::{CellKind, KeyValueData, TableData};
use crate::files::Upload;
use crate::i18n::msg;
use crate::security::enforce::{self, ImportDry};
use crate::wire::imports::{
    ImportApproval, ImportErrorCode, ImportFile, ImportFormat, ImportReport, ImportRowChange, ImportRowError,
    ImportRowOp,
};

/// The most sample errors and sample changes a report keeps.
const SAMPLES: usize = 20;

/// The most sample errors the report's view shows.
const VIEW_ERRORS: usize = 10;

/// The most denied field names the check's audit row lists.
const DENIED_FIELDS: usize = 64;

pub(super) async fn run(
    ctx: &AdminContext,
    config: &ImportConfig,
    input: Value,
) -> Result<ActionResponse, BackroomError> {
    let rt = ctx.runtime().await?;
    let slug = ctx
        .upload_binding()
        .map(|binding| binding.resource.clone())
        .ok_or_else(|| BackroomError::Internal("an import check runs only as a run".to_owned()))?;
    let res = rt.resource(&slug).ok_or(BackroomError::NotFound)?.as_ref();
    let params = CheckParams::read(config, &input)?;
    let upload: Upload = input
        .get(super::FILE_INPUT)
        .cloned()
        .and_then(|value| serde_json::from_value(value).ok())
        .ok_or_else(|| BackroomError::invalid_field(super::FILE_INPUT, msg!("rule.required")))?;
    let format = params.format_for(config, upload.name())?;
    let progress = crate::action::progress_from(ctx)?;
    let mut copy = Copy::of(ctx, &upload).await?;
    let fields = Fields::of(&rt, res, ctx, config, (params.mode, format), &params.columns, None);
    let scanned = scan(&mut copy, &fields, format, params.delimiter, config.rows_for(ctx)).await?;
    progress.total(usize::try_from(scanned.rows).unwrap_or(usize::MAX));
    let header = scanned.header.as_ref();
    let mut tally = Tally::new(UniqueTracker::of(res, ctx));
    let mut errors = ErrorsFile::new(format, params.delimiter, header, rt.files().uploads.max_artifact_size);
    let caps = super::caps();
    let file_hash = copy.sha256.clone();
    let file_size = copy.size;
    let mut blocks = super::evidence::Blocks::new(scanned.rows);
    let mut rows = Rows::of(&mut copy, format, params.delimiter).await?;
    let match_field = fields.match_on.as_deref().and_then(|name| fields.field(name));
    let blanks = format == ImportFormat::Csv;
    // The cells earlier rows write, by match value. The commit reads a record again after an
    // earlier row of the file wrote it, so a later row with the same value is planned against the
    // stored row with those cells over it (or those cells alone, for a record a row creates).
    let mut written: HashMap<String, crate::resource::Row> = HashMap::new();
    loop {
        let chunk = rows.chunk(&fields, header, config.chunk, caps.chunk_bytes).await?;
        if chunk.is_empty() {
            break;
        }
        let done = chunk.len();
        let ready: Vec<&Ready> = chunk
            .iter()
            .filter_map(|built| match built {
                Built::Ready(ready) => Some(ready.as_ref()),
                _ => None,
            })
            .collect();
        let found = rows::lookup(res, ctx, &fields, &ready, 2 * config.chunk + 1).await?;
        let mut resolved = super::resolve::batch(ctx, &fields, &ready, &found).await?;
        let mut lines = Vec::new();
        for built in &chunk {
            let resolution = match built {
                Built::Ready(row) => resolved.remove(&row.row).unwrap_or_default(),
                _ => Default::default(),
            };
            if scanned.bindings.has_lookups() {
                let row = match built {
                    Built::Ready(row) => row.row,
                    Built::Failed(f) => f.error.row,
                    Built::Skip => continue,
                };
                blocks.push(&resolution.digest(&file_hash, row, matches!(built, Built::Failed(_)))?);
            }
            let failed = match built {
                Built::Ready(ready) => {
                    let text = ready
                        .matched_by
                        .as_ref()
                        .and_then(|value| rows::match_text(match_field, value));
                    let plan = rows::plan(res, &fields, &found, ready);
                    let before = text.as_ref().and_then(|text| written.get(text)).map(|cells| {
                        let mut before = match &plan {
                            Plan::Update { stored, .. } => stored.as_object().cloned().unwrap_or_default(),
                            _ => crate::resource::Row::new(),
                        };
                        before.extend(cells.iter().map(|(name, value)| (name.clone(), value.clone())));
                        before
                    });
                    let mut overlay = before.map(Value::Object);
                    if let Some(row) = &mut overlay {
                        crate::tenancy::LinkGuard::new(&rt, ctx, res)
                            .hide(ctx, std::slice::from_mut(row))
                            .await?;
                    }
                    let before = overlay.as_ref().and_then(Value::as_object);
                    let applied = resolution.apply(&fields, ready, &plan, before);
                    let ready = match &applied {
                        Ok(row) => row.as_ref(),
                        Err(error) => {
                            lines.push(errors.line(ctx, &fields, header, error));
                            tally.failed(*error.clone());
                            continue;
                        }
                    };
                    let counted = tally.would_create + tally.would_update;
                    let (failed, body) = match (plan, before) {
                        (Plan::Failed(failed), _) => (Some(failed), None),
                        // An earlier row creates this record, so the commit updates it; there is
                        // no stored record to dry-run against.
                        (Plan::Create, Some(_)) if ready.version.is_some() => (
                            rows::kernel_error(res, ready, &BackroomError::RecordChanged, false),
                            None,
                        ),
                        (Plan::Create, Some(before)) => {
                            let body = rows::body(&fields, ready, overlay.as_ref());
                            if super::unchanged::matches(res, &ctx.actor, before, &body, blanks) {
                                tally.unchanged += 1;
                            } else {
                                tally.would_update += 1;
                            }
                            (None, Some(body))
                        }
                        (plan, before) => tally.dry_run(&rt, ctx, &fields, ready, plan, before).await?,
                    };
                    if tally.would_create + tally.would_update > counted
                        && let (Some(text), Some(body)) = (text, body)
                    {
                        written.entry(text).or_default().extend(body);
                    }
                    failed
                }
                Built::Failed(failed) => Some(failed.clone()),
                Built::Skip => None,
            };
            if let Some(failed) = failed {
                lines.push(errors.line(ctx, &fields, header, &failed));
                tally.failed(failed);
            }
        }
        errors.push(lines).await?;
        progress.advance(done);
        progress.checkpoint().await?;
    }
    let seen = std::mem::take(&mut rows.seen);
    drop(rows);
    let (columns, ignored) = match header {
        Some(header) => (header.columns.clone(), header.ignored.clone()),
        None => (seen.columns, seen.ignored),
    };
    if let Some(handle) = ctx.run_handle() {
        let mut counts = Map::new();
        counts.insert("rows".to_owned(), json!(scanned.rows));
        counts.insert("invalid".to_owned(), json!(tally.invalid));
        counts.insert("denied".to_owned(), json!(tally.denied));
        counts.insert("denied_fields".to_owned(), json!(tally.denied_fields));
        handle.audit_counts(counts);
    }
    let write_bound = scanned.rows - tally.codec_errors;
    let approval = match &config.approval_above {
        Some((above, roles)) => ImportApproval {
            required: write_bound > *above,
            above: Some(*above),
            roles: roles.clone(),
        },
        None => ImportApproval {
            required: false,
            above: None,
            roles: Vec::new(),
        },
    };
    let errors_truncated = errors.truncated();
    let artifact = errors.stage(ctx).await?;
    let mut report = ImportReport {
        mappings: scanned.bindings.mappings.clone(),
        mappings_truncated: scanned.bindings.truncated.then_some(true),
        kind: "import_check".to_owned(),
        format,
        mode: params.mode,
        match_on: fields.match_on.clone(),
        file: ImportFile::new(upload.name(), file_size, file_hash),
        rows: scanned.rows,
        would_create: tally.would_create,
        would_update: tally.would_update,
        unchanged: tally.unchanged,
        invalid: tally.invalid,
        would_write: tally.would_create + tally.would_update,
        codec_errors: tally.codec_errors,
        write_bound,
        columns,
        ignored_columns: ignored,
        sample_errors: tally.sample_errors,
        sample_changes: tally.sample_changes,
        samples_truncated: false,
        errors_file: artifact.is_some(),
        errors_truncated,
        validate_hook: "not_run".to_owned(),
        approval,
        commit_by: super::commit_deadline(crate::clock::timestamp(), config).to_string(),
        writes: None,
    };
    report.writes = Some(super::request::writes_of(
        res,
        report.mode,
        report.match_on.as_deref(),
        &report.columns,
    ));
    // The stored result must fit its column: samples go from the end until it does.
    loop {
        let response = response(ctx, &report);
        let size = serde_json::to_string(&response.stored()).map_or(usize::MAX, |text| text.len());
        if size > super::RESULT_MAX && !report.mappings.is_empty() {
            report.mappings.truncate(report.mappings.len() / 2);
            report.mappings_truncated = Some(true);
            continue;
        }
        if size <= super::RESULT_MAX || (report.sample_changes.is_empty() && report.sample_errors.is_empty()) {
            if config.mapped() {
                scanned.bindings.seal(ctx, &fields, &report, blocks.finish())?;
            }
            return Ok(match artifact {
                Some(staged) => response.artifact(staged),
                None => response,
            });
        }
        report.samples_truncated = true;
        if report.sample_changes.pop().is_none() {
            report.sample_errors.pop();
        }
    }
}

/// The run's response: the report as its data, a sentence of counts, and a view.
fn response(ctx: &AdminContext, report: &ImportReport) -> ActionResponse {
    let message = ctx.localize(&msg!(
        "import.checked",
        count = report.rows,
        create = report.would_create,
        update = report.would_update,
        unchanged = report.unchanged,
        invalid = report.invalid
    ));
    let data = serde_json::to_value(report).unwrap_or(Value::Null);
    let response = ActionResponse::message(message).with_data(data);
    if report.sample_errors.is_empty() {
        let view = KeyValueData::new()
            .entry(ctx.localize(&msg!("import.view.rows")), report.rows, None)
            .entry(ctx.localize(&msg!("import.view.to_create")), report.would_create, None)
            .entry(ctx.localize(&msg!("import.view.to_update")), report.would_update, None)
            .entry(ctx.localize(&msg!("import.view.unchanged")), report.unchanged, None)
            .entry(ctx.localize(&msg!("import.view.with_errors")), report.invalid, None);
        return response.view(view);
    }
    let view = TableData::new()
        .column(ctx.localize(&msg!("import.view.row")), CellKind::Text)
        .column(ctx.localize(&msg!("import.view.field")), CellKind::Text)
        .column(ctx.localize(&msg!("import.view.code")), CellKind::Text)
        .column(ctx.localize(&msg!("import.view.message")), CellKind::Text)
        .rows(report.sample_errors.iter().take(VIEW_ERRORS).map(|error| {
            vec![
                Value::String(error.row.to_string()),
                Value::String(error.field.clone().unwrap_or_default()),
                Value::String(error.code.as_str().to_owned()),
                Value::String(error.message.clone()),
            ]
        }));
    response.view(view)
}

/// What the check counted.
struct Tally {
    would_create: u64,
    would_update: u64,
    unchanged: u64,
    invalid: u64,
    codec_errors: u64,
    denied: u64,
    denied_fields: BTreeSet<String>,
    sample_errors: Vec<ImportRowError>,
    sample_changes: Vec<ImportRowChange>,
    uniques: UniqueTracker,
}

impl Tally {
    fn new(uniques: UniqueTracker) -> Self {
        Self {
            would_create: 0,
            would_update: 0,
            unchanged: 0,
            invalid: 0,
            codec_errors: 0,
            denied: 0,
            denied_fields: BTreeSet::new(),
            sample_errors: Vec::new(),
            sample_changes: Vec::new(),
            uniques,
        }
    }

    /// Dry-runs a row; returns its row error, if it has one, and the body it would write.
    /// `before`: the record as earlier rows of the file leave it, which an update compares with
    /// instead of the stored row.
    async fn dry_run(
        &mut self,
        rt: &crate::PanelRuntime,
        ctx: &AdminContext,
        fields: &Fields<'_>,
        ready: &Ready,
        plan: Plan,
        before: Option<&crate::resource::Row>,
    ) -> Result<(Option<Failed>, Option<crate::resource::Row>), BackroomError> {
        let res = fields.res;
        let slug = res.slug();
        let blanks = fields.format == ImportFormat::Csv;
        // Only a row that becomes a sample shows its changes.
        let shown = self.sample_changes.len() < SAMPLES;
        let (outcome, op, id, body) = match plan {
            Plan::Create => {
                let body = rows::body(fields, ready, None);
                let outcome = enforce::create_dry_run_checked(rt, ctx, slug, body.clone(), shown)
                    .await
                    .map(ImportDry::Dry);
                (outcome, ImportRowOp::Create, None, body)
            }
            Plan::Update { id, stored } => {
                let stored = before.map_or(stored, |before| Value::Object(before.clone()));
                if before.is_some()
                    && let Some(expected) = &ready.version
                    && enforce::visible_version(rt, ctx, res, &stored).await? != *expected
                {
                    return Ok((
                        rows::kernel_error(res, ready, &BackroomError::RecordChanged, false),
                        None,
                    ));
                }
                let body = rows::body(fields, ready, Some(&stored));
                let guard = match before {
                    Some(before) => super::unchanged::guard_against(res, &body, blanks, before),
                    None => super::unchanged::guard(res, &body, blanks, &ready.inherited),
                };
                let target = (id.as_str(), ready.version.as_deref());
                let outcome =
                    enforce::update_dry_run_with_guard(rt, ctx, slug, target, body.clone(), (&guard, shown)).await;
                drop(guard);
                (outcome, ImportRowOp::Update, Some(id), body)
            }
            Plan::Failed(failed) => return Ok((Some(failed), None)),
        };
        match outcome {
            Ok(ImportDry::Unchanged) => self.unchanged += 1,
            Ok(ImportDry::Dry(dry)) => {
                if op == ImportRowOp::Create
                    && before.is_none()
                    && let Some(conflict_field) = self.uniques.check_and_record(&body)
                {
                    return Ok((
                        Some(Failed {
                            error: ImportRowError {
                                row: ready.row,
                                line: ready.line,
                                field: Some(conflict_field),
                                code: ImportErrorCode::Exists,
                                message: msg!("rule.taken").to_string(),
                            },
                            echo: ready.echo.clone(),
                            codec: false,
                        }),
                        None,
                    ));
                }
                match op {
                    ImportRowOp::Create => self.would_create += 1,
                    ImportRowOp::Update => self.would_update += 1,
                }
                if self.sample_changes.len() < SAMPLES {
                    let (changes, changes_hidden) = rows::sample_changes(res, ctx, &dry.changes, dry.changes_hidden);
                    self.sample_changes.push(ImportRowChange {
                        row: ready.row,
                        line: ready.line,
                        op,
                        // A blind update (no `before`) shows no key either.
                        id: id.filter(|_| dry.changes.iter().any(|change| change.get("before").is_some())),
                        changes,
                        changes_hidden,
                    });
                }
            }
            Err(error) => match rows::kernel_error(res, ready, &error, false) {
                Some(failed) => {
                    if let BackroomError::ForbiddenFields { fields, .. } = &error {
                        for name in fields.keys() {
                            if self.denied_fields.len() < DENIED_FIELDS {
                                self.denied_fields.insert(name.clone());
                            }
                        }
                    }
                    return Ok((Some(failed), None));
                }
                None => return Err(error),
            },
        }
        Ok((None, Some(body)))
    }

    fn failed(&mut self, failed: Failed) {
        self.invalid += 1;
        if failed.codec {
            self.codec_errors += 1;
        }
        if failed.error.code == ImportErrorCode::Denied {
            self.denied += 1;
        }
        if self.sample_errors.len() < SAMPLES {
            self.sample_errors.push(failed.error);
        }
    }
}

/// Tracks unique-rule values claimed by earlier creating rows in the same import file so
/// `@import_check` reports in-file duplicates instead of counting both as `would_create`.
struct UniqueTracker {
    rules: Vec<TrackedUnique>,
    actor_tenant: Option<Value>,
}

struct TrackedUnique {
    field: String,
    scope: Vec<String>,
    tenant_column: Option<String>,
    slug_from: bool,
    seen: HashSet<String>,
}

impl UniqueTracker {
    fn of(res: &dyn crate::resource::ErasedResource, ctx: &AdminContext) -> Self {
        let mut rules = Vec::new();
        let declared_tenant = res.declared_tenancy().column().map(str::to_owned);
        let actor_tenant = res
            .tenancy_cell()
            .and_then(std::sync::OnceLock::get)
            .and_then(|settled| ctx.actor.claim(settled.tenancy.claim_name()))
            .and_then(|claim| serde_json::to_value(claim).ok());
        for field in res.fields() {
            let slug_from = matches!(field.server, Some(crate::schema::ServerValue::SlugFrom { .. }));
            for rule in &field.rules {
                let (scope, across_tenants) = match &rule.rule {
                    crate::schema::Rule::Unique { across_tenants, .. } => (Vec::new(), *across_tenants),
                    crate::schema::Rule::UniqueWithin {
                        columns,
                        across_tenants,
                        ..
                    } => (columns.clone(), *across_tenants),
                    _ => continue,
                };
                let tenant_column = declared_tenant.as_ref().and_then(|col| {
                    (!across_tenants && col != &field.name && !scope.contains(col)).then(|| col.clone())
                });
                rules.push(TrackedUnique {
                    field: field.name.clone(),
                    scope,
                    tenant_column,
                    slug_from,
                    seen: HashSet::new(),
                });
            }
        }
        Self { rules, actor_tenant }
    }

    fn key_for(rule: &TrackedUnique, actor_tenant: Option<&Value>, body: &crate::resource::Row) -> Option<String> {
        let value = body.get(&rule.field)?;
        if value.is_null() || (rule.slug_from && value.as_str() == Some("")) {
            return None;
        }
        let mut parts = Vec::with_capacity(1 + rule.scope.len() + usize::from(rule.tenant_column.is_some()));
        parts.push(value.clone());
        for col in &rule.scope {
            let scoped = body.get(col)?;
            if scoped.is_null() {
                return None;
            }
            parts.push(scoped.clone());
        }
        if let Some(col) = &rule.tenant_column {
            let tenant = body.get(col).or(actor_tenant).cloned();
            parts.push(tenant.unwrap_or(Value::Null));
        }
        serde_json::to_string(&parts).ok()
    }

    /// Checks every tracked unique rule against earlier creates in this file; only records the
    /// row's values when every rule is free.
    fn check_and_record(&mut self, body: &crate::resource::Row) -> Option<String> {
        let mut keys = Vec::with_capacity(self.rules.len());
        for (idx, rule) in self.rules.iter().enumerate() {
            let Some(key) = Self::key_for(rule, self.actor_tenant.as_ref(), body) else {
                continue;
            };
            if rule.seen.contains(&key) {
                return Some(rule.field.clone());
            }
            keys.push((idx, key));
        }
        for (idx, key) in keys {
            self.rules[idx].seen.insert(key);
        }
        None
    }
}
