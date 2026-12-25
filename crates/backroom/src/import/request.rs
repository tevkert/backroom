//! An import's request steps: who may import (the authorization branch), what a check request
//! must hold, and what a commit request checks before it is queued or waits for approval.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::config::{CHECK, ImportConfig, mode_ops};
use crate::PanelRuntime;
use crate::action::{ApprovalPolicy, ErasedAction};
use crate::context::{AdminContext, BackroomError, BackroomResult};
use crate::explain::{NoTrace, Trace};
use crate::i18n::msg;
use crate::resource::ErasedResource;
use crate::security::FilterExpr;
use crate::security::enforce;
use crate::wire::explain::{CheckKind, Verdict};
use crate::wire::imports::{ImportFormat, ImportMode, ImportPreview, ImportReport, ImportWrites};

/// The most entries and bytes of a check's `columns` map, and the longest header.
const COLUMNS_MAX: usize = 256;
const COLUMNS_BYTES: usize = 16 * 1024;
const HEADER_MAX: usize = 256;

/// The import's declaration on `res`, or `403` (an import action without one never boots).
pub(crate) fn config_of(res: &dyn ErasedResource) -> BackroomResult<&ImportConfig> {
    res.import_config().ok_or_else(BackroomError::forbidden)
}

/// The authorization branch of the two kernel import actions, ahead of the ordinary one: read-only
/// actors are refused, the import's roles and agent switch admit the actor (and an owner's live
/// actor under a ceiling), and the actor may create or update
/// as some declared mode needs. Row scopes are the kernel's, per row.
///
/// Each gate is recorded into `trace` where it is enforced.
pub(crate) async fn authorize_traced<T: Trace>(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    trace: &mut T,
) -> BackroomResult<Option<FilterExpr>> {
    if ctx.actor.is_read_only() {
        trace.decides(CheckKind::ActorMode, Verdict::Denied, || {
            "the actor is read-only".to_owned()
        });
        return Err(BackroomError::Forbidden(
            ctx.read_only_refusal(msg!("refusal.read_only_action")),
        ));
    }
    let config = match config_of(res) {
        Ok(config) => config,
        Err(error) => {
            trace.decides(CheckKind::Declaration, Verdict::Denied, || {
                "the resource declares no import".to_owned()
            });
            return Err(error);
        }
    };
    let admits = |ctx: &AdminContext| config.roles.is_empty() || ctx.actor.has_any_role(&config.roles);
    if !admits(ctx) {
        trace.decides(CheckKind::Roles, Verdict::Denied, || {
            format!("the import's roles [{}] don't admit the actor", config.roles.join(", "))
        });
        return Err(BackroomError::forbidden());
    }
    if !ctx.actor.is_human() && config.human_only {
        trace.decides(CheckKind::ActorKind, Verdict::Denied, || {
            "the import is for people (`human_only`)".to_owned()
        });
        return Err(BackroomError::forbidden());
    }
    if ctx.has_owner_ceiling() {
        let owner_name = || ctx.owner_label();
        let owner = match Box::pin(ctx.owner_context()).await {
            Ok(owner) => owner,
            Err(error) => {
                trace.decides(CheckKind::OwnerCeiling, Verdict::Error, || {
                    format!("{} can't be resolved: {error}", owner_name())
                });
                return Err(error);
            }
        };
        if let Some(owner) = owner {
            if owner.actor.is_read_only() {
                trace.decides(CheckKind::OwnerCeiling, Verdict::Denied, || {
                    format!("{} is read-only", owner_name())
                });
                return Err(BackroomError::Forbidden(msg!("refusal.read_only_action")));
            }
            if !admits(&owner) {
                trace.decides(CheckKind::OwnerCeiling, Verdict::Denied, || {
                    format!("{}'s roles don't admit the import", owner_name())
                });
                return Err(BackroomError::forbidden());
            }
        }
    }
    // Some declared mode the actor may write as: each mode's operations, until one passes.
    let mut refused = None;
    for mode in config.modes.list() {
        let mut probe = T::default();
        let allowed = mode_allowed_traced(res, ctx, mode, &mut probe).await;
        trace.absorb(&probe, false);
        match allowed {
            Ok(()) => return Ok(None),
            Err(error) => refused = Some(error),
        }
    }
    trace.decides(CheckKind::Policy, Verdict::Denied, || {
        "no declared import mode's operations are authorized for the actor".to_owned()
    });
    Err(refused.unwrap_or_else(BackroomError::forbidden))
}

