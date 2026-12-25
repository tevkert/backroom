//! Artisan commands: `backroom:token`, `backroom:token-revoke`, `backroom:token-clear-trip`,
//! `backroom:guardrails`, `backroom:prune`,
//! `backroom:runs:reconcile`, `backroom:files:sweep`, `backroom:files:status`,
//! `backroom:impersonations:sweep`, `backroom:inspect`, `backroom:resource`,
//! `backroom:lang:export`, `backroom:lang:check`, `backroom:skills`, `backroom:docs` and `backroom:extension`.
//!
//! The console is a trusted, local surface, so it may mint any token kind (including `human`
//! tokens, which network surfaces may only mint for the creator themselves).

use laravel::console::{Console, clap};
use laravel::container::Inject;

use crate::PanelRuntime;
use crate::panels::PanelRegistry;

use crate::context::{Actor, ActorKind, AdminContext, Surface};
use crate::security::tokens::{self, MintRequest};

/// The actor the console's audit rows name: `console`, a service.
fn console_context(runtime: &PanelRuntime) -> AdminContext {
    let actor = Actor {
        id: "console".to_owned(),
        kind: ActorKind::Service,
        roles: Vec::new(),
        token_id: None,
        on_behalf_of: None,
        access_mode: crate::AccessMode::Full,
        claims: Default::default(),
    };
    // The console is the kernel's own trusted caller.
    runtime
        .context(actor, Surface::Cli, laravel::str::uuid7().to_string())
        .kernel()
}

/// The panel `--panel` names (default: the default panel); an unknown id fails,
/// listing the ids.
fn panel_of(registry: &PanelRegistry, panel: Option<&str>) -> laravel::Result<PanelRuntime> {
    match panel {
        None => Ok(registry.default_panel().clone()),
        Some(id) => registry.get(id).cloned().ok_or_else(|| {
            laravel::abort_with(
                422,
                format!("No panel `{id}`; the panels are: {}.", registry.ids().join(", ")),
            )
        }),
    }
}

/// The panels a chore runs over: the one `--panel` names, or every panel.
fn panels_of(registry: &PanelRegistry, panel: Option<&str>) -> laravel::Result<Vec<PanelRuntime>> {
    match panel {
        Some(_) => Ok(vec![panel_of(registry, panel)?]),
        None => Ok(registry.iter().cloned().collect()),
    }
}

/// Mint a scoped Bearer token for the backroom API, MCP server, and CLI.
#[derive(clap::Parser)]
#[command(name = "backroom:token")]
pub struct TokenCreateCommand {
    /// The panel (default: the default panel).
    #[arg(long)]
    panel: Option<String>,
    /// The actor the token authenticates as, such as `agent:moderator` (for a delegated token,
    /// `agent:<owner>/<label>`, or leave it out).
    actor_id: Option<String>,
    /// The actor kind: `agent`, `service`, or `human`. A human token serves the REST API and the
    /// CLI; MCP refuses it.
    #[arg(long, default_value = "agent")]
    kind: String,
    /// A role to grant (repeatable). An agent or service that acts for nobody takes no admin role.
    #[arg(long = "role")]
    roles: Vec<String>,
    /// A display name (defaults to the actor ID).
    #[arg(long)]
    name: Option<String>,
    /// Make the token read-only.
    #[arg(long)]
    read_only: bool,
    /// The access mode: `read_only`, `standard` or `full`. `standard`, an agent that acts for a
    /// person's default, needs `--on-behalf-of`.
    #[arg(long)]
    mode: Option<String>,
    /// Delegate: the person the agent acts for (`user:42`).
    #[arg(long)]
    on_behalf_of: Option<String>,
    /// A delegated agent's label (defaults to one made from the name).
    #[arg(long)]
    label: Option<String>,
    /// Expire the token after this many days.
    #[arg(long)]
    expires_in_days: Option<i64>,
    /// A claim, `name=value` (repeatable); the value is JSON when it parses, else a string.
    #[arg(long = "claim")]
    claims: Vec<String>,
}

#[laravel::console::command]
impl TokenCreateCommand {
    async fn handle(self, console: &mut Console, registry: Inject<PanelRegistry>) -> laravel::Result<()> {
        let runtime = panel_of(&registry, self.panel.as_deref())?;
        let Some(actor_kind) = ActorKind::parse(&self.kind) else {
            return Err(laravel::abort_with(
                422,
                "`--kind` must be `agent`, `service`, or `human`.",
            ));
        };
        let expires_at = match self.expires_in_days {
            Some(days) if days > 0 => {
                let lifetime = days
                    .checked_mul(86_400)
                    .map(laravel::time::SignedDuration::from_secs)
                    .ok_or_else(|| laravel::abort_with(422, "`--expires-in-days` is too large."))?;
                Some(crate::clock::timestamp().checked_add(lifetime)?)
            }
            Some(_) => return Err(laravel::abort_with(422, "`--expires-in-days` must be positive.")),
            None => None,
        };
        let claims = crate::claims::parse_cli_all(&self.claims)
            .map_err(|error| laravel::abort_with(422, format!("`--claim`: {error}")))?;
        let access_mode = match self.mode.as_deref() {
            None => None,
            Some(name) => Some(
                crate::AccessMode::parse(name)
                    .ok_or_else(|| laravel::abort_with(422, "`--mode` must be `read_only`, `standard`, or `full`."))?,
            ),
        };
        let actor_id = self.actor_id.unwrap_or_default();
        let name = self
            .name
            .or_else(|| (!actor_id.is_empty()).then(|| actor_id.clone()))
            .or_else(|| self.label.clone())
            .unwrap_or_else(|| "agent".to_owned());
        let request = MintRequest {
            claims,
            name,
            actor_id,
            actor_kind,
            roles: self.roles,
            read_only: self.read_only,
            access_mode,
            on_behalf_of: self.on_behalf_of,
            label: self.label,
            expires_at,
        };
        let minted = tokens::mint_trusted_audited(&console_context(&runtime), request)
            .await
            .map_err(|error| {
                let said = error
                    .fields()
                    .and_then(|fields| {
                        fields
                            .iter()
                            .find_map(|(field, messages)| Some((field, messages.first()?)))
                    })
                    .map(|(field, message)| match flag_of(field) {
                        Some(flag) => format!("`{flag}`: {message}"),
                        None => message.to_string(),
                    });
                match said {
                    Some(said) => laravel::abort_with(422, said),
                    None => error.into_laravel(),
                }
            })?;
        console.success(format!(
            "Token `{}` created for `{}`.",
            minted.token.id, minted.token.actor_id
        ));
        console.line("Copy it now; it will not be shown again:");
        console.line(minted.secret.expose());
        if let Some(note) = tokens::confirmation_note(&runtime, &minted.token).await {
            console.warn(note);
        }
        Ok(())
    }
}

/// Revoke a backroom Bearer token.
#[derive(clap::Parser)]
#[command(name = "backroom:token-revoke")]
pub struct TokenRevokeCommand {
    /// The panel (default: the default panel).
    #[arg(long)]
    panel: Option<String>,
    /// The token ID.
    id: String,
}

