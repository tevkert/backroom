//! Relation writes: field deltas carried beside the model row, the read-only change
//! planner, and [`apply`], the one pivot write.
//!
//! - [`split_body`] takes every many-field entry out of a create or update body before
//!   `check_writes` sees it, so neither `check_writes` nor the model's `Row` meets a non-column key.
//! - [`check_deltas`] validates them: the writable gate (`relations::eligible`), the shape (0–100
//!   keys to add and to remove, deduplicated as the target key binds, none in both, nothing to
//!   remove on create), and the approval rule.
//! - [`plan_change`] says, read-only, what a delta would do: the eligible keys not linked are added,
//!   the linked eligible keys are removed, everything else requested is unchanged, and an `add` key
//!   outside the eligible set is `422` with one body whatever the reason.
//! - [`apply`] writes, inside its caller's root transaction (it never opens, commits or retries
//!   one): the write gate again for the live actor, the targets locked in key order, the plan again under the
//!   locks, the pivot rows, the hooks with the keys actually changed, and their audit rows.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use super::approval::HeldHalves;
use super::eligible::{decl, eligible};
use super::paths::{Decl, HopKind};
use super::plan::{EligibleOp, RelationPlan};
use super::sql::{self, KeyKind};
use crate::PanelRuntime;
use crate::approvals::Mode;
use crate::audit::{self, Outcome};
use crate::context::{ActorKind, AdminContext, BackroomError, BackroomResult};
use crate::i18n::{Text, msg};
use crate::model_resource::WriteEvent;
use crate::resource::{ErasedResource, Row};
use crate::schema::{FieldDef, FieldType, ManyMode};
use crate::security::can_read_field;
use crate::security::enforce::key_text;

/// The most keys a delta adds, and the most it removes.
pub(crate) const MAX_KEYS: usize = 100;
/// The one `422` message of an `add` key outside the eligible set: nonexistent, hidden, trashed and
/// unopenable keys read alike.
pub(crate) fn unavailable() -> Text {
    msg!("rule.items_unavailable")
}
/// The `422` message of a `remove` on create.
pub(crate) const NOTHING_TO_REMOVE: &str = "A new record has nothing to remove.";
const SHAPE: &str = "Send the changes as { \"add\": [..], \"remove\": [..] }.";
const KEY_SHAPE: &str = "Each key is a number or a string.";
const TOO_MANY: &str = "Send at most 100 keys to add and 100 to remove.";
const BOTH: &str = "A key can't be both added and removed.";

/// One many field's requested change: keys as the target key binds them (`"3"` is `3` for an
/// integer key), deduplicated, none in both lists. A key that can't be a target key never gets
/// here: it is a shape error ([`bound`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Delta {
    pub(crate) add: Vec<Value>,
    pub(crate) remove: Vec<Value>,
}

impl Delta {
    /// Whether the delta asks for nothing.
    pub(crate) fn is_empty(&self) -> bool {
        self.add.is_empty() && self.remove.is_empty()
    }
}

/// The many-field entries of a create or update body, as sent, which [`split_body`] took out of it.
#[derive(Clone, Debug, Default)]
pub(crate) struct RelationDeltas {
    entries: Vec<(String, Value)>,
}

impl RelationDeltas {
    /// Whether the body had no many-field entries at all (the locked pipeline's parent
    /// lock is taken before the deltas are checked, so its relation points key on the raw body).
    #[cfg_attr(not(feature = "testing"), allow(dead_code))]
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The deltas as sent, for a dry run's answer.
    pub(crate) fn entries(&self) -> &[(String, Value)] {
        &self.entries
    }

    /// The many fields the body named, as sent (the caller's own keys).
    pub(crate) fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|(name, _)| name.as_str())
    }
}

/// One checked field delta.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FieldDelta {
    /// The many field.
    pub(crate) rel: String,
    pub(crate) delta: Delta,
}