/// Whether `ctx`'s actor may write as `mode` needs: every operation of the mode.
pub(crate) async fn mode_allowed(res: &dyn ErasedResource, ctx: &AdminContext, mode: ImportMode) -> BackroomResult<()> {
    mode_allowed_traced(res, ctx, mode, &mut NoTrace).await
}

/// [`mode_allowed`], recording each operation's authorization into `trace`.
async fn mode_allowed_traced<T: Trace>(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    mode: ImportMode,
    trace: &mut T,
) -> BackroomResult<()> {
    for op in mode_ops(mode) {
        enforce::authorize_traced(res, ctx, op.clone(), false, trace).await?;
    }
    Ok(())
}

/// A check's parameters, as its request sent them (and its run stored them).
#[derive(Clone, Debug)]
pub(crate) struct CheckParams {
    pub(crate) mode: ImportMode,
    pub(crate) format: Option<ImportFormat>,
    pub(crate) delimiter: u8,
    pub(crate) columns: BTreeMap<String, String>,
    /// The request named a delimiter.
    delimited: bool,
}

impl CheckParams {
    /// Reads `input` (the wire or the sealed form) under `config`.
    pub(crate) fn read(config: &ImportConfig, input: &Value) -> BackroomResult<Self> {
        let modes = config.modes.list();
        let mode = match input.get("mode").and_then(Value::as_str) {
            Some(name) => modes
                .iter()
                .copied()
                .find(|mode| mode.as_str() == name)
                .ok_or_else(|| BackroomError::invalid_field("mode", msg!("import.mode_not_offered")))?,
            None => match modes.as_slice() {
                [only] => *only,
                _ => return Err(BackroomError::invalid_field("mode", msg!("rule.required"))),
            },
        };
        let format = match input.get("format").and_then(Value::as_str) {
            Some(name) => Some(
                config
                    .formats
                    .list()
                    .into_iter()
                    .find(|format| format.as_str() == name)
                    .ok_or_else(|| BackroomError::invalid_field("format", msg!("import.format_not_offered")))?,
            ),
            None => None,
        };
        let (delimiter, columns) = Self::stored(input)?;
        let delimited = input.get("delimiter").is_some_and(|value| !value.is_null());
        if delimited && format == Some(ImportFormat::Jsonl) {
            return Err(jsonl_delimiter());
        }
        Ok(Self {
            mode,
            format,
            delimiter,
            columns,
            delimited,
        })
    }

    /// The delimiter and the column map of `input`, read without asking the declaration: a
    /// commit takes them from its check's stored input, and compares the declaration separately
    /// (`settings_changed`).
    pub(crate) fn stored(input: &Value) -> BackroomResult<(u8, BTreeMap<String, String>)> {
        let delimiter = match input.get("delimiter").and_then(Value::as_str) {
            None | Some(",") => b',',
            Some(";") => b';',
            Some("\t") => b'\t',
            Some(_) => return Err(BackroomError::invalid_field("delimiter", msg!("import.delimiter"))),
        };
        let columns = match input.get("columns") {
            None | Some(Value::Null) => BTreeMap::new(),
            Some(Value::Object(map)) => {
                let bytes = serde_json::to_string(map).map(|text| text.len()).unwrap_or(usize::MAX);
                if map.len() > COLUMNS_MAX || bytes > COLUMNS_BYTES {
                    return Err(BackroomError::invalid_field(
                        "columns",
                        msg!(
                            "import.columns_too_big",
                            entries = COLUMNS_MAX,
                            kib = COLUMNS_BYTES / 1024
                        ),
                    ));
                }
                let mut columns = BTreeMap::new();
                for (header, field) in map {
                    let Some(field) = field.as_str() else {
                        return Err(BackroomError::invalid_field("columns", msg!("import.map_header")));
                    };
                    if header.is_empty() || header.chars().count() > HEADER_MAX {
                        return Err(BackroomError::invalid_field(
                            "columns",
                            msg!("import.header_length", max = HEADER_MAX),
                        ));
                    }
                    columns.insert(header.clone(), field.to_owned());
                }
                columns
            }
            Some(_) => {
                return Err(BackroomError::invalid_field("columns", msg!("import.map_header")));
            }
        };
        Ok((delimiter, columns))
    }