#[laravel::console::command]
impl TokenRevokeCommand {
    async fn handle(self, console: &mut Console, registry: Inject<PanelRegistry>) -> laravel::Result<()> {
        let runtime = panel_of(&registry, self.panel.as_deref())?;
        let token = tokens::revoke_audited(&console_context(&runtime), &[], &self.id, true).await?;
        console.success(format!("Token `{}` revoked.", token.id));
        Ok(())
    }
}

/// Clear a token's tripped guardrail, restoring its own mode and resetting the budgets that
/// tripped it (audited as `guardrail.cleared` by `system`).
#[derive(clap::Parser)]
#[command(name = "backroom:token-clear-trip")]
pub struct TokenClearTripCommand {
    /// The panel (default: the default panel).
    #[arg(long)]
    panel: Option<String>,
    /// The token ID.
    id: String,
}

#[laravel::console::command]
impl TokenClearTripCommand {
    async fn handle(self, console: &mut Console, registry: Inject<PanelRegistry>) -> laravel::Result<()> {
        let runtime = panel_of(&registry, self.panel.as_deref())?;
        let token = crate::guardrails::clear_trip_trusted(&runtime, &self.id).await?;
        console.success(format!(
            "Token `{}` cleared; it acts as `{}` again.",
            token.id,
            token.access_mode.as_str()
        ));
        Ok(())
    }
}

/// Show a panel's agent guardrails and its tripped tokens, or one token's trip and budgets.
#[derive(clap::Parser)]
#[command(name = "backroom:guardrails")]
pub struct GuardrailsCommand {
    /// The panel (default: the default panel).
    #[arg(long)]
    panel: Option<String>,
    /// One token's trip and budgets as used now.
    #[arg(long)]
    token: Option<String>,
}

#[laravel::console::command]
impl GuardrailsCommand {
    async fn handle(self, console: &mut Console, registry: Inject<PanelRegistry>) -> laravel::Result<()> {
        let runtime = panel_of(&registry, self.panel.as_deref())?;
        let Some(id) = self.token else {
            match runtime.guardrails() {
                Some(guardrails) => {
                    for line in guardrails.describe() {
                        console.line(line);
                    }
                }
                None => console.line(format!("Panel `{}` has no agent guardrails.", runtime.id())),
            }
            let tripped = tokens::tripped_on(runtime.id()).await?;
            if tripped.is_empty() {
                console.line("No token is tripped.");
            }
            for token in tripped {
                if let Some(trip) = &token.tripped {
                    console.line(format!(
                        "tripped  {}  {}  acts as {} since {} ({})",
                        token.id,
                        token.name,
                        trip.mode.as_str(),
                        trip.at,
                        trip.reason
                    ));
                }
            }
            return Ok(());
        };
        let token = tokens::find_on(runtime.id(), &id)
            .await?
            .ok_or_else(|| laravel::abort_with(404, format!("No token `{id}` on panel `{}`.", runtime.id())))?;
        match &token.tripped {
            Some(trip) => console.line(format!(
                "Token `{}` is tripped: it acts as {} since {} ({}).",
                token.id,
                trip.mode.as_str(),
                trip.at,
                trip.reason
            )),
            None => console.line(format!("Token `{}` isn't tripped.", token.id)),
        }
        // Its budgets as its actor spends them; a token that can't act now has none to show.
        if let Ok(actor) = tokens::live_actor(&runtime, &token).await {
            let ctx = runtime.context(actor, Surface::Cli, laravel::str::uuid7().to_string());
            for budget in crate::guardrails::usage(&runtime, &ctx).await? {
                console.line(format!(
                    "{}  {}/{} per {} s",
                    budget.name, budget.used, budget.limit, budget.window_seconds
                ));
            }
        }
        Ok(())
    }
}

/// Expire overdue approvals and delete audit rows, decided approvals, idempotency keys, and
/// ended runs older than `--days`, and notices older than `--notification-days` (with their
/// recipients and read receipts, and agents' notice windows older than an hour).
#[derive(clap::Parser)]
#[command(name = "backroom:prune")]
pub struct PruneCommand {
    /// Keep this many days of history.
    #[arg(long, default_value_t = 90)]
    days: i64,
    /// Keep this many days of notices.
    #[arg(long, default_value_t = crate::notify::RETENTION_DAYS)]
    notification_days: i64,
}

#[laravel::console::command]
impl PruneCommand {
    async fn handle(self, console: &mut Console, registry: Inject<PanelRegistry>) -> laravel::Result<()> {
        use laravel::db::{self, col};

        if self.days < 1 {
            return Err(laravel::abort_with(422, "`--days` must be at least 1."));
        }
        if self.notification_days < 1 {
            return Err(laravel::abort_with(422, "`--notification-days` must be at least 1."));
        }
        let notice_cutoff = self
            .notification_days
            .checked_mul(86_400)
            .map(laravel::time::SignedDuration::from_secs)
            .ok_or_else(|| laravel::abort_with(422, "`--notification-days` is too large."))
            .and_then(|window| Ok(crate::clock::timestamp().checked_sub(window)?))?;
        let window = self
            .days
            .checked_mul(86_400)
            .map(laravel::time::SignedDuration::from_secs)
            .ok_or_else(|| laravel::abort_with(422, "`--days` is too large."))?;
        let cutoff = crate::clock::timestamp().checked_sub(window)?;
        // A failed expiry is logged; the rest of the prune and the sweep still run, and the
        // command fails at the end (review A M-2).
        let (expired, expiry_failed) = match crate::approvals::expire_overdue().await {
            Ok(expired) => (expired, None),
            Err(error) => {
                tracing::error!(error = %error, "backroom: expiring overdue approvals failed; the prune goes on");
                (0, Some(error))
            }
        };
        let audits = db::table(crate::audit::TABLE)
            .filter(col("created_at").lt(cutoff))
            .delete()
            .await?;
        // Decided approvals by when they were decided, except an approved one whose run is live.
        let approvals = crate::approvals::prune(cutoff)
            .await
            .map_err(crate::BackroomError::into_laravel)?;
        // Idempotency keys go with the audit log, except the keys of approvals still pending (or
        // approved and handed off) and of runs not ended yet: their replays must keep answering
        // them. Runs go by when they ended (never the runs quota).
        let keys = crate::approvals::prune_keys(cutoff)
            .await
            .map_err(crate::BackroomError::into_laravel)?;
        // A guardrail's claim on a keyed call goes with its ledger row, so a retry the ledger no
        // longer answers is charged as the new request it is.
        crate::guardrails::prune_key_claims(cutoff)
            .await
            .map_err(crate::BackroomError::into_laravel)?;
        let runs = crate::runs::prune(cutoff)
            .await
            .map_err(crate::BackroomError::into_laravel)?;
        // Immediate artifacts' entitlement rows past their time to live.
        let artifacts = crate::files::artifacts::prune(crate::clock::timestamp())
            .await
            .map_err(crate::BackroomError::into_laravel)?;
        let notices = crate::notify::prune(notice_cutoff)
            .await
            .map_err(crate::BackroomError::into_laravel)?;
        console.success(format!(
            "Expired {expired} approvals; deleted {audits} audit rows, {approvals} decided approvals, \
             {keys} idempotency keys, {runs} ended runs, {artifacts} expired artifacts, {} notices, and {} \
             notice windows.",
            notices.notices, notices.windows
        ));
        // Expired codes and grants, OAuth windows, and unused clients.
        let oauth = crate::oauth::prune(cutoff)
            .await
            .map_err(crate::BackroomError::into_laravel)?;
        console.success(format!(
            "OAuth: deleted {} codes and grants, {} windows, and {} clients.",
            oauth.flows, oauth.windows, oauth.clients
        ));
        // Every prune also sweeps files and their `upload_bytes` windows (
        // every panel's).
        for runtime in registry.iter() {
            let swept = crate::files::sweep(runtime, crate::clock::timestamp(), SWEEP_LIMIT)
                .await
                .map_err(crate::BackroomError::into_laravel)?;
            console.success(sweep_line(runtime.id(), &swept));
        }
        expiry_failed.map_or(Ok(()), |error| Err(error.into_laravel()))
    }
}

