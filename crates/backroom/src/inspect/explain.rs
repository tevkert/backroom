//! `backroom:inspect --explain` and `--surfaces`: every decision about one actor on one resource,
//! each with the checks the deciding code made and the one that decided.
//!
//! Nothing here decides. Each decision runs the kernel's own traced function (the one requests run
//! with the no-op collector) and takes its verdict from that function's result; this module only
//! pairs the evidence with what it is about, and words what a hypothetical actor leaves open.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::PanelRuntime;
use crate::action::{ActionTarget, ApprovalPolicy, ErasedAction};
use crate::context::{Actor, ActorKind, AdminContext, BackroomError, BackroomResult, Surface};
use crate::explain::{Explain, Trace};
use crate::relations::EligibleOp;
use crate::resource::ErasedResource;
use crate::schema::{FieldDef, FieldType, ManyMode};
use crate::security::Op;
use crate::security::enforce::{self, Ability, AbilityOutcome};
use crate::tools::ToolOp;
use crate::wire::explain::{
    ActionStep, CheckKind, ExplainActor, ExplainCheck, ExplainDecision, ExplainReport, FieldAccess, OperationName,
    RelationOp, Subject, SurfaceCell, SurfaceRow, SurfacesReport, Verdict,
};

/// The surfaces `--surfaces` compares, in its columns' order: the snapshot's.
pub(crate) use crate::inspect::snapshot::SURFACES;

/// What to explain: whose decisions, on which surface, and against which record.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ExplainRequest {
    actor: Actor,
    hypothetical: bool,
    surface: Option<Surface>,
    record: Option<String>,
    trashed: bool,
}

impl ExplainRequest {
    /// A concrete actor's decisions (`--user`, `--token`).
    pub fn new(actor: Actor) -> Self {
        Self {
            actor,
            hypothetical: false,
            surface: None,
            record: None,
            trashed: false,
        }
    }

    /// A hypothetical actor's (`--kind`, `--role`): rules that depend on who it is stay
    /// conditional.
    pub fn hypothetical(actor: Actor) -> Self {
        Self {
            hypothetical: true,
            ..Self::new(actor)
        }
    }

    /// On `surface` instead of the actor's own.
    #[must_use]
    pub fn on(mut self, surface: Surface) -> Self {
        self.surface = Some(surface);
        self
    }

    /// With the per-record decisions checked against record `id`.
    #[must_use]
    pub fn record(mut self, id: impl Into<String>) -> Self {
        self.record = Some(id.into());
        self
    }

    /// With the record looked up in the trash, as `GET …/{id}?trashed=only` reads it: the `get`
    /// decision reads it there (the writes and relations still read the live row, as their routes
    /// do). It goes with [`ExplainRequest::record`], on a resource that soft-deletes.
    #[must_use]
    pub const fn trashed(mut self) -> Self {
        self.trashed = true;
        self
    }

    /// The surface the decisions are made on: the one asked for, else the actor's own
    /// ([`explain`] picks `api` over `web` on a panel without a web path).
    pub fn surface(&self) -> Surface {
        self.surface.unwrap_or_else(|| default_surface(&self.actor))
    }
}

/// The surface an actor's requests arrive through: `web` for a person, `mcp` for an agent, `api`
/// for a service. A token never reaches the session API, so a person's token is on `api`.
pub fn default_surface(actor: &Actor) -> Surface {
    match actor.kind {
        ActorKind::Human if actor.token_id.is_some() => Surface::Api,
        kind => crate::inspect::snapshot::ActorSpec::default_surface(kind),
    }
}

/// [`default_surface`] on `rt`: a panel without a web path has no session API, so a person's
/// requests there arrive over the Bearer API.
pub(crate) fn effective_default_surface(rt: &PanelRuntime, actor: &Actor) -> Surface {
    match default_surface(actor) {
        Surface::Web if rt.web_path().is_none() => Surface::Api,
        surface => surface,
    }
}

/// Every decision about the request's actor on resource (or page action owner) `slug`.
///
/// # Errors
///
/// `NotFound` for an unknown slug; a store's or a hook's error that the real code propagates.
pub async fn explain(rt: &PanelRuntime, slug: &str, request: &ExplainRequest) -> BackroomResult<ExplainReport> {
    let surface = request
        .surface
        .unwrap_or_else(|| effective_default_surface(rt, &request.actor));
    explain_on(rt, slug, request, surface, true).await
}

/// The decisions about the request's actor that differ across `web`, `api`, `mcp`, `cli` and
/// `app` (MCP tools aside).
///
/// # Errors
///
/// As [`explain`].
pub async fn explain_surfaces(
    rt: &PanelRuntime,
    slug: &str,
    request: &ExplainRequest,
) -> BackroomResult<SurfacesReport> {
    let mut reports = Vec::new();
    for surface in SURFACES {
        reports.push(Box::pin(explain_on(rt, slug, request, surface, false)).await?);
    }
    let res = rt.resource(slug).ok_or(BackroomError::NotFound)?.as_ref();
    // One universe: every subject any surface decides, in the resource's order.
    let mut subjects: Vec<Subject> = Vec::new();
    for report in &reports {
        for decision in &report.decisions {
            if !subjects.contains(&decision.subject) {
                subjects.push(decision.subject.clone());
            }
        }
    }
    subjects.sort_by_key(|subject| subject_rank(rt, res, subject));
    let mut rows = Vec::new();
    for subject in subjects {
        let cells: Vec<SurfaceCell> = reports
            .iter()
            .map(
                |report| match report.decisions.iter().find(|decision| decision.subject == subject) {
                    Some(decision) => SurfaceCell::Decided {
                        verdict: decision.verdict,
                        reason: decision
                            .reason
                            .and_then(|index| decision.checks.get(index as usize))
                            .cloned(),
                    },
                    None => SurfaceCell::Absent,
                },
            )
            .collect();
        if cells.windows(2).any(|pair| pair[0] != pair[1]) {
            rows.push(SurfaceRow { subject, cells });
        }
    }
    let first = reports.into_iter().next().ok_or(BackroomError::NotFound)?;
    Ok(SurfacesReport {
        version: 1,
        resource: first.resource,
        actor: first.actor,
        record: first.record,
        trashed: first.trashed,
        surfaces: SURFACES.to_vec(),
        rows,
    })
}

