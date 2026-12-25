//! Notifications: saved notices for people, addressed to users or roles and matched at
//! read time.
//!
//! * [`Notice::send`] writes a notice from anywhere (a job, a command, a handler, an action),
//!   inside the caller's transaction when one is open. Its link is a kernel [`Link`] resolved
//!   without a request and checked again for every recipient when they read it.
//! * A finished run notifies its **human** requester from the terminal transition, with fixed
//!   wording and counts only, pointing at the run through `run_id` (`run_notice`).
//! * Agents and services may send under the panel's opt-in
//!   ([`BackroomPanel::agent_notifications`](crate::BackroomPanel::agent_notifications)): the MCP
//!   `notify` tool, `POST /notifications` and [`Acting::notify`](crate::Acting::notify). Their
//!   notices go to the opt-in's roles only, link only records and lists they can see, are
//!   rate-limited per clock hour through `backroom_quotas`, and are audited (`notification.sent`).
//! * Recipients are people only: agents and services have no inbox.
//! * Read state is the read-receipt table only; "read all" is one idempotent `INSERT … SELECT`
//!   ([`read_all_sql`]) and the unread count one bounded query ([`unread_count_sql`]).

use std::collections::{BTreeMap, BTreeSet};

use laravel::db::{self, AssertSqlSafe, Driver, col, values};
use laravel::time::Timestamp;
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::PanelRuntime;
use crate::audit::{self, AuditEntry, Outcome};
use crate::context::{Actor, ActorKind, AdminContext, BackroomError, BackroomResult};
use crate::i18n::{Text, msg};
use crate::link::{Allowed, Audience, Link, OpenKind, OpenTarget, ResolvedOpen, WireLink};
use crate::runs::{Run, RunStatus};
use crate::security::enforce::{self, transaction};
use crate::security::{FilterExpr, Op};
use crate::widget::Tone;

/// The notices table.
pub const TABLE: &str = "backroom_notifications";
/// Who each notice is addressed to (`user` or `role` rows).
pub const RECIPIENTS_TABLE: &str = "backroom_notification_recipients";
/// Read receipts.
pub const READS_TABLE: &str = "backroom_notification_reads";
/// How many days of notices the inbox shows, and `backroom:prune`'s default
/// `--notification-days`.
pub const RETENTION_DAYS: i64 = 30;
/// The unread count stops here: `100` means "99+".
pub const UNREAD_CAP: u64 = 100;
/// The default page of `GET /notifications`.
pub const PAGE_DEFAULT: u64 = 20;
/// The largest page of `GET /notifications`.
pub const PAGE_MAX: u64 = 50;

const TITLE_MAX: usize = 200;
const BODY_MAX: usize = 2_000;
const RECIPIENT_MAX: usize = 128;
const NO_INBOX: &str = "Only people receive notifications.";
const EVENT: &str = "notification.sent";
/// The quota name of agents' notices (`backroom_quotas.name`).
const QUOTA: &str = "notices";

// --- The agents' opt-in ---------------------------------------------------------------------

/// Which agents and services may send notices, to whom, and how often
/// ([`BackroomPanel::agent_notifications`](crate::BackroomPanel::agent_notifications)).
#[derive(Clone, Debug)]
pub struct AgentNotifications {
    from: Vec<String>,
    to: Vec<String>,
    per_hour: u32,
}

impl Default for AgentNotifications {
    fn default() -> Self {
        Self {
            from: Vec::new(),
            to: Vec::new(),
            per_hour: 20,
        }
    }
}

impl AgentNotifications {
    /// Agent and service tokens holding one of these roles may send (none by default).
    #[must_use]
    pub fn from<S: Into<String>>(mut self, roles: impl IntoIterator<Item = S>) -> Self {
        self.from = roles.into_iter().map(Into::into).collect();
        self
    }

    /// The roles their notices may go to (none by default).
    #[must_use]
    pub fn to<S: Into<String>>(mut self, roles: impl IntoIterator<Item = S>) -> Self {
        self.to = roles.into_iter().map(Into::into).collect();
        self
    }

    /// At most `n` notices per sender per clock hour (default 20); past it a send answers
    /// `429 rate_limited`.
    #[must_use]
    pub const fn per_hour(mut self, n: u32) -> Self {
        self.per_hour = n;
        self
    }

    /// The sender roles.
    pub fn senders(&self) -> &[String] {
        &self.from
    }

    /// The recipient roles.
    pub fn recipients(&self) -> &[String] {
        &self.to
    }

    /// The hourly limit per sender.
    pub const fn hourly(&self) -> u32 {
        self.per_hour
    }
}

/// Whether `actor` may send notices now: an agent or service, not read-only, holding a `from`
/// role of the panel's opt-in. The MCP `notify` tool is listed only then.
pub fn may_send(rt: &PanelRuntime, actor: &Actor) -> bool {
    sender_refusal(rt, actor).is_none()
}

// --- Notices --------------------------------------------------------------------------------

/// What a notice links to.
#[derive(Clone, Debug)]
enum NoticeLink {
    /// A kernel link (the app's own, or `Acting::notify`).
    Kernel(Link),
    /// A record named by slug (MCP and `POST /notifications`).
    Record { resource: String, id: String },
    /// A list named by slug, filtered by field comparisons (MCP and `POST /notifications`).
    List { resource: String, filters: Value },
}

/// A saved notice for people.
///
/// ```no_run
/// # async fn example() -> backroom::BackroomResult<()> {
/// use backroom::{Notice, Tone};
///
/// Notice::new("Import finished")
///     .body("1,204 rows imported, 3 skipped.")
///     .tone(Tone::Positive)
///     .to_roles(["ops"])
///     .send()
///     .await?;
/// # Ok(()) }
/// ```
///
/// A notice from the app is the app's words to the recipients it chose: don't put data in it
/// that a recipient may not see. Its record and list links are still checked for each recipient
/// when they read it; its `external` and `path` links reach every recipient.
#[derive(Clone, Debug)]
pub struct Notice {
    title: String,
    body: Option<String>,
    // A kernel notice's keyed wording, as clauses (app notices have none).
    title_i18n: Option<Vec<Text>>,
    tone: Tone,
    link: Option<NoticeLink>,
    to_roles: Vec<String>,
    to_users: Vec<String>,
    // The person a confirmation request waits for: listed, counted and read only in
    // their verified session (recipient kind `owner`).
    to_owners: Vec<String>,
    // The approval a kernel notice is about, and the key that writes it once.
    approval_id: Option<String>,
    dedupe_key: Option<String>,
    // The tenant it belongs to, canonical (`Some("")`: a value that names none).
    tenant: Option<String>,
    // The panel it is written to (`None`: the default panel, or the kernel's context).
    panel: Option<String>,
}

impl Notice {
    /// A notice titled `title` (1–200 characters), tone `info`, with no recipients yet.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            body: None,
            title_i18n: None,
            tone: Tone::Info,
            link: None,
            to_roles: Vec::new(),
            to_users: Vec::new(),
            to_owners: Vec::new(),
            approval_id: None,
            dedupe_key: None,
            tenant: None,
            panel: None,
        }
    }

    /// The panel the notice is written to (default: the default panel).
    #[must_use]
    pub fn panel(mut self, id: impl Into<String>) -> Self {
        self.panel = Some(id.into());
        self
    }

    /// The tenant the notice belongs to (an integer or UUID key, as the tenant column
    /// holds it), so a role-addressed notice reaches that tenant's holders of the role. Without
    /// one, a role-addressed app notice reaches exempt holders only, and a user-addressed one its
    /// users.
    #[must_use]
    pub fn tenant(mut self, key: impl Serialize) -> Self {
        let value = serde_json::to_value(key).unwrap_or(Value::Null);
        self.tenant = Some(
            crate::tenancy::canonical_json(&value)
                .filter(|canonical| !canonical.starts_with("s:"))
                .unwrap_or_default(),
        );
        self
    }

    /// Plain text under the title (at most 2,000 characters).
    #[must_use]
    pub fn body(mut self, body: impl Into<String>) -> Self {
        self.body = Some(body.into());
        self
    }

    /// The tone (default `info`).
    #[must_use]
    pub const fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }

    /// Where the notice leads: a record or a filtered list of the panel, a path of the host app,
    /// or an `https` URL.
    #[must_use]
    pub fn link(mut self, link: Link) -> Self {
        self.link = Some(NoticeLink::Kernel(link));
        self
    }

    /// Adds every person holding one of `roles` as a recipient.
    #[must_use]
    pub fn to_roles<S: Into<String>>(mut self, roles: impl IntoIterator<Item = S>) -> Self {
        self.to_roles.extend(roles.into_iter().map(Into::into));
        self
    }

    /// Adds the session user `user_id` (as the actor resolver sees them) as a recipient.
    #[must_use]
    pub fn to_user(mut self, user_id: impl Serialize) -> Self {
        let id = serde_json::to_value(user_id).unwrap_or(Value::Null);
        self.to_users.push(crate::human_actor_id(&id));
        self
    }

    /// Writes the notice now, inside the caller's transaction when one is open on the default
    /// connection, and returns its ID. Sent by the app: no sender, not audited.
    ///
    /// # Errors
    ///
    /// `422` for a title outside 1–200 characters, a body over 2,000, or no recipient; an
    /// internal error for a link that doesn't resolve (an unsafe URL, an unregistered model);
    /// or the database's error.
    pub async fn send(self) -> BackroomResult<String> {
        let rt = match &self.panel {
            Some(id) => crate::panels::runtime(id).await?,
            None => crate::acting::panel().await?,
        };
        let notice = self.checked()?;
        let link = match &notice.link {
            None => None,
            Some(NoticeLink::Kernel(link)) => {
                let mut open = link.resolve_stored(&rt, Allowed::Https)?;
                // The app's own links reach every recipient it chose.
                open.audience = Audience::Everyone;
                Some(open)
            }
            Some(_) => {
                return Err(BackroomError::Internal(
                    "a notice from the app links through `Link`".to_owned(),
                ));
            }
        };
        let id = laravel::str::uuid7().to_string();
        let trace = laravel::str::uuid7().to_string();
        transaction(Some(None), async || {
            store(&Stored {
                panel: rt.id(),
                id: &id,
                notice: &notice,
                link: link.as_ref(),
                sender: None,
                run_id: None,
                trace_id: &trace,
            })
            .await
        })
        .await?;
        Ok(id)
    }

    /// The notice with its recipients de-duplicated, or `422`.
    fn checked(mut self) -> BackroomResult<Self> {
        let title_len = self.title.chars().count();
        if self.title.trim().is_empty() || title_len > TITLE_MAX {
            return Err(BackroomError::invalid_field(
                "title",
                "Give a title of 1 to 200 characters.",
            ));
        }
        if self.body.as_ref().is_some_and(|body| body.chars().count() > BODY_MAX) {
            return Err(BackroomError::invalid_field(
                "body",
                "The body is at most 2,000 characters.",
            ));
        }
        if self.tenant.as_deref() == Some("") {
            return Err(BackroomError::invalid_field(
                "tenant",
                crate::i18n::msg!("rule.notice_tenant"),
            ));
        }
        dedupe(&mut self.to_roles);
        dedupe(&mut self.to_users);
        if self.to_roles.is_empty() && self.to_users.is_empty() {
            return Err(BackroomError::invalid_field(
                "to_roles",
                "Send it to at least one role or person.",
            ));
        }
        for (field, values) in [("to_roles", &self.to_roles), ("to_users", &self.to_users)] {
            if values
                .iter()
                .any(|value| value.trim().is_empty() || value.chars().count() > RECIPIENT_MAX)
            {
                return Err(BackroomError::invalid_field(
                    field,
                    "Each recipient is 1 to 128 characters.",
                ));
            }
            // Recipients compare exactly; MySQL before 8.0 ignores trailing spaces, so no
            // recipient starts or ends with whitespace.
            if values.iter().any(|value| value.trim() != value) {
                return Err(BackroomError::invalid_field(
                    field,
                    "A recipient can't start or end with spaces.",
                ));
            }
        }
        Ok(self)
    }

    fn link_kind(&self) -> Option<&'static str> {
        match &self.link {
            None => None,
            Some(NoticeLink::Record { .. }) => Some("record"),
            Some(NoticeLink::List { .. }) => Some("list"),
            Some(NoticeLink::Kernel(_)) => Some("link"),
        }
    }
}

