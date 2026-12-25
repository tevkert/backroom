//! Stable projections. A missing column disables only the scans that depend on it.
//! Decode individual work items separately so one damaged payload cannot hide its neighbours.

use std::collections::BTreeSet;
use std::panic::AssertUnwindSafe;

use futures::FutureExt;
use laravel::db::{self, FromRow, Row, col};
use laravel::time::Timestamp;
use serde_json::Value;

use super::{Finding, PanelRegistry, Report};
use crate::action::ApprovalPolicy;
use crate::approvals::{self, Grant};
use crate::context::{ActorKind, AdminContext, BackroomError, BackroomResult, Surface};
use crate::contract::{self, Contract, Verdict};
use crate::files::{action_upload, ledger};
use crate::import::{self, request};
use crate::{PanelRuntime, lifecycle, runs};

const APPROVALS: &str = "backroom_approvals";
const RUNS: &str = "backroom_runs";
const COMMON: &[&str] = &["id", "panel", "resource_slug", "action_name", "status"];
const REQUEST: &[&str] = &[
    "contract_json",
    "requested_by_kind",
    "requested_by_id",
    "requested_token_id",
    "tenant",
    "surface",
    "trace_id",
    "locale",
];
const APPROVAL: &[&str] = &["expires_at", "target_ids", "confirm_by_id", "approver_roles"];
const QUEUED: &[&str] = &[
    "start_by",
    "target_ids_json",
    "grant_kind",
    "approval_id",
    "approver_roles_json",
];
const CHECK: &[&str] = &[
    "contract_json",
    "requested_by_kind",
    "finished_at",
    "input_json",
    "result_json",
];
const BINDING: &[&str] = &[
    "id",
    "panel",
    "resource",
    "record_key",
    "target",
    "purpose",
    "status",
    "purge_after",
];

const TOKEN: &[&str] = &[
    "id",
    "panel",
    "actor_kind",
    "roles",
    "on_behalf_of",
    "expires_at",
    "revoked_at",
];
/// Column names that mean a stored credential, compared whole and lower-cased.
const SECRETS: &[&str] = &[
    "password",
    "password_hash",
    "passwd",
    "secret",
    "secret_key",
    "api_key",
    "access_token",
    "refresh_token",
    "private_key",
    "signing_key",
    "otp_secret",
    "totp_secret",
    "recovery_codes",
];

type Columns = BTreeSet<String>;

async fn columns(table: &str) -> laravel::Result<Columns> {
    let connection = db::default_connection()?;
    if !connection.schema().has_table(table).await? {
        return Ok(Columns::new());
    }
    Ok(connection
        .schema()
        .columns(table)
        .await?
        .into_iter()
        .map(|c| c.name)
        .collect())
}

fn covers(columns: &Columns, required: &[&str]) -> bool {
    required.iter().all(|c| columns.contains(*c))
}

#[derive(FromRow)]
struct Requester {
    requested_by_kind: ActorKind,
    requested_by_id: String,
    requested_token_id: Option<String>,
    tenant: Option<String>,
    surface: Option<Surface>,
    trace_id: Option<String>,
    locale: Option<String>,
}

struct Request {
    who: Requester,
    count: usize,
    grant: Grant,
    // Pending imports compare the stored roles even when the grant
    // itself only records that this is an owner's confirmation.
    confirmation_roles: Option<Vec<String>>,
    approval_id: Option<String>,
}

impl Request {
    fn read(row: &Row, approval: bool) -> laravel::Result<Self> {
        let who = Requester::from_row(row)?;
        let mut confirmation_roles = None;
        let (ids, grant, approval_id) = if approval {
            let ids: db::Json<Vec<String>> = row.try_get("target_ids")?;
            let roles: db::Json<Vec<String>> = row.try_get("approver_roles")?;
            let owner: Option<String> = row.try_get("confirm_by_id")?;
            confirmation_roles = owner.as_ref().map(|_| roles.0.clone());
            let grant = Grant::pending(owner.as_deref(), roles.0);
            (ids.0, grant, None)
        } else {
            let ids = serde_json::from_str::<Vec<String>>(&row.try_get::<String>("target_ids_json")?)?;
            let roles = row
                .try_get::<Option<String>>("approver_roles_json")?
                .map(|s| serde_json::from_str(&s))
                .transpose()?;
            let approval_id: Option<String> = row.try_get("approval_id")?;
            let kind: String = row.try_get("grant_kind")?;
            if !matches!(kind.as_str(), "approval" | "confirmation" | "none") || who.surface.is_none() {
                return Err(laravel::abort_with(422, "Invalid grant metadata"));
            }
            let grant = runs::stored_grant(&kind, approval_id.as_deref(), roles);
            (ids, grant, approval_id)
        };
        Ok(Self {
            who,
            count: ids.len(),
            grant,
            confirmation_roles,
            approval_id,
        })
    }
}