/// Where `subject` sorts among a resource's decisions: its kind, then its place in the resource.
fn subject_rank(rt: &PanelRuntime, res: &dyn ErasedResource, subject: &Subject) -> (u8, usize, u8) {
    let field = |name: &str| {
        res.fields()
            .iter()
            .position(|field| field.name == name)
            .unwrap_or(usize::MAX)
    };
    match subject {
        Subject::Operation { op } => (0, OperationName::ALL.iter().position(|each| each == op).unwrap_or(0), 0),
        Subject::Field { field: name, access } => (1, field(name), *access as u8),
        Subject::Action { action, step } => (
            2,
            res.actions()
                .iter()
                .position(|each| each.name() == action)
                .unwrap_or(usize::MAX),
            *step as u8,
        ),
        Subject::Relation { field: name, op } => (3, field(name), *op as u8),
        Subject::Related { tab } => match tab.strip_prefix("many.") {
            Some(name) => (4, res.related().len() + field(name), 0),
            None => (
                4,
                res.related()
                    .iter()
                    .position(|list| list.key() == *tab)
                    .unwrap_or(usize::MAX),
                0,
            ),
        },
        Subject::Tool { tool } => (
            5,
            rt.tools()
                .of(res.slug())
                .iter()
                .position(|each| each.name == *tool)
                .unwrap_or(usize::MAX),
            0,
        ),
    }
}

/// The context the decisions are made in.
fn context(rt: &PanelRuntime, request: &ExplainRequest, surface: Surface) -> AdminContext {
    let ctx = rt.context(request.actor.clone(), surface, "inspect");
    if request.hypothetical { ctx.symbolic() } else { ctx }
}

/// The report's actor.
fn report_actor(request: &ExplainRequest) -> ExplainActor {
    let actor = &request.actor;
    let mut roles = actor.roles.clone();
    roles.sort();
    roles.dedup();
    ExplainActor {
        kind: actor.kind,
        roles,
        access_mode: actor.access_mode,
        hypothetical: request.hypothetical,
        id: (!request.hypothetical).then(|| actor.id.clone()),
        claims: actor.claims.iter().map(|(name, _)| name.clone()).collect(),
    }
}

/// How the real code came out for one decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    /// Granted; `per_record`: whether the subject is decided per record (a scope leaves it open).
    Granted { per_record: bool },
    /// Refused.
    Denied,
    /// The real code failed.
    Failed,
}

impl Outcome {
    fn of<T>(result: &BackroomResult<T>, per_record: bool) -> Self {
        match result {
            Ok(_) => Self::Granted { per_record },
            Err(error) if error.is_forbidden() || matches!(error, BackroomError::NotFound) => Self::Denied,
            Err(_) => Self::Failed,
        }
    }

    fn granted(granted: bool, per_record: bool) -> Self {
        if granted {
            Self::Granted { per_record }
        } else {
            Self::Denied
        }
    }
}

/// The decisions of one report, as they are made.
struct Decisions {
    /// A hypothetical actor checked against a record: what an identity-dependent hook said there
    /// is evidence only.
    hypothetical_record: bool,
    list: Vec<ExplainDecision>,
}

impl Decisions {
    /// Adds the decision about `subject`: its verdict from `outcome`, its reason from the check
    /// that decided. `record_path`: the decision was checked against the record.
    fn push(&mut self, subject: Subject, outcome: Outcome, mut trace: Explain, record_path: bool) {
        let controlling_verdict = trace
            .controlling()
            .and_then(|index| trace.checks().get(index))
            .map(|check| check.verdict);
        let mut verdict = match outcome {
            Outcome::Failed => Verdict::Error,
            // A record a hypothetical rule's placeholder kept out is open, not refused.
            Outcome::Denied if controlling_verdict == Some(Verdict::Conditional) => Verdict::Conditional,
            Outcome::Denied => Verdict::Denied,
            Outcome::Granted { per_record } if per_record && controlling_verdict == Some(Verdict::Conditional) => {
                Verdict::Conditional
            }
            Outcome::Granted { .. } => Verdict::Allowed,
        };
        if self.hypothetical_record && record_path {
            verdict = hypothetical_record(&mut trace, verdict);
        }
        let reason = (verdict != Verdict::Allowed)
            .then(|| trace.controlling())
            .flatten()
            .and_then(|index| u32::try_from(index).ok());
        self.list.push(ExplainDecision {
            revision: None,
            subject,
            verdict,
            checks: trace.checks().iter().map(ExplainCheck::from).collect(),
            reason,
        });
    }
}