fn dedupe(values: &mut Vec<String>) {
    let mut seen = BTreeSet::new();
    values.retain(|value| seen.insert(value.clone()));
}

const fn tone_name(tone: Tone) -> &'static str {
    match tone {
        Tone::Neutral => "neutral",
        Tone::Positive => "positive",
        Tone::Info => "info",
        Tone::Warning => "warning",
        Tone::Critical => "critical",
    }
}

fn parse_tone(name: &str) -> Option<Tone> {
    Some(match name {
        "neutral" => Tone::Neutral,
        "positive" => Tone::Positive,
        "info" => Tone::Info,
        "warning" => Tone::Warning,
        "critical" => Tone::Critical,
        _ => return None,
    })
}

/// One notice and its recipients as written.
struct Stored<'a> {
    /// The panel it is written to.
    panel: &'a str,
    id: &'a str,
    notice: &'a Notice,
    link: Option<&'a ResolvedOpen>,
    sender: Option<&'a Actor>,
    run_id: Option<&'a str>,
    trace_id: &'a str,
}

/// Writes a notice and its recipient rows (on the default connection, joining any open
/// transaction).
async fn store(stored: &Stored<'_>) -> BackroomResult<()> {
    store_claimed(stored).await.map(|_| ())
}

/// [`store`], claiming the notice's `dedupe_key` when it has one: `false`, and no rows
/// written, when a notice with that key is already there.
async fn store_claimed(stored: &Stored<'_>) -> BackroomResult<bool> {
    let now = crate::clock::timestamp();
    let notice = stored.notice;
    let link_json = match stored.link {
        Some(open) => Some(serde_json::to_string(open)?),
        None => None,
    };
    let row = values! {
            id: stored.id.to_owned(),
            title: notice.title.clone(),
            body: notice.body.clone(),
            title_i18n: notice.title_i18n.as_deref().map(clauses_json),
            body_i18n: None::<String>,
            tone: tone_name(notice.tone),
            link_json: link_json,
            sender_kind: stored.sender.map(|sender| sender.kind.as_str().to_owned()),
            sender_id: stored.sender.map(|sender| sender.id.clone()),
            run_id: stored.run_id.map(str::to_owned),
            // Bounded as the audit bounds it: an app's own trace may be longer than the column.
            trace_id: stored.trace_id.chars().take(64).collect::<String>(),
            created_at: now,
            approval_id: notice.approval_id.clone(),
            dedupe_key: notice.dedupe_key.clone(),
            tenant: notice.tenant.clone(),
            panel: stored.panel.to_owned(),
    };
    if notice.dedupe_key.is_some() {
        if !crate::storage::claim_row(TABLE, row).await? {
            return Ok(false);
        }
    } else {
        db::table(TABLE).insert(row).await?;
    }
    let recipients = notice
        .to_roles
        .iter()
        .map(|role| ("role", role))
        .chain(notice.to_users.iter().map(|user| ("user", user)))
        .chain(notice.to_owners.iter().map(|owner| ("owner", owner)));
    for (kind, value) in recipients {
        db::table(RECIPIENTS_TABLE)
            .insert(values! {
                notification_id: stored.id.to_owned(),
                kind: kind,
                value: value.clone(),
                created_at: now,
            })
            .await?;
    }
    Ok(true)
}

/// Why an approval wasn't run, by its decision reason: a target that changed keeps the sentence it
/// always had; every other reason says what changed, and a reason backroom doesn't know only that
/// it should be requested again.
fn approval_stale_clause(reason: Option<&str>, action: Value, resource: Value) -> Text {
    match reason {
        None | Some("target_modified") => {
            msg!("notice.kernel.approval_stale", action = action, resource = resource)
        }
        Some(crate::contract::CHANGED) => {
            msg!(
                "notice.kernel.approval_stale_action",
                action = action,
                resource = resource
            )
        }
        Some(crate::contract::MISSING) => {
            msg!(
                "notice.kernel.approval_stale_upgrade",
                action = action,
                resource = resource
            )
        }
        Some(crate::contract::LIMITS) => {
            msg!(
                "notice.kernel.approval_stale_limits",
                action = action,
                resource = resource
            )
        }
        Some("stale") => msg!(
            "notice.kernel.approval_stale_settings",
            action = action,
            resource = resource
        ),
        Some("approval_required") => {
            msg!(
                "notice.kernel.approval_stale_approval",
                action = action,
                resource = resource
            )
        }
        Some(_) => msg!(
            "notice.kernel.approval_stale_other",
            action = action,
            resource = resource
        ),
    }
}

// --- The run notice -------------------------------------------------------------------------

/// The requester's notice about run `run`'s end, written in the terminal transition's transaction:
/// human requesters only, fixed wording with counts only, no link (`run_id` points at
/// the run).
///
/// # Errors
///
/// The database's error.
pub(crate) async fn run_notice(rt: &PanelRuntime, run: &Run) -> BackroomResult<()> {
    if run.requested_by_kind != ActorKind::Human {
        return Ok(());
    }
    let label = action_label(rt.resource(&run.resource_slug).map(|res| &**res), &run.action_name);
    let (clauses, tone) = run_wording(&label, run);
    let title: String = clauses.iter().map(|clause| clause.english()).collect();
    let mut notice = Notice::new(title).tone(tone);
    notice.title_i18n = Some(clauses);
    notice.to_users.push(run.requested_by_id.clone());
    notice.tenant.clone_from(&run.tenant);
    store(&Stored {
        panel: rt.id(),
        id: &laravel::str::uuid7().to_string(),
        notice: &notice,
        link: None,
        sender: None,
        run_id: Some(&run.id),
        trace_id: &run.trace_id,
    })
    .await
}

/// "Rescrape finished: 38 done, 2 failed": the label, how it ended, and its counts, as keyed
/// clauses whose English concatenates to the title. The label is app text.
fn run_wording(label: &str, run: &Run) -> (Vec<Text>, Tone) {
    let label: String = label.chars().take(120).collect();
    let label = crate::i18n::app(&label);
    let done = run.progress_done;
    let clean = run.progress_failed == 0 && run.progress_skipped == 0;
    let (head, tone, counted) = match run.status {
        RunStatus::Succeeded => (
            msg!("notice.kernel.run_finished", label = label, count = done),
            if clean { Tone::Positive } else { Tone::Warning },
            true,
        ),
        RunStatus::Cancelled => (
            msg!("notice.kernel.run_cancelled", label = label, count = done),
            Tone::Neutral,
            true,
        ),
        RunStatus::Denied => (msg!("notice.kernel.run_denied", label = label), Tone::Critical, false),
        RunStatus::Stale => (run_stale_clause(run, label), Tone::Warning, false),
        RunStatus::Failed | RunStatus::Queued | RunStatus::Running => (
            msg!("notice.kernel.run_failed", label = label, count = done),
            Tone::Critical,
            true,
        ),
    };
    let mut clauses = vec![head];
    if counted && run.progress_failed > 0 {
        clauses.push(msg!("notice.kernel.run_failed_clause", count = run.progress_failed));
    }
    if counted && run.progress_skipped > 0 {
        clauses.push(msg!("notice.kernel.run_skipped_clause", count = run.progress_skipped));
    }
    (clauses, tone)
}

/// Why a run didn't run, by its error.
fn run_stale_clause(run: &Run, label: Value) -> Text {
    let error = run.error();
    stale_run_clause(
        error.as_ref().map(|error| (error.code.as_str(), error.key.as_deref())),
        label,
    )
}

/// The sentence for a stale run's `(code, message key)`: targets that changed keep the sentence
/// they always had, each other reason says what changed, and a code backroom doesn't know (one a
/// later version stored, say) only that it should be requested again.
fn stale_run_clause(error: Option<(&str, Option<&str>)>, label: Value) -> Text {
    match error {
        Some((crate::contract::CHANGED, _)) => msg!("notice.kernel.run_stale_action", label = label),
        Some((crate::contract::MISSING, _)) => msg!("notice.kernel.run_stale_upgrade", label = label),
        Some((crate::contract::LIMITS, _)) => msg!("notice.kernel.run_stale_limits", label = label),
        Some((_, Some("run.error.import_settings_changed"))) => msg!("notice.kernel.run_stale_settings", label = label),
        Some((_, Some("run.error.import_changed"))) => msg!("notice.kernel.run_stale_file", label = label),
        // Rows stored before messages had keys carry none.
        Some(("stale", None | Some("run.error.stale"))) => msg!("notice.kernel.run_stale", label = label),
        _ => msg!("notice.kernel.run_stale_other", label = label),
    }
}

/// A clause array as stored: `[{ key, params }, …]`.
fn clauses_json(clauses: &[Text]) -> String {
    Value::Array(clauses.iter().map(Text::key_json).collect()).to_string()
}

// --- Approval notices and the app's hook ---------------------------------------------

/// What happened to an approval, for [`crate::BackroomPanel::on_approval`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ApprovalEventKind {
    /// It was requested (pending).
    Requested,
    /// It was approved and ran.
    Executed,
    /// It was approved and handed to a background run.
    Approved,
    /// A person rejected it.
    Rejected,
    /// It was approved, but its requester may no longer run it (stored `rejected`).
    Denied,
    /// It wasn't run: its records changed since the request.
    Stale,
    /// It was approved, but it failed.
    Failed,
    /// Nobody decided it in time.
    Expired,
    /// Its requester, or the person a delegated requester acts for, took it back.
    Withdrawn,
}

/// One approval event, as the app's `on_approval` hook receives it after the change committed.
/// It carries no titles, input or reasons: look the approval up for more.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ApprovalEvent {
    /// What happened.
    pub kind: ApprovalEventKind,
    /// The approval.
    pub approval_id: String,
    /// The resource's slug.
    pub resource: String,
    /// The action's name.
    pub action: String,
    /// The action's label.
    pub action_label: String,
    /// The requester's kind.
    pub requester_kind: ActorKind,
    /// The requester's actor ID.
    pub requester_id: String,
    /// The roles that may decide it.
    pub approver_roles: Vec<String>,
    /// A request whose notice an earlier request of the same hour already wrote.
    pub coalesced: bool,
    /// The request's tenant (canonical `i:<n>` / `u:<uuid>`), so the app can route
    /// its own messages; `None` for a platform request.
    pub tenant: Option<String>,
}