/// The field deltas of a write, checked by [`check_deltas`], in body order; fields whose delta asks
/// for nothing are left out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CheckedDeltas {
    /// The write they ride on (`Create` or `Set`).
    pub(crate) op: EligibleOp,
    pub(crate) fields: Vec<FieldDelta>,
    /// Whether the body had many-field entries at all, even ones that asked for nothing (a PATCH
    /// of only empty deltas is a delta-only no-op).
    pub(crate) had_entries: bool,
}

impl CheckedDeltas {
    /// Whether there is nothing to write.
    pub(crate) fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }
}

/// What a delta does (or did): the keys added and removed, ascending, and every other requested key
/// (`unchanged`), as requested. The reply of `@attach` / `@detach` is `{ attached: add, detached:
/// remove, unchanged }`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ChangePlan {
    pub(crate) add: Vec<Value>,
    pub(crate) remove: Vec<Value>,
    pub(crate) unchanged: Vec<Value>,
}

/// Takes every many-field entry out of `body` (before `check_writes`), in body order.
pub(crate) fn split_body(res: &dyn ErasedResource, body: &mut Row) -> RelationDeltas {
    let names: Vec<String> = body
        .keys()
        .filter(|name| {
            res.field(name)
                .is_some_and(|field| matches!(field.kind, FieldType::Many(_)))
        })
        .cloned()
        .collect();
    let entries = names
        .into_iter()
        .filter_map(|name| body.remove(&name).map(|value| (name, value)))
        .collect();
    RelationDeltas { entries }
}

/// Checks the field deltas of a create (`op = Create`) or an update (`op = Set`), in the one
/// refusal rule's order:
///
/// 1. a many field the actor doesn't read: `422 Unknown field.`;
/// 2. a field the actor may not write through `op` (`relations::eligible`: also a target key it
///    can't read, so no plan): the `403` of an unwritable field, "You can't change Tags.";
/// 3. a malformed delta, a `remove` on create, or a delta an approval rule gates: one `422` with
///    every failing field.
///
/// # Errors
///
/// As above, or a plan's error.
pub(crate) async fn check_deltas(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    deltas: RelationDeltas,
    op: EligibleOp,
) -> BackroomResult<CheckedDeltas> {
    if deltas.entries.is_empty() {
        return Ok(CheckedDeltas {
            op,
            fields: Vec::new(),
            had_entries: false,
        });
    }
    // Boxed: the write futures nest deep (the testing clock), so this keeps its share small.
    Box::pin(check(rt, ctx, res, deltas, op)).await
}

/// [`check_deltas`] of a body with many-field entries.
async fn check(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    deltas: RelationDeltas,
    op: EligibleOp,
) -> BackroomResult<CheckedDeltas> {
    let mut unknown = BTreeMap::new();
    let mut refused = Vec::new();
    let mut planned = Vec::new();
    for (name, raw) in deltas.entries {
        let Some(field) = res.field(&name) else {
            unknown.insert(name, vec![msg!("rule.unknown_field")]);
            continue;
        };
        if !can_read_field(&ctx.actor, field) {
            unknown.insert(name, vec![msg!("rule.unknown_field")]);
            continue;
        }
        match eligible(rt, ctx, res, &name, op).await? {
            Some(plan) => planned.push((field, raw, plan)),
            None => refused.push(name),
        }
    }
    if !unknown.is_empty() {
        return Err(BackroomError::Validation {
            message: msg!("error.validation_failed"),
            fields: unknown,
        });
    }
    if !refused.is_empty() {
        return Err(forbidden(res, refused));
    }
    let mut errors = BTreeMap::new();
    let mut fields = Vec::new();
    for (field, raw, plan) in planned {
        match parse(&raw, plan.last().target.key_kind, op) {
            Ok(delta) if super::approval::held_halves(rt, ctx, res, &field.name).hold(&delta) => {
                errors.insert(field.name.clone(), vec![approval_message(field)]);
            }
            Ok(delta) if delta.is_empty() => {}
            Ok(delta) => fields.push(FieldDelta {
                rel: field.name.clone(),
                delta,
            }),
            Err(message) => {
                errors.insert(field.name.clone(), vec![message.into()]);
            }
        }
    }
    if !errors.is_empty() {
        return Err(BackroomError::Validation {
            message: msg!("error.validation_failed"),
            fields: errors,
        });
    }
    Ok(CheckedDeltas {
        op,
        fields,
        had_entries: true,
    })
}