/// A hypothetical actor's record decision: an `access` hook's answer or `can_run`'s is evidence
/// only, since either may depend on who the actor is. Once the record path asked a hook, the
/// decision is open whatever the hook said, even when it kept a policy's refusal, unless something
/// failed: a hook on the deciding branch, or whatever check decided (the store, say), whether the
/// failure ended as an error or as a refusal. A failure is one for anyone. A refusal made before
/// any hook ran stands, and its trace holds no hook check.
fn hypothetical_record(trace: &mut Explain, verdict: Verdict) -> Verdict {
    if verdict == Verdict::Error {
        return verdict;
    }
    let is_hook = |check: &crate::explain::Check| check.kind == CheckKind::AccessHook;
    let checks = trace.checks();
    // The deciding branch: up to the deciding check, or the whole trace when nothing decided.
    let end = trace.controlling().map_or(checks.len(), |index| index + 1);
    let failed = |check: &crate::explain::Check| check.verdict == Verdict::Error;
    let deciding_failed = trace.controlling().is_some_and(|index| failed(&checks[index]));
    if deciding_failed || checks[..end].iter().any(|check| is_hook(check) && failed(check)) {
        return verdict;
    }
    // The hook that decided: the deciding check, else the last hook before it, else the hook that
    // kept the deciding refusal (it runs after the policy it was given).
    let hook = checks[..end]
        .iter()
        .rposition(is_hook)
        .or_else(|| checks.iter().position(is_hook));
    if let Some(hook) = hook {
        let said = checks[hook].detail.clone();
        let said = said.split(" (the policy").next().unwrap_or_default().to_owned();
        trace.decides(CheckKind::AccessHook, Verdict::Conditional, || {
            format!(
                "{said} for a hypothetical actor: the hook may depend on who the actor is; use `--user` or `--token` for a definitive answer"
            )
        });
        return Verdict::Conditional;
    }
    if verdict == Verdict::Conditional {
        return verdict;
    }
    // `can_run`'s answer, when it was called on the row the run loaded; a refusal made before it
    // (a role, an unreadable column) stands.
    let called =
        |detail: &str| detail.starts_with("`can_run` allows record") || detail.starts_with("`can_run` refused record");
    let Some(index) = trace
        .checks()
        .iter()
        .rposition(|check| check.kind == CheckKind::CanRun && called(&check.detail))
    else {
        return verdict;
    };
    if verdict != Verdict::Allowed && trace.controlling() != Some(index) {
        return verdict;
    }
    let said = verdict_name(trace.checks()[index].verdict);
    trace.decides(CheckKind::CanRun, Verdict::Conditional, || {
        format!("`can_run` said {said} for a hypothetical actor: use `--user` or `--token` for a definitive answer")
    });
    Verdict::Conditional
}

/// Every decision about the request's actor on `slug`, on `surface`; MCP tools only with `tools`.
async fn explain_on(
    rt: &PanelRuntime,
    slug: &str,
    request: &ExplainRequest,
    surface: Surface,
    tools: bool,
) -> BackroomResult<ExplainReport> {
    let res = rt.resource(slug).ok_or(BackroomError::NotFound)?.as_ref();
    if request.trashed {
        let refused = |message| Err(BackroomError::invalid_field("trashed", message));
        if request.record.is_none() {
            return refused(crate::i18n::msg!("rule.inspect_trashed_record"));
        }
        if res.page_owner().is_some() || res.store().soft_delete_column().is_none() {
            return refused(crate::i18n::msg!("refusal.no_trash"));
        }
    }
    let ctx = context(rt, request, surface);
    let record = request.record.as_deref();
    let mut decisions = Decisions {
        hypothetical_record: request.hypothetical && record.is_some(),
        list: Vec::new(),
    };
    let page = res.page_owner().map(str::to_owned);
    if page.is_none() {
        operations(rt, res, &ctx, record, request.trashed, &mut decisions).await?;
        fields(rt, res, &ctx, &mut decisions).await;
    }
    actions(rt, res, &ctx, record, &mut decisions).await?;
    if page.is_none() {
        relations(rt, res, &ctx, record, &mut decisions).await?;
        related(rt, res, &ctx, &mut decisions).await;
    }
    if tools && surface == Surface::Mcp {
        tool_decisions(rt, res, &ctx, &mut decisions).await?;
    }
    Ok(ExplainReport {
        version: 1,
        resource: res.slug().to_owned(),
        page,
        actor: report_actor(request),
        surface,
        record: record.map(str::to_owned),
        trashed: request.trashed,
        decisions: decisions.list,
    })
}

