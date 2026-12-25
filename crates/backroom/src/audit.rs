//! The structured audit logger.
//!
//! [`record`] writes through the default connection, so inside a `laravel::db::transaction` it
//! joins that transaction: the audit row commits (or rolls back) together with the write it
//! describes. Denied attempts are recorded *outside* any rolling-back transaction.

use laravel::model::{create, model};
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::PanelRuntime;
use crate::context::{ActorKind, AdminContext, BackroomError, BackroomResult, Surface};
use crate::i18n::msg;
use crate::resource::ListPage;
use crate::schema::FieldDef;

/// The audit table.
pub const TABLE: &str = "backroom_audit_logs";

/// The mask written in place of `redact_in_audit` values.
pub const REDACTED: &str = "[REDACTED]";

/// An audit outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, laravel::Enum)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(
        description = "An audit outcome (`backroom::audit::Outcome`).",
        rename = "AuditOutcome"
    )
)]
#[non_exhaustive]
pub enum Outcome {
    /// The operation succeeded.
    #[cfg_attr(feature = "wire-contract", schemars(description = "It succeeded."))]
    Ok,
    /// The operation was refused.
    #[cfg_attr(feature = "wire-contract", schemars(description = "It was refused."))]
    Denied,
    /// The operation failed.
    #[cfg_attr(feature = "wire-contract", schemars(description = "It failed."))]
    Error,
    /// The operation awaits approval.
    #[cfg_attr(feature = "wire-contract", schemars(description = "It awaits approval."))]
    PendingApproval,
    /// A request for approval expired before anyone decided it.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "A request expired before anyone decided it.")
    )]
    Expired,
    /// The work was accepted and queued to run in the background (`action.queued`).
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "It was queued to run in the background.")
    )]
    Queued,
}

impl Outcome {
    /// The stored value.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Denied => "denied",
            Self::Error => "error",
            Self::PendingApproval => "pending_approval",
            Self::Expired => "expired",
            Self::Queued => "queued",
        }
    }
}

/// One audit event (built with [`AuditEntry::new`]).
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct AuditEntry {
    /// Event name, such as `resource.updated`.
    pub event: String,
    /// Outcome.
    pub outcome: Outcome,
    /// Resource slug.
    pub resource_slug: Option<String>,
    /// Record key.
    pub record_id: Option<String>,
    /// The record the event is about (a record's Activity), when there is exactly one.
    pub subject_id: Option<String>,
    /// Action name.
    pub action_name: Option<String>,
    /// Original requester (approval executions).
    pub requested_by_id: Option<String>,
    /// The original requester's kind.
    pub requested_by_kind: Option<ActorKind>,
    /// Approver (approval executions).
    pub approved_by_id: Option<String>,
    /// The person a delegated requester acts for, when the row is written in another
    /// actor's context (an approval decision, a run's end); else the context's own.
    pub on_behalf_of: Option<String>,
    /// The subject's title, when it is safe for every audit reader (see [`safe_title`]).
    pub subject_title: Option<String>,
    /// Safe, redacted state before.
    pub before: Option<Value>,
    /// Safe, redacted state after.
    pub after: Option<Value>,
    /// The requester's mode, for a row written in another actor's context (a run's
    /// end): `Some(None)` when it isn't known. `None` takes the context's own.
    pub(crate) access_mode: Option<Option<crate::AccessMode>>,
}

impl AuditEntry {
    /// A new entry for `event`.
    pub fn new(event: impl Into<String>, outcome: Outcome) -> Self {
        Self {
            event: event.into(),
            outcome,
            resource_slug: None,
            record_id: None,
            subject_id: None,
            action_name: None,
            requested_by_id: None,
            requested_by_kind: None,
            on_behalf_of: None,
            approved_by_id: None,
            subject_title: None,
            before: None,
            after: None,
            access_mode: None,
        }
    }

    /// Sets the resource slug.
    #[must_use]
    pub fn resource(mut self, slug: impl Into<String>) -> Self {
        self.resource_slug = Some(slug.into());
        self
    }

    /// Sets the record key.
    #[must_use]
    pub fn record(mut self, id: impl Into<String>) -> Self {
        self.record_id = Some(id.into());
        self
    }

    /// Sets the record the event is about.
    #[must_use]
    pub fn subject(mut self, id: impl Into<String>) -> Self {
        self.subject_id = Some(id.into());
        self
    }