/// Rows per selection of one sweeper pass.
const SWEEP_LIMIT: u64 = 500;

fn sweep_line(panel: &str, swept: &crate::files::Swept) -> String {
    let files = if panel == crate::panels::DEFAULT_ID {
        "Files".to_owned()
    } else {
        format!("Files ({panel})")
    };
    format!(
        "{files}: claimed {}, deleted {} objects, purged {} rows, {} left for the next pass; deleted {} upload windows.",
        swept.claimed, swept.deleted, swept.purged, swept.failed, swept.windows
    )
}

/// Sweep files now: expired uploads, let-go files and abandoned writes (what the hourly
/// `backroom.files` tick does).
#[derive(clap::Parser)]
#[command(name = "backroom:files:sweep")]
pub struct FilesSweepCommand {
    /// Only this panel (default: every panel).
    #[arg(long)]
    panel: Option<String>,
}

#[laravel::console::command]
impl FilesSweepCommand {
    async fn handle(self, console: &mut Console, registry: Inject<PanelRegistry>) -> laravel::Result<()> {
        let runtimes = panels_of(&registry, self.panel.as_deref())?;
        // An overdue request lets its input files go before the sweep looks for them
        // (once, for every panel). A failure is logged, the sweep still runs, and the command
        // fails at the end.
        let expiry_failed = crate::approvals::expire_before_sweep().await;
        for runtime in runtimes {
            let swept = crate::files::sweep(&runtime, crate::clock::timestamp(), SWEEP_LIMIT)
                .await
                .map_err(crate::BackroomError::into_laravel)?;
            console.success(sweep_line(runtime.id(), &swept));
        }
        expiry_failed.map_or(Ok(()), |error| Err(error.into_laravel()))
    }
}

/// End impersonations past their time limit (what the `backroom.impersonations` tick does every
/// 5 minutes).
#[derive(clap::Parser)]
#[command(name = "backroom:impersonations:sweep")]
pub struct ImpersonationsSweepCommand {
    /// Only this panel (default: every panel).
    #[arg(long)]
    panel: Option<String>,
}

#[laravel::console::command]
impl ImpersonationsSweepCommand {
    async fn handle(self, console: &mut Console, registry: Inject<PanelRegistry>) -> laravel::Result<()> {
        let mut ended = 0;
        for runtime in panels_of(&registry, self.panel.as_deref())? {
            ended += crate::impersonation::sweep(&runtime, SWEEP_LIMIT)
                .await
                .map_err(crate::BackroomError::into_laravel)?;
        }
        console.success(format!("Ended {ended} expired impersonation(s)."));
        Ok(())
    }
}

/// Show the upload ledger: stale destinations and old prefixes with their counts, tombstones, and
/// rows due for the sweeper.
#[derive(clap::Parser)]
#[command(name = "backroom:files:status")]
pub struct FilesStatusCommand {
    /// The panel (default: the default panel).
    #[arg(long)]
    panel: Option<String>,
}

#[laravel::console::command]
impl FilesStatusCommand {
    async fn handle(self, console: &mut Console, registry: Inject<PanelRegistry>) -> laravel::Result<()> {
        let runtime = panel_of(&registry, self.panel.as_deref())?;
        let status = crate::files::status(&runtime, crate::clock::timestamp())
            .await
            .map_err(crate::BackroomError::into_laravel)?;
        for line in status.lines() {
            console.line(line);
        }
        Ok(())
    }
}

/// Re-dispatch runs whose push was lost, and end runs that never started or whose worker stopped
/// (what the `backroom.runs` tick does every 15 seconds).
#[derive(clap::Parser)]
#[command(name = "backroom:runs:reconcile")]
pub struct ReconcileRunsCommand {}

#[laravel::console::command]
impl ReconcileRunsCommand {
    async fn handle(self, console: &mut Console) -> laravel::Result<()> {
        let done = crate::runs::reconcile()
            .await
            .map_err(crate::BackroomError::into_laravel)?;
        console.success(format!(
            "Re-dispatched {} runs; {} never started; {} lost their worker.",
            done.redispatched, done.not_started, done.worker_lost
        ));
        Ok(())
    }
}

/// Print what an actor gets from a resource: operations, fields, actions, and MCP tools. With
/// `--all`, a capability snapshot of every resource for each `--actor`, which `--write`
/// saves and `--check` compares. With `--extensions`, the panel's extensions and where each declared
/// element is used.
#[derive(clap::Parser)]
#[command(name = "backroom:inspect")]
pub struct InspectCommand {
    /// The panel (default: the default panel).
    #[arg(long)]
    panel: Option<String>,
    /// The resource slug.
    slug: Option<String>,
    /// Every resource, for each `--actor`: a capability snapshot.
    #[arg(long)]
    all: bool,
    /// The panel's extensions and where each declared element is used.
    #[arg(long)]
    extensions: bool,
    /// An actor of the snapshot, `kind:roles[:ro|:standard][@surface]` (repeat for more).
    #[arg(long = "actor")]
    actors: Vec<String>,
    /// Write the snapshot to this file (with `--all`).
    #[arg(long)]
    write: Option<std::path::PathBuf>,
    /// Compare the panel with the snapshot in this file: exit 0 when nothing differs, 1 with the
    /// changes.
    #[arg(long)]
    check: Option<std::path::PathBuf>,
    /// A hypothetical actor's kind: `human`, `agent`, or `service`.
    #[arg(long, conflicts_with_all = ["token", "user"])]
    kind: Option<String>,
    /// A role of the hypothetical actor (repeat for more).
    #[arg(long = "role")]
    roles: Vec<String>,
    /// The hypothetical actor is read-only (the same as `--mode read_only`).
    #[arg(long)]
    read_only: bool,
    /// The hypothetical actor's access mode: `full` (the default), `read_only` or
    /// `standard` (for an agent).
    #[arg(long, conflicts_with_all = ["token", "user"])]
    mode: Option<String>,
    /// The person the hypothetical agent acts for (`user:42`): its roles are capped to theirs, and
    /// it acts with their claims.
    #[arg(long = "on-behalf-of", conflicts_with_all = ["token", "user"])]
    on_behalf_of: Option<String>,
    /// A claim of the hypothetical actor, as `name=value` (a JSON value, else text;
    /// repeat for more), so tenant and claim rules print concretely.
    #[arg(long = "claim")]
    claims: Vec<String>,
    /// A token's live identity (its ID).
    #[arg(long, conflicts_with = "user")]
    token: Option<String>,
    /// A session user, through the actor resolver (their user ID).
    #[arg(long)]
    user: Option<String>,
    /// Gone: use `--kind agent --role moderator`.
    #[arg(long = "as", hide = true)]
    legacy_as: Option<String>,
    /// The surface to decide on: `web`, `api`, `mcp`, `cli` or `app` (default: the one the actor's
    /// requests arrive through).
    #[arg(long)]
    surface: Option<String>,
    /// With `--explain` or `--surfaces`: decide the per-record answers against this record.
    #[arg(long)]
    record: Option<String>,
    /// With `--record`: look the record up in the trash.
    #[arg(long)]
    trashed: bool,
    /// Explain each decision: the checks made and the one that decided.
    #[arg(long)]
    explain: bool,
    /// The decisions that differ across `web`, `api`, `mcp`, `cli` and `app`.
    #[arg(long)]
    surfaces: bool,
    /// Print JSON.
    #[arg(long)]
    json: bool,
}