/// The nine CRUD operations.
async fn operations(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    record: Option<&str>,
    trashed: bool,
    decisions: &mut Decisions,
) -> BackroomResult<()> {
    let mut abilities: BTreeMap<u8, (AbilityOutcome, Explain)> = BTreeMap::new();
    enforce::abilities_traced(res, ctx, &mut |ability, outcome, trace: Explain| {
        abilities.insert(ability as u8, (outcome, trace));
    })
    .await;
    let mut ability = |which: Ability| abilities.remove(&(which as u8)).unwrap_or_default();
    let subject = |op: OperationName| Subject::Operation { op };

    // `list` and `export` are collection operations: a scope is the rows they show.
    let mut trace = Explain::default();
    let listed = enforce::authorize_traced(res, ctx, Op::List, false, &mut trace).await;
    decisions.push(subject(OperationName::List), Outcome::of(&listed, false), trace, false);

    let (get, get_trace) = ability(Ability::Get);
    match record {
        Some(id) => {
            let mut trace = Explain::default();
            let found = enforce::get_explained_traced(res, ctx, id, trashed, &mut trace).await;
            decisions.push(subject(OperationName::Get), Outcome::of(&found, false), trace, true);
        }
        None => decisions.push(
            subject(OperationName::Get),
            Outcome::granted(get.granted, true),
            get_trace,
            false,
        ),
    }

    let (create, create_trace) = ability(Ability::Create);
    decisions.push(
        subject(OperationName::Create),
        Outcome::granted(create.granted, false),
        create_trace,
        false,
    );

    // A delete the delegated actor's mode has its owner confirm, on a panel that can't take it.
    let confirming_owner = crate::approvals::delete_confirmer(res, &ctx.actor);
    for (which, op, name) in [
        (Ability::Update, Op::Update, OperationName::Update),
        (Ability::Delete, Op::Delete, OperationName::Delete),
    ] {
        let (outcome, mut trace) = ability(which);
        // A delete that waits for the owner, as the delete itself decides it: nobody can confirm
        // on a panel without a browser session, and only a store on the default connection holds
        // the request and the write in one transaction.
        let waits_for = confirming_owner.filter(|_| op == Op::Delete && outcome.granted);
        if waits_for.is_some() {
            if !crate::approvals::takes_confirmations(rt) {
                trace.decides(CheckKind::Approval, Verdict::Denied, || unconfirmable(ctx));
                decisions.push(subject(name), Outcome::Denied, trace, record.is_some());
                continue;
            }
            if !crate::approvals::holds_delete_request(res) {
                trace.decides(CheckKind::ActorMode, Verdict::Denied, || {
                    "the store can't hold a confirmation request".to_owned()
                });
                decisions.push(subject(name), Outcome::Denied, trace, record.is_some());
                continue;
            }
        }
        match record {
            Some(id) if outcome.granted => {
                // The write a client sends with the record's version, as the panel and MCP do.
                let mut reach = Explain::default();
                let reached = enforce::versioned_write_reaches(res, ctx, op, id, &mut reach).await;
                trace.absorb(&reach, true);
                let outcome = match reached {
                    Ok(true) if waits_for.is_some() => {
                        owner_confirms(&mut trace, ctx);
                        Outcome::granted(true, true)
                    }
                    Ok(reached) => Outcome::granted(reached, false),
                    Err(error) => Outcome::of::<()>(&Err(error), false),
                };
                decisions.push(subject(name), outcome, trace, true);
            }
            Some(_) => decisions.push(subject(name), Outcome::Denied, trace, true),
            None => {
                if waits_for.is_some() {
                    owner_confirms(&mut trace, ctx);
                }
                decisions.push(subject(name), Outcome::granted(outcome.granted, true), trace, false);
            }
        }
    }

    let (duplicate, duplicate_trace) = ability(Ability::Duplicate);
    decisions.push(
        subject(OperationName::Duplicate),
        Outcome::granted(duplicate.granted, true),
        duplicate_trace,
        false,
    );

    let mut trace = Explain::default();
    let exported = enforce::authorize_traced(res, ctx, Op::Export, false, &mut trace).await;
    decisions.push(
        subject(OperationName::Export),
        Outcome::of(&exported, false),
        trace,
        false,
    );

    for (op, name, builtin) in [
        (Op::Restore, OperationName::Restore, "@restore"),
        (Op::ForceDelete, OperationName::ForceDelete, "@force_delete"),
    ] {
        let action = res.action(builtin);
        let action = action.as_ref().map(|action| action.as_ref());
        match record {
            Some(id) => {
                let (granted, mut trace) = record_run(res, ctx, id, builtin, true).await?;
                // The run of the built-in action, approval and confirmation included.
                let outcome = match action.filter(|_| granted) {
                    Some(action) => match approval_and_queue(rt, action, ctx, &mut trace, false) {
                        Some(waits) => Outcome::granted(true, waits),
                        None => Outcome::Denied,
                    },
                    None => Outcome::granted(granted, false),
                };
                decisions.push(subject(name), outcome, trace, true);
            }
            None => {
                let mut trace = Explain::default();
                let found = enforce::authorize_traced(res, ctx, op.clone(), false, &mut trace).await;
                let outcome = match action {
                    _ if found.is_err() => Outcome::of(&found, true),
                    Some(action) => lifecycle_run(rt, res, action, ctx, &mut trace).await,
                    None => no_lifecycle_action(ctx, &op, builtin, &mut trace),
                };
                decisions.push(subject(name), outcome, trace, false);
            }
        }
    }
    Ok(())
}

/// A restore or permanent delete, granted by the policy, decided as its built-in action's run
/// is: the action offered to the actor (its gates, and `Get` on the targets in the trash), then
/// an organization approval or the owner's confirmation, which leaves it waiting, on a panel that
/// can take the confirmation.
async fn lifecycle_run(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    action: &dyn crate::action::ErasedAction,
    ctx: &AdminContext,
    trace: &mut Explain,
) -> Outcome {
    if !crate::approvals::action_available_traced(res, action, ctx, trace)
        .await
        .available
    {
        return Outcome::Denied;
    }
    // The wait decides unless a scope already leaves the decision to each record.
    let open = trace
        .controlling()
        .and_then(|index| trace.checks().get(index))
        .is_some_and(|check| check.verdict == Verdict::Conditional);
    match approval_and_queue(rt, action, ctx, trace, open) {
        Some(_) => Outcome::granted(true, true),
        None => Outcome::Denied,
    }
}

/// A restore or permanent delete the policy grants on a resource without its built-in action (no
/// trash): the policy's answer, as the plain report gives it, unless the actor's owner would have
/// to confirm it, which nothing can.
fn no_lifecycle_action(ctx: &AdminContext, op: &Op, builtin: &str, trace: &mut Explain) -> Outcome {
    let effect = if matches!(op, Op::Restore) {
        crate::action::SideEffect::Mutating
    } else {
        crate::action::SideEffect::Destructive
    };
    if crate::approvals::confirmation_owner(&ApprovalPolicy::None, &ctx.actor, effect).is_some() {
        trace.decides(CheckKind::Declaration, Verdict::Denied, || {
            format!("the resource has no record action `{builtin}`")
        });
        return Outcome::Denied;
    }
    Outcome::granted(true, true)
}

/// Whether `ctx`'s actor may run `name` on record `id` now, exactly as a run decides it, and the
/// trace of that decision. An action the run code never reaches (absent, or standalone) is
/// refused with why.
async fn record_run(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    id: &str,
    name: &str,
    trashed: bool,
) -> BackroomResult<(bool, Explain)> {
    let mut found = None;
    let actions = crate::approvals::record_actions_traced(
        res,
        ctx,
        id,
        &Value::Null,
        trashed,
        false,
        Some(name),
        &mut |action, trace: Explain| {
            if action == name {
                found = Some(trace);
            }
        },
    )
    .await?;
    let trace = found.unwrap_or_else(|| {
        let mut trace = Explain::default();
        trace.decides(CheckKind::Declaration, Verdict::Denied, || {
            format!("the resource has no record action `{name}`")
        });
        trace
    });
    Ok((matches!(actions.get(name), Some(None)), trace))
}

