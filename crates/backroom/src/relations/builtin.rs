//! The relation built-ins: `@attach.<rel>` / `@detach.<rel>`, one pair per writable
//! many field, run through the `RequestChecks` like `@restore`.
//!
//! - **Declared** at resource build ([`actions`]): `ActionTarget::Single`, input `{ "ids": [..] }`
//!   (1–100 keys typed as the target key), an empty `Placement` (the SPA reaches them from the many
//!   tab and the field editor only), `Mutating`, or `Destructive` for a detach on a pivot whose
//!   join row holds data. Their names and labels are interned once ([`intern`]), so `action.rs`'s
//!   `&'static str` accessors stay as they are.
//! - **Step 1** (authorize): `S`'s `Update` (in `authorize_action`, as any built-in's operation),
//!   then [`authorize_traced`], the many field's one write gate (`relations::eligible`).
//! - **Step 2** (validate canonically): [`canonical`] types each key as the target key binds it,
//!   deduplicates and sorts them; the request hash covers that form.
//! - **Step 3** (replay) is the action pipeline's, unchanged: it comes before everything below.
//! - **Step 4**: [`ready`] (`503` in both modes), then [`run`] or [`dry_run`]: the parent under
//!   `Get` ∩ `Update` (the masking `404`), `plan_change` (`422`), the no-op branch, and admission
//!   ([`Admission`]): the write in one root transaction with the ledger claim, or (with the
//!   approvals step) an approval of the actionable delta.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use futures::future::BoxFuture;
use serde_json::{Map, Value, json};

use super::change::{self, ChangePlan, Delta, many_decl, text, unavailable};
use super::eligible::eligible;
use super::plan::EligibleOp;
use super::sql::{self, KeyKind};
use super::{Declared, DeclaredKind};
use crate::PanelRuntime;
use crate::action::{ActionResponse, ActionTarget, ApprovalPolicy, ErasedAction, Placement, SideEffect};
use crate::approvals::{
    self, ActionOutcome, ActionRequest, DryApproval, DryRun, DryTargets, LedgerKey, Mode, Receipt, RequestChecks,
};
use crate::audit;
use crate::context::{AdminContext, BackroomError, BackroomResult};
use crate::i18n::msg;
use crate::lifecycle::{Builtin, BuiltinOp};
use crate::resource::{ErasedResource, Row};
use crate::schema::FieldDef;
use crate::schema::profile::ProfileError;
use crate::security::can_read_field;
use crate::security::enforce::{key_text, retry_root, transaction};

/// The most keys one request names.
pub(crate) const MAX_IDS: usize = 100;

/// One relation built-in of one resource.
pub(crate) struct RelationBuiltin {
    op: BuiltinOp,
    name: &'static str,
    label: &'static str,
    description: &'static str,
    side_effect: SideEffect,
    schema: Value,
    /// The relation's approval rule, resolved when the panel is built.
    rule: Option<super::approval::Rule>,
}

/// `text`, leaked once: names and labels are a bounded set (one pair per writable relation), and a
/// panel built again (as tests do) reuses them.
fn intern(text: String) -> &'static str {
    static INTERNED: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let mut interned = INTERNED.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(found) = interned.get(text.as_str()) {
        return found;
    }
    let leaked: &'static str = Box::leak(text.into_boxed_str());
    interned.insert(leaked);
    leaked
}

/// The relation built-ins of a resource's declarations (`fields` are its field definitions): an
/// `@attach.<rel>` / `@detach.<rel>` pair for each writable many field, in declaration order.
pub(crate) fn actions<'a>(
    declared: impl IntoIterator<Item = &'a Declared>,
    fields: &[FieldDef],
) -> Vec<Arc<dyn ErasedAction>> {
    let mut actions: Vec<Arc<dyn ErasedAction>> = Vec::new();
    for declared in declared {
        let DeclaredKind::Many(many) = &declared.kind else {
            continue;
        };
        if !many.writable {
            continue;
        }
        let relation = declared.field;
        let label = fields
            .iter()
            .find(|field| field.name == relation)
            .map_or_else(|| relation.to_owned(), |field| field.label.clone());
        let integer = many.relation.related.integer_key;
        let holds_data = many.relation.facts.as_deref().is_some_and(|facts| {
            super::approval::holds_data(
                &facts.columns,
                [facts.parent_column, facts.related_column],
                [facts.created_at, facts.updated_at],
            )
        });
        let rule = super::approval::Rule::resolve(&many.approval);
        for attach in [true, false] {
            let (op, verb, side_effect) = if attach {
                (BuiltinOp::Attach { relation }, "attach", SideEffect::Mutating)
            } else {
                let effect = if holds_data {
                    SideEffect::Destructive
                } else {
                    SideEffect::Mutating
                };
                (BuiltinOp::Detach { relation }, "detach", effect)
            };
            let description = if attach {
                format!("Links {label} to one record.")
            } else {
                format!("Unlinks {label} from one record.")
            };
            actions.push(Arc::new(RelationBuiltin {
                op,
                name: intern(format!("@{verb}.{relation}")),
                label: intern(format!(
                    "{} {}",
                    if attach { "Attach" } else { "Detach" },
                    label.to_lowercase()
                )),
                description: intern(description),
                side_effect,
                schema: input_schema(&label, verb, integer),
                rule: rule.clone(),
            }));
        }
    }
    actions
}