    /// Sets the subject to the target when an action names exactly one (several have none).
    #[must_use]
    pub fn single_target(self, target_ids: &[String]) -> Self {
        match target_ids {
            [only] => self.subject(only.clone()),
            _ => self,
        }
    }

    /// Sets the action name.
    #[must_use]
    pub fn action(mut self, name: impl Into<String>) -> Self {
        self.action_name = Some(name.into());
        self
    }

    /// Sets the original requester and their kind.
    #[must_use]
    pub fn requested_by(mut self, requested_by: impl Into<String>, kind: ActorKind) -> Self {
        self.requested_by_id = Some(requested_by.into());
        self.requested_by_kind = Some(kind);
        self
    }

    /// The requester's mode (`None`: unknown), for a row written in another actor's
    /// context.
    #[must_use]
    pub(crate) fn requester_mode(mut self, mode: Option<crate::AccessMode>) -> Self {
        self.access_mode = Some(mode);
        self
    }

    /// Sets the person a delegated requester acts for.
    #[must_use]
    pub fn on_behalf_of(mut self, owner: Option<String>) -> Self {
        self.on_behalf_of = owner;
        self
    }

    /// Sets the approver (with [`requested_by`](Self::requested_by)).
    #[must_use]
    pub fn approved_by(mut self, approved_by: impl Into<String>) -> Self {
        self.approved_by_id = Some(approved_by.into());
        self
    }

    /// Sets the subject's title (pass only a title [`safe_title`] allowed).
    #[must_use]
    pub fn title(mut self, title: Option<String>) -> Self {
        self.subject_title = title.map(|title| truncate(&title, 255));
        self
    }

    /// Sets the before state.
    #[must_use]
    pub fn before(mut self, value: Value) -> Self {
        self.before = Some(value);
        self
    }

    /// Sets the after state.
    #[must_use]
    pub fn after(mut self, value: Value) -> Self {
        self.after = Some(value);
        self
    }
}

/// A stored audit row. Its states hold only declared, redacted fields.
#[model(table = "backroom_audit_logs")]
#[derive(PartialEq)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "A stored audit row (`backroom::audit::AuditLog`, without its panel).")
)]
#[non_exhaustive]
pub struct AuditLog {
    /// ID.
    pub id: String,
    /// The request's trace ID.
    pub trace_id: String,
    /// The surface the call arrived through.
    pub surface: Surface,
    /// The acting principal.
    pub actor_id: String,
    /// The actor's kind.
    pub actor_kind: ActorKind,
    /// The Bearer token used, if any.
    #[cfg_attr(feature = "wire-contract", schemars(description = "The Bearer token used."))]
    pub token_id: Option<String>,
    /// The original requester (approval executions).
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The original requester, for an approval's execution.")
    )]
    pub requested_by_id: Option<String>,
    /// The original requester's kind (rows from older releases have none).
    #[cfg_attr(feature = "wire-contract", schemars(description = "Its kind."))]
    pub requested_by_kind: Option<ActorKind>,
    /// The approver (approval executions).
    #[cfg_attr(feature = "wire-contract", schemars(description = "The approver."))]
    pub approved_by_id: Option<String>,
    /// The admin who acted as `actor_id`, while impersonating.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The admin who acted as `actor_id`, while impersonating.")
    )]
    pub impersonator_id: Option<String>,
    /// The person a delegated agent acted for.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The person a delegated agent acted for.")
    )]
    pub on_behalf_of: Option<String>,
    /// A token actor's effective access mode (`None` for sessions and older rows).
    #[cfg_attr(feature = "wire-contract", schemars(description = "A token actor's access mode."))]
    pub access_mode: Option<String>,
    /// Event name.
    #[cfg_attr(feature = "wire-contract", schemars(description = "The event's name."))]
    pub event: String,
    /// Resource.
    #[cfg_attr(feature = "wire-contract", schemars(description = "The resource."))]
    pub resource_slug: Option<String>,
    /// Record key.
    #[cfg_attr(feature = "wire-contract", schemars(description = "The record's key."))]
    pub record_id: Option<String>,
    /// The record the event is about, when there is exactly one (rows from older releases have none).
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The record the event is about, when there is exactly one.")
    )]
    pub subject_id: Option<String>,
    /// The subject's title when it was written, if safe for every audit reader (rows
    /// from older releases have none).
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "That record's title when it was written.")
    )]
    pub subject_title: Option<String>,
    /// Action.
    #[cfg_attr(feature = "wire-contract", schemars(description = "The action."))]
    pub action_name: Option<String>,
    /// Outcome.
    pub outcome: Outcome,
    /// Safe, redacted state before.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The redacted state before: the declared fields an event chose to keep.")
    )]
    pub before: Option<Value>,
    /// Safe, redacted state after.
    #[cfg_attr(feature = "wire-contract", schemars(description = "The redacted state after."))]
    pub after: Option<Value>,
    /// When it happened.
    #[cfg_attr(feature = "wire-contract", schemars(with = "crate::IsoTimestamp"))]
    pub created_at: Timestamp,
    /// The panel it happened in. Never serialized.
    #[serde(skip_serializing)]
    pub panel: String,
}