/// The `422` message of a field delta an approval rule gates.
pub(crate) fn approval_message(field: &FieldDef) -> Text {
    msg!(
        "refusal.relation_needs_approval",
        field = crate::i18n::app(&field.label)
    )
}

/// The `403` of many fields the actor may not write, as `check_writes` words it for columns: "You
/// can't change Tags." for one, "You can't change these fields." for several.
fn forbidden(res: &dyn ErasedResource, names: Vec<String>) -> BackroomError {
    let message = match names.as_slice() {
        [only] => msg!(
            "refusal.change_field",
            field = crate::i18n::app(res.field(only).map_or(only.as_str(), |field| field.label.as_str()))
        ),
        _ => msg!("refusal.change_fields"),
    };
    BackroomError::ForbiddenFields {
        message,
        fields: names
            .into_iter()
            .map(|name| (name, vec![msg!("refusal.field")]))
            .collect(),
    }
}

/// A delta's JSON, checked: `{ "add"?: [..], "remove"?: [..] }` with at most [`MAX_KEYS`] number
/// or string keys in each (counted as sent, before duplicates collapse), each one `kind` binds
/// (a shape error otherwise, [`unbindable`]), canonical and deduplicated, none in both, and no
/// `remove` on create.
fn parse(raw: &Value, kind: KeyKind, op: EligibleOp) -> Result<Delta, &'static str> {
    let Value::Object(object) = raw else {
        return Err(SHAPE);
    };
    if object.keys().any(|key| key != "add" && key != "remove") {
        return Err(SHAPE);
    }
    let keys = |name: &str| -> Result<Vec<Value>, &'static str> {
        let Some(list) = object.get(name) else {
            return Ok(Vec::new());
        };
        let Value::Array(list) = list else {
            return Err(SHAPE);
        };
        if list.len() > MAX_KEYS {
            return Err(TOO_MANY);
        }
        let mut seen = BTreeSet::new();
        let mut keys = Vec::new();
        for key in list {
            if !matches!(key, Value::Number(_) | Value::String(_)) {
                return Err(KEY_SHAPE);
            }
            let key = bound(kind, key).ok_or_else(|| unbindable(kind))?;
            if seen.insert(text(&key)) {
                keys.push(key);
            }
        }
        Ok(keys)
    };
    let (add, remove) = (keys("add")?, keys("remove")?);
    if op == EligibleOp::Create && !remove.is_empty() {
        return Err(NOTHING_TO_REMOVE);
    }
    let added: BTreeSet<String> = add.iter().map(text).collect();
    if remove.iter().any(|key| added.contains(&text(key))) {
        return Err(BOTH);
    }
    Ok(Delta { add, remove })
}

/// `key` as the target key binds it: `"3"` is `3` for an integer key, a UUID is lowercase and
/// hyphenated, and a number is text for a text key. `None` when it can't be a key of that type
/// (`"x"`, `"01"` or `1.5` for an integer key): a shape error, defined apart from an unavailable key
pub(super) fn bound(kind: KeyKind, key: &Value) -> Option<Value> {
    match (kind, key) {
        (KeyKind::Integer, Value::Number(number)) => number.as_i64().map(Value::from),
        (KeyKind::Integer, Value::String(text)) => text
            .parse::<i64>()
            .ok()
            .filter(|int| int.to_string() == *text)
            .map(Value::from),
        (KeyKind::Uuid, Value::String(text)) => text
            .parse::<uuid::Uuid>()
            .ok()
            .map(|uuid| Value::String(uuid.hyphenated().to_string())),
        (KeyKind::Text, Value::Number(number)) => Some(Value::String(number.to_string())),
        (KeyKind::Text, Value::String(_)) => Some(key.clone()),
        _ => None,
    }
}