/// The input `{ "ids": [..] }`: 1–100 keys, integers for an integer target key, else strings.
fn input_schema(label: &str, verb: &str, integer: bool) -> Value {
    json!({
        "type": "object",
        "properties": {
            "ids": {
                "type": "array",
                "items": { "type": if integer { "integer" } else { "string" } },
                "minItems": 1,
                "maxItems": MAX_IDS,
                "description": format!("Keys of {label} to {verb}.")
            }
        },
        "required": ["ids"],
        "additionalProperties": false
    })
}

impl ErasedAction for RelationBuiltin {
    fn name(&self) -> &'static str {
        self.name
    }

    fn label(&self) -> &'static str {
        self.label
    }

    fn description(&self) -> &'static str {
        self.description
    }

    fn side_effect(&self) -> SideEffect {
        self.side_effect
    }

    /// `Required` when the relation's rule holds this actor's requests.
    fn approval(&self, ctx: &AdminContext) -> ApprovalPolicy {
        super::approval::policy_of(self.rule.as_ref(), ctx)
    }

    /// A rule that can hold a person's request (bots-only rules wait for agents only).
    fn may_require_approval(&self) -> bool {
        self.rule.as_ref().is_some_and(|rule| !rule.bots_only)
    }

    fn allowed_roles(&self) -> &'static [&'static str] {
        &[]
    }

    fn input_schema(&self) -> Result<&Value, &ProfileError> {
        Ok(&self.schema)
    }

    fn target(&self) -> ActionTarget {
        ActionTarget::Single
    }

    /// None: the SPA offers them from the many tab and the field editor, never as buttons.
    fn placement(&self) -> Placement {
        Placement::default()
    }

    fn confirm_text(&self) -> Option<&'static str> {
        None
    }

    fn confirm_button(&self) -> Option<&'static str> {
        None
    }

    fn primary(&self) -> bool {
        false
    }

    fn can_run_columns(&self) -> &'static [&'static str] {
        &[]
    }

    fn can_run(&self, _: &AdminContext, _: &Row) -> Option<crate::action::Refusal> {
        None
    }

    fn preview_columns(&self) -> &'static [&'static str] {
        &[]
    }

    fn preview(&self, _: &AdminContext, _: &Row, _: &Value) -> Option<Value> {
        None
    }

    fn max_targets(&self) -> usize {
        1
    }

    fn run_json<'a>(
        &'a self,
        _: &'a AdminContext,
        _: Vec<String>,
        _: Value,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async {
            Err(BackroomError::Internal(
                "relation built-ins run through relations::apply".to_owned(),
            ))
        })
    }

    fn builtin(&self) -> Option<Builtin> {
        Some(Builtin {
            op: self.op,
            event: match self.op {
                BuiltinOp::Attach { .. } => super::project::ATTACHED,
                _ => super::project::DETACHED,
            },
        })
    }
}

/// The many field of a relation built-in, if `builtin` is one.
pub(crate) fn relation_of(builtin: Option<Builtin>) -> Option<&'static str> {
    builtin.and_then(|builtin| builtin.op.relation())
}