/// An explanation's error: `--trashed` where it can't go is a usage error (exit `2`), anything
/// else fails the command.
fn trashed_refusal(console: &mut Console, error: crate::BackroomError) -> laravel::Result<u8> {
    if let crate::BackroomError::Validation { fields, .. } = &error
        && let Some(message) = fields.get("trashed").and_then(|messages| messages.first())
    {
        console.error(format!("--trashed: {message}"));
        return Ok(2);
    }
    Err(error.into_laravel())
}

/// The option that gives each field of a token or a modeled actor.
const FLAGS: [(&str, &str); 5] = [
    ("on_behalf_of", "--on-behalf-of"),
    ("access_mode", "--mode"),
    ("actor_kind", "--kind"),
    ("roles", "--role"),
    ("claims", "--claim"),
];

/// The option that gives `field`, when one does.
fn flag_of(field: &str) -> Option<&'static str> {
    FLAGS.iter().find(|(name, _)| *name == field).map(|(_, flag)| *flag)
}

/// A modeled actor that can't be, as the flag that described it: a malformed or unknown
/// `--on-behalf-of`, say, exits 2 with its field's message. Any other failure is the command's.
fn modeled_refusal(console: &mut Console, error: crate::BackroomError) -> laravel::Result<u8> {
    if let crate::BackroomError::Validation { fields, .. } = &error {
        for (field, flag) in FLAGS {
            if let Some(message) = fields.get(field).and_then(|messages| messages.first()) {
                console.error(format!("{flag}: {message}"));
                return Ok(2);
            }
        }
    }
    Err(error.into_laravel())
}

/// `--claim name=value` pairs as claims: each value is JSON (`7`, `["a"]`), else text.
pub(crate) fn parse_claims(pairs: &[String]) -> Result<crate::claims::Claims, String> {
    let mut object = serde_json::Map::new();
    for pair in pairs {
        let Some((name, value)) = pair.split_once('=') else {
            return Err(format!("`{pair}` isn't `name=value`"));
        };
        let value = serde_json::from_str(value).unwrap_or_else(|_| serde_json::Value::String(value.to_owned()));
        object.insert(name.to_owned(), value);
    }
    crate::claims::Claims::from_json(&serde_json::Value::Object(object))
}

#[laravel::console::command]
impl InspectCommand {
    async fn handle(self, console: &mut Console, registry: Inject<PanelRegistry>) -> laravel::Result<u8> {
        let runtime = panel_of(&registry, self.panel.as_deref())?;
        use crate::inspect::{InspectAs, Inspected};

        if self.legacy_as.is_some() {
            console.error("--as is gone: use `--kind agent --role moderator`");
            return Ok(2);
        }
        if let Some(problem) = self.usage_problem() {
            console.error(problem);
            return Ok(2);
        }
        if self.all || self.check.is_some() {
            return self.snapshot(console, &runtime).await;
        }
        if self.extensions {
            let report = crate::inspect::extensions(&runtime);
            if self.json {
                console.line(&serde_json::to_string_pretty(&report)?);
            } else {
                console.line(crate::inspect::render_extensions(&report));
            }
            return Ok(0);
        }
        let mode = match self.access_mode() {
            Ok(mode) => mode,
            Err(problem) => {
                console.error(problem);
                return Ok(2);
            }
        };
        if self.read_only && (self.token.is_some() || self.user.is_some()) {
            console.error("`--read-only` is ignored with `--token`/`--user`: the live identity carries its own mode.");
        }
        let Some(slug) = self.slug else {
            return Ok(2);
        };
        let who = match (self.kind, self.token, self.user) {
            (_, Some(token), _) => InspectAs::Token(token),
            (_, None, Some(user)) => {
                InspectAs::User(serde_json::from_str(&user).unwrap_or(serde_json::Value::String(user)))
            }
            (Some(kind), None, None) => {
                let kind = crate::ActorKind::parse(&kind)
                    .ok_or_else(|| laravel::abort_with(422, "`--kind` is `human`, `agent`, or `service`"))?;
                let claims = match parse_claims(&self.claims) {
                    Ok(claims) => claims,
                    Err(problem) => {
                        console.error(format!("--claim: {problem}"));
                        return Ok(2);
                    }
                };
                let mut modeled = crate::inspect::ModeledActor::new(kind)
                    .roles(self.roles)
                    .mode(mode)
                    .claims(claims);
                if let Some(owner) = self.on_behalf_of {
                    modeled = modeled.on_behalf_of(owner);
                }
                InspectAs::Modeled(modeled)
            }
            (None, None, None) => {
                console.error("Give `--kind` (with `--role`), `--token`, or `--user`.");
                return Ok(2);
            }
        };
        let surface = match self.surface.as_deref() {
            None => None,
            Some(name) => match crate::inspect::SURFACES
                .into_iter()
                .find(|surface| surface.as_str() == name)
            {
                Some(surface) => Some(surface),
                None => {
                    console.error(format!("--surface: `{name}` isn't `web`, `api`, `mcp`, `cli` or `app`"));
                    return Ok(2);
                }
            },
        };
        let hypothetical = matches!(&who, InspectAs::Modeled(modeled) if modeled.is_hypothetical());
        let resolved = match crate::inspect::resolve(&runtime, who).await {
            Ok(resolved) => resolved,
            Err(error) => return modeled_refusal(console, error),
        };
        let refused_state = matches!(resolved, Inspected::Refused(_));
        let actor = match resolved {
            Inspected::Actor(actor) => actor,
            Inspected::Inactive(token) | Inspected::Refused(token) => {
                let state = if refused_state {
                    "refused"
                } else if token.revoked_at.is_some() {
                    "revoked"
                } else {
                    "expired"
                };
                if self.json {
                    console.line(&serde_json::to_string_pretty(&serde_json::json!({
                        "token": { "id": token.id, "name": token.name, "state": state },
                        "abilities": null,
                    }))?);
                } else {
                    console.line(format!(
                        "Token `{}` ({}) is {state}: its requests get 401, so it has no abilities.",
                        token.name, token.id
                    ));
                }
                return Ok(3);
            }
        };
        if self.explain || self.surfaces {
            let mut request = if hypothetical {
                crate::inspect::ExplainRequest::hypothetical(actor)
            } else {
                crate::inspect::ExplainRequest::new(actor)
            };
            if let Some(surface) = surface {
                request = request.on(surface);
            }
            if let Some(record) = self.record {
                request = request.record(record);
            }
            if self.trashed {
                request = request.trashed();
            }
            if self.surfaces {
                let report = match crate::inspect::explain_surfaces(&runtime, &slug, &request).await {
                    Ok(report) => report,
                    Err(error) => return trashed_refusal(console, error),
                };
                if self.json {
                    console.line(&serde_json::to_string_pretty(&report)?);
                } else {
                    console.line(crate::inspect::render_surfaces(&report));
                }
            } else {
                let report = match crate::inspect::explain(&runtime, &slug, &request).await {
                    Ok(report) => report,
                    Err(error) => return trashed_refusal(console, error),
                };
                if self.json {
                    console.line(&serde_json::to_string_pretty(&report)?);
                } else {
                    console.line(crate::inspect::render_explain(&report));
                }
            }
            return Ok(0);
        }
        let surface = surface.unwrap_or_else(|| crate::inspect::effective_default_surface(&runtime, &actor));
        let report = if hypothetical {
            crate::inspect::inspect_hypothetical_on(&runtime, &slug, actor, surface).await
        } else {
            crate::inspect::inspect_on(&runtime, &slug, actor, surface).await
        }
        .map_err(crate::BackroomError::into_laravel)?;
        if self.json {
            console.line(&serde_json::to_string_pretty(&report)?);
        } else {
            console.line(crate::inspect::render(&report));
        }
        Ok(0)
    }
}