/// How many characters of an action or resource label a kernel title quotes.
const LABEL_MAX: usize = 60;

/// `name`'s label on `res`; a confirmed CRUD delete's reserved name reads "Delete".
fn action_label(res: Option<&dyn crate::resource::ErasedResource>, name: &str) -> String {
    if name == crate::lifecycle::DELETE {
        return crate::lifecycle::delete_request(false).label().to_owned();
    }
    res.and_then(|res| res.action(name))
        .map_or_else(|| name.to_owned(), |action| action.label().to_owned())
}

/// The action's label and the resource's plural label of `approval`, each cut to [`LABEL_MAX`].
fn approval_labels(rt: &PanelRuntime, approval: &crate::Approval) -> (String, String) {
    let res = rt.resource(&approval.resource_slug);
    let action = action_label(res.map(|res| &**res), &approval.action_name);
    let resource = res.map_or_else(|| approval.resource_slug.clone(), |res| res.plural_label().to_owned());
    let cut = |label: String| label.chars().take(LABEL_MAX).collect::<String>();
    (cut(action), cut(resource))
}

/// `sha256` hex of `tuple`'s canonical JSON: 64 ASCII characters. Panel
/// `main` keeps that hash; every other panel hashes in its own domain, with its id.
fn dedupe_key(panel: &str, tuple: &Value) -> String {
    use sha2::{Digest, Sha256};
    let hashed = if panel == crate::panels::DEFAULT_ID {
        tuple.to_string()
    } else {
        // Not JSON, so never the text of a tuple `main` hashes (always a JSON array); a panel id
        // holds no newline.
        format!("backroom.notice_dedupe.v2\n{panel}\n{tuple}")
    };
    hex::encode(Sha256::digest(hashed.as_bytes()))
}

/// The notice of a tripped token, once per trip (`trip`, the trip's own id): to the guardrails'
/// `notify_roles` (in the caller's tenant) and to the person the token acts for, linking the
/// tokens page.
///
/// # Errors
///
/// The database's error.
pub(crate) async fn guardrail_tripped(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    token: &crate::security::tokens::TokenRecord,
    reason: &str,
    trip: &str,
) -> BackroomResult<()> {
    let clauses = vec![msg!(
        "notice.kernel.guardrail_tripped",
        token = crate::i18n::app(&token.name),
        reason = reason
    )];
    let mut notice = kernel_notice(clauses, Tone::Critical);
    notice.to_roles = rt
        .guardrails()
        .map(|g| g.notify_roles.clone())
        .unwrap_or_default()
        .into_iter()
        .filter(|role| role.chars().count() <= RECIPIENT_MAX)
        .collect();
    notice.to_users.extend(token.on_behalf_of.clone());
    dedupe(&mut notice.to_roles);
    if notice.to_roles.is_empty() && notice.to_users.is_empty() {
        return Ok(());
    }
    notice.dedupe_key = Some(dedupe_key(rt.id(), &json!(["guardrail.tripped", token.id, trip])));
    notice.tenant = rt.tenant_of(ctx).record_tenant();
    let link = ResolvedOpen::from_target(OpenTarget::panel_page("/tokens"), rt);
    transaction(Some(None), async || {
        store_claimed(&Stored {
            panel: rt.id(),
            id: &laravel::str::uuid7().to_string(),
            notice: &notice,
            link: Some(&link),
            sender: None,
            run_id: None,
            trace_id: &ctx.trace_id,
        })
        .await
    })
    .await
    .map(|_| ())
}

/// A kernel notice worded by `clauses`, its English title cut to `TITLE_MAX`.
fn kernel_notice(clauses: Vec<Text>, tone: Tone) -> Notice {
    let title: String = clauses
        .iter()
        .map(Text::english)
        .collect::<String>()
        .chars()
        .take(TITLE_MAX)
        .collect();
    let mut notice = Notice::new(title).tone(tone);
    notice.title_i18n = Some(clauses);
    notice
}

fn approval_event(
    rt: &PanelRuntime,
    approval: &crate::Approval,
    kind: ApprovalEventKind,
    coalesced: bool,
) -> ApprovalEvent {
    let (action_label, _) = approval_labels(rt, approval);
    ApprovalEvent {
        kind,
        approval_id: approval.id.clone(),
        resource: approval.resource_slug.clone(),
        action: approval.action_name.clone(),
        action_label,
        requester_kind: approval.requested_by_kind,
        requester_id: approval.requested_by_id.clone(),
        approver_roles: approval.approver_roles.0.clone(),
        coalesced,
        tenant: approval.tenant.clone(),
    }
}

/// The request notice, in the request's transaction: one role-addressed notice to the
/// approver roles, linking the Waiting view, coalesced per requester, action, roles and clock hour.
/// Then the hook's `Requested` event.
///
/// # Errors
///
/// The database's error.
pub(crate) async fn approval_requested(rt: &PanelRuntime, approval: &crate::Approval) -> BackroomResult<()> {
    // A confirmation request's one notice goes to its owner.
    if let Some(owner) = &approval.confirm_by_id {
        let (action, resource) = approval_labels(rt, approval);
        let clauses = vec![msg!(
            "notice.kernel.confirmation_requested",
            action = crate::i18n::app(&action),
            resource = crate::i18n::app(&resource)
        )];
        let mut notice = kernel_notice(clauses, Tone::Warning);
        notice.to_owners = vec![owner.clone()];
        notice.approval_id = Some(approval.id.clone());
        notice.dedupe_key = Some(dedupe_key(rt.id(), &json!(["confirmation.requested", approval.id])));
        notice.tenant.clone_from(&approval.tenant);
        let link = ResolvedOpen::from_target(OpenTarget::panel_page("/approvals"), rt);
        let trace = approval
            .trace_id
            .clone()
            .unwrap_or_else(|| laravel::str::uuid7().to_string());
        let coalesced = !store_claimed(&Stored {
            panel: rt.id(),
            id: &laravel::str::uuid7().to_string(),
            notice: &notice,
            link: Some(&link),
            sender: None,
            run_id: None,
            trace_id: &trace,
        })
        .await?;
        return emit(
            rt,
            approval_event(rt, approval, ApprovalEventKind::Requested, coalesced),
            approval.trace_id.clone(),
        )
        .await;
    }
    let mut roles = approval.approver_roles.0.clone();
    roles.sort();
    roles.dedup();
    let mut parts = json!([
        "approval.requested",
        approval.requested_by_kind.as_str(),
        approval.requested_by_id,
        approval.resource_slug,
        approval.action_name,
        roles,
        hour_of(crate::clock::timestamp()),
    ]);
    // A tenant's requests coalesce in that tenant; a platform request keeps the key
    // it had before tenancy.
    if let (Some(tenant), Some(parts)) = (&approval.tenant, parts.as_array_mut()) {
        parts.push(json!(tenant));
    }
    let key = dedupe_key(rt.id(), &parts);
    // A role the recipient column can't hold gets no row; it still decides.
    let recipients: Vec<String> = roles
        .iter()
        .filter(|role| {
            let fits = !role.trim().is_empty() && role.trim() == role.as_str() && role.chars().count() <= RECIPIENT_MAX;
            if !fits {
                tracing::warn!(
                    action = %approval.action_name,
                    resource = %approval.resource_slug,
                    "backroom: an approver role longer than 128 characters (or blank) gets no request notice"
                );
            }
            fits
        })
        .cloned()
        .collect();
    let mut coalesced = false;
    if !recipients.is_empty() {
        let (action, resource) = approval_labels(rt, approval);
        let clauses = vec![msg!(
            "notice.kernel.approval_requested",
            action = crate::i18n::app(&action),
            resource = crate::i18n::app(&resource)
        )];
        let mut notice = kernel_notice(clauses, Tone::Warning);
        notice.to_roles = recipients;
        notice.approval_id = Some(approval.id.clone());
        notice.dedupe_key = Some(key);
        notice.tenant.clone_from(&approval.tenant);
        let link = ResolvedOpen::from_target(OpenTarget::panel_page("/approvals"), rt);
        let trace = approval
            .trace_id
            .clone()
            .unwrap_or_else(|| laravel::str::uuid7().to_string());
        coalesced = !store_claimed(&Stored {
            panel: rt.id(),
            id: &laravel::str::uuid7().to_string(),
            notice: &notice,
            link: Some(&link),
            sender: None,
            run_id: None,
            trace_id: &trace,
        })
        .await?;
    }
    emit(
        rt,
        approval_event(rt, approval, ApprovalEventKind::Requested, coalesced),
        approval.trace_id.clone(),
    )
    .await
}

/// The decision notice, in the transaction of the terminal update that won: one notice
/// to a human requester, once per approval. Then the hook's event.
///
/// # Errors
///
/// The database's error.
pub(crate) async fn approval_decided(
    rt: &PanelRuntime,
    approval: &crate::Approval,
    kind: ApprovalEventKind,
) -> BackroomResult<()> {
    Box::pin(decided(rt, approval, kind, None)).await
}

/// [`approval_decided`] for an approval that ended stale for `reason` (its stored decision
/// reason), which the notice names.
///
/// # Errors
///
/// The database's error.
pub(crate) async fn approval_stale(rt: &PanelRuntime, approval: &crate::Approval, reason: &str) -> BackroomResult<()> {
    Box::pin(decided(rt, approval, ApprovalEventKind::Stale, Some(reason))).await
}

async fn decided(
    rt: &PanelRuntime,
    approval: &crate::Approval,
    kind: ApprovalEventKind,
    reason: Option<&str>,
) -> BackroomResult<()> {
    // Whoever took a request back knows, so that sends no notice.
    if approval.requested_by_kind == ActorKind::Human && kind != ApprovalEventKind::Withdrawn {
        let (action, resource) = approval_labels(rt, approval);
        let (action, resource) = (crate::i18n::app(&action), crate::i18n::app(&resource));
        let (clause, tone) = match kind {
            ApprovalEventKind::Executed => (
                msg!("notice.kernel.approval_executed", action = action, resource = resource),
                Tone::Positive,
            ),
            ApprovalEventKind::Approved => (
                msg!("notice.kernel.approval_approved", action = action, resource = resource),
                Tone::Positive,
            ),
            ApprovalEventKind::Rejected => (
                msg!("notice.kernel.approval_rejected", action = action, resource = resource),
                Tone::Warning,
            ),
            ApprovalEventKind::Denied => (
                msg!("notice.kernel.approval_denied", action = action, resource = resource),
                Tone::Critical,
            ),
            ApprovalEventKind::Stale => (approval_stale_clause(reason, action, resource), Tone::Warning),
            ApprovalEventKind::Failed => (
                msg!("notice.kernel.approval_failed", action = action, resource = resource),
                Tone::Critical,
            ),
            ApprovalEventKind::Expired => (
                msg!("notice.kernel.approval_expired", action = action, resource = resource),
                Tone::Neutral,
            ),
            ApprovalEventKind::Requested | ApprovalEventKind::Withdrawn => {
                return Err(BackroomError::Internal("only a decision has a notice".to_owned()));
            }
        };
        let mut notice = kernel_notice(vec![clause], tone);
        notice.to_users.push(approval.requested_by_id.clone());
        notice.approval_id = Some(approval.id.clone());
        notice.dedupe_key = Some(dedupe_key(rt.id(), &json!(["approval.decided", approval.id])));
        notice.tenant.clone_from(&approval.tenant);
        let trace = approval
            .trace_id
            .clone()
            .unwrap_or_else(|| laravel::str::uuid7().to_string());
        let written = store_claimed(&Stored {
            panel: rt.id(),
            id: &laravel::str::uuid7().to_string(),
            notice: &notice,
            link: None,
            sender: None,
            run_id: None,
            trace_id: &trace,
        })
        .await?;
        if !written {
            return Ok(());
        }
    }
    emit(rt, approval_event(rt, approval, kind, false), approval.trace_id.clone()).await
}