/// Step 1, after `S`'s `Update`: the write gate for `relation` (the field writable for the actor,
/// `T`'s `List` and `Get`, `T`'s key readable). `403` "You can't change Tags." otherwise.
///
/// # Errors
///
/// As above, or a plan's error.
///
/// The gate's checks are recorded into `trace`.
pub(crate) async fn authorize_traced<T: crate::explain::Trace>(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    relation: &str,
    trace: &mut T,
) -> BackroomResult<()> {
    let rt = ctx.runtime().await?;
    match Box::pin(super::eligible::eligible_traced(
        &rt,
        ctx,
        res,
        relation,
        EligibleOp::Attach,
        trace,
    ))
    .await?
    {
        Some(_) => Ok(()),
        None => Err(BackroomError::Forbidden(msg!(
            "refusal.change_field",
            field = crate::i18n::app(res.field(relation).map_or(relation, |field| field.label.as_str()))
        ))),
    }
}

/// Step 2: the canonical form of a relation built-in's request (`None` for any other action, or
/// an input whose shape the schema check refuses next: not a list of numbers and strings, or more
/// than [`MAX_IDS`] keys as sent, before duplicates collapse): each key as the target key binds it
/// (`"3"` is `3` for an integer key), deduplicated and sorted. The request hash covers this form,
/// so `[7, 3, 3]` and `[3, 7]` are one request. The idempotency key's length is the `evaluate`
/// check (1–128 characters on every `Mode::Run`), as for any action.
///
/// # Errors
///
/// A key that can't be a target key (`"x"` for an integer key): the shape's `422` on `ids`, apart
/// from the unavailable key's.
pub(crate) fn canonical(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    builtin: Option<Builtin>,
    request: &ActionRequest,
) -> BackroomResult<Option<ActionRequest>> {
    let Some(relation) = relation_of(builtin) else {
        return Ok(None);
    };
    let Some(target) = many_decl(rt, res, relation)
        .ok()
        .and_then(|decl| rt.resource(decl.target()))
    else {
        return Ok(None);
    };
    let kind = KeyKind::of(target.as_ref());
    let Some(Value::Array(ids)) = request.input.get("ids") else {
        return Ok(None);
    };
    if ids.len() > MAX_IDS || !ids.iter().all(|id| id.is_number() || id.is_string()) {
        return Ok(None);
    }
    let mut seen = BTreeSet::new();
    let mut keys = Vec::with_capacity(ids.len());
    for id in ids {
        let key =
            change::bound(kind, id).ok_or_else(|| BackroomError::invalid_field("ids", change::unbindable(kind)))?;
        if seen.insert(text(&key)) {
            keys.push(key);
        }
    }
    keys.sort_by(order);
    let mut canonical = request.clone();
    canonical.input["ids"] = Value::Array(keys);
    Ok(Some(canonical))
}

/// Keys in order: numbers ascending, then texts.
fn order(a: &Value, b: &Value) -> std::cmp::Ordering {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => match (x.as_i64(), y.as_i64()) {
            (Some(x), Some(y)) => x.cmp(&y),
            _ => x
                .as_f64()
                .unwrap_or_default()
                .total_cmp(&y.as_f64().unwrap_or_default()),
        },
        (Value::Number(_), _) => std::cmp::Ordering::Less,
        (_, Value::Number(_)) => std::cmp::Ordering::Greater,
        _ => text(a).cmp(&text(b)),
    }
}

/// Step 4's first check: `relation`'s pivot is ready, in both modes (`503 unavailable` while it
/// isn't verified).
///
/// # Errors
///
/// As above.
pub(crate) async fn ready(rt: &PanelRuntime, res: &dyn ErasedResource, relation: &str) -> BackroomResult<()> {
    Box::pin(super::ready(rt, many_decl(rt, res, relation)?)).await
}

/// The delta a relation built-in's (canonical) input asks for.
fn delta(op: BuiltinOp, input: &Value) -> Delta {
    let ids = input["ids"].as_array().cloned().unwrap_or_default();
    match op {
        BuiltinOp::Attach { .. } => Delta {
            add: ids,
            remove: Vec::new(),
        },
        _ => Delta {
            add: Vec::new(),
            remove: ids,
        },
    }
}

/// What the checked request acts on: the built-in, its relation and its delta.
fn parts(checks: &RequestChecks<'_>) -> BackroomResult<(BuiltinOp, &'static str, Delta)> {
    let builtin = checks
        .builtin
        .ok_or_else(|| BackroomError::Internal("not a relation built-in".to_owned()))?;
    let relation = builtin
        .op
        .relation()
        .ok_or_else(|| BackroomError::Internal("not a relation built-in".to_owned()))?;
    Ok((builtin.op, relation, delta(builtin.op, &checks.request.input)))
}

