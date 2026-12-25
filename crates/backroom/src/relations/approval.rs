//! Relation approvals: who waits, what is frozen, who may decide, and how an
//! approved request runs.
//!
//! - **Rules.** [`ApprovalRule`] on an `f.many` field (`.approval(..)`); without one nothing waits
//!   for the organization. [`Rule::applies_to`] says whether an actor's attaches and detaches wait;
//!   `RelationBuiltin::approval` turns it into the `ApprovalPolicy`.
//! - **Freezing.** A request freezes its actionable delta only (`{ add, remove }`, at least one key)
//!   and `target_etag = sha256(parent row hash ‖ relation ‖ add ‖ remove)` ([`Frozen`]).
//! - **Deciding.** An approver decides only with full sight of every frozen key ([`sees_all`],
//!   through `relations::project`).
//! - **Running.** [`execute`] runs an approved request as its requester inside the approval claim
//!   transaction (the root): refused when the parent left the requester's `Update` scope or a
//!   frozen `add` key is no longer eligible; stale when the parent changed or the frozen membership
//!   moved; otherwise the one plan it classified, written as is under the same locks. The decider's
//!   sight and the requester are checked again there first ([`decision_locked`]).
//! - **Showing.** [`present`] projects a relation approval for one viewer: the frozen input stays
//!   internal, the preview's keys are projected, a stored result is projected for its requester.

use std::collections::BTreeSet;
use std::time::Duration;

use serde_json::{Value, json};

use super::change::{self, ChangePlan, Delta, text};
use super::eligible::eligible;
use super::paths::{Feature, HopKind};
use super::plan::EligibleOp;
use super::sql;
use crate::PanelRuntime;
use crate::action::{ActionResponse, ApprovalPolicy, ErasedAction};
use crate::approvals::{self, Approval, ApprovalStatus};
use crate::context::{Actor, AdminContext, BackroomError, BackroomResult, Surface, Trashed};
use crate::resource::ErasedResource;
use crate::schema::canonical::canonical_hash;

/// The longest a relation request waits: 7 days.
pub(crate) const MAX_TTL_SECONDS: u64 = 7 * 86_400;
/// How long a request under a declared rule waits by default: 24 hours.
pub(crate) const DEFAULT_TTL_SECONDS: u64 = 86_400;
/// Why an approved relation request was refused: one generic reason, whatever changed.
pub(crate) const CANNOT_RUN: &str = "This request can no longer run.";
/// Why an approver who can't see every frozen key may not decide.
pub(crate) const CANT_DECIDE: &str = "You can't decide this request.";

/// Who must approve changes to a many field, and for how long a request waits:
/// `.approval(ApprovalRule::by(["admin"]).ttl(Duration::from_secs(3600)).bots_only())`.
///
/// A rule makes every attach and detach of the relation wait (by agents and services only with
/// [`bots_only`](Self::bots_only)). The TTL defaults to 24 hours. Boot refuses a rule with no roles
/// or a TTL outside 1 second – 7 days.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApprovalRule {
    by: Vec<String>,
    /// As declared (never clamped; boot refuses one out of range).
    ttl: Duration,
    bots_only: bool,
}

impl ApprovalRule {
    /// Requests wait for a person holding one of `roles` (at least one).
    pub fn by<S: Into<String>>(roles: impl IntoIterator<Item = S>) -> Self {
        Self {
            by: roles.into_iter().map(Into::into).collect(),
            ttl: Duration::from_secs(DEFAULT_TTL_SECONDS),
            bots_only: false,
        }
    }

    /// How long a request waits: 1 second to 7 days (boot refuses anything else).
    #[must_use]
    pub const fn ttl(mut self, ttl: Duration) -> Self {
        self.ttl = ttl;
        self
    }

    /// Only agents' and services' requests wait; people's run at once.
    #[must_use]
    pub fn bots_only(mut self) -> Self {
        self.bots_only = true;
        self
    }

    /// Why boot refuses the rule: no approver roles, or a TTL
    /// outside 1 second – 7 days. `None` for a valid rule.
    pub(crate) fn problem(&self) -> Option<String> {
        if self.by.is_empty() {
            return Some(
                "its approval rule names no approver roles; pass at least one to `ApprovalRule::by`".to_owned(),
            );
        }
        if self.ttl < Duration::from_secs(1) || self.ttl > Duration::from_secs(MAX_TTL_SECONDS) {
            return Some(format!(
                "its approval rule's TTL is 1 second to 7 days, and it's {:?}",
                self.ttl
            ));
        }
        None
    }
}