    /// The format, from the request or the file's name.
    pub(crate) fn format_for(&self, config: &ImportConfig, file_name: &str) -> BackroomResult<ImportFormat> {
        if let Some(format) = self.format {
            return Ok(format);
        }
        let lower = file_name.to_ascii_lowercase();
        let named = if lower.ends_with(".csv") {
            Some(ImportFormat::Csv)
        } else if lower.ends_with(".jsonl") {
            Some(ImportFormat::Jsonl)
        } else {
            None
        };
        let format = named
            .filter(|format| config.formats.has(*format))
            .ok_or_else(|| BackroomError::invalid_field("format", msg!("import.name_format")))?;
        // A delimiter is CSV's, whether the request or the file's name says JSONL.
        if self.delimited && format == ImportFormat::Jsonl {
            return Err(jsonl_delimiter());
        }
        Ok(format)
    }
}

fn jsonl_delimiter() -> BackroomError {
    BackroomError::invalid_field("delimiter", msg!("import.jsonl_delimiter"))
}

/// The check request's own step: its parameters are declared, the actor may write as its mode
/// needs, the format is known, and the database can run an import.
pub(crate) async fn check_request(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    action: &dyn ErasedAction,
    input: &Value,
) -> BackroomResult<()> {
    let config = config_of(res)?;
    let params = CheckParams::read(config, input)?;
    mode_allowed(res, ctx, params.mode).await?;
    if params.format.is_none() {
        let described = crate::files::action_upload::describe(rt, ctx, res, action, input).await?;
        let name = described
            .pointer("/file/name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        params.format_for(config, name)?;
    }
    rollback_on_timeout_off().await
}

/// What a commit freezes from its check, so it never reads the check's run row again: the file
/// and the parameters, the check's counts, and how many rows it may write.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Ticket {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) mapping: Option<super::evidence::Evidence>,
    pub(crate) format: ImportFormat,
    pub(crate) mode: ImportMode,
    pub(crate) delimiter: String,
    pub(crate) columns: BTreeMap<String, String>,
    pub(crate) match_on: Option<String>,
    pub(crate) file: TicketFile,
    pub(crate) written: Vec<String>,
    pub(crate) rows: u64,
    pub(crate) invalid: u64,
    pub(crate) codec_errors: u64,
    pub(crate) write_bound: u64,
    pub(crate) would_write: u64,
    pub(crate) allowed_writes: u64,
    /// The columns each operation wrote at the check. A ticket frozen before it existed has none,
    /// and is compared by the column alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) writes: Option<ImportWrites>,
}

/// The check's file, as the ticket names it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TicketFile {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) size: u64,
    pub(crate) sha256: String,
}

impl Ticket {
    /// Accept exactly one envelope. A mapped ticket always needs the newer reader.
    pub(crate) fn of_input(input: &Value) -> BackroomResult<(String, Self)> {
        let check = input.get("check").and_then(Value::as_str).map(str::to_owned);
        let v2 = input.get("ticket_v2").is_some();
        let ticket = input
            .get(if v2 { "ticket_v2" } else { "ticket" })
            .cloned()
            .and_then(|ticket| serde_json::from_value::<Self>(ticket).ok());
        match (check, ticket) {
            (Some(check), Some(ticket)) if v2 == ticket.mapping.is_some() && !(v2 && input.get("ticket").is_some()) => {
                Ok((check, ticket))
            }
            _ => Err(BackroomError::invalid(msg!("import.stored_input"))),
        }
    }

    /// What an approver sees.
    pub(crate) fn preview(&self, check: &str) -> ImportPreview {
        ImportPreview {
            lookups: self.mapping.iter().flat_map(|m| m.lookups()).collect(),
            check: check.to_owned(),
            mode: self.mode,
            format: self.format,
            match_on: self.match_on.clone(),
            file: crate::wire::imports::ImportFile::new(
                self.file.name.clone(),
                self.file.size,
                self.file.sha256.clone(),
            ),
            columns: self.written.clone(),
            rows: self.rows,
            would_write: self.would_write,
            write_bound: self.write_bound,
            invalid: self.invalid,
        }
    }