/// `plan_change` on the parent `key`, with the unavailable key's `422` on `ids` (one body for every
/// reason, as field deltas give it on the field).
async fn planned(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    key: &Value,
    relation: &str,
    delta: &Delta,
    mode: Mode,
) -> BackroomResult<ChangePlan> {
    let plan = Box::pin(change::plan_change(
        rt,
        ctx,
        res,
        Some(key),
        relation,
        delta,
        EligibleOp::Attach,
        mode,
    ))
    .await;
    plan.map_err(|error| on_ids(relation, error))
}

/// The unavailable key's `422` on `relation`, as `ids` (the one body at
/// preflight and under the lock), and so is a key into another tenant; any other error
/// as it is.
fn on_ids(relation: &str, error: BackroomError) -> BackroomError {
    let foreign = msg!("rule.relation_invalid");
    for message in [unavailable(), foreign] {
        if let BackroomError::Validation { fields, .. } = &error
            && fields.len() == 1
            && fields
                .get(relation)
                .is_some_and(|messages| messages.iter().all(|sent| *sent == message))
        {
            return BackroomError::invalid_field("ids", message);
        }
    }
    error
}

/// The parent's key in its state row.
fn parent_key(res: &dyn ErasedResource, row: &Value) -> BackroomResult<Value> {
    row.get(res.id_field())
        .filter(|key| !key.is_null())
        .cloned()
        .ok_or(BackroomError::NotFound)
}

/// `error`, with a refusal audited as the request's `denied` row (`Mode::Run` only).
async fn denied(ctx: &AdminContext, checks: &RequestChecks<'_>, error: BackroomError) -> BackroomError {
    if error.is_forbidden() {
        audit::record_denied(ctx, checks.denied()).await;
    }
    error
}

/// How an actionable relation request is admitted. **The admission seam**:
/// The approvals step gives relation built-ins approval rules (`RelationBuiltin::approval`), and
/// [`run`] then routes `Approval` to a request that freezes the actionable delta
/// (`ChangePlan.add` / `remove`) and claims `approval:<id>` in the transaction that inserts it.
pub(crate) enum Admission {
    /// Written now, in one root transaction with the ledger claim.
    Immediate,
    /// Waits for one of `approver_roles`.
    Approval {
        /// Who may decide.
        approver_roles: Vec<String>,
        /// How long the request waits.
        ttl_seconds: u64,
    },
}

impl Admission {
    /// The admission today's policy gives a checked request.
    pub(crate) fn of(checks: &RequestChecks<'_>) -> Self {
        match &checks.policy {
            ApprovalPolicy::None => Self::Immediate,
            ApprovalPolicy::Required {
                approver_roles,
                ttl_seconds,
            } => Self::Approval {
                approver_roles: approver_roles.clone(),
                ttl_seconds: *ttl_seconds,
            },
        }
    }
}

/// After a `Mode::Run` replay lookup that found nothing: the parent under `Get` ∩
/// `Update` (the masking `404`; a request that waits for approval reuses the parent `RequestChecks`
/// selected), the plan (`422` for an unavailable key), the no-op branch (`200` with nothing
/// written, audited, approved or claimed), then admission.
///
/// A keyed request that ends here without a claim (a preflight or planning error, or a no-op)
/// first looks its key up again: a same-key winner that committed meanwhile answers instead, as
/// its replay, and no `denied` row is written (as the `run_now` answers
/// its loser).
///
/// # Errors
///
/// As above, or the write's error.
pub(crate) async fn run(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    checks: &RequestChecks<'_>,
) -> BackroomResult<ActionOutcome> {
    let res = checks.res;
    let (_, relation, delta) = parts(checks)?;
    #[cfg(feature = "testing")]
    crate::testing::relation_point(crate::testing::RelationPoint::BeforePlan).await;
    let preflight = async {
        // `RequestChecks` already selected the parent of a request that
        // waits for approval.
        let rows = match &checks.rows {
            Some(rows) => rows.clone(),
            None => checks.load(false).await?,
        };
        let parent = rows.first().ok_or(BackroomError::NotFound)?;
        let key = parent_key(res, parent)?;
        let plan = planned(rt, &checks.target_ctx, res, &key, relation, &delta, Mode::Run).await?;
        // A request never waits for approval on a link into another tenant.
        if matches!(Admission::of(checks), Admission::Approval { .. }) {
            crate::tenancy::check_targets(rt, ctx, res, parent, relation, &plan.add)
                .await
                .map_err(|error| on_ids(relation, error))?;
        }
        Ok::<_, BackroomError>((rows, key, plan))
    };
    let (rows, key, plan) = match preflight.await {
        Ok(checked) => checked,
        Err(error) => {
            if let Some(replayed) = winner(ctx, checks).await {
                return replayed;
            }
            return Err(denied(ctx, checks, error).await);
        }
    };
    if plan.add.is_empty() && plan.remove.is_empty() {
        if let Some(replayed) = winner(ctx, checks).await {
            return replayed;
        }
        return reply(rt, ctx, res, &key, relation, &plan).await;
    }
    match Admission::of(checks) {
        Admission::Immediate => immediate(rt, ctx, checks, relation, &delta).await,
        // The request freezes its actionable delta only (no no-ops, no unavailable keys).
        Admission::Approval {
            approver_roles,
            ttl_seconds,
        } => {
            // The request is what the caller pays for: every link its frozen change adds or
            // removes, as an immediate write would.
            let links = (plan.add.len() + plan.remove.len()) as u64;
            crate::guardrails::meter(format!("rel:{}.{relation}:{key}", res.slug()), 0, links).await?;
            let frozen = super::approval::Frozen {
                relation: relation.to_owned(),
                delta: Delta {
                    add: plan.add,
                    remove: plan.remove,
                },
            };
            Box::pin(approvals::request_relation_approval(
                rt,
                ctx,
                checks,
                rows,
                frozen,
                approver_roles,
                ttl_seconds,
            ))
            .await
        }
    }
}