/// The shape error of a key that `kind` can't bind ([`bound`]).
pub(super) const fn unbindable(kind: KeyKind) -> &'static str {
    match kind {
        KeyKind::Integer => "Each key must be a whole number.",
        KeyKind::Uuid => "Each key must be a UUID.",
        KeyKind::Text => KEY_SHAPE,
    }
}

/// A key's text, for comparing keys (a JSON string's text, a number's digits).
pub(super) fn text(key: &Value) -> String {
    key_text(key).unwrap_or_else(|| key.to_string())
}

/// What `delta` on the many field `rel` of `res` would do for `ctx`'s actor, on the parent
/// with key `parent` (`None` on create, which has no links yet). Read-only in both `Mode`s: it
/// takes no lock and writes nothing (no audit row either).
///
/// # Errors
///
/// The `403` of an unwritable field when `relations::eligible` gives no plan for `op`; `422`
/// ([`unavailable`], on `rel`) when an `add` key is outside the eligible set; a plan's or the
/// database's error.
#[expect(
    clippy::too_many_arguments,
    reason = "each argument is a separate input to planning one change"
)]
pub(crate) async fn plan_change(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    parent: Option<&Value>,
    rel: &str,
    delta: &Delta,
    op: EligibleOp,
    mode: Mode,
) -> BackroomResult<ChangePlan> {
    // The same reads in both modes: nothing here writes, so a dry run needs no branch.
    let _ = mode;
    #[cfg(feature = "testing")]
    crate::testing::write_step(crate::testing::WriteStep::Plan(rel.to_owned()));
    let plan = eligible(rt, ctx, res, rel, op)
        .await?
        .ok_or_else(|| forbidden(res, vec![rel.to_owned()]))?;
    changes(&plan, rel, parent, delta, Reading::Plain).await
}

/// How [`changes`] reads.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reading {
    /// Without locks (the planner).
    Plain,
    /// Under the locks, inside the root transaction (`apply`).
    Locked,
    /// Under the locks, with stale links (a forced race in tests).
    Stale,
}

/// The change plan of `delta` under `plan` (an eligible plan): the eligible requested keys (locked
/// in key order when reading under the locks) and the parent's links among them (a locking read
/// under the locks, [`sql::linked`]).
async fn changes(
    plan: &RelationPlan,
    rel: &str,
    parent: Option<&Value>,
    delta: &Delta,
    reading: Reading,
) -> BackroomResult<ChangePlan> {
    let requested: Vec<Value> = delta.add.iter().chain(&delta.remove).cloned().collect();
    let in_set = sql::targets_in_set(plan, &requested, reading != Reading::Plain).await?;
    let eligible: BTreeSet<String> = in_set.iter().map(text).collect();
    let linked: BTreeSet<String> = match (parent, reading) {
        (None, _) => BTreeSet::new(),
        // Stale: every `add` key reads as unlinked and every `remove` key as linked.
        (Some(_), Reading::Stale) => delta.remove.iter().map(text).collect(),
        (Some(parent), _) => sql::linked(plan, parent, &requested, reading != Reading::Plain)
            .await?
            .iter()
            .map(text)
            .collect(),
    };
    let mut change = ChangePlan::default();
    let (mut add, mut remove) = (BTreeSet::new(), BTreeSet::new());
    for key in &delta.add {
        let key_text = text(key);
        if !eligible.contains(&key_text) {
            return Err(BackroomError::invalid_field(rel, unavailable()));
        }
        if linked.contains(&key_text) {
            change.unchanged.push(key.clone());
        } else {
            add.insert(key_text);
        }
    }
    for key in &delta.remove {
        let key_text = text(key);
        if eligible.contains(&key_text) && linked.contains(&key_text) {
            remove.insert(key_text);
        } else {
            change.unchanged.push(key.clone());
        }
    }
    // Ascending, as the eligible set read them.
    for key in in_set {
        if add.contains(&text(&key)) {
            change.add.push(key);
        } else if remove.contains(&text(&key)) {
            change.remove.push(key);
        }
    }
    Ok(change)
}