    /// The delimiter byte.
    pub(crate) fn delimiter_byte(&self) -> u8 {
        self.delimiter.bytes().next().unwrap_or(b',')
    }
}

/// The ledger key every commit of check `check` claims.
pub(crate) fn commit_key(check: &str) -> String {
    format!("import:{check}")
}

/// A commit request's first steps, before the key ledger is read: the check is this actor's
/// `@import_check` run on this resource (one answer for missing, someone else's and another
/// resource's), and the key is the check's own (`import:<check>`).
///
/// # Errors
///
/// `422` naming `check` or `idempotency_key`; the database's error.
pub(crate) async fn commit_identity(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    input: &Value,
    caller_key: Option<&str>,
) -> BackroomResult<(crate::runs::Run, String)> {
    let check = input.get("check").and_then(Value::as_str).unwrap_or_default();
    let missing = || BackroomError::invalid_field("check", msg!("import.no_check"));
    let run = crate::runs::find_on_primary(rt.id(), check)
        .await?
        .ok_or_else(missing)?;
    let mine = run.resource_slug == res.slug()
        && run.action_name == CHECK
        && run.requested_by_kind == ctx.actor.kind
        && run.requested_by_id == ctx.actor.id
        && run.on_behalf_of == ctx.actor.on_behalf_of
        && ctx.tenant().same_requester(run.tenant.as_deref());
    if !mine {
        return Err(missing());
    }
    let key = commit_key(&run.id);
    if caller_key.is_some_and(|sent| sent != key) {
        return Err(BackroomError::invalid_field(
            "idempotency_key",
            msg!("import.commit_key"),
        ));
    }
    Ok((run, key))
}

/// Whether the import's declaration on `res` changed, since the check `ticket` freezes, in a way
/// that changes which rows the commit writes or how: a mode or format no longer offered, another
/// match column, a written column the allow-list dropped or the declaration no longer lets the
/// mode write, or a file over the current size or row limit. Everything else stays live on
/// purpose: how cells read by each field's current type, `before_save`, rules and validation.
pub(crate) fn settings_changed(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    config: &ImportConfig,
    ctx: &AdminContext,
    ticket: &Ticket,
) -> bool {
    !settings_changes(rt, res, config, ctx.actor.kind, ticket).is_empty()
}

pub(crate) fn settings_changes(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    config: &ImportConfig,
    kind: crate::context::ActorKind,
    ticket: &Ticket,
) -> Vec<&'static str> {
    use crate::schema::WriteOp;
    let mut changes = Vec::new();
    if !super::evidence::unchanged(rt, res, config, ticket.mapping.as_ref()) {
        changes.push("mapping");
    }
    if !config.modes.has(ticket.mode) {
        changes.push("modes");
    }
    if !config.formats.has(ticket.format) {
        changes.push("formats");
    }
    let key = res.id_field();
    let match_on = (ticket.mode != ImportMode::Create).then(|| config.match_field(key).to_owned());
    if ticket.match_on != match_on {
        changes.push("match_on");
    }
    // The check wrote a column that some operation of its mode may write. A create or an update
    // has one operation, so a column it may no longer write is a change; an upsert's column may
    // be one operation's only (`hide_on_update`), so it needs one of the two still.
    let allows = |name: &str, field: &crate::schema::FieldDef, op: WriteOp| {
        super::mapping::op_allows(field, op)
            // An update never writes its match column or the key: it only reads them.
            || (op == WriteOp::Update && (ticket.match_on.as_deref() == Some(name) || name == key))
    };
    let written_ok = ticket.written.iter().all(|name| {
        config.columns.as_ref().is_none_or(|allowed| allowed.contains(name))
            && res.field(name).is_some_and(|field| {
                super::mapping::importable(field)
                    && match ticket.mode {
                        ImportMode::Create => allows(name, field, WriteOp::Create),
                        ImportMode::Update => allows(name, field, WriteOp::Update),
                        ImportMode::Upsert => {
                            allows(name, field, WriteOp::Create) || allows(name, field, WriteOp::Update)
                        }
                    }
            })
    });
    // Each operation must write exactly the columns it wrote at the check: in upsert mode a
    // column one operation gained or lost changes what the check previewed, even when the other
    // operation still writes it.
    let ops_changed = ticket
        .writes
        .as_ref()
        .is_some_and(|frozen| *frozen != writes_of(res, ticket.mode, ticket.match_on.as_deref(), &ticket.written));
    if !written_ok {
        changes.push("columns");
    }
    if ops_changed {
        changes.push("writes");
    }
    if ticket.file.size > config.max_size {
        changes.push("max_size");
    }
    if ticket.rows > config.rows_for_kind(kind) {
        changes.push("max_rows");
    }
    changes
}