impl InspectCommand {
    /// The argument rules (exit `2`): exactly one of a slug, `--all` and `--check`;
    /// `--all` with an `--actor`; `--write` and `--actor` only with `--all`; the one-actor flags
    /// only with a slug.
    fn usage_problem(&self) -> Option<&'static str> {
        let modes = usize::from(self.slug.is_some())
            + usize::from(self.all)
            + usize::from(self.check.is_some())
            + usize::from(self.extensions);
        let one_actor = self.kind.is_some()
            || !self.roles.is_empty()
            || self.read_only
            || self.mode.is_some()
            || self.on_behalf_of.is_some()
            || !self.claims.is_empty()
            || self.token.is_some()
            || self.user.is_some();
        if modes != 1 {
            Some("Give exactly one of a resource slug, `--all`, `--check <file>`, or `--extensions`.")
        } else if self.all && self.actors.is_empty() {
            Some("`--all` needs at least one `--actor kind:roles[:ro|:standard][@surface]`.")
        } else if self.write.is_some() && !self.all {
            Some("`--write` goes with `--all`.")
        } else if !self.actors.is_empty() && !self.all {
            Some("`--actor` goes with `--all`; `--check` reads its actors from the file.")
        } else if one_actor && self.slug.is_none() {
            Some(
                "`--kind`, `--role`, `--read-only`, `--mode`, `--on-behalf-of`, `--claim`, `--token` and `--user` go with a resource slug.",
            )
        } else if (self.surface.is_some() || self.record.is_some() || self.explain || self.surfaces)
            && self.slug.is_none()
        {
            Some("`--surface`, `--record`, `--explain` and `--surfaces` go with a resource slug.")
        } else if self.explain && self.surfaces {
            Some("Give one of `--explain` and `--surfaces`.")
        } else if self.surfaces && self.surface.is_some() {
            Some("`--surfaces` decides on every surface: drop `--surface`.")
        } else if self.record.is_some() && !(self.explain || self.surfaces) {
            Some("`--record` goes with `--explain` or `--surfaces`.")
        } else if self.trashed && self.record.is_none() {
            Some("`--trashed` goes with `--record`.")
        } else if self.on_behalf_of.is_some() && self.kind.as_deref() != Some("agent") {
            Some("`--on-behalf-of` goes with `--kind agent`.")
        } else if self.on_behalf_of.is_some() && !self.claims.is_empty() {
            Some("`--on-behalf-of` acts with the owner's claims: drop `--claim`.")
        } else {
            None
        }
    }

    /// The modeled actor's mode: `--mode`, else `--read-only`'s. `--mode` names a known mode,
    /// agrees with `--read-only` when both are given, and is `standard` only for an agent.
    fn access_mode(&self) -> Result<crate::AccessMode, String> {
        use crate::AccessMode;

        let Some(name) = self.mode.as_deref() else {
            return Ok(AccessMode::from_read_only(self.read_only));
        };
        let mode = AccessMode::parse(name)
            .ok_or_else(|| format!("--mode: `{name}` isn't `full`, `read_only` or `standard`"))?;
        if self.read_only && mode != AccessMode::ReadOnly {
            return Err(format!("`--read-only` contradicts `--mode {name}`."));
        }
        if mode == AccessMode::Standard && self.kind.as_deref() != Some("agent") {
            return Err(format!(
                "`--mode {name}` goes with `--kind agent`: only an agent acts for a person."
            ));
        }
        Ok(mode)
    }

    /// `--all` (print or `--write`) and `--check`.
    async fn snapshot(self, console: &mut Console, runtime: &PanelRuntime) -> laravel::Result<u8> {
        use crate::inspect::ActorSpec;

        let (actors, old) = if let Some(file) = &self.check {
            let old = std::fs::read_to_string(file)
                .map_err(|error| error.to_string())
                .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).map_err(|error| error.to_string()))
                .and_then(|old| crate::inspect::snapshot::actors_of(&old).map(|actors| (actors, old)));
            match old {
                Ok((actors, old)) => (actors, Some(old)),
                Err(problem) => {
                    console.error(format!("Can't read `{}`: {problem}.", file.display()));
                    return Ok(2);
                }
            }
        } else {
            let mut actors = Vec::with_capacity(self.actors.len());
            for spec in &self.actors {
                match spec.parse::<ActorSpec>() {
                    Ok(actor) => actors.push(actor),
                    Err(problem) => {
                        console.error(problem);
                        return Ok(2);
                    }
                }
            }
            (actors, None)
        };
        let snapshot = match crate::inspect::snapshot(runtime, &actors).await {
            Ok(snapshot) => snapshot,
            Err(error @ crate::BackroomError::Validation { .. }) => {
                let problem = error
                    .fields()
                    .and_then(|fields| fields.values().flatten().next())
                    .map_or_else(|| error.to_string(), ToString::to_string);
                console.error(problem);
                return Ok(2);
            }
            Err(error) => return Err(error.into_laravel()),
        };
        if let Some(old) = old {
            let lines = crate::inspect::diff(&old, &snapshot);
            if lines.is_empty() {
                console.line(format!("No capability changes for {} actors.", actors.len()));
                return Ok(0);
            }
            for line in &lines {
                console.line(line);
            }
            let file = self
                .check
                .as_ref()
                .map(|file| file.display().to_string())
                .unwrap_or_default();
            let file = shell_word(&file);
            let flags: Vec<String> = actors
                .iter()
                .map(|actor| format!("--actor {}", shell_word(&actor.key())))
                .collect();
            console.line(format!(
                "\n{} changes. To accept them: backroom:inspect --all {} --write={file}",
                lines.len(),
                flags.join(" ")
            ));
            return Ok(1);
        }
        if let Some(file) = &self.write {
            let mut text = serde_json::to_string_pretty(&snapshot)?;
            text.push('\n');
            std::fs::write(file, text)?;
            console.line(format!(
                "Wrote the capabilities of {} actors to {}.",
                actors.len(),
                file.display()
            ));
        } else if self.json {
            console.line(&serde_json::to_string_pretty(&snapshot)?);
        } else {
            console.line(crate::inspect::snapshot::render(&snapshot));
        }
        Ok(0)
    }
}