/// Each field the actor reads, or writes on create or update.
async fn fields(rt: &PanelRuntime, res: &dyn ErasedResource, ctx: &AdminContext, decisions: &mut Decisions) {
    let availability = crate::relations::availability_or_none(rt, ctx, res).await;
    for field in res.fields() {
        let mut read_trace = Explain::default();
        let read = if field.is_relation_derived() {
            let reads = availability.reads(&ctx.actor, field);
            if reads {
                read_trace.check(CheckKind::Relation, Verdict::Allowed, || {
                    format!("the actor has a read plan for `{}`", field.name)
                });
            } else {
                read_trace.decides(CheckKind::Relation, Verdict::Denied, || {
                    format!("the actor has no read plan for `{}`", field.name)
                });
            }
            reads
        } else {
            crate::security::can_read_field_traced(&ctx.actor, field, &mut read_trace)
        };
        // A relation-derived field the actor can't use isn't there for them.
        if !read && field.is_relation_derived() {
            continue;
        }
        let mut create_trace = Explain::default();
        let mut update_trace = Explain::default();
        let (create, update) =
            crate::inspect::write_flags_traced(rt, ctx, res, field, &mut create_trace, &mut update_trace).await;
        if !(read || create || update) {
            continue;
        }
        let subject = |access: FieldAccess| Subject::Field {
            field: field.name.clone(),
            access,
        };
        decisions.push(
            subject(FieldAccess::Read),
            Outcome::granted(read, false),
            read_trace,
            false,
        );
        decisions.push(
            subject(FieldAccess::Create),
            Outcome::granted(create, false),
            create_trace,
            false,
        );
        decisions.push(
            subject(FieldAccess::Update),
            Outcome::granted(update, false),
            update_trace,
            false,
        );
    }
}

/// Each action: whether it is offered, and whether it runs.
async fn actions(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    record: Option<&str>,
    decisions: &mut Decisions,
) -> BackroomResult<()> {
    // With a record, each record action's run is decided as a run decides it, in one pass per
    // trash mode (each pass reads `Get`'s scope once, as the run code does).
    let mut runs: BTreeMap<String, (Option<String>, Explain)> = BTreeMap::new();
    if let Some(id) = record {
        for trashed in [false, true] {
            let mut traces: BTreeMap<String, Explain> = BTreeMap::new();
            let answers = crate::approvals::record_actions_traced(
                res,
                ctx,
                id,
                &Value::Null,
                trashed,
                false,
                None,
                &mut |action, trace: Explain| {
                    traces.insert(action.to_owned(), trace);
                },
            )
            .await?;
            for (name, trace) in traces {
                let refusal = match answers.get(&name) {
                    Some(None) => None,
                    Some(Some(reason)) => Some(reason.clone()),
                    None => Some(String::new()),
                };
                runs.insert(name, (refusal, trace));
            }
        }
    }
    for action in res.actions() {
        let action = action.as_ref();
        let mut advertised = Explain::default();
        let available = crate::approvals::action_available_traced(res, action, ctx, &mut advertised).await;
        let subject = |step: ActionStep| Subject::Action {
            action: action.name().to_owned(),
            step,
        };
        let standalone = action.target() == ActionTarget::Standalone;
        let (mut granted, mut run, record_path) = match record {
            Some(_) if !standalone => match runs.remove(action.name()) {
                Some((refusal, trace)) => (refusal.is_none(), trace, true),
                None => {
                    let mut trace = Explain::default();
                    trace.decides(CheckKind::Declaration, Verdict::Denied, || {
                        "the run code doesn't reach this action on this record".to_owned()
                    });
                    (false, trace, true)
                }
            },
            Some(_) => {
                let mut trace = advertised.clone();
                trace.check(CheckKind::Declaration, Verdict::Allowed, || {
                    "the action runs on no records".to_owned()
                });
                (available.available, trace, false)
            }
            None => (available.available, advertised.clone(), false),
        };
        decisions.push(
            subject(ActionStep::Advertised),
            Outcome::granted(available.available, false),
            advertised,
            false,
        );
        let mut per_record = false;
        if granted {
            if !standalone && record.is_none() {
                per_record = available.scoped;
                if !available.scoped && !action.can_run_columns().is_empty() {
                    per_record = true;
                    run.decides(CheckKind::CanRun, Verdict::Conditional, || {
                        format!(
                            "`can_run` decides per record (reads {})",
                            action.can_run_columns().join(", ")
                        )
                    });
                }
            }
            match approval_and_queue(rt, action, ctx, &mut run, per_record) {
                Some(waits) => per_record |= waits,
                None => granted = false,
            }
        }
        decisions.push(
            subject(ActionStep::Run),
            Outcome::granted(granted, per_record),
            run,
            record_path,
        );
        if let Some(decision) = decisions.list.last_mut() {
            decision.revision = Some(crate::contract::revision(action));
        }
    }
    Ok(())
}

/// Records what a run of `action` waits for and where it runs; returns whether it waits (an
/// approval or the owner's confirmation), which leaves the run conditional. The wait controls when
/// nothing else already does. `None` when the run is refused: its owner would have to confirm it
/// on a panel that can't take a confirmation.
fn approval_and_queue(
    rt: &PanelRuntime,
    action: &dyn ErasedAction,
    ctx: &AdminContext,
    trace: &mut Explain,
    open: bool,
) -> Option<bool> {
    let policy = crate::approvals::approval_for(action, ctx);
    let owner = crate::approvals::confirmation_owner(&policy, &ctx.actor, action.side_effect());
    let waits = match (&policy, owner) {
        (
            ApprovalPolicy::Required {
                approver_roles,
                ttl_seconds,
            },
            _,
        ) => {
            let detail = || {
                format!(
                    "waits for approval by roles [{}] (within {ttl_seconds}s)",
                    approver_roles.join(", ")
                )
            };
            if open {
                trace.check(CheckKind::Approval, Verdict::Conditional, detail);
            } else {
                trace.decides(CheckKind::Approval, Verdict::Conditional, detail);
            }
            true
        }
        (_, Some(_)) if !crate::approvals::takes_confirmations(rt) => {
            trace.decides(CheckKind::Approval, Verdict::Denied, || unconfirmable(ctx));
            return None;
        }
        (_, Some(_)) => {
            let detail = || waits_for_owner(ctx);
            if open {
                trace.check(CheckKind::Approval, Verdict::Conditional, detail);
            } else {
                trace.decides(CheckKind::Approval, Verdict::Conditional, detail);
            }
            true
        }
        _ => {
            trace.check(CheckKind::Approval, Verdict::Allowed, || {
                "runs without approval".to_owned()
            });
            false
        }
    };
    match action.queue().filter(|_| action.builtin().is_none()) {
        Some(queue) => trace.check(CheckKind::Queue, Verdict::Allowed, || {
            format!("queued (timeout {}s)", queue.timeout_seconds)
        }),
        None => trace.check(CheckKind::Queue, Verdict::Allowed, || "runs in the request".to_owned()),
    }
    Some(waits)
}