/// Whether an `@import` approval's frozen ticket (in its stored `input`) no longer fits `res`'s
/// import settings, read for its requester (`ctx`): deciding it would only end its run stale.
///
/// # Errors
///
/// `403` when `res` no longer imports; `422` when the stored input is unreadable.
pub(crate) fn stored_settings_changed(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    input: &Value,
) -> BackroomResult<bool> {
    let config = config_of(res)?;
    let (_, ticket) = Ticket::of_input(input)?;
    Ok(settings_changed(rt, res, config, ctx, &ticket))
}

/// Whether a commit of the stored `input` now needs an approval it wasn't granted: the current
/// `approval_above` covers the rows its file can write, and `granted` (the approver roles it was
/// approved under; `None` when it was queued without an approval, or they were lost) aren't the
/// roles it names now. A requirement that went away passes: the grant is stricter.
///
/// # Errors
///
/// The stored input is unreadable; `res` has no import.
pub(crate) fn policy_outgrown(
    res: &dyn ErasedResource,
    input: &Value,
    granted: Option<&[String]>,
) -> BackroomResult<bool> {
    #[cfg(feature = "testing")]
    if crate::testing::import_approval_forced_off() {
        return Ok(false);
    }
    let config = config_of(res)?;
    let (_, ticket) = Ticket::of_input(input)?;
    let Some((above, roles)) = &config.approval_above else {
        return Ok(false);
    };
    if ticket.write_bound <= *above {
        return Ok(false);
    }
    Ok(granted.is_none_or(|granted| role_set(granted) != role_set(roles)))
}

/// `roles` as a set: their order and repeats don't matter.
fn role_set(roles: &[String]) -> std::collections::BTreeSet<&str> {
    roles.iter().map(String::as_str).collect()
}

/// Of `written`, the columns a created row and an updated row write under `res`'s declaration in
/// `mode`, whoever the actor is. An update never writes the key or its match column: it only
/// reads them, so neither is listed for it.
pub(crate) fn writes_of(
    res: &dyn ErasedResource,
    mode: ImportMode,
    match_on: Option<&str>,
    written: &[String],
) -> ImportWrites {
    use crate::schema::WriteOp;
    let key = res.id_field();
    let on = |op: WriteOp| -> Vec<String> {
        written
            .iter()
            .filter(|name| op == WriteOp::Create || (match_on != Some(name.as_str()) && name.as_str() != key))
            .filter(|name| {
                res.field(name)
                    .is_some_and(|field| super::mapping::op_allows(field, op))
            })
            .cloned()
            .collect()
    };
    ImportWrites {
        create: if mode == ImportMode::Update {
            Vec::new()
        } else {
            on(WriteOp::Create)
        },
        update: if mode == ImportMode::Create {
            Vec::new()
        } else {
            on(WriteOp::Update)
        },
    }
}