/// Hands `event` to the app's hook once the transaction commits: the callback only
/// spawns the hook, with the Laravel context, and returns `Ok`, so a failing or panicking hook
/// never fails the response or stops later callbacks. Best effort: lost if the process dies first.
async fn emit(rt: &PanelRuntime, event: ApprovalEvent, trace_id: Option<String>) -> BackroomResult<()> {
    let Some(hook) = rt.approval_hook() else {
        return Ok(());
    };
    db::after_commit(move || async move {
        laravel::task::spawn(async move {
            let (kind, approval) = (event.kind, event.approval_id.clone());
            let trace_id = trace_id.unwrap_or_default();
            // The hook is called inside the inner task, so a panic while it builds its future is
            // caught too.
            match laravel::task::spawn(async move { hook(event).await }).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    tracing::warn!(approval = %approval, kind = ?kind, trace_id = %trace_id, error = %error, "backroom: the on_approval hook failed");
                }
                Err(error) => {
                    tracing::warn!(approval = %approval, kind = ?kind, trace_id = %trace_id, error = %error, "backroom: the on_approval hook panicked");
                }
            }
        });
        Ok(())
    })
    .await
    .map_err(BackroomError::from_laravel)
}

// --- Sending as an actor -------------------------------------------------------------------

/// Why an actor's send was refused: the error and the audit row's reason code.
struct Refusal {
    error: BackroomError,
    code: &'static str,
}

impl Refusal {
    fn new(code: &'static str, error: BackroomError) -> Self {
        Self { error, code }
    }

    fn forbidden(code: &'static str, message: &str) -> Self {
        Self::new(code, BackroomError::Forbidden(message.into()))
    }
}

impl From<BackroomError> for Refusal {
    fn from(error: BackroomError) -> Self {
        let code = match error {
            BackroomError::RateLimited => "rate_limited",
            BackroomError::Validation { .. } => "invalid",
            _ => "error",
        };
        Self { error, code }
    }
}

/// [`sender_refusal`] of `ctx`'s actor, naming its token's trip when only that holds it read-only.
fn context_refusal(rt: &PanelRuntime, ctx: &AdminContext) -> Option<Refusal> {
    let refusal = sender_refusal(rt, &ctx.actor)?;
    Some(match refusal {
        Refusal {
            error: BackroomError::Forbidden(text),
            code: code @ "read_only",
        } => Refusal::new(code, BackroomError::Forbidden(ctx.read_only_refusal(text))),
        other => other,
    })
}

/// Why `actor` can't send at all, if it can't.
fn sender_refusal(rt: &PanelRuntime, actor: &Actor) -> Option<Refusal> {
    if actor.is_human() {
        return Some(Refusal::forbidden(
            "not_a_bot",
            "Only agent and service tokens send notices.",
        ));
    }
    let allowed = rt
        .agent_notifications()
        .is_some_and(|opt_in| actor.has_any_role(opt_in.senders()));
    if !allowed {
        return Some(Refusal::forbidden("not_allowed", "You can't send notices."));
    }
    if actor.is_read_only() {
        return Some(Refusal::forbidden("read_only", "Read-only actors can't send notices."));
    }
    // A bound bot without a tenant has nobody to send to.
    if matches!(rt.tenant_of_actor(actor), crate::tenancy::ActorTenant::Bound(None)) {
        return Some(Refusal::new(
            "no_tenant",
            BackroomError::Forbidden(crate::i18n::msg!("refusal.no_tenant")),
        ));
    }
    None
}

/// Sends `notice` as `ctx`'s actor (an agent or service under the opt-in): the sender, the
/// recipients and the link are checked, the hourly quota admits it, and the notice commits with
/// its `notification.sent` audit row. A refusal writes nothing but its `denied` audit row.
///
/// # Errors
///
/// `403` for a sender outside the opt-in (people, read-only actors), a role outside its `to`
/// list, or a link to a record or list the sender can't see; `422` for an invalid notice, a
/// person as a recipient, or an `external` / `path` link; `429 rate_limited` past `per_hour`; or
/// the database's error.
pub(crate) async fn send_as(rt: &PanelRuntime, ctx: &AdminContext, notice: Notice) -> BackroomResult<String> {
    let audit_roles = notice.to_roles.clone();
    let link_kind = notice.link_kind();
    let sent = send_checked(rt, ctx, notice).await;
    refused(ctx, sent, &audit_roles, link_kind).await
}

/// The send of a `POST /notifications` or MCP `notify` body.
///
/// # Errors
///
/// As [`send_as`], plus `422` for a body that isn't a notice.
pub(crate) async fn send_request(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    body: &Map<String, Value>,
) -> BackroomResult<String> {
    if let Some(refusal) = context_refusal(rt, ctx) {
        return refused(ctx, Err(refusal), &[], None).await;
    }
    match from_body(body) {
        Ok(notice) => send_as(rt, ctx, notice).await,
        Err(error) => refused(ctx, Err(Refusal::from(error)), &[], None).await,
    }
}

/// Audits a refusal (any `4xx`) as `denied`, in its own transaction after the send's rolled back.
async fn refused(
    ctx: &AdminContext,
    sent: Result<String, Refusal>,
    to_roles: &[String],
    link_kind: Option<&str>,
) -> BackroomResult<String> {
    match sent {
        Ok(id) => Ok(id),
        Err(Refusal { error, code }) => {
            if error.status().is_client_error() {
                let entry = AuditEntry::new(EVENT, Outcome::Denied).after(json!({
                    "code": code,
                    "to_roles": to_roles,
                    "link_kind": link_kind,
                }));
                audit::record_denied(ctx, entry).await;
            }
            Err(error)
        }
    }
}

async fn send_checked(rt: &PanelRuntime, ctx: &AdminContext, notice: Notice) -> Result<String, Refusal> {
    if let Some(refusal) = context_refusal(rt, ctx) {
        return Err(refusal);
    }
    let opt_in = rt
        .agent_notifications()
        .ok_or_else(|| Refusal::forbidden("not_allowed", "You can't send notices."))?;
    let mut notice = notice.checked()?;
    // A bot's notice belongs to its tenant (`sender_refusal` refuses one without).
    notice.tenant = rt.tenant_of(ctx).record_tenant();
    if !notice.to_users.is_empty() {
        return Err(Refusal::new(
            "user_recipient",
            BackroomError::invalid_field("to_users", "A bot's notice goes to roles, not to people."),
        ));
    }
    if let Some(role) = notice.to_roles.iter().find(|role| !opt_in.recipients().contains(role)) {
        return Err(Refusal::forbidden(
            "role_not_allowed",
            &format!("You can't send notices to `{role}`."),
        ));
    }
    let link = match &notice.link {
        Some(link) => Some(ResolvedOpen::from_target(bot_link(rt, ctx, link).await?, rt)),
        None => None,
    };
    let id = laravel::str::uuid7().to_string();
    let entry = AuditEntry::new(EVENT, Outcome::Ok).record(id.clone()).after(json!({
        "to_roles": notice.to_roles,
        "to_users": notice.to_users,
        "title": notice.title,
        "link_kind": link.as_ref().map(|open| match open.kind {
            OpenKind::Record => "record",
            OpenKind::List => "list",
            OpenKind::Path => "path",
            OpenKind::External => "external",
        }),
    }));
    let limit = i64::from(opt_in.hourly());
    transaction(Some(None), async || {
        admit(rt.id(), &ctx.actor, limit).await?;
        store(&Stored {
            panel: rt.id(),
            id: &id,
            notice: &notice,
            link: link.as_ref(),
            sender: Some(&ctx.actor),
            run_id: None,
            trace_id: &ctx.trace_id,
        })
        .await?;
        audit::record(ctx, entry).await
    })
    .await?;
    Ok(id)
}

/// The start of the clock hour around `now`, in unix seconds.
fn hour_of(now: Timestamp) -> i64 {
    let seconds = now.as_second();
    seconds - seconds.rem_euclid(3600)
}

/// Admission of one notice for `actor` in this hour, inside the send's transaction:
/// the window row is created if missing, then counted up only below `limit`.
async fn admit(panel: &str, actor: &Actor, limit: i64) -> BackroomResult<()> {
    let window = hour_of(crate::clock::timestamp());
    crate::storage::ensure_row(
        crate::runs::QUOTAS_TABLE,
        values! {
            panel: panel.to_owned(),
            actor_kind: actor.kind.as_str(),
            actor_id: actor.id.clone(),
            name: QUOTA,
            window_start: window,
            count: 0_i64,
        },
        &crate::runs::QUOTA_KEY,
        "count",
    )
    .await?;
    let admitted = db::table(crate::runs::QUOTAS_TABLE)
        .filter(
            col("panel").eq(panel.to_owned())
                & col("actor_kind").eq(actor.kind.as_str())
                & col("actor_id").eq(actor.id.clone())
                & col("name").eq(QUOTA)
                & col("window_start").eq(window)
                & col("count").lt(limit),
        )
        .update(values! { count: col("count") + 1 })
        .await?;
    if admitted == 0 {
        return Err(BackroomError::RateLimited);
    }
    Ok(())
}

/// A bot's link, checked as its sender: only records it finds (`visible_visit`) and lists it may
/// list whose filter it may use (`Op::List`, `check_filter`). Checked the same whether or not the
/// panel has a web path to open it under.
async fn bot_link(rt: &PanelRuntime, ctx: &AdminContext, link: &NoticeLink) -> Result<OpenTarget, Refusal> {
    let unseen = |what: &str| Refusal::forbidden("link_hidden", &format!("You can't link {what}."));
    let open = match link {
        NoticeLink::Kernel(link) => {
            if !link.is_panel_link() {
                return Err(Refusal::new(
                    "link_not_allowed",
                    BackroomError::invalid_field("link", "A bot's notice can link only a record or a list."),
                ));
            }
            link.resolve(rt, Allowed::Https)?
        }
        NoticeLink::Record { resource, id } => {
            if rt.resource(resource).is_none() {
                return Err(unseen("that record"));
            }
            OpenTarget::record(resource, id)
        }
        NoticeLink::List { resource, filters } => {
            let res = rt.resource(resource).ok_or_else(|| unseen("that list"))?;
            if enforce::authorize(res.as_ref(), ctx, Op::List).await.is_err() {
                return Err(unseen("that list"));
            }
            let filter = list_filter(filters)?;
            enforce::check_filter(res.as_ref(), &ctx.actor, &filter).map_err(|error| {
                let code = if error.is_forbidden() {
                    "link_hidden"
                } else {
                    "invalid_link"
                };
                Refusal::new(code, error)
            })?;
            OpenTarget::list(resource, filter).ok_or_else(|| {
                Refusal::new(
                    "invalid_link",
                    BackroomError::invalid_field("link.filters", "A list link takes field comparisons only."),
                )
            })?
        }
    };
    if !open.visible(rt, ctx, false).await {
        return Err(match open.kind {
            OpenKind::Record => unseen("a record you can't see"),
            _ => unseen("a list you can't see"),
        });
    }
    Ok(open)
}