/// The immediate write: one root transaction on the default connection that locks the parent
/// first, on every dialect (`sql::lock_source_row`: SQLite's writer lock, or `SELECT … FOR UPDATE`
/// on PostgreSQL and MySQL), claims the request's key through the claim
/// helper before it reads anything (a lost claim rolls back and answers the
/// winner's receipt), then evaluates the action scope as `authorize_action` answers it in this
/// attempt and reads the parent again with a row lock under `Get` and that scope (a deny is
/// `403`, a parent outside it the masking `404`), applies the delta (re-planned under the locks)
/// with its hooks and audit rows, and settles the claim as `done:<audit id>` (`done` when the plan
/// under the locks changed nothing). The claim and the pivot rows commit together, and an error
/// before the write rolls the claim back.
///
/// **One retry loop**: `retry_root!` runs this root again on `Busy` (3 attempts) and once more on a
/// relation race. The pre-body claim wait in `run_now` (`Busy` before
/// the body retried with backoff for up to 5 s) never wraps this root, since a relation built-in
/// leaves `run_action` before `run_now`. None is needed: the root takes SQLite's writer lock before
/// its first read, so a concurrent request with the same key waits in SQLite's busy timeout rather
/// than failing a read-to-write upgrade. A keyed request that fails (the attempts run out, or any
/// error) answers the winner's receipt if one committed (`ledger_find`, then `lost_claim`), as other
/// keyed actions do, with no `denied` row.
///
/// A reply whose projection fails after the commit is a successful, redacted one.
async fn immediate(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    checks: &RequestChecks<'_>,
    relation: &str,
    delta: &Delta,
) -> BackroomResult<ActionOutcome> {
    let res = checks.res;
    let decl = many_decl(rt, res, relation)?;
    let ledger = checks.ledger_key();
    let id = Value::String(checks.request.target_ids.first().cloned().unwrap_or_default());
    let connection = Some(res.store().db_connection().unwrap_or(None));
    #[cfg(feature = "testing")]
    crate::testing::relation_point(crate::testing::RelationPoint::BeforeRoot).await;
    let result = retry_root!(
        None::<&str>,
        true,
        transaction(connection, async || {
            // The parent lock first, on every dialect.
            Box::pin(sql::lock_source_row(decl, KeyKind::of(res), &id)).await?;
            #[cfg(feature = "testing")]
            crate::testing::relation_point(crate::testing::RelationPoint::AfterParentLock).await;
            // The key first, before anything is read.
            let claim_id = match &ledger {
                Some(key) => Some(claim(key, &checks.request_hash).await?),
                None => None,
            };
            let rows = Box::pin(locked_parent(checks)).await?;
            let parent = rows.first().ok_or(BackroomError::NotFound)?;
            let (change, audit_id) = Box::pin(change::apply_audited(
                rt,
                &checks.target_ctx,
                res,
                parent,
                relation,
                delta,
                EligibleOp::Attach,
            ))
            .await
            .map_err(|error| on_ids(relation, error))?;
            if let (Some(key), Some(claim_id)) = (&ledger, &claim_id) {
                settle(key, claim_id, audit_id).await?;
            }
            Ok((parent_key(res, parent)?, change))
        })
        .await
    );
    match result {
        Ok((key, change)) => Ok(committed(rt, ctx, res, &key, relation, &change).await),
        Err(error) => {
            if let Some(key) = &ledger {
                // A concurrent request with this key won the claim: answer as its replay.
                let lost = matches!(&error, BackroomError::Conflict(message) if message == approvals::DUPLICATE_KEY);
                // Any other failure (`Busy` past the attempts included): the winner's receipt, if
                // one committed.
                if lost || approvals::ledger_find(key).await?.is_some() {
                    return approvals::lost_claim(ctx, key, &checks.request_hash).await;
                }
            }
            Err(denied(ctx, checks, error).await)
        }
    }
}