#[derive(FromRow)]
pub(super) struct Item {
    id: String,
    pub(super) panel: String,
    #[db(rename = "resource_slug")]
    pub(super) resource: String,
    #[db(rename = "action_name")]
    pub(super) action: String,
}

struct Scan<'a> {
    registry: &'a PanelRegistry,
    panel: Option<&'a str>,
    now: Timestamp,
    approvals: Columns,
    runs: Columns,
    uploads: Columns,
    tokens: Columns,
    report: Report,
}

pub(super) async fn scan(registry: &PanelRegistry, panel: Option<&str>) -> laravel::Result<Option<Report>> {
    if panel.is_some_and(|id| !crate::panels::is_valid_id(id)) {
        return Ok(None);
    }
    let mut scan = Scan {
        registry,
        panel,
        now: crate::clock::timestamp(),
        approvals: columns(APPROVALS).await?,
        runs: columns(RUNS).await?,
        uploads: columns(ledger::TABLE).await?,
        tokens: columns(crate::security::tokens::TABLE).await?,
        report: Report::default(),
    };
    if let Some(id) = panel
        && registry.get(id).is_none()
        && scan.approvals.contains("panel")
        && scan.runs.contains("panel")
        && !db::table(APPROVALS)
            .filter(col("panel").eq(id.to_owned()))
            .exists()
            .await?
        && !db::table(RUNS).filter(col("panel").eq(id.to_owned())).exists().await?
    {
        return Ok(None);
    }
    // On a database without the circuit breaker's columns, tokens are read without them, so a
    // requester still resolves.
    let legacy = !covers(&scan.tokens, &crate::guardrails::TRIP_COLUMNS);
    scan.secrets();
    scan.bots().await?;
    let kinds = async {
        for kind in ["approval", "queued", "running", "import_check"] {
            scan.kind(kind).await?;
        }
        Ok::<(), laravel::Error>(())
    };
    if legacy {
        crate::security::tokens::with_legacy_columns(kinds).await?;
    } else {
        kinds.await?;
    }
    Ok(Some(scan.report))
}

// A binding belongs to one exact panel, resource, run and sealed upload.
type Binding = (String, String, String, String);

enum Outcome {
    Assessed(Finding),
    Unreadable,
    MissingColumn,
}