/// Writes `entry` for the context's actor. Joins the caller's open transaction, if any.
pub async fn record(ctx: &AdminContext, entry: AuditEntry) -> Result<(), BackroomError> {
    record_returning_id(ctx, entry).await.map(|_| ())
}

/// [`record`], answering the new row's ID.
pub(crate) async fn record_returning_id(ctx: &AdminContext, entry: AuditEntry) -> Result<String, BackroomError> {
    let id = laravel::str::uuid7().to_string();
    create!(AuditLog {
        id: id.clone(),
        trace_id: truncate(&ctx.trace_id, 64),
        surface: ctx.surface,
        actor_id: ctx.actor.id.clone(),
        actor_kind: ctx.actor.kind,
        token_id: ctx.actor.token_id.clone(),
        requested_by_id: entry.requested_by_id,
        requested_by_kind: entry.requested_by_kind,
        approved_by_id: entry.approved_by_id,
        // Every audit write goes through here, so no caller changes.
        impersonator_id: ctx.impersonator().map(|admin| admin.id.clone()),
        // The same single write point fills the owner and the mode.
        on_behalf_of: entry.on_behalf_of.or_else(|| ctx.actor.on_behalf_of.clone()),
        access_mode: match entry.access_mode {
            Some(mode) => mode.map(|mode| mode.as_str().to_owned()),
            None => ctx
                .actor
                .token_id
                .is_some()
                .then(|| ctx.actor.access_mode.as_str().to_owned()),
        },
        event: entry.event,
        resource_slug: entry.resource_slug,
        record_id: entry.record_id.map(|id| truncate(&id, 128)),
        subject_id: entry.subject_id.map(|id| truncate(&id, 128)),
        subject_title: entry.subject_title,
        action_name: entry.action_name,
        outcome: entry.outcome,
        before: entry.before,
        after: entry.after,
        created_at: crate::clock::timestamp(),
        panel: ctx.panel().to_owned(),
    })
    .await?;
    Ok(id)
}

/// The successful moves of record `record_id` of `slug` to trash (`resource.deleted`, `ok`): how
/// many panel `panel`'s log holds, and whether `audit_id` is one of them.
pub(crate) async fn trash_events(
    panel: &str,
    slug: &str,
    record_id: &str,
    audit_id: &str,
) -> Result<(u64, bool), BackroomError> {
    let events = || {
        AuditLog::query().filter(
            AuditLog::panel.eq(panel)
                & AuditLog::event.eq("resource.deleted")
                & AuditLog::outcome.eq(Outcome::Ok)
                & AuditLog::resource_slug.eq(slug)
                & AuditLog::record_id.eq(truncate(record_id, 128)),
        )
    };
    let count = events().count().await?;
    let found = events().filter(AuditLog::id.eq(audit_id)).first().await?.is_some();
    Ok((count, found))
}