/// The many declaration behind `res`'s field `rel`, with its pivot.
pub(super) fn many_decl<'a>(rt: &'a PanelRuntime, res: &dyn ErasedResource, rel: &str) -> BackroomResult<&'a Decl> {
    decl(rt, res, rel)
        .filter(|decl| matches!(decl.hops.first().map(|hop| &hop.kind), Some(HopKind::Many(_))))
        .ok_or_else(|| BackroomError::Internal(format!("`{}.{rel}` isn't a many relation", res.slug())))
}

/// The preconditions of a write's field deltas, before its root transaction: each pivot is
/// ready (`503 unavailable` otherwise), and each delta plans (`422` for an unavailable `add` key)
/// on the parent with key `parent` (`None` on create).
///
/// # Errors
///
/// As [`relations::ready`](super::ready) and [`plan_change`].
pub(crate) async fn prepare(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    deltas: &CheckedDeltas,
    parent: Option<&str>,
) -> BackroomResult<()> {
    for field in &deltas.fields {
        Box::pin(super::ready(rt, many_decl(rt, res, &field.rel)?)).await?;
    }
    let parent = parent.map(|id| Value::String(id.to_owned()));
    for field in &deltas.fields {
        Box::pin(plan_change(
            rt,
            ctx,
            res,
            parent.as_ref(),
            &field.rel,
            &field.delta,
            deltas.op,
            Mode::Run,
        ))
        .await?;
    }
    Ok(())
}

/// For a root that hasn't written yet: the lock on the parent `id` of `res`, before the
/// root transaction's first read and before its policy (`sql::lock_source_row`: SQLite's writer
/// lock, taken by a no-op write, or the parent's `SELECT … FOR UPDATE` on PostgreSQL and MySQL).
/// Nothing without field deltas.
///
/// # Errors
///
/// The database's error.
pub(crate) async fn lock_parent(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    deltas: &CheckedDeltas,
    id: &str,
) -> BackroomResult<()> {
    let Some(first) = deltas.fields.first() else {
        return Ok(());
    };
    let decl = many_decl(rt, res, &first.rel)?;
    Box::pin(sql::lock_source_row(
        decl,
        KeyKind::of(res),
        &Value::String(id.to_owned()),
    ))
    .await
}

/// [`apply`] for each field delta of a write, in body order, on the parent row `parent` (just
/// written, and locked).
///
/// # Errors
///
/// As [`apply`].
pub(crate) async fn apply_all(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    parent: &Value,
    deltas: &CheckedDeltas,
) -> BackroomResult<Vec<(String, ChangePlan)>> {
    let mut applied = Vec::new();
    for field in &deltas.fields {
        let change = Box::pin(apply(rt, ctx, res, parent, &field.rel, &field.delta, deltas.op)).await?;
        applied.push((field.rel.clone(), change));
    }
    Ok(applied)
}

/// A race the `testing` feature forces on one write (never in other builds).
#[cfg_attr(not(feature = "testing"), allow(dead_code))]
enum Forced {
    None,
    Stale,
    Before(std::pin::Pin<Box<dyn Future<Output = ()> + Send>>),
    AfterAudit,
}

fn forced() -> Forced {
    #[cfg(feature = "testing")]
    {
        use crate::testing::Forcing;
        match crate::testing::forced_race() {
            Some(Forcing::StalePlan) => Forced::Stale,
            Some(Forcing::BeforePlan(work)) => Forced::Before(work),
            Some(Forcing::AfterAudit) => Forced::AfterAudit,
            None => Forced::None,
        }
    }
    #[cfg(not(feature = "testing"))]
    Forced::None
}