/// Inside the root, after the claim: the parent, locked, under `Get` and the action scope as
/// `authorize_action` composes it now (`S`'s `Update` and the write gate), so an access rule that
/// changed while the request waited for the lock is the one applied.
async fn locked_parent(checks: &RequestChecks<'_>) -> BackroomResult<Vec<Value>> {
    let scope = approvals::authorize_action(checks.res, checks.action, checks.ctx).await?;
    #[cfg(feature = "testing")]
    crate::testing::relation_step(crate::testing::RelationStep::ParentRead);
    approvals::load_targets(checks.res, &checks.target_ctx, &checks.request.target_ids, scope, true).await
}

/// A keyed request that holds no claim and ends without writing: the
/// same-key winner's receipt as its replay when one committed meanwhile, else `None`.
async fn winner(ctx: &AdminContext, checks: &RequestChecks<'_>) -> Option<BackroomResult<ActionOutcome>> {
    late_replay(ctx, checks.ledger_key(), &checks.request_hash).await
}

/// A keyed relation built-in whose preflight failed (`RequestChecks`,
/// its pivot's readiness, or a gated request's parent selection; and [`run`]'s own exits): the
/// same-key winner's receipt as its replay when one committed since the replay lookup, else `None`
/// (also for a request without a key). The caller answers it before writing any `denied` row.
pub(crate) async fn late_replay(
    ctx: &AdminContext,
    key: Option<LedgerKey<'_>>,
    request_hash: &str,
) -> Option<BackroomResult<ActionOutcome>> {
    let key = key?;
    match approvals::ledger_find(&key).await {
        Ok(Some(_)) => Some(approvals::lost_claim(ctx, &key, request_hash).await),
        Ok(None) => None,
        Err(error) => Some(Err(error)),
    }
}

// --- The ledger helpers, in thin blocks (a claim's `claim_id` is what settle and
// --- release match) ------------------------------------------------------------------------------

/// Claims `key` for this request inside the root transaction, with the claim helper and the
/// receipt a keyed immediate action records (`done`, settled below), returning the claim's
/// `claim_id`. A lost claim is `DUPLICATE_KEY`, which rolls the root back and answers the winner's
/// receipt. There is no reservation to release (the `transaction_ended` rule is for a named
/// connection's committed reservation): the claim commits or rolls back with the pivot rows on the
/// default connection, so an ambiguous commit leaves both or neither.
async fn claim(key: &LedgerKey<'_>, request_hash: &str) -> BackroomResult<String> {
    approvals::ledger_claim(key, request_hash, &Receipt::Done(None), None)
        .await?
        .ok_or_else(|| BackroomError::Conflict(approvals::DUPLICATE_KEY.to_owned().into()))
}

/// Settles claim `claim_id` with the first relation audit row (`done:<audit id>`; `done` alone
/// when the plan under the locks changed nothing).
async fn settle(key: &LedgerKey<'_>, claim_id: &str, audit_id: Option<String>) -> BackroomResult<()> {
    approvals::ledger_settle(key, claim_id, &Receipt::Done(audit_id), None).await?;
    Ok(())
}

// --- replies ------------------------------------------------------------------------------------------