/// Filters for [`list`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct AuditQuery {
    /// Only this resource.
    pub resource: Option<String>,
    /// Only events about this record of `resource`.
    pub subject: Option<String>,
    /// Only this actor.
    pub actor: Option<String>,
    /// Only this event.
    pub event: Option<String>,
    /// Only actors of this kind.
    pub actor_kind: Option<ActorKind>,
    /// Only these outcomes (any of them; empty means all).
    pub outcomes: Vec<Outcome>,
    /// Only these surfaces (any of them; empty means all).
    pub surfaces: Vec<Surface>,
    /// Only this trace.
    pub trace: Option<String>,
    /// Only this token.
    pub token: Option<String>,
    /// Rows done as someone else by this admin, and the admin's impersonation events.
    pub impersonator: Option<String>,
    /// Only rows done as someone else (`true`), or only the others (`false`).
    pub impersonated: Option<bool>,
    /// Only rows an agent did for this person.
    pub on_behalf_of: Option<String>,
    /// From this moment (inclusive).
    pub from: Option<Timestamp>,
    /// Until this moment (exclusive).
    pub to: Option<Timestamp>,
    /// 1-based page.
    pub page: Option<u64>,
    /// Rows per page (at most 100).
    pub per_page: Option<u64>,
}

/// Setters chained from `AuditQuery::default()`, which matches every row.
impl AuditQuery {
    /// Only this resource.
    #[must_use]
    pub fn resource(mut self, resource: impl Into<String>) -> Self {
        self.resource = Some(resource.into());
        self
    }

    /// Only events about this record of `resource`.
    #[must_use]
    pub fn subject(mut self, subject: impl Into<String>) -> Self {
        self.subject = Some(subject.into());
        self
    }

    /// Only this actor.
    #[must_use]
    pub fn actor(mut self, actor: impl Into<String>) -> Self {
        self.actor = Some(actor.into());
        self
    }

    /// Only this event.
    #[must_use]
    pub fn event(mut self, event: impl Into<String>) -> Self {
        self.event = Some(event.into());
        self
    }

    /// Only actors of this kind.
    #[must_use]
    pub fn actor_kind(mut self, actor_kind: ActorKind) -> Self {
        self.actor_kind = Some(actor_kind);
        self
    }

    /// Only these outcomes (any of them; none means all).
    #[must_use]
    pub fn outcomes(mut self, outcomes: impl IntoIterator<Item = Outcome>) -> Self {
        self.outcomes = outcomes.into_iter().collect();
        self
    }

    /// Only these surfaces (any of them; none means all).
    #[must_use]
    pub fn surfaces(mut self, surfaces: impl IntoIterator<Item = Surface>) -> Self {
        self.surfaces = surfaces.into_iter().collect();
        self
    }

    /// Only this trace.
    #[must_use]
    pub fn trace(mut self, trace: impl Into<String>) -> Self {
        self.trace = Some(trace.into());
        self
    }

    /// Only this token.
    #[must_use]
    pub fn token(mut self, token: impl Into<String>) -> Self {
        self.token = Some(token.into());
        self
    }

    /// Rows done as someone else by this admin, and the admin's impersonation events.
    #[must_use]
    pub fn impersonator(mut self, impersonator: impl Into<String>) -> Self {
        self.impersonator = Some(impersonator.into());
        self
    }

    /// Only rows done as someone else (`true`), or only the others (`false`).
    #[must_use]
    pub fn impersonated(mut self, impersonated: bool) -> Self {
        self.impersonated = Some(impersonated);
        self
    }

    /// Only rows an agent did for this person.
    #[must_use]
    pub fn on_behalf_of(mut self, on_behalf_of: impl Into<String>) -> Self {
        self.on_behalf_of = Some(on_behalf_of.into());
        self
    }

    /// From this moment (inclusive).
    #[must_use]
    pub fn from(mut self, from: Timestamp) -> Self {
        self.from = Some(from);
        self
    }

    /// Until this moment (exclusive).
    #[must_use]
    pub fn to(mut self, to: Timestamp) -> Self {
        self.to = Some(to);
        self
    }

    /// The 1-based page.
    #[must_use]
    pub fn page(mut self, page: u64) -> Self {
        self.page = Some(page);
        self
    }

    /// Rows per page (at most 100).
    #[must_use]
    pub fn per_page(mut self, per_page: u64) -> Self {
        self.per_page = Some(per_page);
        self
    }
}

/// The impersonation lifecycle events.
pub const IMPERSONATION_EVENTS: [&str; 3] = ["impersonation.started", "impersonation.stopped", "impersonation.ended"];