/// A list link's `filters` (`{ field: { op: value } }`, at least one comparison, no named
/// filters) as one filter expression.
fn list_filter(filters: &Value) -> Result<FilterExpr, Refusal> {
    let invalid = || {
        Refusal::new(
            "invalid_link",
            BackroomError::invalid_field(
                "link.filters",
                "A list link takes field comparisons, such as `{\"status\": {\"eq\": \"pending\"}}`.",
            ),
        )
    };
    let (mut conditions, inputs) =
        crate::tools::parse_filters(Some(filters)).map_err(|error| Refusal::new("invalid_link", error))?;
    if !inputs.is_empty() || conditions.is_empty() || conditions.iter().any(|condition| condition.op.is_none()) {
        return Err(invalid());
    }
    // A stored notice is opened days later, when a relative period would match other rows than
    // the sender saw; it takes absolute comparisons only.
    if conditions
        .iter()
        .any(|condition| condition.op.as_deref() == Some("within"))
    {
        return Err(Refusal::new(
            "invalid_link",
            BackroomError::invalid_field("link.filters", crate::i18n::msg!("link.absolute_only")),
        ));
    }
    for condition in &mut conditions {
        if condition.op.as_deref() == Some("null") {
            match condition.value.as_str() {
                Some("true" | "1") => condition.value = Value::Bool(true),
                Some("false" | "0") => condition.value = Value::Bool(false),
                _ => {}
            }
        }
    }
    let mut parsed = conditions
        .iter()
        .map(|condition| enforce::condition_expr(condition, enforce::MAX_LIST_ITEMS))
        .collect::<BackroomResult<Vec<_>>>()
        .map_err(|error| Refusal::new("invalid_link", error))?;
    Ok(if parsed.len() == 1 {
        parsed.remove(0)
    } else {
        FilterExpr::And(parsed)
    })
}

/// A notice from a `POST /notifications` or MCP `notify` body:
/// `{ to_roles, title, body?, tone?, link?: { resource, id } | { resource, filters } }`.
///
/// # Errors
///
/// `422` naming the field.
pub(crate) fn from_body(body: &Map<String, Value>) -> BackroomResult<Notice> {
    if let Some(key) = body
        .keys()
        .find(|key| !["to_roles", "title", "body", "tone", "link"].contains(&key.as_str()))
    {
        return Err(BackroomError::invalid_field(key.clone(), "Unknown field."));
    }
    let roles = match body.get("to_roles") {
        Some(Value::Array(roles)) => roles
            .iter()
            .map(|role| role.as_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| BackroomError::invalid_field("to_roles", "Give role names as strings."))?,
        _ => return Err(BackroomError::invalid_field("to_roles", "Give an array of roles.")),
    };
    let title = match body.get("title") {
        Some(Value::String(title)) => title.clone(),
        _ => return Err(BackroomError::invalid_field("title", "Required.")),
    };
    let mut notice = Notice::new(title).to_roles(roles);
    match body.get("body") {
        None | Some(Value::Null) => {}
        Some(Value::String(text)) => notice = notice.body(text.clone()),
        Some(_) => return Err(BackroomError::invalid_field("body", "Must be a string.")),
    }
    match body.get("tone") {
        None | Some(Value::Null) => {}
        Some(Value::String(name)) => {
            let tone = parse_tone(name).ok_or_else(|| {
                BackroomError::invalid_field("tone", "Use neutral, positive, info, warning, or critical.")
            })?;
            notice = notice.tone(tone);
        }
        Some(_) => return Err(BackroomError::invalid_field("tone", "Must be a string.")),
    }
    match body.get("link") {
        None | Some(Value::Null) => {}
        Some(Value::Object(link)) => notice.link = Some(link_from(link)?),
        Some(_) => {
            return Err(BackroomError::invalid_field(
                "link",
                "Give `{ resource, id }` or `{ resource, filters }`.",
            ));
        }
    }
    Ok(notice)
}

fn link_from(link: &Map<String, Value>) -> BackroomResult<NoticeLink> {
    let shape = || BackroomError::invalid_field("link", "Give `{ resource, id }` or `{ resource, filters }`.");
    if link
        .keys()
        .any(|key| !["resource", "id", "filters"].contains(&key.as_str()))
    {
        return Err(shape());
    }
    let resource = link
        .get("resource")
        .and_then(Value::as_str)
        .ok_or_else(shape)?
        .to_owned();
    match (link.get("id"), link.get("filters")) {
        (Some(id), None) => {
            let id = match id {
                Value::String(id) => id.clone(),
                Value::Number(number) => number.to_string(),
                _ => return Err(shape()),
            };
            Ok(NoticeLink::Record { resource, id })
        }
        (None, Some(filters)) => Ok(NoticeLink::List {
            resource,
            filters: filters.clone(),
        }),
        _ => Err(shape()),
    }
}

// --- Reading --------------------------------------------------------------------------------

/// Who sent a notice (`null` on the wire for the app or the system).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "Who sent a notice (`backroom::notify::Sender`).")
)]
#[non_exhaustive]
pub struct Sender {
    /// The sender's kind.
    pub kind: ActorKind,
    /// The sender's actor ID.
    pub id: String,
}

/// The record a notice is about.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "The record a notice is about (`backroom::notify::NoticeTarget`).")
)]
#[non_exhaustive]
pub struct NoticeTarget {
    /// The resource's slug.
    pub resource: String,
    /// The record's key.
    pub id: String,
}

/// One notice as a recipient sees it.
#[derive(Clone, Debug, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "One notice as a recipient sees it (`backroom::notify::NoticeView`).")
)]
#[non_exhaustive]
pub struct NoticeView {
    /// ID.
    pub id: String,
    /// Title.
    pub title: String,
    /// Plain text.
    pub body: Option<String>,
    /// A kernel notice's title as keyed clauses whose English concatenates to `title`
    /// (`null` for app notices and older rows).
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "A kernel notice's title as keyed clauses (`null` for app notices and older rows).")
    )]
    pub title_i18n: Option<Vec<crate::i18n::MessageRef>>,
    /// The body's clauses, likewise.
    pub body_i18n: Option<Vec<crate::i18n::MessageRef>>,
    /// Tone.
    pub tone: Tone,
    /// Its link, when this recipient may follow it.
    pub link: Option<WireLink>,
    /// The record it is about, when it links one this recipient may see: kept on a panel without
    /// a web path too, where the notice has no `link`.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(
            description = "The record it is about, when it links one this recipient may see; given on a panel without a web path too, where `link` is `null`."
        )
    )]
    pub target: Option<NoticeTarget>,
    /// The run it is about (run notices), when this recipient may see the run.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The run it is about, when this recipient may see the run.")
    )]
    pub run_id: Option<String>,
    /// The approval a decision notice is about, when this recipient may see it now.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The approval a decision notice is about, when this recipient may see it.")
    )]
    pub approval_id: Option<String>,
    /// The bot that sent it (`None` for the app or the system).
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The bot that sent it (`null` for the app or the system).")
    )]
    pub sender: Option<Sender>,
    /// Whether this recipient read it.
    pub read: bool,
    /// When it was sent.
    #[cfg_attr(feature = "wire-contract", schemars(with = "crate::IsoTimestamp"))]
    pub created_at: Timestamp,
}

/// A page of notices, newest first.
#[derive(Clone, Debug, Serialize)]
#[non_exhaustive]
pub struct NoticePage {
    /// The notices.
    pub data: Vec<NoticeView>,
    /// Whether older notices follow (page back with `before` = the last ID).
    pub has_more: bool,
}

/// A notice marked read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "A notice marked read (`backroom::notify::Marked`).")
)]
#[non_exhaustive]
pub struct Marked {
    /// The notice.
    pub id: String,
    /// Always `true`.
    pub read: bool,
    /// Its run, for run notices the reader may see.
    pub run_id: Option<String>,
}

/// What "read all" did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "What \"read all\" did (`backroom::notify::ReadAll`).")
)]
#[non_exhaustive]
pub struct ReadAll {
    /// How many notices it marked.
    pub marked: u64,
    /// The runs of the notices it marked.
    pub run_ids: Vec<String>,
}

#[derive(Clone, Debug, laravel::db::FromRow)]
struct Addressed {
    notification_id: String,
    created_at: Timestamp,
}

#[derive(Clone, Debug, laravel::db::FromRow)]
struct NoticeRow {
    id: String,
    title: String,
    body: Option<String>,
    title_i18n: Option<String>,
    body_i18n: Option<String>,
    tone: String,
    link_json: Option<String>,
    sender_kind: Option<String>,
    sender_id: Option<String>,
    run_id: Option<String>,
    created_at: Timestamp,
    approval_id: Option<String>,
}

const NOTICE_COLUMNS: [&str; 12] = [
    "id",
    "title",
    "body",
    "title_i18n",
    "body_i18n",
    "tone",
    "link_json",
    "sender_kind",
    "sender_id",
    "run_id",
    "created_at",
    "approval_id",
];

fn person(ctx: &AdminContext) -> BackroomResult<&Actor> {
    if ctx.actor.is_human() {
        Ok(&ctx.actor)
    } else {
        Err(BackroomError::Forbidden(NO_INBOX.into()))
    }
}

/// The oldest notice the inbox shows.
fn retention() -> Timestamp {
    let now = crate::clock::timestamp();
    now.checked_sub(laravel::time::SignedDuration::from_hours(24 * RETENTION_DAYS))
        .unwrap_or(now)
}

/// Recipient rows addressed to `actor`: its user row, or one of its roles; and, in its
/// verified session (`owner`), its confirmation requests.
fn addressed(actor: &Actor, owner: bool) -> db::Condition {
    let mut condition = col("kind").eq("user") & col("value").eq(actor.id.clone());
    if !actor.roles.is_empty() {
        condition |= col("kind").eq("role") & col("value").is_in(actor.roles.clone());
    }
    if owner {
        condition |= col("kind").eq("owner") & col("value").eq(actor.id.clone());
    }
    condition
}

fn mine(ctx: &AdminContext, actor: &Actor) -> db::Condition {
    addressed(actor, ctx.in_verified_session()) & col("created_at").ge(retention()) & seen_here(ctx)
}