/// The reply of a committed write: [`reply`], or, when projecting it fails after the commit, a
/// successful reply with every key left out (logged), as `Written`'s committed-write fallback does:
/// failing it would invite a retry that writes twice.
async fn committed(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    parent: &Value,
    relation: &str,
    change: &ChangePlan,
) -> ActionOutcome {
    match reply(rt, ctx, res, parent, relation, change).await {
        Ok(outcome) => outcome,
        Err(error) => {
            tracing::warn!(resource = res.slug(), relation, %error, "backroom: a relation write's reply couldn't be projected; it answers without its keys");
            let label = res.field(relation).map_or(relation, |field| field.label.as_str());
            let response = ActionResponse::message(format!("Saved the changes to {label}.")).with_data(json!({
                "attached": [],
                "detached": [],
                "unchanged": [],
            }));
            ActionOutcome::Completed { response }
        }
    }
}

/// The keys of `keys` the caller sees, in order.
fn kept(keys: &[Value], visible: &BTreeSet<String>) -> Vec<Value> {
    keys.iter()
        .filter(|key| visible.contains(&text(key)))
        .cloned()
        .collect()
}

/// The run reply: `result` is `{ "attached", "detached", "unchanged" }`, projected for the caller
/// (hidden keys dropped with no count).
async fn reply(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    parent: &Value,
    relation: &str,
    change: &ChangePlan,
) -> BackroomResult<ActionOutcome> {
    let all: Vec<Value> = change
        .add
        .iter()
        .chain(&change.remove)
        .chain(&change.unchanged)
        .cloned()
        .collect();
    let projected = Box::pin(super::project(rt, ctx, res.slug(), parent, relation, &all)).await?;
    let visible: BTreeSet<String> = projected.keys.iter().map(text).collect();
    let (attached, detached, unchanged) = (
        kept(&change.add, &visible),
        kept(&change.remove, &visible),
        kept(&change.unchanged, &visible),
    );
    let label = res.field(relation).map_or(relation, |field| field.label.as_str());
    let message = match (attached.len(), detached.len()) {
        (0, 0) => "Nothing changed.".to_owned(),
        (added, 0) => format!("Attached {added} to {label}."),
        (0, removed) => format!("Detached {removed} from {label}."),
        (added, removed) => format!("Attached {added} to and detached {removed} from {label}."),
    };
    let response = ActionResponse::message(message).with_data(json!({
        "attached": attached,
        "detached": detached,
        "unchanged": unchanged,
    }));
    Ok(ActionOutcome::Completed { response })
}

/// In `Mode::DryRun` (read-only: no lookup, claim, lock or audit row): the parent was
/// selected by `RequestChecks` (the masking `404`); the plan (`422`); the dry-run object, whose
/// one `changes` item carries `relations.<rel>` with the keys that would be attached and detached
/// (projected for the caller, with the titles it reads) and how many requested keys would stay
/// unchanged. A no-op answers empty lists and `approval: null`.
///
/// # Errors
///
/// As above.
pub(crate) async fn dry_run(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    checks: &RequestChecks<'_>,
) -> BackroomResult<DryRun> {
    let res = checks.res;
    let (_, relation, delta) = parts(checks)?;
    let parent = checks
        .rows
        .as_ref()
        .and_then(|rows| rows.first())
        .ok_or(BackroomError::NotFound)?;
    let key = parent_key(res, parent)?;
    let plan = planned(rt, &checks.target_ctx, res, &key, relation, &delta, Mode::DryRun).await?;
    let all: Vec<Value> = plan.add.iter().chain(&plan.remove).cloned().collect();
    let projected = Box::pin(super::project(rt, ctx, res.slug(), &key, relation, &all)).await?;
    let visible: BTreeSet<String> = projected.keys.iter().map(text).collect();
    let entries = |keys: &[Value]| -> Vec<Value> {
        kept(keys, &visible)
            .into_iter()
            .map(|key| {
                let mut entry = Map::new();
                if let Some(title) = projected.titles.get(&text(&key)) {
                    entry.insert("id".to_owned(), key);
                    entry.insert("title".to_owned(), title.clone());
                } else {
                    entry.insert("id".to_owned(), key);
                }
                Value::Object(entry)
            })
            .collect()
    };
    let mut relations = Map::new();
    relations.insert(
        relation.to_owned(),
        json!({
            "attach": entries(&plan.add),
            "detach": entries(&plan.remove),
            "unchanged": plan.unchanged.len(),
        }),
    );
    let id = checks.request.target_ids.first().cloned().unwrap_or_default();
    let no_op = plan.add.is_empty() && plan.remove.is_empty();
    let approval = match Admission::of(checks) {
        Admission::Approval {
            approver_roles,
            ttl_seconds,
        } if !no_op && checks.confirm_by.is_none() => Some(DryApproval {
            by: approver_roles,
            ttl_seconds,
        }),
        _ => None,
    };
    Ok(DryRun {
        status: "dry_run",
        targets: DryTargets {
            matched: 1,
            runnable: 1,
            titles: title(res, ctx, parent).into_iter().collect(),
            skipped: Vec::new(),
            query: false,
            max_targets: 1,
            rejected: Vec::new(),
        },
        confirmation: approvals::DryConfirmation::of(checks).filter(|_| !no_op),
        approval,
        queued: None,
        changes: Some(json!([{ "id": id, "relations": relations }])),
        changes_hidden: 0,
        note: None,
    })
}