/// Human panel administrators may read the audit log (the audit page, record Activity, and the
/// dashboard's agent and refusal counts). Agents and services never may, whatever their roles:
/// audit rows hold titles and diffs that `.human_only()` on a field doesn't filter.
///
/// Under tenancy, only an exempt admin reads it (audit rows carry no tenant).
pub fn ensure_can_read(rt: &PanelRuntime, actor: &crate::context::Actor) -> BackroomResult<()> {
    if !(rt.is_admin(actor) && actor.is_human()) {
        return Err(BackroomError::Forbidden(msg!("refusal.audit_admins")));
    }
    match rt.settled_tenancy() {
        Some(settled) if !settled.tenancy.is_exempt(actor) => {
            Err(BackroomError::Forbidden(msg!("refusal.tenancy_exempt")))
        }
        _ => Ok(()),
    }
}

/// The audit log, newest first (see [`ensure_can_read`]).
pub async fn list(rt: &PanelRuntime, ctx: &AdminContext, query: AuditQuery) -> BackroomResult<ListPage<AuditLog>> {
    ensure_can_read(rt, &ctx.actor)?;
    if query.subject.is_some() && query.resource.is_none() {
        return Err(BackroomError::invalid_field("record", "Give `resource` with `record`."));
    }
    let mut builder = AuditLog::query().filter(AuditLog::panel.eq(rt.id()));
    if let Some(resource) = &query.resource {
        builder = builder.filter(AuditLog::resource_slug.eq(resource));
    }
    if let Some(subject) = &query.subject {
        builder = builder.filter(AuditLog::subject_id.eq(subject));
    }
    if let Some(actor) = &query.actor {
        builder = builder.filter(AuditLog::actor_id.eq(actor));
    }
    if let Some(event) = &query.event {
        builder = builder.filter(AuditLog::event.eq(event));
    }
    if let Some(kind) = query.actor_kind {
        builder = builder.filter(AuditLog::actor_kind.eq(kind));
    }
    if !query.outcomes.is_empty() {
        builder = builder.filter(AuditLog::outcome.is_in(query.outcomes.clone()));
    }
    if !query.surfaces.is_empty() {
        builder = builder.filter(AuditLog::surface.is_in(query.surfaces.clone()));
    }
    if let Some(trace) = &query.trace {
        builder = builder.filter(AuditLog::trace_id.eq(trace));
    }
    if let Some(token) = &query.token {
        builder = builder.filter(AuditLog::token_id.eq(token));
    }
    if let Some(owner) = &query.on_behalf_of {
        builder = builder.filter(AuditLog::on_behalf_of.eq(owner));
    }
    if let Some(admin) = &query.impersonator {
        builder = builder.filter(
            AuditLog::impersonator_id.eq(admin)
                | (AuditLog::actor_id.eq(admin) & AuditLog::event.is_in(IMPERSONATION_EVENTS.map(str::to_owned))),
        );
    }
    match query.impersonated {
        Some(true) => builder = builder.filter(AuditLog::impersonator_id.is_not_null()),
        Some(false) => builder = builder.filter(AuditLog::impersonator_id.is_null()),
        None => {}
    }
    if let Some(from) = query.from {
        builder = builder.filter(AuditLog::created_at.ge(from));
    }
    if let Some(to) = query.to {
        builder = builder.filter(AuditLog::created_at.lt(to));
    }
    let page = query.page.unwrap_or(1).max(1);
    let per_page = query.per_page.unwrap_or(50).clamp(1, 100);
    // Counted like a list, up to the default cap (`null` above), so a large log's
    // count costs at most the cap's scan.
    let cap = crate::resource::DEFAULT_TOTALS_CAP;
    let counted = builder.clone().limit(cap.saturating_add(1)).count().await?;
    let total = (counted <= cap).then_some(counted);
    let mut data = builder
        .order_by(AuditLog::created_at.desc())
        .order_by(AuditLog::id.desc())
        .for_page(page, per_page)
        .get()
        .await?;
    // Relation rows show the keys the reader may see now, or a placeholder; rows are
    // never dropped, so the page and `total` are every reader's.
    crate::relations::project::audit_rows(rt, ctx, &mut data).await;
    // File values in diffs are projections, never keys (rows written by older releases too).
    for row in &mut data {
        let Some(res) = row.resource_slug.as_deref().and_then(|slug| rt.resource(slug)) else {
            continue;
        };
        // A title written by an older release may be a now-file column's key.
        if title_may_be_a_key(res.fields(), res.title_field(), row) {
            // Check item: the neutral label names the subject (the record), never an approval's
            // or a run's own id in `record_id`.
            row.subject_title = Some(match &row.subject_id {
                Some(id) => format!("{} {id}", res.label()),
                None => res.label().to_owned(),
            });
        }
        for side in [&mut row.before, &mut row.after].into_iter().flatten() {
            crate::files::project_stored(res.fields(), side);
        }
    }
    Ok(ListPage::new(data, page, per_page, total))
}