/// Print (or write) a resource file spelling out a zero-config resource, to customize it.
#[derive(clap::Parser)]
#[command(name = "backroom:resource")]
pub struct ResourceCommand {
    /// The resource slug.
    slug: String,
    /// Write `src/admin/<slug>.rs` (refuses to overwrite).
    #[arg(long)]
    write: bool,
}

#[laravel::console::command]
impl ResourceCommand {
    async fn handle(self, console: &mut Console, registry: Inject<PanelRegistry>) -> laravel::Result<()> {
        // The default panel only.
        let runtime = registry.default_panel().clone();
        let res = runtime
            .resource(&self.slug)
            .ok_or_else(|| laravel::abort_with(404, format!("No resource `{}`.", self.slug)))?;
        let source = crate::eject::eject(res.as_ref()).map_err(|message| laravel::abort_with(422, message))?;
        if !self.write {
            console.line(&source);
            return Ok(());
        }
        let module = self.slug.replace('-', "_");
        let path = std::path::Path::new("src/admin").join(format!("{module}.rs"));
        if path.exists() {
            return Err(laravel::abort_with(
                409,
                format!("`{}` already exists.", path.display()),
            ));
        }
        std::fs::create_dir_all("src/admin")?;
        std::fs::write(&path, source)?;
        console.success(format!("Wrote `{}`.", path.display()));
        console.line(format!("Add `mod {module};` to `src/admin/mod.rs`."));
        Ok(())
    }
}

/// Add what the panel lacks to a language's file, `lang/ru.json`: the texts the panel declares,
/// untranslated, and backroom's own texts in a language it doesn't ship. Like Laravel's
/// `lang:publish`, it never changes a translation that is there; run it again after an upgrade.
#[derive(clap::Parser)]
#[command(name = "backroom:lang:export")]
pub struct LangExportCommand {
    /// The panel (default: the default panel).
    #[arg(long)]
    panel: Option<String>,
    /// The language, such as `ru` or `pt_BR`.
    locale: String,
    /// Take translations from this file: a language file, or a catalog from before backroom used
    /// Laravel's language files.
    #[arg(long)]
    from: Option<std::path::PathBuf>,
    /// The file to add to (default: the language's file in the app's `lang` directory). What the
    /// panel already finds in its other files is left out.
    #[arg(long)]
    out: Option<std::path::PathBuf>,
    /// Add backroom's own texts too when it ships the language, to reword them.
    #[arg(long)]
    all: bool,
}

#[laravel::console::command]
impl LangExportCommand {
    async fn handle(self, console: &mut Console, registry: Inject<PanelRegistry>) -> laravel::Result<u8> {
        use crate::i18n::{catalog, tooling};

        let runtime = panel_of(&registry, self.panel.as_deref())?;
        match catalog::tag_of(&self.locale).as_deref() {
            None => {
                console.error(format!("`{}` isn't a language such as `ru` or `pt_BR`.", self.locale));
                return Ok(2);
            }
            Some("en") => {
                console.error("English is built in: export another language.");
                return Ok(2);
            }
            Some(_) => {}
        }
        let directory = laravel::config().app.base_path.join("lang");
        let sources = runtime.translation_sources(&directory);
        let found = sources
            .lines(&self.locale)
            .and_then(|(found, _)| Ok((found, sources.file(&self.locale)?)));
        let read = |path: &std::path::Path| match std::fs::read_to_string(path) {
            Ok(json) => Ok(Some(json)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.to_string()),
        };
        let named = |path: &std::path::Path, problem: String| format!("`{}` {problem}", path.display());
        let exported = found.and_then(|(found, own)| {
            let path = self
                .out
                .clone()
                .or(own)
                .unwrap_or_else(|| directory.join(format!("{}.json", self.locale)));
            let existing = match read(&path).map_err(|problem| named(&path, problem))? {
                Some(json) => tooling::entries(&json).map_err(|problem| named(&path, problem))?,
                None => tooling::Entries::new(),
            };
            let declared = crate::i18n::declared::declared(&runtime);
            // Panels may have shared the catalog `--from` names.
            let nouns = registry
                .iter()
                .flat_map(|panel| crate::i18n::declared::declared(panel).nouns)
                .collect();
            let (from, lost) = match &self.from {
                Some(from) => read(from)
                    .and_then(|json| json.ok_or_else(|| "doesn't exist".to_owned()))
                    .and_then(|json| tooling::translations(&json, &self.locale, &nouns))
                    .map_err(|problem| named(from, problem))?,
                None => Default::default(),
            };
            let export = tooling::Export {
                locale: &self.locale,
                existing,
                found: &found,
                from,
                all: self.all,
            };
            Ok((path, export.run(&declared), lost))
        });
        let (path, exported, lost) = match exported {
            Ok(exported) => exported,
            Err(problem) => {
                console.error(problem);
                return Ok(1);
            }
        };
        for text in lost {
            console.warn(format!("{text}."));
        }
        for key in &exported.kept {
            console.warn(format!(
                "`{key}`: the file already has another translation, which was kept."
            ));
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, &exported.text)?;
        let taken = match &self.from {
            Some(from) => format!("; {} translations taken from `{}`", exported.taken, from.display()),
            None => String::new(),
        };
        console.success(format!(
            "`{}`: {} entries added{taken}.",
            path.display(),
            exported.added
        ));
        Ok(0)
    }
}

/// Report each language's coverage: panel texts it lacks, problems in its files,
/// placeholders left out, plural forms missing a category, and the panel's declared texts with no
/// translation. Exits 1 when the languages don't boot, and with `--strict` when anything is missing.
#[derive(clap::Parser)]
#[command(name = "backroom:lang:check")]
pub struct LangCheckCommand {
    /// The panel (default: the default panel).
    #[arg(long)]
    panel: Option<String>,
    /// Check only this registered locale.
    locale: Option<String>,
    /// Fail when anything is missing.
    #[arg(long)]
    strict: bool,
}

#[laravel::console::command]
impl LangCheckCommand {
    async fn handle(self, console: &mut Console, registry: Inject<PanelRegistry>) -> laravel::Result<u8> {
        let runtime = panel_of(&registry, self.panel.as_deref())?;
        let languages = match runtime.language_sources() {
            Ok(languages) => languages,
            Err(error) => {
                console.error(format!("The panel's languages don't boot: {error}"));
                return Ok(1);
            }
        };
        let catalogs: Vec<&std::sync::Arc<crate::i18n::Catalog>> = match &self.locale {
            Some(locale) => match languages.catalog(locale) {
                Some(catalog) => vec![catalog],
                None => {
                    console.error(format!("`{locale}` isn't a registered language."));
                    return Ok(2);
                }
            },
            None => languages.catalogs().iter().collect(),
        };
        if catalogs.is_empty() {
            console.line("Only English is registered: nothing to check.");
            return Ok(0);
        }
        let declared = crate::i18n::declared::declared(&runtime);
        let mut missing = false;
        for catalog in catalogs {
            let report = crate::i18n::tooling::check(catalog, &declared);
            missing |= report.missing_anything();
            console.line(report.render().trim_end());
        }
        Ok(u8::from(self.strict && missing))
    }
}