/// On a recipient row, whether its notice is the reader's panel's and, under tenancy, in
/// the reader's tenant or an app notice with no tenant addressed to the reader as a user.
fn seen_here(ctx: &AdminContext) -> db::Condition {
    let mut condition = col("backroom_notifications.id").eq(col("backroom_notification_recipients.notification_id"))
        & col("backroom_notifications.panel").eq(ctx.panel().to_owned());
    if let Some(sees) = ctx.tenant().sees_on("backroom_notifications.tenant") {
        let app_user = col("backroom_notifications.tenant").is_null()
            & col("backroom_notifications.sender_id").is_null()
            & col("backroom_notifications.run_id").is_null()
            & col("backroom_notifications.approval_id").is_null()
            & col("backroom_notification_recipients.kind").eq("user");
        condition &= sees | app_user;
    }
    db::exists(db::table(TABLE).filter(condition))
}

/// The raw-SQL form of `seen_here` for the read-all and unread-count statements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TenantClause {
    /// No condition: tenancy is off, or the reader sees every tenant.
    All,
    /// A bound reader without a tenant: tenantless app notices addressed to them only.
    Platform,
    /// A bound reader: their tenant's notices (one bind), and tenantless app notices addressed
    /// to them.
    Tenant,
}

impl TenantClause {
    /// The clause for `ctx`'s reader, with its bind.
    pub(crate) fn of(ctx: &AdminContext) -> (Self, Option<String>) {
        match ctx.tenant() {
            crate::tenancy::ActorTenant::Bound(Some(key)) => (Self::Tenant, Some(key.canonical())),
            crate::tenancy::ActorTenant::Bound(None) => (Self::Platform, None),
            _ => (Self::All, None),
        }
    }

    /// The notice's panel (one bind) and this clause (with its bind).
    fn sql(self, params: &mut Params) -> String {
        let app_user = "(n.tenant IS NULL AND n.sender_id IS NULL AND n.run_id IS NULL AND n.approval_id IS NULL \
             AND r.kind = 'user')";
        let panel = params.param();
        let seen = match self {
            Self::All => String::new(),
            Self::Platform => format!(" AND {app_user}"),
            Self::Tenant => format!(" AND (n.tenant = {} OR {app_user})", params.param()),
        };
        format!(" AND EXISTS (SELECT 1 FROM {TABLE} n WHERE n.id = r.notification_id AND n.panel = {panel}{seen})")
    }
}

/// The run IDs among `ids` that `actor` may see.
async fn visible_runs(rt: &PanelRuntime, actor: &Actor, ids: Vec<String>) -> BackroomResult<BTreeSet<String>> {
    if ids.is_empty() {
        return Ok(BTreeSet::new());
    }
    let found = Run::query()
        .filter(Run::id.is_in(ids) & Run::panel.eq(rt.id()))
        .get()
        .await?
        .into_iter()
        .map(Run::checked)
        .collect::<BackroomResult<Vec<_>>>()?;
    Ok(found
        .into_iter()
        .filter(|run| crate::runs::can_view(rt, actor, run))
        .map(|run| run.id)
        .collect())
}

/// The run IDs among `ids` whose run exists and `actor` may not see.
async fn hidden_runs(rt: &PanelRuntime, actor: &Actor, ids: &[String]) -> BackroomResult<BTreeSet<String>> {
    if ids.is_empty() {
        return Ok(BTreeSet::new());
    }
    let found = Run::query()
        .filter(Run::id.is_in(ids.to_vec()) & Run::panel.eq(rt.id()))
        .get()
        .await?
        .into_iter()
        .map(Run::checked)
        .collect::<BackroomResult<Vec<_>>>()?;
    Ok(found
        .into_iter()
        .filter(|run| !crate::runs::can_view(rt, actor, run))
        .map(|run| run.id)
        .collect())
}

/// The newest notices addressed to `ctx`'s person, `limit` (1–50) at a time, older than the
/// notice `before` when given: one row per notice, read state per row, links filtered for them.
///
/// # Errors
///
/// `403` for agents and services, `422` for a `limit` outside 1–50 or an unknown `before`, or
/// the database's error.
pub async fn list(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    before: Option<&str>,
    limit: u64,
) -> BackroomResult<NoticePage> {
    let ctx = &*ctx.with_panel_tenancy().await;
    let actor = person(ctx)?;
    if !(1..=PAGE_MAX).contains(&limit) {
        return Err(BackroomError::invalid_field("limit", "Use a number from 1 to 50."));
    }
    let mut condition = mine(ctx, actor);
    if let Some(before) = before {
        let at = db::table(RECIPIENTS_TABLE)
            .select(["notification_id", "created_at"])
            .filter(mine(ctx, actor) & col("notification_id").eq(before.to_owned()))
            .first::<Addressed>()
            .await?
            .ok_or_else(|| BackroomError::invalid_field("before", "Unknown notice."))?;
        condition &= col("created_at").lt(at.created_at)
            | (col("created_at").eq(at.created_at) & col("notification_id").lt(before.to_owned()));
    }
    let mut page = db::table(RECIPIENTS_TABLE)
        .select(["notification_id", "created_at"])
        .distinct()
        .filter(condition)
        .order_by(col("created_at").desc())
        .order_by(col("notification_id").desc())
        .limit(limit + 1)
        .get::<Addressed>()
        .await?;
    let has_more = page.len() as u64 > limit;
    page.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
    if page.is_empty() {
        return Ok(NoticePage {
            data: Vec::new(),
            has_more,
        });
    }
    let ids: Vec<String> = page.iter().map(|row| row.notification_id.clone()).collect();
    let rows: BTreeMap<String, NoticeRow> = db::table(TABLE)
        .select(NOTICE_COLUMNS)
        .filter(col("id").is_in(ids.clone()) & col("panel").eq(ctx.panel().to_owned()))
        .get::<NoticeRow>()
        .await?
        .into_iter()
        .map(|row| (row.id.clone(), row))
        .collect();
    let read: BTreeSet<String> = db::table(READS_TABLE)
        .filter(
            col("actor_kind").eq(actor.kind.as_str())
                & col("actor_id").eq(actor.id.clone())
                & col("notification_id").is_in(ids.clone()),
        )
        .pluck::<String>("notification_id")
        .await?
        .into_iter()
        .collect();
    let runs = visible_runs(rt, actor, rows.values().filter_map(|row| row.run_id.clone()).collect()).await?;
    let approvals = visible_approvals(rt, actor, rows.values().filter_map(decision_of).collect()).await?;
    let mut data = Vec::with_capacity(ids.len());
    for id in &ids {
        let Some(row) = rows.get(id) else { continue };
        data.push(view(rt, ctx, row, read.contains(id), &runs, &approvals).await);
    }
    Ok(NoticePage { data, has_more })
}

/// The approval a decision notice is about. A request notice, which also stores its approval,
/// always links the Waiting view; a decision notice never has a link.
fn decision_of(row: &NoticeRow) -> Option<String> {
    row.link_json.is_none().then(|| row.approval_id.clone()).flatten()
}

/// The approval IDs among `ids` that `actor` may see now.
async fn visible_approvals(rt: &PanelRuntime, actor: &Actor, ids: Vec<String>) -> BackroomResult<BTreeSet<String>> {
    if ids.is_empty() {
        return Ok(BTreeSet::new());
    }
    Ok(crate::Approval::query()
        .filter(crate::Approval::id.is_in(ids) & crate::Approval::panel.eq(rt.id()))
        .get()
        .await?
        .into_iter()
        .filter(|approval| crate::approvals::can_view(rt, actor, approval))
        .map(|approval| approval.id)
        .collect())
}

async fn view(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    row: &NoticeRow,
    read: bool,
    runs: &BTreeSet<String>,
    approvals: &BTreeSet<String>,
) -> NoticeView {
    let stored = row
        .link_json
        .as_deref()
        .and_then(|text| serde_json::from_str::<ResolvedOpen>(text).ok())
        .and_then(|open| open.target());
    // One check for both: the link where the panel serves it, and the record it names even where
    // the panel has no web path to link it under.
    // A record's link and target name it by its key as the record spells it, whatever the sender
    // wrote.
    let (shown, key) = match stored {
        Some(target) if target.kind == OpenKind::Record => match target.visible_key(rt, ctx).await {
            Some(key) => {
                let own = target.resource.as_deref().map(|slug| OpenTarget {
                    audience: target.audience,
                    ..OpenTarget::record(slug, &key)
                });
                (own, Some(key))
            }
            None => (None, None),
        },
        Some(target) if target.visible(rt, ctx, false).await => (Some(target), None),
        _ => (None, None),
    };
    let link = shown.as_ref().and_then(|target| target.wire(rt));
    let target = shown.and_then(|target| match (target.kind, target.resource, key) {
        (OpenKind::Record, Some(resource), Some(id)) => Some(NoticeTarget { resource, id }),
        _ => None,
    });
    let sender = match (&row.sender_kind, &row.sender_id) {
        (Some(kind), Some(id)) => ActorKind::parse(kind).map(|kind| Sender { kind, id: id.clone() }),
        _ => None,
    };
    NoticeView {
        id: row.id.clone(),
        title: row.title.clone(),
        body: row.body.clone(),
        title_i18n: row
            .title_i18n
            .as_deref()
            .and_then(|text| serde_json::from_str(text).ok()),
        body_i18n: row
            .body_i18n
            .as_deref()
            .and_then(|text| serde_json::from_str(text).ok()),
        tone: parse_tone(&row.tone).unwrap_or(Tone::Info),
        link,
        target,
        run_id: row.run_id.clone().filter(|run| runs.contains(run)),
        approval_id: decision_of(row).filter(|approval| approvals.contains(approval)),
        sender,
        read,
        created_at: row.created_at,
    }
}

/// Marks notice `id` read for `ctx`'s person (read-only people included); marking it again
/// changes nothing.
///
/// # Errors
///
/// `403` for agents and services, `404` for a notice not addressed to them, or the database's
/// error.
pub async fn mark_read(rt: &PanelRuntime, ctx: &AdminContext, id: &str) -> BackroomResult<Marked> {
    crate::impersonation::gate(ctx, crate::impersonation::Gate::Never)?;
    let actor = person(ctx)?;
    let addressed = db::table(RECIPIENTS_TABLE)
        .filter(mine(ctx, actor) & col("notification_id").eq(id.to_owned()))
        .exists()
        .await?;
    if !addressed {
        return Err(BackroomError::NotFound);
    }
    // The first read's receipt stays.
    crate::storage::ensure_row(
        READS_TABLE,
        values! {
            actor_kind: actor.kind.as_str(),
            actor_id: actor.id.clone(),
            notification_id: id.to_owned(),
            read_at: crate::clock::timestamp(),
        },
        &["actor_kind", "actor_id", "notification_id"],
        "read_at",
    )
    .await?;
    let row = db::table(TABLE)
        .select(NOTICE_COLUMNS)
        .filter(col("id").eq(id.to_owned()))
        .first::<NoticeRow>()
        .await?
        .ok_or(BackroomError::NotFound)?;
    let runs = visible_runs(rt, actor, row.run_id.clone().into_iter().collect()).await?;
    Ok(Marked {
        id: id.to_owned(),
        read: true,
        run_id: row.run_id.filter(|run| runs.contains(run)),
    })
}