/// **The one pivot write**: `delta` on the many field `rel` of the parent
/// row `parent` of `res`, through `op`, inside the caller's root transaction, which already holds
/// the parent's lock (step 1). It never opens, commits or retries a transaction.
///
/// 2. The write gate's prerequisites again, for the live actor (`403` as an unwritable field).
/// 3. The requested targets in the eligible set, locked in ascending key order.
/// 4. The plan again under the locks: an `add` key no longer eligible is `422`; keys linked or
///    unlinked meanwhile become `unchanged`.
/// 5. `attach(add)`, then `detach(remove)`. A unique violation on the pivot insert, or a detach
///    count short of `remove`, is a relation race: the caller's root runs again (`retry_root!`).
/// 6. The hooks (`after_attach` / `after_detach`) with the keys actually changed.
/// 7. A `relation.attached` / `relation.detached` audit row for the rows actually changed.
///
/// # Errors
///
/// As above, a hook's error, or the database's error.
pub(crate) async fn apply(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    parent: &Value,
    rel: &str,
    delta: &Delta,
    op: EligibleOp,
) -> BackroomResult<ChangePlan> {
    Ok(apply_audited(rt, ctx, res, parent, rel, delta, op).await?.0)
}

/// [`apply`], with the ID of its first audit row (the `relation.attached` row when it attached,
/// else the `relation.detached` one), or `None` when nothing changed under the locks: a keyed
/// `@attach` / `@detach` records it as its ledger receipt (`done:<audit id>`).
///
/// # Errors
///
/// As [`apply`].
pub(crate) async fn apply_audited(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    parent: &Value,
    rel: &str,
    delta: &Delta,
    op: EligibleOp,
) -> BackroomResult<(ChangePlan, Option<String>)> {
    apply_provenanced(rt, ctx, res, parent, rel, Planning::Delta(delta, op), None).await
}

/// Who asked for an approved relation change and who approved it, for its audit rows.
pub(crate) struct Provenance<'a> {
    /// The requester's ID and kind.
    pub(crate) requested_by: (&'a str, ActorKind),
    /// The approver's ID.
    pub(crate) approved_by: &'a str,
}