/// What a many field declares about approvals.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum RuleChoice {
    /// Nothing declared: no request waits for the organization.
    #[default]
    Default,
    /// `.no_approval()`.
    Off,
    /// `.approval(..)`.
    Declared(ApprovalRule),
}

/// A many field's approval rule, resolved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Rule {
    /// Who may decide.
    pub(crate) approver_roles: Vec<String>,
    /// How long a request waits.
    pub(crate) ttl_seconds: u64,
    /// Only agents' and services' requests wait.
    pub(crate) bots_only: bool,
}

impl Rule {
    /// The rule `choice` declares, if any.
    pub(crate) fn resolve(choice: &RuleChoice) -> Option<Self> {
        match choice {
            RuleChoice::Default | RuleChoice::Off => None,
            RuleChoice::Declared(rule) => Some(Self {
                approver_roles: rule.by.clone(),
                // Boot refused a TTL outside 1 s – 7 days (`ApprovalRule::problem`).
                ttl_seconds: rule.ttl.as_secs(),
                bots_only: rule.bots_only,
            }),
        }
    }

    /// Whether the rule applies to `actor` at all.
    pub(crate) fn applies_to(&self, actor: &Actor) -> bool {
        !self.bots_only || !actor.is_human()
    }

    /// The approval policy for a request that waits.
    pub(crate) fn policy(&self) -> ApprovalPolicy {
        ApprovalPolicy::Required {
            approver_roles: self.approver_roles.clone(),
            ttl_seconds: self.ttl_seconds,
        }
    }

    /// The `relations.<rel>.approval` sidecar: `{ by, ttl_seconds }`.
    pub(crate) fn sidecar(&self) -> Value {
        serde_json::to_value(self.wire()).unwrap_or_default()
    }

    /// The sidecar's typed form.
    pub(crate) fn wire(&self) -> crate::wire::records::RelationApproval {
        crate::wire::records::RelationApproval {
            by: self.approver_roles.clone(),
            ttl_seconds: self.ttl_seconds,
        }
    }
}