/// Placeholders in the connection's own form: `?`, or `$1`, `$2`, … on PostgreSQL.
struct Params {
    driver: Driver,
    next: usize,
}

impl Params {
    const fn new(driver: Driver) -> Self {
        Self { driver, next: 0 }
    }

    fn param(&mut self) -> String {
        self.next += 1;
        match self.driver {
            Driver::Postgres => format!("${}", self.next),
            Driver::MySql | Driver::MariaDb | Driver::Sqlite => "?".to_owned(),
        }
    }

    /// `(r.kind = 'user' AND r.value = ?) OR (r.kind = 'role' AND r.value IN (?, …))`, for
    /// `roles` roles; with `owner`, also `OR (r.kind = 'owner' AND r.value = ?)`. Binds:
    /// the actor ID, each role, then (with `owner`) the actor ID again.
    fn addressed(&mut self, roles: usize, owner: bool) -> String {
        let mut clauses = vec![format!("(r.kind = 'user' AND r.value = {})", self.param())];
        if roles > 0 {
            let list = (0..roles).map(|_| self.param()).collect::<Vec<_>>().join(", ");
            clauses.push(format!("(r.kind = 'role' AND r.value IN ({list}))"));
        }
        if owner {
            clauses.push(format!("(r.kind = 'owner' AND r.value = {})", self.param()));
        }
        format!("({})", clauses.join(" OR "))
    }
}

/// "Read all" for an actor holding `roles` roles, in `driver`'s dialect: one
/// idempotent `INSERT … SELECT DISTINCT` of the notices addressed to the actor since the
/// retention cutoff, each receipt stamped with the call's own `batch`. A notice already read keeps
/// its receipt through a conflict clause on the receipt's key: never `INSERT IGNORE` /
/// `INSERT OR IGNORE`, which would also skip a row with a missing value. Binds, in order: actor
/// kind, actor ID, `read_at`, `batch`, actor ID, each role, (with `owner`) actor ID, the cutoff,
/// the panel, and the tenant for [`TenantClause::Tenant`].
pub fn read_all_sql(driver: Driver, roles: usize, owner: bool, tenant: TenantClause) -> String {
    let mut params = Params::new(driver);
    let (kind, id, at, batch) = (params.param(), params.param(), params.param(), params.param());
    let addressed = params.addressed(roles, owner);
    let cutoff = params.param();
    let seen = tenant.sql(&mut params);
    let conflict = match driver {
        // `WHERE true` keeps SQLite from reading `ON` as a join's.
        Driver::Sqlite => " WHERE true ON CONFLICT (actor_kind, actor_id, notification_id) DO NOTHING",
        Driver::MySql | Driver::MariaDb => " ON DUPLICATE KEY UPDATE read_at = read_at",
        Driver::Postgres => " ON CONFLICT (actor_kind, actor_id, notification_id) DO NOTHING",
    };
    format!(
        "INSERT INTO {READS_TABLE} (actor_kind, actor_id, notification_id, read_at, batch) \
         SELECT {kind}, {id}, d.notification_id, {at}, {batch} FROM \
         (SELECT DISTINCT r.notification_id FROM {RECIPIENTS_TABLE} r \
         WHERE {addressed} AND r.created_at >= {cutoff}{seen}) d{conflict}"
    )
}

/// The exact unread count for an actor holding `roles` roles, in `driver`'s dialect,
/// bounded at [`UNREAD_CAP`]. Binds, in order: actor ID, each role, (with `owner`) actor ID, the
/// cutoff, the panel, the tenant for [`TenantClause::Tenant`], actor kind,
/// actor ID.
pub fn unread_count_sql(driver: Driver, roles: usize, owner: bool, tenant: TenantClause) -> String {
    let mut params = Params::new(driver);
    let addressed = params.addressed(roles, owner);
    let cutoff = params.param();
    let seen = tenant.sql(&mut params);
    let (kind, id) = (params.param(), params.param());
    format!(
        "SELECT COUNT(*) FROM (SELECT DISTINCT r.notification_id FROM {RECIPIENTS_TABLE} r \
         WHERE {addressed} AND r.created_at >= {cutoff}{seen} AND NOT EXISTS \
         (SELECT 1 FROM {READS_TABLE} x WHERE x.actor_kind = {kind} AND x.actor_id = {id} \
         AND x.notification_id = r.notification_id) LIMIT {UNREAD_CAP}) c"
    )
}

/// Marks every notice addressed to `ctx`'s person read, exactly those the statement sees
/// committed: a notice committed later stays unread, whatever its `created_at`. The reply's run
/// IDs are those of the receipts this call wrote (its own `batch`), never another call's.
///
/// # Errors
///
/// `403` for agents and services, or the database's error.
pub async fn read_all(ctx: &AdminContext) -> BackroomResult<ReadAll> {
    let ctx = &*ctx.with_panel_tenancy().await;
    crate::impersonation::gate(ctx, crate::impersonation::Gate::Never)?;
    let actor = person(ctx)?.clone();
    let (clause, tenant) = TenantClause::of(ctx);
    let owner = ctx.in_verified_session();
    // This call's receipts, apart from any other call's (even one in the same second).
    let batch = uuid::Uuid::new_v4().simple().to_string();
    transaction(Some(None), async || {
        let connection = db::default_connection()?;
        let mut query = connection
            .query(AssertSqlSafe(read_all_sql(
                connection.driver(),
                actor.roles.len(),
                owner,
                clause,
            )))
            .bind(actor.kind.as_str())
            .bind(actor.id.clone())
            .bind(crate::clock::timestamp())
            .bind(batch.clone())
            .bind(actor.id.clone());
        for role in &actor.roles {
            query = query.bind(role.clone());
        }
        if owner {
            query = query.bind(actor.id.clone());
        }
        query = query.bind(retention()).bind(ctx.panel().to_owned());
        if let Some(tenant) = &tenant {
            query = query.bind(tenant.clone());
        }
        query.statement().await?;
        // This call's receipts, counted: MySQL's affected rows count a kept duplicate too.
        let marked = db::table(READS_TABLE)
            .filter(
                col("actor_kind").eq(actor.kind.as_str())
                    & col("actor_id").eq(actor.id.clone())
                    & col("batch").eq(batch.clone()),
            )
            .count()
            .await?;
        let run_ids = if marked == 0 {
            Vec::new()
        } else {
            let receipts = db::table(READS_TABLE).filter(
                col("backroom_notification_reads.notification_id").eq(col("backroom_notifications.id"))
                    & col("backroom_notification_reads.actor_kind").eq(actor.kind.as_str())
                    & col("backroom_notification_reads.actor_id").eq(actor.id.clone())
                    & col("backroom_notification_reads.batch").eq(batch.clone()),
            );
            let mut ids = db::table(TABLE)
                .filter(col("panel").eq(ctx.panel().to_owned()) & col("run_id").is_not_null() & db::exists(receipts))
                .pluck::<String>("run_id")
                .await?;
            ids.sort();
            ids.dedup();
            // No run the reader can't see now (an id whose run is gone names nothing).
            let rt = ctx.runtime().await?;
            let hidden = hidden_runs(&rt, &actor, &ids).await?;
            ids.into_iter().filter(|id| !hidden.contains(id)).collect()
        };
        Ok(ReadAll { marked, run_ids })
    })
    .await
}

/// The number of unread notices addressed to `ctx`'s actor, exact up to 99 (`100` means more);
/// `None` for agents and services, who have no inbox.
///
/// # Errors
///
/// The database's error.
pub async fn unread_count(ctx: &AdminContext) -> BackroomResult<Option<u64>> {
    let ctx = &*ctx.with_panel_tenancy().await;
    let Ok(actor) = person(ctx) else {
        return Ok(None);
    };
    let (clause, tenant) = TenantClause::of(ctx);
    let owner = ctx.in_verified_session();
    let connection = db::default_connection()?;
    let mut query = connection
        .query(AssertSqlSafe(unread_count_sql(
            connection.driver(),
            actor.roles.len(),
            owner,
            clause,
        )))
        .bind(actor.id.clone());
    for role in &actor.roles {
        query = query.bind(role.clone());
    }
    if owner {
        query = query.bind(actor.id.clone());
    }
    query = query.bind(retention()).bind(ctx.panel().to_owned());
    if let Some(tenant) = &tenant {
        query = query.bind(tenant.clone());
    }
    let count = query
        .bind(actor.kind.as_str())
        .bind(actor.id.clone())
        .scalar::<i64>()
        .await?
        .unwrap_or(0);
    Ok(Some(u64::try_from(count).unwrap_or(0)))
}

/// The viewer's own unread notice about run `run_id` (`RunView.notification_id`): people only.
///
/// # Errors
///
/// The database's error.
pub(crate) async fn unread_run_notice(ctx: &AdminContext, run_id: &str) -> BackroomResult<Option<String>> {
    let Ok(actor) = person(ctx) else {
        return Ok(None);
    };
    let notices = db::table(TABLE)
        .filter(col("panel").eq(ctx.panel().to_owned()) & col("run_id").eq(run_id.to_owned()))
        .pluck::<String>("id")
        .await?;
    for id in notices {
        let addressed = db::table(RECIPIENTS_TABLE)
            .filter(mine(ctx, actor) & col("notification_id").eq(id.clone()))
            .exists()
            .await?;
        if !addressed {
            continue;
        }
        let read = db::table(READS_TABLE)
            .filter(
                col("actor_kind").eq(actor.kind.as_str())
                    & col("actor_id").eq(actor.id.clone())
                    & col("notification_id").eq(id.clone()),
            )
            .exists()
            .await?;
        if !read {
            return Ok(Some(id));
        }
    }
    Ok(None)
}

/// How many queued or running runs `actor` requested (`/inbox`'s `runs_active`).
///
/// # Errors
///
/// The database's error.
pub(crate) async fn runs_active(ctx: &AdminContext) -> BackroomResult<u64> {
    let actor = &ctx.actor;
    let mut condition = col("panel").eq(ctx.panel().to_owned())
        & col("requested_by_kind").eq(actor.kind.as_str())
        & col("requested_by_id").eq(actor.id.clone())
        & col("status").is_in(["queued", "running"]);
    // The runs of the tenant the reader is in now.
    if let Some(sees) = ctx.tenant().sees_condition() {
        condition &= sees;
    }
    Ok(db::table(crate::runs::TABLE).filter(condition).count().await?)
}

/// What a prune deleted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Pruned {
    /// Notices.
    pub(crate) notices: u64,
    /// `notices` quota windows.
    pub(crate) windows: u64,
}