/// What [`apply_provenanced`] writes.
pub(crate) enum Planning<'a> {
    /// A delta through an operation, planned again under the locks (steps 2–4).
    Delta(&'a Delta, EligibleOp),
    /// An approved request's change, already planned and classified under the locks against its
    /// whole frozen delta, with its eligible plan: written exactly as
    /// planned, never planned again. Links that moved meanwhile make the insert or the detach
    /// count fail as a relation race (the claim root runs again and classifies again), so the
    /// request never runs on part of its delta.
    Planned(&'a RelationPlan, ChangePlan),
}

/// [`apply_audited`], with the audit rows naming who asked and who approved (`provenance`) when an
/// approval runs it; an approval passes its own plan ([`Planning::Planned`]).
///
/// # Errors
///
/// As [`apply`].
pub(crate) async fn apply_provenanced(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    parent: &Value,
    rel: &str,
    planning: Planning<'_>,
    provenance: Option<&Provenance<'_>>,
) -> BackroomResult<(ChangePlan, Option<String>)> {
    let decl = many_decl(rt, res, rel)?;
    let timestamps = match decl.hops.first().map(|hop| &hop.kind) {
        Some(HopKind::Many(pivot)) => [pivot.created_at, pivot.updated_at],
        _ => [None, None],
    };
    let key = parent
        .get(res.id_field())
        .filter(|key| !key.is_null())
        .ok_or(BackroomError::NotFound)?;
    // Step 2 (a delta only).
    let planned_here;
    let plan = match &planning {
        Planning::Delta(_, op) => {
            planned_here = eligible(rt, ctx, res, rel, *op)
                .await?
                .ok_or_else(|| forbidden(res, vec![rel.to_owned()]))?;
            &planned_here
        }
        Planning::Planned(plan, _) => *plan,
    };
    let mut reading = Reading::Locked;
    let mut race_after_audit = false;
    match forced() {
        Forced::None => {}
        // Only a re-plan reads links; a planned change has none.
        Forced::Stale => reading = Reading::Stale,
        Forced::Before(work) => work.await,
        Forced::AfterAudit => race_after_audit = true,
    }
    // Steps 3 and 4 (a delta only). A create's parent has no links yet, but reading them is the
    // same query.
    let change = match planning {
        Planning::Delta(delta, _) => changes(plan, rel, Some(key), delta, reading).await?,
        Planning::Planned(_, change) => change,
    };
    let id = key_text(key).ok_or(BackroomError::NotFound)?;
    // The caller's guardrails pay for every link this plan adds or removes, before any is written.
    let links = (change.add.len() + change.remove.len()) as u64;
    crate::guardrails::meter(format!("rel:{}.{rel}:{id}", res.slug()), 0, links).await?;
    // The links before the write, so the check after the hooks sees every new far end
    // (a hook may add its own).
    let before = if crate::tenancy::links_checked(rt, res) {
        Some(sql::pivot_keys(plan, key).await?)
    } else {
        None
    };
    // Step 5.
    for target in &change.add {
        sql::insert_link(plan, timestamps, key, target).await.map_err(|error| {
            if laravel::db::is_unique_violation(&error) {
                BackroomError::RelationRace
            } else {
                BackroomError::from_laravel(error)
            }
        })?;
    }
    if !change.remove.is_empty() {
        let deleted = sql::delete_links(plan, key, &change.remove).await?;
        if deleted != change.remove.len() as u64 {
            return Err(BackroomError::RelationRace);
        }
    }
    // Step 6.
    if !change.add.is_empty() {
        let event = WriteEvent::Attached {
            parent,
            id: &id,
            relation: rel,
            keys: &change.add,
        };
        res.after_write(ctx, event, None).await?;
    }
    if !change.remove.is_empty() {
        let event = WriteEvent::Detached {
            parent,
            id: &id,
            relation: rel,
            keys: &change.remove,
        };
        res.after_write(ctx, event, None).await?;
    }
    // After the hooks, the parent keeps its tenant and every new link stays in it.
    let added = match &before {
        Some(before) => {
            let before: std::collections::BTreeSet<String> =
                before.iter().filter_map(crate::tenancy::canonical_json).collect();
            sql::pivot_keys(plan, key)
                .await?
                .into_iter()
                .filter(|key| crate::tenancy::canonical_json(key).is_some_and(|text| !before.contains(&text)))
                .collect()
        }
        None => Vec::new(),
    };
    crate::tenancy::verify_links(rt, ctx, res, parent, &id, rel, &added, &change.add).await?;
    // Step 7.
    let mut first_audit = None;
    for (attached, keys) in [(true, &change.add), (false, &change.remove)] {
        if !keys.is_empty() {
            let mut entry = super::project::audit_entry(rt, res, rel, parent, attached, Outcome::Ok, keys);
            if let Some(provenance) = provenance {
                let (id, kind) = provenance.requested_by;
                entry = entry.requested_by(id, kind).approved_by(provenance.approved_by);
            }
            let id = audit::record_returning_id(ctx, entry).await?;
            first_audit.get_or_insert(id);
        }
    }
    if race_after_audit {
        return Err(BackroomError::RelationRace);
    }
    Ok((change, first_audit))
}

/// The JSON Schema of a many field's delta in a write body: `add` (and on update
/// `remove`), each up to [`MAX_KEYS`] keys. A half in `held` is left out, and the description says
/// where it goes instead.
fn delta_schema(slug: &str, field: &FieldDef, op: EligibleOp, held: HeldHalves) -> Value {
    let keys = |what: &str| {
        json!({
            "type": "array",
            "items": { "type": ["integer", "string"] },
            "maxItems": MAX_KEYS,
            "description": format!("Keys of {} to {what}.", field.label),
        })
    };
    let mut properties = Map::new();
    if !held.add {
        properties.insert("add".to_owned(), keys("link"));
    }
    if op != EligibleOp::Create && !held.remove {
        properties.insert("remove".to_owned(), keys("unlink"));
    }
    let description = match (held.add, held.remove) {
        (false, _) if op == EligibleOp::Create => "The links to make with the record: keys to add.".to_owned(),
        (false, false) => "Changes to the links, not the whole set: keys to add and keys to remove.".to_owned(),
        (false, true) => format!(
            "Changes to the links, not the whole set: keys to add. Unlinking waits for a person: request it with `@detach.{}` (the `{slug}_detach` tool).",
            field.name
        ),
        _ => format!(
            "Changes to the links wait for a person: request them with `@attach.{0}` and `@detach.{0}` (the `{slug}_attach` and `{slug}_detach` tools).",
            field.name
        ),
    };
    json!({
        "type": "object",
        "title": field.label,
        "description": description,
        "properties": properties,
        "additionalProperties": false,
    })
}

/// The field-mode many fields of `res` that `ctx`'s actor may write through `op` (the one gate,
/// `relations::eligible`, which also holds the agent rule), with their delta schemas, in field
/// order. A plan's error leaves
/// the field out (logged): a schema can't fail as a whole.
pub(crate) async fn write_schemas(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    op: EligibleOp,
) -> Vec<(String, Value)> {
    let mut schemas = Vec::new();
    for field in res.fields() {
        let FieldType::Many(many) = &field.kind else {
            continue;
        };
        if many.mode != ManyMode::Field {
            continue;
        }
        match eligible(rt, ctx, res, &field.name, op).await {
            Ok(Some(_)) => {
                let held = super::approval::held_halves(rt, ctx, res, &field.name);
                schemas.push((field.name.clone(), delta_schema(res.slug(), field, op, held)));
            }
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(resource = res.slug(), field = %field.name, %error, "backroom: a many field's write gate couldn't be planned; it's left out of the write schema");
            }
        }
    }
    schemas
}