/// The parent's title, when the caller reads the title field.
fn title(res: &dyn ErasedResource, ctx: &AdminContext, row: &Value) -> Option<String> {
    let field = res
        .title_field()
        .and_then(|name| res.field(name))
        .filter(|field| can_read_field(&ctx.actor, field))?;
    match row.get(&field.name)? {
        Value::Null => None,
        Value::String(text) => Some(text.clone()),
        other => Some(other.to_string()),
    }
}

// --- the relation route's row actions ------------------------------------------------------

/// The relation route's `row_actions`: for each row of the page (by target key text), `@detach.<rel>`
/// (`null`: it has no `can_run`) when the row is eligible and the actor may detach from this parent
/// (its `relations.<rel>` affordance `can_detach`, and the built-in available to it), else `{}`. One eligible-set query
/// over the page's keys; every row with a key is in the answer.
///
/// # Errors
///
/// A plan's or the database's error.
pub(crate) async fn row_actions(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    relation: &str,
    affordances: &BTreeMap<String, Value>,
    target: &dyn ErasedResource,
    rows: &[Value],
) -> BackroomResult<crate::security::enforce::RowActions> {
    let key = target.id_field();
    let page: Vec<(String, Value)> = rows
        .iter()
        .filter_map(|row| row.get(key).filter(|key| !key.is_null()))
        .filter_map(|value| key_text(value).map(|text| (text, value.clone())))
        .collect();
    let mut offered: crate::security::enforce::RowActions =
        page.iter().map(|(text, _)| (text.clone(), BTreeMap::new())).collect();
    let name = format!("@detach.{relation}");
    let Some(action) = res.action(&name) else {
        return Ok(offered);
    };
    let may_detach = affordances
        .get(relation)
        .is_some_and(|entry| entry["can_detach"] == Value::Bool(true));
    // While viewing as someone, a detach the session couldn't run (any write in a read-only one) is
    // left out, as from the list's own row actions.
    if page.is_empty()
        || !may_detach
        || approvals::gated_out(action.as_ref(), ctx)
        || !approvals::action_available(res, action.as_ref(), ctx).await
    {
        return Ok(offered);
    }
    let Some(plan) = Box::pin(eligible(rt, ctx, res, relation, EligibleOp::Attach)).await? else {
        return Ok(offered);
    };
    let keys: Vec<Value> = page.iter().map(|(_, value)| value.clone()).collect();
    for eligible in sql::targets_in_set(&plan, &keys, false).await? {
        if let Some(names) = offered.get_mut(&text(&eligible)) {
            names.insert(action.name().to_owned(), None);
        }
    }
    Ok(offered)
}

#[cfg(test)]
pub(crate) use tests::builtin as test_attach;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::relations::approval::Rule;

    pub(crate) fn builtin(rule: Option<Rule>) -> RelationBuiltin {
        RelationBuiltin {
            op: BuiltinOp::Attach { relation: "tags" },
            name: "@attach.tags",
            label: "Attach tags",
            description: "Links tags to one record.",
            side_effect: SideEffect::Mutating,
            schema: Value::Null,
            rule,
        }
    }

    fn rule(bots_only: bool) -> Rule {
        Rule {
            approver_roles: vec!["admin".to_owned()],
            ttl_seconds: 3600,
            bots_only,
        }
    }

    /// A rule that can hold a person's request keeps `Approvals` in the navigation; a
    /// bots-only rule (agents reach the panel through a token surface) or none doesn't.
    #[test]
    fn only_rules_for_people_may_require_approval() {
        assert!(builtin(Some(rule(false))).may_require_approval());
        assert!(!builtin(Some(rule(true))).may_require_approval());
        assert!(!builtin(None).may_require_approval());
    }
}