/// Records that a write waits for the actor's owner to confirm it: the deciding check unless
/// something else already leaves the decision open.
fn owner_confirms(trace: &mut Explain, ctx: &AdminContext) {
    let open = trace
        .controlling()
        .and_then(|index| trace.checks().get(index))
        .is_some_and(|check| check.verdict == Verdict::Conditional);
    let detail = || waits_for_owner(ctx);
    if open {
        trace.check(CheckKind::Approval, Verdict::Conditional, detail);
    } else {
        trace.decides(CheckKind::Approval, Verdict::Conditional, detail);
    }
}

/// That a write waits for the actor's owner, named as an explanation names it.
fn waits_for_owner(ctx: &AdminContext) -> String {
    format!(
        "waits for {} to confirm (mode `{:?}`)",
        ctx.owner_label(),
        ctx.actor.access_mode
    )
}

/// Why a request the actor's owner must confirm is refused on a panel without a web path.
fn unconfirmable(ctx: &AdminContext) -> String {
    format!(
        "needs {} to confirm (mode `{:?}`), which this panel can't take",
        ctx.owner_label(),
        ctx.actor.access_mode
    )
}

/// Each field-mode many field's writes: on create, on update (`set`), and attaching.
async fn relations(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    record: Option<&str>,
    decisions: &mut Decisions,
) -> BackroomResult<()> {
    let many: Vec<&FieldDef> = res
        .fields()
        .iter()
        .filter(|field| matches!(&field.kind, FieldType::Many(many) if many.mode == ManyMode::Field))
        .collect();
    if many.is_empty() {
        return Ok(());
    }
    // With a record, `set` and `attach` are its affordances, on the row `get` reads.
    let mut per_parent: BTreeMap<String, (bool, bool, Explain, Explain)> = BTreeMap::new();
    let mut unread: Option<Explain> = None;
    if let Some(id) = record {
        let mut read = Explain::default();
        match enforce::get_unprojected_traced(res, ctx, id, &mut read).await {
            Ok(row) => {
                let availability = crate::relations::availability_or_none(rt, ctx, res).await;
                let mut traces: BTreeMap<String, (Explain, Explain)> = BTreeMap::new();
                let sidecar = crate::relations::affordances_traced(
                    rt,
                    ctx,
                    res,
                    &row,
                    &availability,
                    None,
                    &mut |field, set, attach| {
                        traces.insert(field.to_owned(), (set, attach));
                    },
                )
                .await?;
                for (name, (set, attach)) in traces {
                    let entry = sidecar.get(&name);
                    let flag =
                        |key: &str| entry.and_then(|entry| entry.get(key)).and_then(Value::as_bool) == Some(true);
                    per_parent.insert(name, (flag("can_edit"), flag("can_attach"), set, attach));
                }
            }
            Err(error) if error.is_forbidden() || matches!(error, BackroomError::NotFound) => unread = Some(read),
            Err(error) => return Err(error),
        }
    }
    for field in many {
        let subject = |op: RelationOp| Subject::Relation {
            field: field.name.clone(),
            op,
        };
        let mut create = Explain::default();
        let creates =
            crate::relations::gate_open_traced(rt, ctx, res, &field.name, EligibleOp::Create, &mut create).await;
        decisions.push(
            subject(RelationOp::Create),
            Outcome::granted(creates, false),
            create,
            false,
        );
        for (op, eligible) in [
            (RelationOp::Set, EligibleOp::Set),
            (RelationOp::Attach, EligibleOp::Attach),
        ] {
            match record {
                Some(_) => {
                    let (granted, trace) = match (&unread, per_parent.get(&field.name)) {
                        (Some(read), _) => (false, read.clone()),
                        (None, Some((edit, attach, set_trace, attach_trace))) => match op {
                            RelationOp::Set => (*edit, set_trace.clone()),
                            _ => (*attach, attach_trace.clone()),
                        },
                        (None, None) => {
                            let mut trace = Explain::default();
                            trace.decides(CheckKind::Relation, Verdict::Denied, || {
                                format!("the actor has no display plan for `{}`", field.name)
                            });
                            (false, trace)
                        }
                    };
                    decisions.push(subject(op), Outcome::granted(granted, false), trace, true);
                }
                None => {
                    let mut trace = Explain::default();
                    let open =
                        crate::relations::gate_open_traced(rt, ctx, res, &field.name, eligible, &mut trace).await;
                    decisions.push(subject(op), Outcome::granted(open, true), trace, false);
                }
            }
        }
    }
    Ok(())
}

/// Each declared related list, and each tab-mode many field's tab.
async fn related(rt: &PanelRuntime, res: &dyn ErasedResource, ctx: &AdminContext, decisions: &mut Decisions) {
    for list in res.related() {
        let mut trace = Explain::default();
        let outcome = match enforce::published_list_traced(rt, ctx, res, list, &mut trace).await {
            Ok(found) => Outcome::granted(found.is_some(), false),
            Err(error) => {
                trace.decides(CheckKind::Relation, Verdict::Denied, || {
                    format!("the tab couldn't be planned, so it's hidden: {error}")
                });
                Outcome::Denied
            }
        };
        decisions.push(Subject::Related { tab: list.key() }, outcome, trace, false);
    }
    let tabs: Vec<&FieldDef> = res
        .fields()
        .iter()
        .filter(|field| matches!(&field.kind, FieldType::Many(many) if many.mode == ManyMode::Tab))
        .collect();
    if tabs.is_empty() {
        return;
    }
    let availability = crate::relations::availability_or_none(rt, ctx, res).await;
    for field in tabs {
        let mut trace = Explain::default();
        let has = availability.has(&field.name);
        if has {
            trace.check(CheckKind::Relation, Verdict::Allowed, || {
                format!("the actor has a display plan for `{}`", field.name)
            });
        } else {
            trace.decides(CheckKind::Relation, Verdict::Denied, || {
                format!("the actor has no display plan for `{}`", field.name)
            });
        }
        decisions.push(
            Subject::Related {
                tab: format!("many.{}", field.name),
            },
            Outcome::granted(has, false),
            trace,
            false,
        );
    }
}