/// Puts the delta schemas of [`write_schemas`] into a write tool's object `schema` (MCP's
/// `{slug}_create` / `{slug}_update`), after dropping every many field a plain field schema may
/// have put there: a many field is written only through its delta, and only past the gate.
pub(crate) async fn put_write_schemas(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    op: EligibleOp,
    schema: &mut Value,
) {
    let many: Vec<&str> = res
        .fields()
        .iter()
        .filter(|field| matches!(field.kind, FieldType::Many(_)))
        .map(|field| field.name.as_str())
        .collect();
    if let Some(properties) = schema["properties"].as_object_mut() {
        properties.retain(|name, _| !many.contains(&name.as_str()));
    }
    if let Some(required) = schema["required"].as_array_mut() {
        required.retain(|name| !name.as_str().is_some_and(|name| many.contains(&name)));
    }
    for (name, delta) in write_schemas(rt, ctx, res, op).await {
        // A field with nothing left to send is no argument of the tool.
        if delta["properties"].as_object().is_some_and(|halves| !halves.is_empty()) {
            schema["properties"][name] = delta;
        }
    }
}

/// The write keys of the published many fields in `fields` (the manifest's field schemas
/// of `res`): `writable_on_create` / `writable_on_update` (and `writable`) by the one gate, and the
/// delta's `create_schema` / `update_schema`.
pub(crate) async fn manifest_write_keys(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    fields: &mut [crate::wire::manifest::FieldSchema],
) {
    if !fields.iter().any(|schema| schema.admin.many.is_some()) {
        return;
    }
    let create = write_schemas(rt, ctx, res, EligibleOp::Create).await;
    let update = write_schemas(rt, ctx, res, EligibleOp::Set).await;
    for schema in fields.iter_mut().filter(|schema| schema.admin.many.is_some()) {
        let hints = &mut schema.admin;
        let find = |list: &[(String, Value)]| {
            list.iter()
                .find(|(field, _)| *field == hints.name)
                .map(|(_, s)| s.as_object().unwrap().clone())
        };
        let (on_create, on_update) = (find(&create), find(&update));
        hints.writable_on_create = on_create.is_some();
        hints.writable_on_update = on_update.is_some();
        hints.writable = on_update.is_some();
        if on_create.is_some() || on_update.is_some() {
            hints.read_only(None);
        }
        if on_create.is_some() {
            hints.hide_on_create(None);
            hints.create_schema(on_create);
        }
        if on_update.is_some() {
            hints.hide_on_update(None);
            hints.update_schema(on_update);
        }
    }
}