/// A commit request's steps after replay: the check succeeded within its TTL and would write
/// something, the approval policy on the rows the file can still write, and the frozen ticket.
///
/// # Errors
///
/// `422` naming `check`; `422 import.rollback_on_timeout`; the database's error.
pub(crate) async fn commit_admission(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    check: &crate::runs::Run,
) -> BackroomResult<(Ticket, ApprovalPolicy)> {
    let config = config_of(res)?;
    // The commit writes where its check previewed, or not at all: a resource pointed at another
    // table since the check would give the commit's own contract the new one.
    let check_action = res.action(CHECK).ok_or_else(BackroomError::forbidden)?;
    let current = crate::contract::Contract::current(res, check_action.as_ref());
    let verdict = crate::contract::compare(check.contract_json.as_deref(), &current);
    if let Some(code) = verdict.code() {
        tracing::info!(check = %check.id, code, fields = ?verdict.fields(), "backroom: an import commit was refused: its check no longer matches the import");
        return Err(BackroomError::Conflict(crate::contract::refusal(code)));
    }
    if check.status != crate::runs::RunStatus::Succeeded {
        return Err(BackroomError::invalid_field("check", msg!("import.check_failed")));
    }
    if check_expired(config, check.finished_at, crate::clock::timestamp()) {
        return Err(BackroomError::invalid_field("check", msg!("import.check_expired")));
    }
    let report = check_report(check.result_json.as_deref())?;
    if report.would_write == 0 {
        return Err(BackroomError::invalid_field("check", msg!("import.nothing")));
    }
    let (ticket, policy) = checked_ticket(config, report, &check.input_json)?;
    super::evidence::check_size(&ticket, &check.id, &check.input_json)?;
    rollback_on_timeout_off().await?;
    if settings_changed(rt, res, config, ctx, &ticket) {
        return Err(BackroomError::invalid_field("check", msg!("import.settings_changed")));
    }
    Ok((ticket, policy))
}

pub(crate) fn check_expired(
    config: &ImportConfig,
    finished: Option<laravel::time::Timestamp>,
    now: laravel::time::Timestamp,
) -> bool {
    let ttl = laravel::time::SignedDuration::try_from(config.check_ttl).unwrap_or(laravel::time::SignedDuration::MAX);
    finished
        .and_then(|at| at.checked_add(ttl).ok())
        .is_none_or(|until| until <= now)
}

pub(crate) fn check_report(result: Option<&str>) -> BackroomResult<ImportReport> {
    let unreadable = || BackroomError::invalid_field("check", msg!("import.report_unreadable"));
    let report: ImportReport = result
        .and_then(|stored| serde_json::from_str::<Value>(stored).ok())
        .and_then(|stored| stored.get("data").cloned())
        .and_then(|data| serde_json::from_value(data).ok())
        .ok_or_else(unreadable)?;
    Ok(report)
}

/// Reconstruct admission facts without taking a claim, probing the connection or opening a file.
pub(crate) fn checked_ticket(
    config: &ImportConfig,
    report: ImportReport,
    stored_input: &str,
) -> BackroomResult<(Ticket, ApprovalPolicy)> {
    let unreadable = || BackroomError::invalid_field("check", msg!("import.report_unreadable"));
    let input: Value = serde_json::from_str(stored_input).map_err(|_| unreadable())?;
    let (delimiter, columns) = CheckParams::stored(&input).map_err(|_| unreadable())?;
    let file_id = input
        .pointer(&format!("/file/{}", crate::files::action_upload::SEALED_KEY))
        .and_then(Value::as_str)
        .ok_or_else(unreadable)?;
    #[cfg(feature = "testing")]
    let approval_off = crate::testing::import_approval_forced_off();
    #[cfg(not(feature = "testing"))]
    let approval_off = false;
    let policy = match &config.approval_above {
        Some((above, roles)) if report.write_bound > *above && !approval_off => ApprovalPolicy::Required {
            approver_roles: roles.clone(),
            ttl_seconds: config.check_ttl.as_secs(),
        },
        _ => ApprovalPolicy::None,
    };
    let allowed_writes = match (&policy, &config.approval_above) {
        (ApprovalPolicy::Required { .. }, _) => report.write_bound,
        (_, Some((above, _))) => *above,
        (_, None) => config.max_rows,
    };
    let ticket = Ticket {
        mapping: input
            .get("import_mapping")
            .cloned()
            .map(serde_json::from_value)
            .transpose()
            .map_err(|_| unreadable())?,
        format: report.format,
        mode: report.mode,
        delimiter: char::from(delimiter).to_string(),
        columns,
        match_on: report.match_on.clone(),
        file: TicketFile {
            id: file_id.to_owned(),
            name: report.file.name.clone(),
            size: report.file.size,
            sha256: report.file.sha256.clone(),
        },
        written: report.columns.clone(),
        rows: report.rows,
        invalid: report.invalid,
        codec_errors: report.codec_errors,
        write_bound: report.write_bound,
        would_write: report.would_write,
        allowed_writes,
        writes: report.writes.clone(),
    };
    Ok((ticket, policy))
}