/// Each MCP tool the panel's registry gives the resource (or page owner).
async fn tool_decisions(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    decisions: &mut Decisions,
) -> BackroomResult<()> {
    let mut gates: Vec<(ToolOp, bool, Explain)> = Vec::new();
    let mut specs = Vec::new();
    let mut sink = |op: ToolOp, listed: bool, trace: Explain| gates.push((op, listed, trace));
    if res.page_owner().is_some() {
        crate::tools::page_action_tools_traced(rt, res, ctx, &mut specs, &mut sink).await?;
    } else {
        crate::tools::resource_tools_traced(rt, res, ctx, &mut specs, &mut sink).await?;
    }
    drop(sink);
    for tool in rt.tools().of(res.slug()) {
        let subject = Subject::Tool {
            tool: tool.name.clone(),
        };
        match gates.iter().position(|(op, ..)| *op == tool.op) {
            Some(index) => {
                let (_, listed, trace) = gates.remove(index);
                decisions.push(subject, Outcome::granted(listed, false), trace, false);
            }
            None => {
                let mut trace = Explain::default();
                trace.decides(CheckKind::Tool, Verdict::Denied, || {
                    "its builder leaves it out for the actor".to_owned()
                });
                decisions.push(subject, Outcome::Denied, trace, false);
            }
        }
    }
    Ok(())
}

/// The mark of a check's verdict in the text report.
fn mark(verdict: Verdict) -> char {
    match verdict {
        Verdict::Allowed => '+',
        Verdict::Denied => '-',
        Verdict::Conditional => '?',
        Verdict::Error => '!',
    }
}

/// A verdict as the text report prints it.
fn verdict_name(verdict: Verdict) -> &'static str {
    match verdict {
        Verdict::Allowed => "allowed",
        Verdict::Denied => "denied",
        Verdict::Conditional => "conditional",
        Verdict::Error => "error",
    }
}

/// A check kind as the text report prints it.
fn kind_name(kind: CheckKind) -> String {
    serde_json::to_value(kind)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// A subject as the text report prints it.
fn subject_name(subject: &Subject) -> String {
    match subject {
        Subject::Operation { op } => op.as_str().to_owned(),
        Subject::Field { field, access } => format!("field {field} {}", access_name(*access)),
        Subject::Action { action, step } => format!(
            "action {action} {}",
            match step {
                ActionStep::Advertised => "advertised",
                ActionStep::Run => "run",
            }
        ),
        Subject::Relation { field, op } => format!("relation {field} {}", relation_op_name(*op)),
        Subject::Related { tab } => format!("related {tab}"),
        Subject::Tool { tool } => format!("tool {tool}"),
    }
}

fn access_name(access: FieldAccess) -> &'static str {
    match access {
        FieldAccess::Read => "read",
        FieldAccess::Create => "create",
        FieldAccess::Update => "update",
    }
}

/// The report's first line: who, on what, where.
fn header(resource: &str, actor: &ExplainActor) -> String {
    let mode = match actor.access_mode {
        crate::AccessMode::Standard => " (standard)",
        _ => "",
    };
    format!(
        "{resource} as {} [{}]{mode}",
        crate::policy::kind_name(actor.kind),
        actor.roles.join(", ")
    )
}

/// A surface's name.
fn surface_name(surface: Surface) -> &'static str {
    surface.as_str()
}

/// A decision's controlling check, as `kind: detail`.
fn reason_text(decision: &ExplainDecision) -> Option<String> {
    decision
        .reason
        .and_then(|index| decision.checks.get(index as usize))
        .map(|check| format!("{}: {}", kind_name(check.kind), check.detail))
}

/// One line of the `--explain` text: a subject's decisions (`parts` names each when there are
/// several), what decided those that aren't `allowed`, then their checks.
struct Line<'a> {
    name: String,
    parts: Vec<(&'static str, &'a ExplainDecision)>,
}

impl Line<'_> {
    fn verdicts(&self) -> String {
        match self.parts.as_slice() {
            [(_, decision)] => verdict_name(decision.verdict).to_owned(),
            // Actions read "advertised allowed; run conditional"; fields and relations list
            // their verdicts in the section's order.
            parts if parts.iter().any(|(part, _)| *part == "advertised") => parts
                .iter()
                .map(|(part, decision)| format!("{part} {}", verdict_name(decision.verdict)))
                .collect::<Vec<_>>()
                .join("; "),
            parts => parts
                .iter()
                .map(|(_, decision)| verdict_name(decision.verdict))
                .collect::<Vec<_>>()
                .join(" / "),
        }
    }

    fn reasons(&self) -> String {
        let refused: Vec<&(&str, &ExplainDecision)> = self
            .parts
            .iter()
            .filter(|(_, decision)| decision.verdict != Verdict::Allowed)
            .collect();
        match refused.as_slice() {
            [] => String::new(),
            [(_, decision)] if self.parts.len() == 1 => reason_text(decision).unwrap_or_default(),
            // An action's run repeats what refused its advertisement: name it once.
            [(_, first), ..] if self.parts.iter().any(|(part, _)| *part == "advertised") => {
                reason_text(first).unwrap_or_default()
            }
            refused => refused
                .iter()
                .filter_map(|(part, decision)| reason_text(decision).map(|reason| format!("{part}: {reason}")))
                .collect::<Vec<_>>()
                .join("; "),
        }
    }
}