impl Scan<'_> {
    /// Fields named like a credential that agents can read.
    fn secrets(&mut self) {
        for rt in self
            .registry
            .iter()
            .filter(|rt| self.panel.is_none_or(|id| id == rt.id()))
        {
            for res in rt.resources() {
                for field in res.fields() {
                    if !field.is_agent_hidden() && SECRETS.contains(&field.name.to_lowercase().as_str()) {
                        self.report
                            .note("field", rt.id(), res.slug(), &field.name, "unprotected_secret_field");
                    }
                }
            }
        }
    }

    /// Live tokens of agents and services that act for nobody and hold an admin role: the
    /// candidate refuses them.
    async fn bots(&mut self) -> laravel::Result<()> {
        if !covers(&self.tokens, TOKEN) {
            self.report.migration_required.insert("token");
            return Ok(());
        }
        let mut last: Option<String> = None;
        loop {
            let mut query = db::table(crate::security::tokens::TABLE)
                .select(["id", "panel", "roles"])
                .filter(
                    col("on_behalf_of").is_null()
                        & col("actor_kind").ne("human")
                        & col("revoked_at").is_null()
                        & (col("expires_at").is_null() | col("expires_at").gt(self.now)),
                )
                .use_write_connection();
            if let Some(panel) = self.panel {
                query = query.filter(col("panel").eq(panel.to_owned()));
            }
            if let Some(id) = last {
                query = query.filter(col("id").gt(id));
            }
            let rows = query.order_by(col("id").asc()).limit(128).into_query().select().await?;
            last = rows.last().map(|row| row.try_get::<String>("id")).transpose()?;
            if rows.is_empty() {
                return Ok(());
            }
            for row in &rows {
                let (id, panel): (String, String) = (row.try_get("id")?, row.try_get("panel")?);
                // Another panel's token acts nowhere here, and a comparison may ignore case.
                let Some(rt) = self
                    .registry
                    .get(&panel)
                    .filter(|_| self.panel.is_none_or(|only| only == panel))
                else {
                    continue;
                };
                match row.try_get::<db::Json<Vec<String>>>("roles") {
                    Ok(roles) if roles.0.iter().any(|role| rt.admin_roles().contains(role)) => {
                        self.report.note("token", &panel, "tokens", &id, "bot_admin_role");
                    }
                    Ok(_) => {}
                    Err(_) => self.report.unreadable += 1,
                }
            }
        }
    }

    async fn kind(&mut self, kind: &'static str) -> laravel::Result<()> {
        let mut fields = COMMON.to_vec();
        let (table, available, filter) = match kind {
            "approval" => {
                fields.extend(REQUEST);
                fields.extend(APPROVAL);
                (
                    APPROVALS,
                    &self.approvals,
                    col("status").eq("pending") & col("expires_at").gt(self.now),
                )
            }
            "queued" => {
                fields.extend(REQUEST);
                fields.extend(QUEUED);
                (RUNS, &self.runs, col("status").eq("queued"))
            }
            "running" => (RUNS, &self.runs, col("status").eq("running")),
            _ => {
                fields.extend(CHECK);
                (
                    RUNS,
                    &self.runs,
                    col("status").eq("succeeded") & col("action_name").eq(import::CHECK),
                )
            }
        };
        if !covers(available, &fields) || (kind == "import_check" && !covers(&self.uploads, BINDING)) {
            self.report.migration_required.insert(kind);
            return Ok(());
        }
        let mut last = None;
        loop {
            let mut query = db::table(table)
                .select(fields.clone())
                .filter(filter.clone())
                .use_write_connection();
            if let Some(panel) = self.panel {
                query = query.filter(col("panel").eq(panel.to_owned()));
            }
            if let Some(id) = last {
                query = query.filter(col("id").gt(id));
            }
            let rows = query.order_by(col("id").asc()).limit(128).into_query().select().await?;
            let items = rows.iter().map(Item::from_row).collect::<laravel::Result<Vec<_>>>()?;
            last = items.last().map(|item| item.id.clone());
            if items.is_empty() {
                break;
            }
            let bindings = if kind == "import_check" {
                let keys: Vec<_> = items.iter().map(|item| action_upload::run_key(&item.id)).collect();
                db::table(ledger::TABLE)
                    .select(["panel", "resource", "record_key", "id"])
                    .use_write_connection()
                    .filter(
                        col("panel").is_in(
                            items
                                .iter()
                                .map(|item| item.panel.clone())
                                .collect::<BTreeSet<_>>()
                                .into_iter()
                                .collect::<Vec<_>>(),
                        ) & col("record_key").is_in(keys)
                            & col("target").eq(import::file_target())
                            & col("purpose").eq(ledger::purpose::ACTION_INPUT)
                            & col("status").eq(ledger::status::ATTACHED)
                            & col("purge_after").gt(self.now),
                    )
                    .get::<Binding>()
                    .await?
            } else {
                Vec::new()
            };
            for (item, row) in items.iter().zip(&rows) {
                if self.panel.is_some_and(|id| id != item.panel) {
                    continue;
                }
                // Liveness comes before decoding. A consumed check's report and an
                // expired run's target list are irrelevant to the deployment.
                let outcome = match kind {
                    "running" => Outcome::Assessed(Finding::new("running")),
                    "import_check" => match self.check(item, row, &bindings) {
                        Ok(None) => continue,
                        Ok(Some(finding)) => Outcome::Assessed(finding),
                        Err(_) => Outcome::Unreadable,
                    },
                    "queued" => match row.try_get::<Timestamp>("start_by") {
                        Ok(by) if by <= self.now => Outcome::Assessed(Finding::new("start_expired")),
                        Ok(_) => self.request(item, row, false).await?,
                        Err(_) => Outcome::Unreadable,
                    },
                    _ => self.request(item, row, true).await?,
                };
                match outcome {
                    Outcome::Assessed(finding) => self.report.add(kind, item, finding),
                    Outcome::Unreadable => self.report.unreadable += 1,
                    Outcome::MissingColumn => {
                        self.report.migration_required.insert(kind);
                    }
                }
            }
        }
        Ok(())
    }

    async fn request(&self, item: &Item, row: &Row, approval: bool) -> laravel::Result<Outcome> {
        let (Ok(mut req), Ok(contract)) = (
            Request::read(row, approval),
            row.try_get::<Option<String>>("contract_json"),
        ) else {
            return Ok(Outcome::Unreadable);
        };
        let stored = contract.as_deref();
        let Some(rt) = self.registry.get(&item.panel) else {
            return Ok(Outcome::Assessed(Finding::new("panel_removed")));
        };
        let Some(res) = rt.resource(&item.resource).map(AsRef::as_ref) else {
            return Ok(Outcome::Assessed(Finding::new("resource_removed")));
        };
        let delete = approval && item.action == lifecycle::DELETE;
        let action = if delete {
            lifecycle::delete_request(res.store().soft_delete_column().is_none())
        } else if let Some(action) = res.action(&item.action) {
            action.as_ref()
        } else {
            return Ok(Outcome::Assessed(Finding::new("action_removed")));
        };
        let verdict = if delete {
            contract::compare(stored, &Contract::current(res, action))
        } else {
            contract::assess(res, action, req.count, req.who.requested_by_kind, stored)
        };
        if verdict != Verdict::Same {
            return Ok(drift(verdict, stored).map_or(Outcome::Unreadable, Outcome::Assessed));
        }
        let ctx = match resolve(requester_context(rt, req.who)).await {
            Ok(ctx) => ctx,
            Err(outcome) => return Ok(outcome),
        };
        if let Grant::Approval(roles @ None) = &mut req.grant
            && let Some(id) = req.approval_id
        {
            if !covers(&self.approvals, &["id", "panel", "approver_roles"]) {
                return Ok(Outcome::MissingColumn);
            }
            let fallback = db::table(APPROVALS)
                .select(["approver_roles"])
                .use_write_connection()
                .filter(col("panel").eq(item.panel.clone()) & col("id").eq(id))
                .first::<Roles>()
                .await?;
            if let Some(Roles(value)) = fallback {
                let Some(value) = value else {
                    return Ok(Outcome::Unreadable);
                };
                *roles = Some(value);
            }
        }
        let mut settings = Vec::new();
        if action.import_stage() == Some(import::ImportStage::Commit) {
            let (table, columns, column) = if approval {
                (APPROVALS, &self.approvals, "input")
            } else {
                (RUNS, &self.runs, "input_json")
            };
            if !columns.contains(column) {
                return Ok(Outcome::MissingColumn);
            }
            let input = db::table(table)
                .select([column])
                .use_write_connection()
                .filter(col("panel").eq(item.panel.clone()) & col("id").eq(item.id.clone()))
                .first::<Input>()
                .await?;
            let Some(Input(Some(input))) = input else {
                return Ok(Outcome::Unreadable);
            };
            let granted = match &req.grant {
                Grant::Approval(roles) => roles.as_deref(),
                Grant::Confirmation => req.confirmation_roles.as_deref(),
                Grant::None => None,
            };
            match import::policy_outgrown(res, &input, granted) {
                Ok(true) => {
                    return Ok(Outcome::Assessed(Finding(
                        contract::LIMITS,
                        vec!["approval_above", "approval"],
                    )));
                }
                Err(_) => return Ok(Outcome::Unreadable),
                Ok(false) => {}
            }
            let (Ok((_, ticket)), Ok(config)) = (request::Ticket::of_input(&input), request::config_of(res)) else {
                return Ok(Outcome::Unreadable);
            };
            settings = request::settings_changes(rt, res, config, ctx.actor.kind, &ticket);
            if approval && !settings.is_empty() {
                return Ok(Outcome::Assessed(Finding("settings_changed", settings)));
            }
        }
        let outcome = match resolve(approvals::grant_problem(action, &ctx, &req.grant)).await {
            Ok(Some(problem)) => Finding(problem.code(), vec!["approval"]),
            Ok(None) if !settings.is_empty() => Finding("settings_changed", settings),
            Ok(None) => Finding::new("compatible"),
            Err(outcome) => return Ok(outcome),
        };
        Ok(Outcome::Assessed(outcome))
    }

    fn check(&self, item: &Item, row: &Row, bindings: &[Binding]) -> laravel::Result<Option<Finding>> {
        let key = action_upload::run_key(&item.id);
        let mut held = bindings
            .iter()
            .filter(|(panel, res, run, _)| panel == &item.panel && res == &item.resource && run == &key)
            .peekable();
        if held.peek().is_none() {
            return Ok(None);
        }
        let finished: Option<Timestamp> = row.try_get("finished_at")?;
        let panel = self.registry.get(&item.panel);
        let resource = panel.and_then(|rt| rt.resource(&item.resource)).map(AsRef::as_ref);
        let config = resource.and_then(|r| r.import_config());
        if let Some(config) = config
            && request::check_expired(config, finished, self.now)
        {
            return Ok(None);
        }
        let input: String = row.try_get("input_json")?;
        let input_json: Value = serde_json::from_str(&input)?;
        let id = input_json
            .get("file")
            .and_then(|f| f.get(action_upload::SEALED_KEY))
            .and_then(Value::as_str)
            .ok_or_else(|| laravel::Error::msg("Missing sealed file"))?;
        if !held.any(|(_, _, _, file)| file == id) {
            return Ok(None);
        }
        let result: Option<String> = row.try_get("result_json")?;
        let report = request::check_report(result.as_deref())?;
        if report.would_write == 0 {
            return Ok(None);
        }
        let Some(rt) = panel else {
            return Ok(Some(Finding::new("panel_removed")));
        };
        let Some(res) = resource else {
            return Ok(Some(Finding::new("resource_removed")));
        };
        let (Some(config), Some(action)) = (config, res.action(import::CHECK)) else {
            return Ok(Some(Finding::new("action_removed")));
        };
        let contract: Option<String> = row.try_get("contract_json")?;
        let stored = contract.as_deref();
        let verdict = contract::compare(stored, &Contract::current(res, action.as_ref()));
        if verdict != Verdict::Same {
            return drift(verdict, stored)
                .map(Some)
                .ok_or_else(|| laravel::Error::msg("Unreadable contract"));
        }
        let kind: ActorKind = row.try_get("requested_by_kind")?;
        let (ticket, policy) = request::checked_ticket(config, report, &input)?;
        let changes = request::settings_changes(rt, res, config, kind, &ticket);
        Ok(Some(if !changes.is_empty() {
            Finding("settings_changed", changes)
        } else if matches!(policy, ApprovalPolicy::Required { .. }) {
            Finding("needs_approval", vec!["approval_above"])
        } else {
            Finding::new("compatible")
        }))
    }
}