/// Print a type's entry in the bundled API reference: its exact signatures and its section.
#[derive(clap::Parser)]
#[command(name = "backroom:docs")]
pub struct DocsCommand {
    /// A type, such as `Fields`, `DashboardBuilder` or `backroom::data::ValueCard`; none lists them.
    topic: Option<String>,
}

#[laravel::console::command]
impl DocsCommand {
    async fn handle(self, console: &mut Console) -> laravel::Result<u8> {
        let Some(topic) = self.topic else {
            console.line("Types in the reference (`backroom:docs <Type>` prints one):");
            console.line(crate::docs_lookup::topics().join(", "));
            console.line(format!(
                "The guides are in {} (`backroom:skills --docs-path`).",
                crate::skills::docs_dir().display()
            ));
            return Ok(0);
        };
        match crate::docs_lookup::entry(&topic) {
            Some(entry) => {
                console.line(entry.trim_end());
                Ok(0)
            }
            None => {
                console.error(format!(
                    "The reference doesn't name `{topic}`. Run `backroom:docs` for the types it covers."
                ));
                Ok(1)
            }
        }
    }
}

/// Install or update the `backroom` crate's bundled agent skills under `.agents/skills/`.
#[derive(clap::Parser)]
#[command(name = "backroom:skills")]
pub struct SkillsCommand {
    /// Target skills directory (defaults to `<APP_BASE_PATH>/.agents/skills`).
    #[arg(long)]
    dir: Option<std::path::PathBuf>,
    /// Check whether synced skills match the installed crate without writing (exits 1 if stale).
    #[arg(long)]
    check: bool,
    /// Print the absolute path to the installed `backroom` crate's bundled `docs/` directory and exit.
    #[arg(long)]
    docs_path: bool,
}

#[laravel::console::command]
impl SkillsCommand {
    async fn handle(self, console: &mut Console) -> laravel::Result<u8> {
        if self.docs_path {
            console.line(crate::skills::docs_dir().display().to_string());
            return Ok(0);
        }

        let custom_dir = self.dir.clone();
        let target = self
            .dir
            .unwrap_or_else(|| laravel::config().app.base_path.join(".agents/skills"));
        let report = crate::skills::sync(&target, self.check)
            .map_err(|error| laravel::Error::msg(format!("backroom:skills: {error}")))?;

        if self.check {
            if report.is_in_sync() {
                console.success(format!(
                    "Skills in `{}` are up to date (backroom {}).",
                    target.display(),
                    crate::skills::VERSION
                ));
                return Ok(0);
            }
            for path in &report.stale {
                console.error(format!("Out of date or missing: {}", path.display()));
            }
            match custom_dir {
                Some(dir) => console.line(format!(
                    "Run `backroom:skills --dir {}` to update them.",
                    shell_word(&dir.display().to_string())
                )),
                None => console.line("Run `backroom:skills` to update them."),
            }
            return Ok(1);
        }

        for path in &report.created {
            console.line(format!("  created   {}", path.display()));
        }
        for path in &report.updated {
            console.line(format!("  updated   {}", path.display()));
        }
        for path in &report.unchanged {
            console.line(format!("  unchanged {}", path.display()));
        }
        console.success(format!(
            "Synced backroom {} skills into `{}` ({} created, {} updated, {} unchanged).",
            crate::skills::VERSION,
            target.display(),
            report.created.len(),
            report.updated.len(),
            report.unchanged.len(),
        ));
        Ok(0)
    }
}

/// Write an element on the extension kit and its test, and keep the kit's copy beside the
/// extensions: without a tag, only the copy is brought up to date. With `--types`, write a
/// resource's TypeScript declarations instead.
#[derive(clap::Parser)]
#[command(name = "backroom:extension")]
pub struct ExtensionCommand {
    /// The element's tag, such as `acme-rating` (its extension id is `acme` unless `--extension`
    /// says); without one, only `_kit/` is synced.
    tag: Option<String>,
    /// The seam: `field`, `widget`, `page` or `shell`, `display` for a value, `form` for a form
    /// element, or `screen` for a resource's body.
    #[arg(long)]
    kind: Option<String>,
    /// The screen's body with `--kind screen`: `index`, `detail` or `form` (create and edit).
    #[arg(long)]
    mode: Option<String>,
    /// The extension's id (default: the tag's part before its first `-`).
    #[arg(long)]
    extension: Option<String>,
    /// The extensions directory (default: `<APP_BASE_PATH>/extensions`).
    #[arg(long)]
    dir: Option<std::path::PathBuf>,
    /// Check that `_kit/` (with `--types`, the types file) matches what this run would write,
    /// writing nothing (exits 1 if not); ignores the tag.
    #[arg(long)]
    check: bool,
    /// Write `<dir>/_types/<panel>/<resource>.d.ts`: the resource's values, actions, screens and
    /// form elements as TypeScript, from the panel's declarations.
    #[arg(long, value_name = "RESOURCE")]
    types: Option<String>,
    /// The panel whose declarations `--types` reads (needed when the app has several).
    #[arg(long)]
    panel: Option<String>,
}

#[laravel::console::command]
impl ExtensionCommand {
    async fn handle(self, console: &mut Console) -> laravel::Result<u8> {
        use crate::generate::extension::{self as generate, Generated};

        let dir = self
            .dir
            .clone()
            .unwrap_or_else(|| laravel::config().app.base_path.join("extensions"));
        if let Some(resource) = &self.types {
            if self.tag.is_some() || self.kind.is_some() || self.mode.is_some() || self.extension.is_some() {
                console.error("`--types` writes types only; generate the element in another run.");
                return Ok(2);
            }
            return self.write_types(console, &dir, resource).await;
        }
        if self.panel.is_some() {
            console.error("`--panel` goes with `--types`.");
            return Ok(2);
        }
        let names = match self.tag.as_deref() {
            Some(tag) if !self.check => match generate::names(
                tag,
                self.kind.as_deref(),
                self.mode.as_deref(),
                self.extension.as_deref(),
            ) {
                Ok(names) => Some(names),
                Err(message) => {
                    console.error(message);
                    return Ok(2);
                }
            },
            None if !self.check && (self.kind.is_some() || self.mode.is_some() || self.extension.is_some()) => {
                console.error("Give the element's tag.");
                return Ok(2);
            }
            _ => None,
        };
        let kit = match generate::kit_files() {
            Ok(kit) => kit,
            Err(generate::KitError::NotBuilt) => {
                console.error(
                    "The extension kit isn't built: in backroom's checkout run `cd ui && npm ci && npm run build`, then rebuild.",
                );
                return Ok(1);
            }
            Err(generate::KitError::Invalid(why)) => {
                console.error(format!("The extension kit's distribution manifest is invalid: {why}."));
                return Ok(1);
            }
        };
        let failed = |error: std::io::Error| laravel::Error::msg(format!("backroom:extension: {error}"));

        let Some(names) = names else {
            let report = generate::sync_kit(&dir, &kit, self.check).map_err(failed)?;
            if !self.check {
                for (change, paths) in [
                    (generate::Change::Created, &report.created),
                    (generate::Change::Updated, &report.updated),
                    (generate::Change::Unchanged, &report.unchanged),
                ] {
                    for path in paths {
                        console.line(format!("  {} {}", change.label(), path.display()));
                    }
                }
                return Ok(0);
            }
            if report.is_in_sync() {
                console.success(format!(
                    "The kit in `{}` is up to date (backroom {}).",
                    dir.join(generate::KIT_DIR).display(),
                    crate::skills::VERSION
                ));
                return Ok(0);
            }
            for path in &report.stale {
                console.error(format!("Out of date or missing: {}", path.display()));
            }
            match &self.dir {
                Some(custom) => console.line(format!(
                    "Run `backroom:extension --dir {}` to update it.",
                    shell_word(&custom.display().to_string())
                )),
                None => console.line("Run `backroom:extension` to update it."),
            }
            return Ok(1);
        };

        match generate::generate(&dir, &names, &kit).map_err(failed)? {
            Generated::Refused(existing) => {
                for path in &existing {
                    console.error(format!("`{}` already exists.", path.display()));
                }
                console.line("Nothing was written.");
                Ok(1)
            }
            Generated::Written { files, entry } => {
                for (change, path) in &files {
                    console.line(format!("  {} {}", change.label(), path.display()));
                }
                match entry {
                    Some(entry) if names.kind.lazy() => console.line(format!(
                        "Don't import `{}.js` from `{}`: it's a lazy entry of its own.",
                        names.tag,
                        entry.display()
                    )),
                    Some(entry) => {
                        console.line(format!("Add `import './{}.js'` to `{}`.", names.tag, entry.display()));
                    }
                    None => {}
                }
                for line in generate::instructions(&names) {
                    console.line(line);
                }
                Ok(0)
            }
        }
    }
}