/// `--explain`'s text: the decisions in sections, each line with what decided it, and every check
/// of a decision that isn't `allowed` under it (`>` marks the one that decided).
pub fn render_explain(report: &ExplainReport) -> String {
    use std::fmt::Write;

    let mut out = header(&report.resource, &report.actor);
    let _ = write!(out, " on {}", surface_name(report.surface));
    if report.actor.hypothetical {
        out.push_str(" (hypothetical)");
    }
    out.push('\n');
    if let Some(record) = &report.record {
        let _ = writeln!(
            out,
            "record {record}{}",
            if report.trashed { " (in the trash)" } else { "" }
        );
    }
    let mut sections: Vec<(&str, Vec<Line<'_>>)> = vec![
        ("Operations", Vec::new()),
        ("Fields (read / create / update)", Vec::new()),
        ("Actions", Vec::new()),
        ("Relations (create / set / attach)", Vec::new()),
        ("Related", Vec::new()),
        ("Tools", Vec::new()),
    ];
    for decision in &report.decisions {
        let (section, name, part) = match &decision.subject {
            Subject::Operation { op } => (0, op.as_str().to_owned(), ""),
            Subject::Field { field, access } => (1, field.clone(), access_name(*access)),
            Subject::Action { action, step } => (
                2,
                action.clone(),
                match step {
                    ActionStep::Advertised => "advertised",
                    ActionStep::Run => "run",
                },
            ),
            Subject::Relation { field, op } => (3, field.clone(), relation_op_name(*op)),
            Subject::Related { tab } => (4, tab.clone(), ""),
            Subject::Tool { tool } => (5, tool.clone(), ""),
        };
        let lines = &mut sections[section].1;
        match lines.last_mut() {
            Some(line) if line.name == name && !part.is_empty() => line.parts.push((part, decision)),
            _ => lines.push(Line {
                name,
                parts: vec![(part, decision)],
            }),
        }
    }
    for (title, lines) in &sections {
        if lines.is_empty() {
            continue;
        }
        let _ = write!(out, "\n{title}\n");
        let names = lines.iter().map(|line| line.name.len()).max().unwrap_or(0);
        let verdicts: Vec<String> = lines.iter().map(Line::verdicts).collect();
        let width = verdicts.iter().map(String::len).max().unwrap_or(0);
        for (line, verdict) in lines.iter().zip(&verdicts) {
            let mut reasons = line.reasons();
            if let Some(revision) = line.parts.iter().find_map(|(_, d)| d.revision) {
                if !reasons.is_empty() {
                    reasons.push(' ');
                }
                let _ = write!(reasons, "[revision {revision}]");
            }
            let text = format!("  {:names$}  {verdict:width$}  {reasons}", line.name);
            let _ = writeln!(out, "{}", text.trim_end());
            for (part, decision) in &line.parts {
                if decision.verdict == Verdict::Allowed {
                    continue;
                }
                if line.parts.len() > 1 {
                    let _ = writeln!(out, "    {part}");
                }
                for (index, check) in decision.checks.iter().enumerate() {
                    let decided = if decision.reason == u32::try_from(index).ok() {
                        '>'
                    } else {
                        ' '
                    };
                    let _ = writeln!(
                        out,
                        "     {decided}{} {}: {}",
                        mark(check.verdict),
                        kind_name(check.kind),
                        check.detail
                    );
                }
            }
        }
    }
    out
}

fn relation_op_name(op: RelationOp) -> &'static str {
    match op {
        RelationOp::Create => "create",
        RelationOp::Set => "set",
        RelationOp::Attach => "attach",
    }
}

/// `--surfaces`' text: the decisions that differ, one column per surface.
pub fn render_surfaces(report: &SurfacesReport) -> String {
    use std::fmt::Write;

    let mut out = header(&report.resource, &report.actor);
    out.push_str(": decisions that differ across surfaces\n");
    if let Some(record) = &report.record {
        let _ = writeln!(
            out,
            "record {record}{}",
            if report.trashed { " (in the trash)" } else { "" }
        );
    }
    if report.rows.is_empty() {
        out.push_str("No decision differs across surfaces.\n");
        return out;
    }
    let width = report
        .rows
        .iter()
        .map(|row| subject_name(&row.subject).len())
        .max()
        .unwrap_or(0);
    let mut line = format!("  {:width$}", "");
    for surface in &report.surfaces {
        let _ = write!(line, "  {:11}", surface_name(*surface));
    }
    let _ = writeln!(out, "{}", line.trim_end());
    for row in &report.rows {
        let mut line = format!("  {:width$}", subject_name(&row.subject));
        let mut reasons: Vec<(String, &ExplainCheck)> = Vec::new();
        for (surface, cell) in report.surfaces.iter().zip(&row.cells) {
            let text = match cell {
                SurfaceCell::Decided { verdict, reason } => {
                    if let Some(reason) = reason {
                        match reasons.iter_mut().find(|(_, check)| *check == reason) {
                            Some((names, _)) => {
                                names.push_str(", ");
                                names.push_str(surface_name(*surface));
                            }
                            None => reasons.push((surface_name(*surface).to_owned(), reason)),
                        }
                    }
                    verdict_name(*verdict)
                }
                SurfaceCell::Absent => "absent",
            };
            let _ = write!(line, "  {text:11}");
        }
        for (names, reason) in reasons {
            let _ = write!(line, "  {names}: {}: {}", kind_name(reason.kind), reason.detail);
        }
        let _ = writeln!(out, "{}", line.trim_end());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tokens_default_surface_is_never_the_session_api() {
        let mut person = Actor::human("1");
        assert_eq!(default_surface(&person), Surface::Web);
        person.token_id = Some("t".into());
        assert_eq!(default_surface(&person), Surface::Api);
        assert_eq!(default_surface(&Actor::agent("a")), Surface::Mcp);
        assert_eq!(default_surface(&Actor::service("s")), Surface::Api);
    }
}