struct Roles(Option<Vec<String>>);
impl FromRow for Roles {
    fn from_row(row: &Row) -> laravel::Result<Self> {
        Ok(Self(row.try_get::<db::Json<Vec<String>>>(0).ok().map(|roles| roles.0)))
    }
}

struct Input(Option<Value>);
impl FromRow for Input {
    fn from_row(row: &Row) -> laravel::Result<Self> {
        Ok(Self(if row.column_names().contains(&"input") {
            row.try_get("input").ok()
        } else {
            row.try_get::<String>("input_json")
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())
        }))
    }
}

// A refusal already stops this work at runtime. A failed or panicking
// resolver leaves its status unknown, so strict mode must block.
async fn resolve<T>(work: impl Future<Output = BackroomResult<T>>) -> Result<T, Outcome> {
    match AssertUnwindSafe(work).catch_unwind().await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error))
            if error.is_forbidden() || matches!(error, BackroomError::NotFound | BackroomError::Unauthenticated) =>
        {
            Err(Outcome::Assessed(Finding::new("already_stale")))
        }
        _ => Err(Outcome::Unreadable),
    }
}

async fn requester_context(rt: &PanelRuntime, who: Requester) -> BackroomResult<AdminContext> {
    let actor = runs::reload_requester(
        rt,
        &runs::StoredRequester {
            kind: who.requested_by_kind,
            id: &who.requested_by_id,
            token_id: who.requested_token_id.as_deref(),
            tenant: who.tenant.as_deref(),
        },
    )
    .await?;
    Ok(rt.stored_context(
        actor,
        who.surface.unwrap_or(Surface::System),
        who.trace_id.unwrap_or_default(),
        who.locale.as_deref(),
    ))
}

fn drift(verdict: Verdict, stored: Option<&str>) -> Option<Finding> {
    match verdict {
        Verdict::Missing
            if stored.is_some_and(|s| !matches!(serde_json::from_str::<Value>(s), Ok(Value::Object(_)))) =>
        {
            None
        }
        Verdict::Missing => Some(Finding::new("already_stale")),
        Verdict::Changed(names) => Some(Finding(
            contract::CHANGED,
            contract::COMPARED
                .into_iter()
                .filter(|key| names.iter().any(|name| name == key))
                .collect(),
        )),
        Verdict::Limits(names) => Some(Finding(
            contract::LIMITS,
            ["freshness", "max_targets"]
                .into_iter()
                .filter(|key| names.iter().any(|name| name == key))
                .collect(),
        )),
        Verdict::Same => Some(Finding::new("compatible")),
    }
}