/// The commit's stored input: the check as sent, and the ticket.
pub(crate) fn stored_input(check: &str, ticket: &Ticket) -> Value {
    if ticket.mapping.is_some() {
        json!({"check":check,"ticket_v2":ticket})
    } else {
        json!({ "check": check, "ticket": ticket })
    }
}

/// MySQL and MariaDB: imports need `innodb_rollback_on_timeout = OFF`, or a lock-wait timeout
/// would end a chunk's transaction behind its back.
///
/// # Errors
///
/// `422 import.rollback_on_timeout` when it is on; the database's error.
pub(crate) async fn rollback_on_timeout_off() -> BackroomResult<()> {
    if rollback_on_timeout().await? {
        return Err(BackroomError::invalid(msg!("import.rollback_on_timeout")));
    }
    Ok(())
}

/// Whether the default connection's server rolls a whole transaction back on a lock-wait
/// timeout (always `false` off MySQL and MariaDB).
async fn rollback_on_timeout() -> BackroomResult<bool> {
    #[cfg(feature = "testing")]
    if let Some(forced) = crate::testing::forced_rollback_on_timeout() {
        return Ok(forced);
    }
    let connection = laravel::db::default_connection()?;
    if !matches!(
        connection.driver(),
        laravel::db::Driver::MySql | laravel::db::Driver::MariaDb
    ) {
        return Ok(false);
    }
    let on = connection
        .query("SELECT @@innodb_rollback_on_timeout")
        .use_write_connection()
        .scalar::<i64>()
        .await?;
    Ok(on.unwrap_or(0) != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolver_ticket_version() {
        let action = crate::import::actions(&ImportConfig::new()).pop().unwrap();
        let mut ticket: Ticket = serde_json::from_value(json!({
            "format":"csv", "mode":"create", "delimiter":",", "columns":{},
            "file":{"id":"a","name":"orders.csv","size":12,"sha256":"f".repeat(64)},
            "written":["ref"], "rows":1,"invalid":0,"codec_errors":0,
            "write_bound":1,"would_write":1,"allowed_writes":1
        }))
        .unwrap();
        // Keep both old readers here. Workers validate the public shape first,
        // whereas approvals and claims go straight to the stored ticket.
        let old_validate = |input: &Value| {
            let mut sent = input.clone();
            sent.as_object_mut().unwrap().remove("ticket");
            action.validate_input(&sent)
        };
        let old_read = |input: &Value| {
            input
                .get("ticket")
                .cloned()
                .and_then(|v| serde_json::from_value::<Ticket>(v).ok())
                .ok_or_else(|| BackroomError::invalid(msg!("import.stored_input")))
        };
        let plain = stored_input("check", &ticket);
        old_validate(&plain).unwrap();
        assert_eq!(old_read(&plain).unwrap(), ticket);
        assert_eq!(Ticket::of_input(&plain).unwrap().1, ticket);
        ticket.mapping = Some(
            serde_json::from_value(json!({
                "declarations":[], "signature":"1".repeat(64), "used":[], "bindings":"2".repeat(64),"blocks":""
            }))
            .unwrap(),
        );
        for allowed in [1, 100] {
            ticket.allowed_writes = allowed;
            let v2 = stored_input("check", &ticket);
            assert_eq!(old_validate(&v2).unwrap_err().status(), 422);
            assert!(old_read(&v2).is_err());
            crate::files::action_upload::validate_sealed(action.as_ref(), &v2).unwrap();
            assert_eq!(Ticket::of_input(&v2).unwrap().1, ticket);
            for bad in [
                json!({"check":"check","ticket":ticket}),
                json!({"check":"check","ticket_v2":plain["ticket"]}),
                json!({"check":"check","ticket":plain["ticket"],"ticket_v2":ticket}),
                json!({"check":"check","ticket":plain["ticket"],"ticket_v2":null}),
            ] {
                assert!(Ticket::of_input(&bad).is_err());
            }
        }
        let mut oversized = stored_input("check", &ticket);
        oversized["extra"] = json!("a".repeat(super::super::RESULT_MAX));
        assert!(super::super::evidence::check_size(&ticket, "check", &oversized.to_string()).is_err());
        ticket
            .columns
            .insert("a".repeat(super::super::RESULT_MAX), "ref".into());
        assert!(super::super::evidence::check_size(&ticket, "check", "{}").is_err());
    }
}