/// Deletes notices created before `cutoff` with their recipient rows and read receipts, and
/// `notices` quota windows older than an hour. Never `runs` quota rows.
///
/// # Errors
///
/// The database's error.
pub(crate) async fn prune(cutoff: Timestamp) -> BackroomResult<Pruned> {
    let notices = db::table(TABLE).filter(col("created_at").lt(cutoff)).delete().await?;
    db::table(RECIPIENTS_TABLE)
        .filter(col("created_at").lt(cutoff))
        .delete()
        .await?;
    let live = db::table(TABLE)
        .filter(col("backroom_notifications.id").eq(col("backroom_notification_reads.notification_id")));
    db::table(READS_TABLE).filter(!db::exists(live)).delete().await?;
    let windows = db::table(crate::runs::QUOTAS_TABLE)
        .filter(col("name").eq(QUOTA) & col("window_start").lt(crate::clock::timestamp().as_second() - 3600))
        .delete()
        .await?;
    Ok(Pruned { notices, windows })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stale_run_says_why_and_an_unknown_reason_asks_again() {
        let say = |error: Option<(&str, Option<&str>)>| {
            stale_run_clause(error, crate::i18n::app("Pack")).english().to_owned()
        };
        let changed = "Pack didn't run: its records changed";
        assert_eq!(say(Some(("stale", Some("run.error.stale")))), changed);
        assert_eq!(say(Some(("stale", None))), changed);
        assert_eq!(
            say(Some(("contract_changed", Some("run.error.contract_changed")))),
            "Pack didn't run: the action changed since it was requested"
        );
        assert_eq!(
            say(Some(("stale", Some("run.error.import_changed")))),
            "Pack didn't run: its file changed"
        );
        let again = "Pack didn't run: request it again";
        assert_eq!(say(Some(("quota_spent", None))), again);
        assert_eq!(say(Some(("quota_spent", Some("app.quota")))), again);
        assert_eq!(say(None), again);
    }

    #[test]
    fn read_all_runs_in_each_dialect() {
        assert_eq!(
            read_all_sql(Driver::Sqlite, 2, false, TenantClause::All),
            "INSERT INTO backroom_notification_reads (actor_kind, actor_id, notification_id, read_at, batch) \
             SELECT ?, ?, d.notification_id, ?, ? FROM (SELECT DISTINCT r.notification_id FROM \
             backroom_notification_recipients r WHERE ((r.kind = 'user' AND r.value = ?) OR \
             (r.kind = 'role' AND r.value IN (?, ?))) AND r.created_at >= ? AND EXISTS (SELECT 1 FROM \
             backroom_notifications n WHERE n.id = r.notification_id AND n.panel = ?)) d WHERE true \
             ON CONFLICT (actor_kind, actor_id, notification_id) DO NOTHING"
        );
        for driver in [Driver::MySql, Driver::MariaDb] {
            assert_eq!(
                read_all_sql(driver, 1, false, TenantClause::All),
                "INSERT INTO backroom_notification_reads (actor_kind, actor_id, notification_id, read_at, batch) \
                 SELECT ?, ?, d.notification_id, ?, ? FROM (SELECT DISTINCT r.notification_id FROM \
                 backroom_notification_recipients r WHERE ((r.kind = 'user' AND r.value = ?) OR \
                 (r.kind = 'role' AND r.value IN (?))) AND r.created_at >= ? AND EXISTS (SELECT 1 FROM \
                 backroom_notifications n WHERE n.id = r.notification_id AND n.panel = ?)) d \
                 ON DUPLICATE KEY UPDATE read_at = read_at"
            );
        }
        assert_eq!(
            read_all_sql(Driver::Postgres, 2, false, TenantClause::All),
            "INSERT INTO backroom_notification_reads (actor_kind, actor_id, notification_id, read_at, batch) \
             SELECT $1, $2, d.notification_id, $3, $4 FROM (SELECT DISTINCT r.notification_id FROM \
             backroom_notification_recipients r WHERE ((r.kind = 'user' AND r.value = $5) OR \
             (r.kind = 'role' AND r.value IN ($6, $7))) AND r.created_at >= $8 AND EXISTS (SELECT 1 FROM \
             backroom_notifications n WHERE n.id = r.notification_id AND n.panel = $9)) d \
             ON CONFLICT (actor_kind, actor_id, notification_id) DO NOTHING"
        );
        assert_eq!(
            read_all_sql(Driver::Sqlite, 0, false, TenantClause::All),
            "INSERT INTO backroom_notification_reads (actor_kind, actor_id, notification_id, read_at, batch) \
             SELECT ?, ?, d.notification_id, ?, ? FROM (SELECT DISTINCT r.notification_id FROM \
             backroom_notification_recipients r WHERE ((r.kind = 'user' AND r.value = ?)) \
             AND r.created_at >= ? AND EXISTS (SELECT 1 FROM backroom_notifications n WHERE \
             n.id = r.notification_id AND n.panel = ?)) d WHERE true ON CONFLICT (actor_kind, actor_id, notification_id) DO NOTHING",
            "no roles: the user row only"
        );
    }

    /// `main` keeps the legacy unscoped dedupe hash (a notice written just before the upgrade
    /// still deduplicates); every other panel hashes in its own domain.
    #[test]
    fn mains_dedupe_hash_is_unchanged_and_other_panels_hash_apart() {
        use sha2::{Digest, Sha256};
        let tuple = json!(["approval.requested", "agent:bot", "publish", 7]);
        let before_m26 = hex::encode(Sha256::digest(tuple.to_string().as_bytes()));
        assert_eq!(dedupe_key("main", &tuple), before_m26);
        assert_eq!(
            dedupe_key("main", &json!(["confirmation.requested", "a1"])),
            "ffddd9ccac904ca5f658b2fec1e07a4f4c54c15b5e9ca1f8041ac34243f2ead8"
        );
        let support = dedupe_key("support", &tuple);
        assert_ne!(support, before_m26);
        assert_ne!(support, dedupe_key("portal", &tuple));
        // No tuple of `main` can spell another panel's key.
        assert_ne!(
            support,
            dedupe_key("main", &json!(["backroom.notice_dedupe.v2", "support", tuple]))
        );
    }

    #[test]
    fn the_unread_count_is_bounded_in_each_dialect() {
        assert_eq!(
            unread_count_sql(Driver::Postgres, 1, false, TenantClause::All),
            "SELECT COUNT(*) FROM (SELECT DISTINCT r.notification_id FROM backroom_notification_recipients r \
             WHERE ((r.kind = 'user' AND r.value = $1) OR (r.kind = 'role' AND r.value IN ($2))) \
             AND r.created_at >= $3 AND EXISTS (SELECT 1 FROM backroom_notifications n WHERE \
             n.id = r.notification_id AND n.panel = $4) AND NOT EXISTS (SELECT 1 FROM backroom_notification_reads x \
             WHERE x.actor_kind = $5 AND x.actor_id = $6 AND x.notification_id = r.notification_id) LIMIT 100) c"
        );
        for driver in [Driver::Sqlite, Driver::MySql, Driver::MariaDb] {
            let sql = unread_count_sql(driver, 2, false, TenantClause::All);
            assert!(
                sql.contains("r.value IN (?, ?)") && sql.ends_with("LIMIT 100) c"),
                "{sql}"
            );
            assert!(!sql.contains('$'), "{sql}");
        }
    }

    #[test]
    fn a_bound_reader_counts_their_tenants_notices_and_tenantless_app_ones_to_them() {
        assert_eq!(
            unread_count_sql(Driver::Postgres, 0, false, TenantClause::Tenant),
            "SELECT COUNT(*) FROM (SELECT DISTINCT r.notification_id FROM backroom_notification_recipients r \
             WHERE ((r.kind = 'user' AND r.value = $1)) AND r.created_at >= $2 AND EXISTS \
             (SELECT 1 FROM backroom_notifications n WHERE n.id = r.notification_id AND n.panel = $3 AND \
             (n.tenant = $4 OR (n.tenant IS NULL AND n.sender_id IS NULL AND n.run_id IS NULL AND \
             n.approval_id IS NULL AND r.kind = 'user'))) AND NOT EXISTS (SELECT 1 FROM backroom_notification_reads x \
             WHERE x.actor_kind = $5 AND x.actor_id = $6 AND x.notification_id = r.notification_id) LIMIT 100) c"
        );
        let platform = read_all_sql(Driver::Postgres, 0, false, TenantClause::Platform);
        assert!(
            platform.contains("AND EXISTS") && !platform.contains("n.tenant = $"),
            "{platform}"
        );
    }

    #[test]
    fn hours_start_on_the_hour() {
        let at = Timestamp::from_second(7_200 + 1_234).unwrap();
        assert_eq!(hour_of(at), 7_200);
    }

    #[test]
    fn bodies_take_roles_text_tone_and_one_panel_link() {
        let body = |value: Value| from_body(value.as_object().unwrap());
        let notice = body(json!({ "to_roles": ["ops"], "title": "T", "tone": "warning",
                                  "link": { "resource": "orders", "id": 42 } }))
        .unwrap();
        assert_eq!(notice.tone, Tone::Warning);
        assert!(matches!(notice.link, Some(NoticeLink::Record { ref id, .. }) if id == "42"));
        for bad in [
            json!({ "title": "T" }),
            json!({ "to_roles": ["ops"] }),
            json!({ "to_roles": ["ops"], "title": "T", "tone": "loud" }),
            json!({ "to_roles": ["ops"], "title": "T", "link": { "resource": "orders" } }),
            json!({ "to_roles": ["ops"], "title": "T", "link": { "resource": "orders", "id": 1, "filters": {} } }),
            json!({ "to_roles": ["ops"], "title": "T", "link": { "href": "https://example.com" } }),
            json!({ "to_roles": ["ops"], "title": "T", "extra": true }),
        ] {
            assert_eq!(body(bad.clone()).unwrap_err().status().as_u16(), 422, "{bad}");
        }
    }

    #[test]
    fn notices_need_a_title_a_short_body_and_a_recipient() {
        assert!(Notice::new("T").to_roles(["ops"]).checked().is_ok());
        assert!(Notice::new("").to_roles(["ops"]).checked().is_err());
        assert!(Notice::new("x".repeat(201)).to_roles(["ops"]).checked().is_err());
        assert!(Notice::new("x".repeat(200)).to_roles(["ops"]).checked().is_ok());
        assert!(
            Notice::new("T")
                .body("y".repeat(2_001))
                .to_roles(["ops"])
                .checked()
                .is_err()
        );
        assert!(Notice::new("T").checked().is_err());
        let notice = Notice::new("T")
            .to_roles(["ops", "ops"])
            .to_user(42)
            .to_user(42)
            .checked()
            .unwrap();
        assert_eq!(notice.to_roles, ["ops"]);
        assert_eq!(notice.to_users, ["user:42"]);
    }

    #[test]
    fn recipients_with_edge_whitespace_are_refused() {
        for role in [" ops", "ops ", "ops\t", "\nops"] {
            let checked = Notice::new("T").to_roles([role]).checked();
            assert!(checked.is_err(), "a role with edge whitespace is refused: {role:?}");
            let error = checked.unwrap_err();
            assert_eq!(error.status().as_u16(), 422, "role {role:?}");
            assert!(format!("{error:?}").contains("start or end with spaces"), "{error:?}");
        }
        // The stored value is `user:<id>`: an id that ends in whitespace ends it too.
        for user in ["abc ", "abc\n"] {
            let checked = Notice::new("T").to_user(user).checked();
            assert!(checked.is_err(), "a user with edge whitespace is refused: {user:?}");
            assert_eq!(checked.unwrap_err().status().as_u16(), 422, "user {user:?}");
        }
        assert!(
            Notice::new("T").to_roles(["on call"]).checked().is_ok(),
            "inner spaces are kept"
        );
    }
}