/// Whether `row`'s stored title may be a file column's key,
/// for a resource with file fields. A title is kept only with positive provenance: a snapshot
/// shows the current title column holding that title, and no file field holds it. A title is
/// stored truncated to 255 characters, so values compare the same way. Anything else (no
/// snapshot, a sparse one, or a title column that changed since) gets the neutral label.
fn title_may_be_a_key(fields: &[FieldDef], title_field: Option<&str>, row: &AuditLog) -> bool {
    let Some(title) = row.subject_title.as_deref() else {
        return false;
    };
    let files: Vec<&str> = fields
        .iter()
        .filter(|field| matches!(field.kind, crate::schema::FieldType::File(_)))
        .map(|field| field.name.as_str())
        .collect();
    if files.is_empty() {
        return false;
    }
    let as_title = |value: &Value| match value {
        Value::Null => None,
        Value::String(text) => Some(truncate(text, 255)),
        other => Some(truncate(&other.to_string(), 255)),
    };
    let mut proven = false;
    for side in [&row.before, &row.after].into_iter().flatten() {
        for name in &files {
            if side.get(*name).and_then(as_title).as_deref() == Some(title) {
                return true;
            }
        }
        if let Some(name) = title_field
            && side.get(name).and_then(as_title).as_deref() == Some(title)
        {
            proven = true;
        }
    }
    !proven
}

/// The title of `row` for an audit row about one record of `res`, when it is safe for every audit
/// reader: the panel has admin roles, an actor holding any one of them alone may read the title
/// field, and the field isn't `redact()` (a title written once can't be re-redacted later).
pub fn safe_title(rt: &PanelRuntime, res: &dyn crate::resource::ErasedResource, row: &Value) -> Option<String> {
    let field = res.field(res.title_field()?)?;
    if field.redact_in_audit || field.is_write_only() || rt.admin_roles().is_empty() {
        return None;
    }
    let each_admin_reads = rt.admin_roles().iter().all(|role| {
        let admin = crate::context::Actor {
            id: String::new(),
            kind: ActorKind::Human,
            roles: vec![role.clone()],
            token_id: None,
            on_behalf_of: None,
            access_mode: crate::AccessMode::Full,
            claims: Default::default(),
        };
        crate::security::can_read_field(&admin, field)
    });
    if !each_admin_reads {
        return None;
    }
    match row.get(&field.name)? {
        Value::Null => None,
        Value::String(text) => Some(text.clone()),
        other => Some(other.to_string()),
    }
}

/// Writes a `denied` entry, logging (never propagating) a failure to record it.
pub async fn record_denied(ctx: &AdminContext, entry: AuditEntry) {
    if let Err(error) = record(ctx, entry).await {
        tracing::warn!(error = %error, "backroom: failed to record a denied audit entry");
    }
}

/// Keeps only declared fields of `row`, masking `redact_in_audit` values and dropping write-only
/// ones whatever the store returned.
pub fn redact(fields: &[FieldDef], row: &Value) -> Value {
    let Some(object) = row.as_object() else {
        return Value::Null;
    };
    let safe: Map<String, Value> = fields
        .iter()
        .filter(|field| !field.is_write_only())
        .filter_map(|field| {
            object.get(&field.name).map(|value| {
                let value = if field.redact_in_audit {
                    Value::String(REDACTED.to_owned())
                } else {
                    value.clone()
                };
                (field.name.clone(), value)
            })
        })
        .collect();
    Value::Object(safe)
}

fn truncate(value: &str, max: usize) -> String {
    value.chars().take(max).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::FieldType;

    #[test]
    fn redaction_masks_and_drops_undeclared_fields() {
        let fields = vec![
            FieldDef::new("title", FieldType::String),
            FieldDef::new("secret", FieldType::String).redact_in_audit(),
        ];
        let row = serde_json::json!({ "title": "Hi", "secret": "s3cr3t", "password": "hash" });
        assert_eq!(
            redact(&fields, &row),
            serde_json::json!({ "title": "Hi", "secret": REDACTED })
        );
    }
}