/// Whether a join row holds data: a column other than its two keys, its timestamps and an `id`.
pub(crate) fn holds_data(
    columns: &[(&'static str, bool)],
    keys: [&str; 2],
    timestamps: [Option<&'static str>; 2],
) -> bool {
    columns
        .iter()
        .any(|(column, _)| !keys.contains(column) && !timestamps.contains(&Some(*column)) && *column != "id")
}

/// Whether `backroom::testing::relation_rules_off` is in force (never outside tests).
fn rules_off() -> bool {
    #[cfg(feature = "testing")]
    {
        crate::testing::rules_off()
    }
    #[cfg(not(feature = "testing"))]
    {
        false
    }
}

/// The approval policy for a relation built-in under `rule`: `Required` when `ctx`'s actor's
/// attaches and detaches wait.
pub(crate) fn policy_of(rule: Option<&Rule>, ctx: &AdminContext) -> ApprovalPolicy {
    match rule {
        Some(rule) if !rules_off() && rule.applies_to(&ctx.actor) => rule.policy(),
        _ => ApprovalPolicy::None,
    }
}

/// Whether removing keys from `res`'s many field `rel` is a destructive detach `ctx`'s actor's mode
/// sends through `@detach.<rel>` (its confirmation): a `Standard` actor removing from a pivot that
/// holds data.
fn mode_holds_detach(rt: &PanelRuntime, ctx: &AdminContext, res: &dyn ErasedResource, rel: &str) -> bool {
    if ctx.actor.access_mode != crate::AccessMode::Standard {
        return false;
    }
    let Some(decl) = super::eligible::decl(rt, res, rel) else {
        return false;
    };
    let Some(HopKind::Many(pivot)) = decl.hops.first().map(|hop| &hop.kind) else {
        return false;
    };
    holds_data(
        &pivot.columns,
        [pivot.parent_column, pivot.related_column],
        [pivot.created_at, pivot.updated_at],
    )
}

/// The resolved rule of `res`'s writable many field `rel`, if it has one.
pub(crate) fn rule(rt: &PanelRuntime, res: &dyn ErasedResource, rel: &str) -> Option<Rule> {
    if rules_off() {
        return None;
    }
    let decl = super::eligible::decl(rt, res, rel)?;
    let Feature::Many {
        writable: true,
        approval,
        ..
    } = &decl.feature
    else {
        return None;
    };
    Rule::resolve(approval)
}

/// The halves of a field delta on `rel` that a write by `ctx`'s actor can't carry, since a person
/// decides them: they go through `@attach.<rel>` and `@detach.<rel>`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct HeldHalves {
    /// Keys to add.
    pub(crate) add: bool,
    /// Keys to remove.
    pub(crate) remove: bool,
}

impl HeldHalves {
    /// Whether `delta` carries a held half.
    pub(crate) const fn hold(self, delta: &Delta) -> bool {
        (self.add && !delta.add.is_empty()) || (self.remove && !delta.remove.is_empty())
    }
}

/// The [`HeldHalves`] of `rel`: both under a declared rule that applies to the actor, a removal
/// alone when only the actor's mode holds it.
pub(crate) fn held_halves(rt: &PanelRuntime, ctx: &AdminContext, res: &dyn ErasedResource, rel: &str) -> HeldHalves {
    let ruled = rule(rt, res, rel).is_some_and(|rule| rule.applies_to(&ctx.actor));
    HeldHalves {
        add: ruled,
        remove: ruled || mode_holds_detach(rt, ctx, res, rel),
    }
}

// --- freezing -------------------------------------------------------------------------------------

/// What a relation request freezes: its actionable delta (every key was eligible for the
/// requester at request time; no-ops and unavailable keys are already gone).
pub(crate) struct Frozen {
    /// The many field.
    pub(crate) relation: String,
    /// The keys to attach and to detach (at least one in all).
    pub(crate) delta: Delta,
}

impl Frozen {
    /// The approval's stored `input`: `{ "add", "remove" }`. It stays internal (never serialized).
    pub(crate) fn input(&self) -> Value {
        json!({ "add": self.delta.add, "remove": self.delta.remove })
    }

    /// `target_etag = sha256(parent row hash ‖ relation ‖ add ‖ remove)`.
    pub(crate) fn etag(&self, parent_hash: &str) -> String {
        etag(parent_hash, &self.relation, &self.delta)
    }

    /// The preview's `relations` (raw keys; [`present`] projects them for each viewer).
    pub(crate) fn preview(&self) -> Value {
        json!({ self.relation.as_str(): { "attach": self.delta.add, "detach": self.delta.remove } })
    }
}

fn etag(parent_hash: &str, relation: &str, delta: &Delta) -> String {
    canonical_hash(&json!({
        "parent": parent_hash,
        "relation": relation,
        "add": delta.add,
        "remove": delta.remove,
    }))
}

/// The frozen delta of a relation approval, from its stored `input`.
fn frozen(approval: &Approval) -> Delta {
    let keys = |name: &str| {
        approval
            .input
            .get(name)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    Delta {
        add: keys("add"),
        remove: keys("remove"),
    }
}

// --- deciding -------------------------------------------------------------------------------------

/// The many field of a relation approval (`@attach.<rel>` / `@detach.<rel>`), by its action name.
pub(crate) fn relation_of(approval: &Approval) -> Option<&str> {
    approval
        .action_name
        .strip_prefix("@attach.")
        .or_else(|| approval.action_name.strip_prefix("@detach."))
}

/// The parent of a relation approval, as `relations::project` takes it.
fn parent_of(approval: &Approval) -> Option<Value> {
    approval.target_ids.first().cloned().map(Value::String)
}

/// Whether `ctx`'s actor may decide `approval` as far as its frozen keys go: they see every one of
/// them now, or it is a relation request whose relation changed since it was made. Such a request
/// is only ever ended stale (approved) or rejected, which shows nothing of its keys and writes
/// nothing; reading them through the relation as it is now would refuse every decider and leave it
/// pending until it expires. Approving, rejecting, the view's `can_decide` and the waiting count
/// all ask this, so they agree.
///
/// # Errors
///
/// A projection's error.
pub(crate) async fn may_decide(rt: &PanelRuntime, ctx: &AdminContext, approval: &Approval) -> BackroomResult<bool> {
    if outdated(rt, approval) {
        return Ok(true);
    }
    Box::pin(sees_all(rt, ctx, approval)).await
}

/// Whether `approval` is a relation request whose action no longer matches its contract.
pub(crate) fn outdated(rt: &PanelRuntime, approval: &Approval) -> bool {
    if relation_of(approval).is_none() {
        return false;
    }
    let Some(res) = rt.resource(&approval.resource_slug) else {
        return false;
    };
    let Some(action) = res.action(&approval.action_name) else {
        return false;
    };
    let current = crate::contract::Contract::current(res.as_ref(), action.as_ref());
    crate::contract::compare(approval.contract_json.as_deref(), &current) != crate::contract::Verdict::Same
}

/// Whether `ctx`'s actor sees every frozen key of `approval` now (`relations::project` keeps each
/// one); true for any other approval. A request with nothing frozen is seen by nobody.
///
/// # Errors
///
/// A projection's error.
pub(crate) async fn sees_all(rt: &PanelRuntime, ctx: &AdminContext, approval: &Approval) -> BackroomResult<bool> {
    let Some(rel) = relation_of(approval) else {
        return Ok(true);
    };
    let delta = frozen(approval);
    let keys: Vec<Value> = delta.add.iter().chain(&delta.remove).cloned().collect();
    let Some(parent) = parent_of(approval) else {
        return Ok(false);
    };
    if keys.is_empty() {
        return Ok(false);
    }
    let projected = Box::pin(super::project(rt, ctx, &approval.resource_slug, &parent, rel, &keys)).await?;
    let seen: BTreeSet<String> = projected.keys.iter().map(text).collect();
    Ok(keys.iter().all(|key| seen.contains(&text(key))))
}

/// Inside a relation approval's decision transaction (`approve`'s claim, `reject`'s update), after
/// its write took the lock, in each attempt: the decider `ctx` must still see every frozen key.
/// Nothing for any other approval.
///
/// # Errors
///
/// `403` ([`CANT_DECIDE`]) when it doesn't (the caller's transaction rolls back, so the approval
/// stays pending), or a projection's error.
pub(crate) async fn decision_locked(rt: &PanelRuntime, ctx: &AdminContext, approval: &Approval) -> BackroomResult<()> {
    if relation_of(approval).is_none() {
        return Ok(());
    }
    #[cfg(feature = "testing")]
    crate::testing::relation_point(crate::testing::RelationPoint::DecisionLocked).await;
    if Box::pin(may_decide(rt, ctx, approval)).await? {
        Ok(())
    } else {
        Err(BackroomError::Forbidden(crate::i18n::msg!("refusal.cant_decide")))
    }
}

/// The requester of a relation approval as they are now (the `reload_requester`: a live token of
/// the stored kind and id, or the session user resolved again), read inside the claim transaction
/// after its lock, in each attempt.
///
/// # Errors
///
/// `403` ("The requester is no longer authorized.") for a revoked, expired or reassigned token or
/// a user who no longer resolves (the claim then rolls back: the approval stays pending), or the
/// database's error.
async fn requester_now(rt: &PanelRuntime, approval: &Approval) -> BackroomResult<Actor> {
    let stored = crate::runs::StoredRequester {
        kind: approval.requested_by_kind,
        id: &approval.requested_by_id,
        token_id: approval.requested_token_id.as_deref(),
        tenant: approval.tenant.as_deref(),
    };
    crate::runs::reload_requester(rt, &stored).await
}

// --- running --------------------------------------------------------------------------------------

/// How an approved relation request ended.
pub(crate) enum Executed {
    /// Written: the response to store.
    Done(Box<ActionResponse>),
    /// Refused: the requester can't run it any more (its parent left the requester's `Update`
    /// scope, or a frozen `add` key is no longer eligible); [`CANNOT_RUN`].
    Refused,
    /// The parent's row changed, a frozen `add` key is attached, or a frozen `remove` key is
    /// detached or no longer eligible.
    Stale,
    /// Not run: the decider no longer sees every frozen key, or the
    /// requester no longer authenticates. `approve` answers this error and rolls the claim back,
    /// so the approval stays pending.
    Held(Box<BackroomError>),
    /// The relation's approver roles for the requester now differ from
    /// the ones the request was granted under; `approve` denies it.
    RequirementChanged,
    /// It now needs a grant it wasn't given; `approve` ends it `stale`.
    ApprovalRequired,
}

/// `Refused` for a refusal or a missing row, else the error.
fn refused<T>(result: BackroomResult<T>) -> BackroomResult<Result<T, Executed>> {
    match result {
        Ok(value) => Ok(Ok(value)),
        Err(BackroomError::NotFound) => Ok(Err(Executed::Refused)),
        Err(error) if error.is_forbidden() => Ok(Err(Executed::Refused)),
        Err(error) => Err(error),
    }
}

/// Runs an approved relation request as its requester, on the surface it arrived
/// through, **inside the approval claim transaction**, which is the root: on SQLite the claim's
/// write holds the writer lock; the parent is read again with a row lock, the targets are locked in
/// key order and the links are read with a locking read, as for an immediate write. In each
/// attempt:
///
/// 0. **Identities**: the decider `approver` still sees every frozen key
///    (`403`, [`CANT_DECIDE`]), and the requester is re-authenticated now (`403`, "The requester is
///    no longer authorized."); otherwise `Held` with that error, which rolls the claim back: the
///    approval stays pending.
/// 1. **Parent check**: the requester still authorized, the parent in its `Get` ∩ `Update` scope,
///    and every frozen `add` key eligible; otherwise `Refused`.
/// 2. **Frozen check**: the parent's row hash, and the frozen membership (each `add` key still
///    detached, each `remove` key still attached and eligible); otherwise `Stale`.
/// 3. **Write**: the one plan steps 1 and 2 classified, the whole frozen
///    delta, written as is (`change::Planning::Planned`) with its hooks and audit rows (with who asked
///    and who approved). A link that moved anyway is a relation race: the root runs again and
///    classifies again.
///
/// # Errors
///
/// A database or hook error (the request then ends `failed`), or a relation race (the root runs
/// again).
#[expect(clippy::too_many_arguments, reason = "the request, who decides on it, and how")]
pub(crate) async fn execute(
    rt: &PanelRuntime,
    approver: &AdminContext,
    approver_language: &str,
    res: &dyn ErasedResource,
    action: &dyn ErasedAction,
    approval: &Approval,
    surface: Surface,
    trace_id: String,
) -> BackroomResult<Executed> {
    // 0. Who decides and who asked, again under the lock.
    // The caller runs this in the requester's language; the check on the approver is in their own.
    let decided = crate::i18n::in_language(approver_language, decision_locked(rt, approver, approval));
    if let Err(error) = decided.await {
        return Ok(Executed::Held(Box::new(error)));
    }
    let requester = match Box::pin(requester_now(rt, approval)).await {
        Ok(requester) => requester,
        Err(error) => return Ok(Executed::Held(Box::new(error))),
    };
    #[cfg(feature = "testing")]
    crate::testing::relation_execution_point().await;
    let rel = relation_of(approval).ok_or_else(|| BackroomError::Internal("not a relation approval".to_owned()))?;
    // 1. The parent check, as the requester.
    let ctx = rt
        .stored_context(requester, surface, trace_id, approval.locale.as_deref())
        .with_trashed(Trashed::Without);
    match approvals::grant_problem(action, &ctx, &approvals::Grant::of(approval)).await? {
        None => {}
        Some(approvals::GrantProblem::ApprovalRequired) => return Ok(Executed::ApprovalRequired),
        Some(_) => return Ok(Executed::RequirementChanged),
    }
    let scope = match refused(approvals::authorize_action(res, action, &ctx).await)? {
        Ok(scope) => scope,
        Err(executed) => return Ok(executed),
    };
    let rows = match refused(approvals::load_targets(res, &ctx, &approval.target_ids, scope, true).await)? {
        Ok(rows) => rows,
        Err(executed) => return Ok(executed),
    };
    let Some(parent) = rows.first() else {
        return Ok(Executed::Refused);
    };
    let Some(key) = parent.get(res.id_field()).filter(|key| !key.is_null()) else {
        return Ok(Executed::Refused);
    };
    let delta = frozen(approval);
    let Some(plan) = Box::pin(eligible(rt, &ctx, res, rel, EligibleOp::Attach)).await? else {
        return Ok(Executed::Refused);
    };
    let requested: Vec<Value> = delta.add.iter().chain(&delta.remove).cloned().collect();
    // The eligible requested keys, locked, ascending.
    let eligible_keys = sql::targets_in_set(&plan, &requested, true).await?;
    let in_set: BTreeSet<String> = eligible_keys.iter().map(text).collect();
    if delta.add.iter().any(|key| !in_set.contains(&text(key))) {
        return Ok(Executed::Refused);
    }
    // 2. The frozen check, on links read with a locking read.
    if etag(&approvals::target_hash(res, &rows), rel, &delta) != approval.target_etag {
        return Ok(Executed::Stale);
    }
    let linked: BTreeSet<String> = sql::linked(&plan, key, &requested, true)
        .await?
        .iter()
        .map(text)
        .collect();
    let gone = |key: &Value| !linked.contains(&text(key)) || !in_set.contains(&text(key));
    if delta.add.iter().any(|key| linked.contains(&text(key))) || delta.remove.iter().any(gone) {
        return Ok(Executed::Stale);
    }
    // The one plan: every frozen key, as classified (ascending, as the eligible set read them).
    let (adding, removing): (BTreeSet<String>, BTreeSet<String>) = (
        delta.add.iter().map(text).collect(),
        delta.remove.iter().map(text).collect(),
    );
    let planned = ChangePlan {
        add: eligible_keys
            .iter()
            .filter(|key| adding.contains(&text(key)))
            .cloned()
            .collect(),
        remove: eligible_keys
            .iter()
            .filter(|key| removing.contains(&text(key)))
            .cloned()
            .collect(),
        unchanged: Vec::new(),
    };
    #[cfg(feature = "testing")]
    crate::testing::relation_point(crate::testing::RelationPoint::BeforeApprovalWrite).await;
    // 3. The write, of exactly that plan.
    let provenance = change::Provenance {
        requested_by: (&approval.requested_by_id, approval.requested_by_kind),
        approved_by: &approver.actor.id,
    };
    let (change, _) = Box::pin(change::apply_provenanced(
        rt,
        &ctx,
        res,
        parent,
        rel,
        change::Planning::Planned(&plan, planned),
        Some(&provenance),
    ))
    .await?;
    let label = res.field(rel).map_or(rel, |field| field.label.as_str());
    Ok(Executed::Done(Box::new(response(label, &change))))
}

/// The keys of a change, and its message, as a stored or replied result.
pub(crate) fn response(label: &str, change: &ChangePlan) -> ActionResponse {
    let message = match (change.add.len(), change.remove.len()) {
        (0, 0) => "Nothing changed.".to_owned(),
        (added, 0) => format!("Attached {added} to {label}."),
        (0, removed) => format!("Detached {removed} from {label}."),
        (added, removed) => format!("Attached {added} to and detached {removed} from {label}."),
    };
    ActionResponse::message(message).with_data(json!({
        "attached": change.add,
        "detached": change.remove,
        "unchanged": change.unchanged,
    }))
}

// --- showing --------------------------------------------------------------------------------------

/// The keys of `keys` among `visible`, as `{ "id", "title"? }` entries.
fn entries(keys: &[Value], visible: &BTreeSet<String>, projected: &super::Projected) -> Vec<Value> {
    keys.iter()
        .filter(|key| visible.contains(&text(key)))
        .map(|key| match projected.titles.get(&text(key)) {
            Some(title) => json!({ "id": key, "title": title }),
            None => json!({ "id": key }),
        })
        .collect()
}

/// Projects a relation approval for `ctx`'s actor, after the generic `present` did its part.
/// The generic `present` already applies its own rules to every approval, relation
/// approvals included: a failure's free-form message reaches only its entitled requester on a
/// single read, and `target_ids` keeps only the parent keys the viewer may open now (`target_count`
/// stays). This adds what is relation-specific:
///
/// - the frozen input stays internal: `input` is `{}` and the preview has no `input`;
/// - the preview's `relations.<rel>` lists the frozen keys the viewer sees now, with the titles it
///   reads (`{ "attach": [{ "id", "title" }], "detach": [..] }`); hidden keys are dropped with no
///   count, and a `.redact()` field shows none (`"redacted": true`);
/// - a stored result (only its entitled requester gets one, on a single read) is projected for the
///   requester now, its message counting what it sees;
/// - a refusal reads [`CANNOT_RUN`] for every viewer (it names no keys, so the count of refused
///   records doesn't apply).
///
/// # Errors
///
/// A projection's error.
pub(crate) async fn present(rt: &PanelRuntime, ctx: &AdminContext, approval: &mut Approval) -> BackroomResult<()> {
    let Some(rel) = relation_of(approval).map(str::to_owned) else {
        return Ok(());
    };
    let parent = parent_of(approval);
    let delta = frozen(approval);
    approval.input = json!({});
    let Some(res) = rt.resource(&approval.resource_slug).map(AsRef::as_ref) else {
        approval.diff_preview = None;
        return Ok(());
    };
    // The preview.
    let redacted = res.field(&rel).is_none_or(|field| field.redact_in_audit);
    let keys: Vec<Value> = delta.add.iter().chain(&delta.remove).cloned().collect();
    let projected = match (&parent, redacted) {
        (Some(parent), false) => Box::pin(super::project(rt, ctx, res.slug(), parent, &rel, &keys)).await?,
        _ => super::Projected::default(),
    };
    let visible: BTreeSet<String> = projected.keys.iter().map(text).collect();
    if let Some(preview) = approval.diff_preview.as_mut().and_then(Value::as_object_mut) {
        preview.remove("input");
        let mut entry = json!({
            "attach": entries(&delta.add, &visible, &projected),
            "detach": entries(&delta.remove, &visible, &projected),
        });
        if redacted {
            entry["redacted"] = Value::Bool(true);
        }
        preview.insert("relations".to_owned(), json!({ rel.as_str(): entry }));
    }
    // A stored result: the entitled requester's only (it is withheld from everyone else).
    if let Some(parent) = &parent {
        project_result(rt, ctx, res, approval, parent, &rel).await?;
    }
    // A refusal: the one generic reason, for every viewer.
    if approval.status == ApprovalStatus::Rejected && approval.approved_by_id.is_some() {
        approval.decision_reason = Some(CANNOT_RUN.to_owned());
    }
    Ok(())
}

/// The approve reply to a relation request, in place of
/// [`present`]: the approver gets the status only, nothing relation-specific, and nothing is
/// projected (no target access hook runs, so none can fail a committed
/// decision). The frozen input is stripped (`input` is `{}`, the preview has no `input`) and the
/// stored `diff_preview.relations` is dropped (the result is withheld already). A read of the
/// approval keeps the projected preview.
pub(crate) fn decision_reply(approval: &mut Approval) {
    if relation_of(approval).is_none() {
        return;
    }
    approval.input = json!({});
    if let Some(preview) = approval.diff_preview.as_mut().and_then(Value::as_object_mut) {
        preview.remove("input");
        preview.remove("relations");
    }
}

/// A stored result's `{ attached, detached, unchanged }`, projected for `ctx`'s actor now, with the
/// message counting what it sees.
async fn project_result(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    approval: &mut Approval,
    parent: &Value,
    rel: &str,
) -> BackroomResult<()> {
    let Some(stored) = approval.result.as_mut().and_then(Value::as_object_mut) else {
        return Ok(());
    };
    let Some(result) = stored.get("result").filter(|result| result.is_object()) else {
        return Ok(());
    };
    let list = |name: &str| result.get(name).and_then(Value::as_array).cloned().unwrap_or_default();
    let (attached, detached, unchanged) = (list("attached"), list("detached"), list("unchanged"));
    let all: Vec<Value> = attached.iter().chain(&detached).chain(&unchanged).cloned().collect();
    let seen = Box::pin(super::project(rt, ctx, res.slug(), parent, rel, &all)).await?;
    let seen: BTreeSet<String> = seen.keys.iter().map(text).collect();
    let kept = |keys: Vec<Value>| -> Vec<Value> { keys.into_iter().filter(|key| seen.contains(&text(key))).collect() };
    let change = ChangePlan {
        add: kept(attached),
        remove: kept(detached),
        unchanged: kept(unchanged),
    };
    let label = res.field(rel).map_or(rel, |field| field.label.as_str());
    let response = response(label, &change);
    stored.insert("result".to_owned(), response.data);
    stored.insert("message".to_owned(), json!(response.message));
    Ok(())
}