impl ExtensionCommand {
    /// `--types`: the resource's declarations on the panel `--panel` names (or the only one), into
    /// `<dir>/_types/<panel>/<resource>.d.ts`, or (`--check`) compared with it.
    async fn write_types(&self, console: &mut Console, dir: &std::path::Path, slug: &str) -> laravel::Result<u8> {
        use crate::generate::types::{self, TypesError};

        let Ok(registry) = crate::panels::registry().await else {
            console.error("This app registers no panel, so there are no types to write.");
            return Ok(2);
        };
        let ids = registry.ids();
        let runtime = match self.panel.as_deref() {
            Some(id) => match registry.get(id) {
                Some(runtime) => runtime.clone(),
                None => {
                    console.error(format!("No panel `{id}`; the panels are: {}.", ids.join(", ")));
                    return Ok(2);
                }
            },
            None if ids.len() == 1 => registry.default_panel().clone(),
            None => {
                let listed: Vec<String> = ids.iter().map(|id| format!("`{id}`")).collect();
                console.error(format!(
                    "This app has panels {}: give `--panel` (types differ by panel).",
                    listed.join(", ")
                ));
                return Ok(2);
            }
        };
        let id = runtime.id().to_owned();
        if runtime.web_path().is_none() {
            console.error(format!("Panel `{id}` serves no SPA, so no extension runs there."));
            return Ok(2);
        }
        // The slug names the file under `_types/<panel>/`, sits in the file's first comment line
        // and in the import the alias prints: nothing path-like (a drive prefix such as `C:orders`
        // is a path on Windows), and no line break or control character.
        let drive = matches!(slug.as_bytes(), [letter, b':', ..] if letter.is_ascii_alphabetic());
        let breaks = slug
            .chars()
            .any(|c| c.is_control() || c == '\u{2028}' || c == '\u{2029}');
        if slug.is_empty()
            || slug.starts_with('.')
            || slug.contains(['/', '\\'])
            || slug.contains("..")
            || drive
            || breaks
        {
            console.error(format!(
                "The slug {slug:?} can't name a file under `_types/{id}/`: no path, drive prefix, \
                 line break or control character."
            ));
            return Ok(2);
        }
        let emitted = match types::emit(&runtime, slug) {
            Ok(emitted) => emitted,
            Err(TypesError::NoResource) => {
                console.error(format!("Panel `{id}` has no resource `{slug}`."));
                return Ok(2);
            }
        };
        let path = dir.join("_types").join(&id).join(format!("{slug}.d.ts"));
        let failed = |error: std::io::Error| {
            laravel::Error::msg(format!("backroom:extension: writing `{}`: {error}", path.display()))
        };
        let dir_word = self
            .dir
            .as_ref()
            .map(|custom| format!(" --dir {}", shell_word(&custom.display().to_string())))
            .unwrap_or_default();
        if self.check {
            if std::fs::read(&path).ok().as_deref() == Some(emitted.text.as_bytes()) {
                console.success(format!("`{}` is up to date.", path.display()));
                return Ok(0);
            }
            console.error(format!("Out of date or missing: {}", path.display()));
            console.line(format!(
                "Run `backroom:extension --types {} --panel {}{dir_word}` to update it.",
                shell_word(slug),
                shell_word(&id)
            ));
            return Ok(1);
        }
        let existed = std::fs::read(&path).ok();
        if existed.as_deref() != Some(emitted.text.as_bytes()) {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(failed)?;
            }
            std::fs::write(&path, &emitted.text).map_err(failed)?;
        }
        let change = match existed {
            None => crate::generate::extension::Change::Created,
            Some(old) if old == emitted.text.as_bytes() => crate::generate::extension::Change::Unchanged,
            Some(_) => crate::generate::extension::Change::Updated,
        };
        console.line(format!("  {} {}", change.label(), path.display()));
        match &emitted.alias {
            Some(alias) => {
                console.line("Type an element's spec with its alias, from `<dir>/<extension>/`:");
                // A JSON string is a JS string literal too: a quote in the slug can't end it.
                let from = serde_json::to_string(&format!("../_types/{id}/{slug}.js")).expect("a string serializes");
                console.line(format!("    /** @type {{import({from}).{alias}}} */"));
            }
            None => console.line(format!(
                "`{slug}` declares no form element or screen yet; these are its values and actions."
            )),
        }
        // The types import the kit's declarations: say so when `_kit/` is missing or older.
        if let Ok(kit) = crate::generate::extension::kit_files()
            && let Ok(report) = crate::generate::extension::sync_kit(dir, &kit, true)
            && !report.is_in_sync()
        {
            console.line(format!(
                "Run `backroom:extension{dir_word}` to refresh `_kit/`: the types import its declarations."
            ));
        }
        Ok(0)
    }
}

/// `word` as one POSIX shell word: as is when it holds only safe characters, else single-quoted
/// (a role or path with spaces or quotes still pastes as one argument).
pub(crate) fn shell_word(word: &str) -> String {
    let safe = |c: char| c.is_ascii_alphanumeric() || "@%+=:,./_-".contains(c);
    if !word.is_empty() && word.chars().all(safe) {
        return word.to_owned();
    }
    format!("'{}'", word.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::shell_word;

    #[test]
    fn shell_words_quote_only_what_needs_it() {
        assert_eq!(shell_word("human:editor,admin@web"), "human:editor,admin@web");
        assert_eq!(shell_word("human:o'brien"), r"'human:o'\''brien'");
        assert_eq!(shell_word("my snapshots/caps.json"), "'my snapshots/caps.json'");
        assert_eq!(shell_word(""), "''");
    }
}
