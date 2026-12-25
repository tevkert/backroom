//! A declarative resource policy: `Policy::admins().scope(["moderator"], Ops::READ, filter)`.
//!
//! It compiles to the kernel's [`Access`] decisions, so the kernel itself is unchanged.

use std::collections::BTreeMap;
use std::marker::PhantomData;
use std::ops::{BitAnd, BitOr};
use std::sync::Arc;

use laravel::model::Column;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::context::{Actor, ActorKind};
use crate::explain::{NoTrace, Trace, op_name};
use crate::security::{Access, FilterExpr, FilterValue, Op};
use crate::wire::explain::{CheckKind, Verdict};

/// A set of operations, combined with `|`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Ops(u16);

impl Ops {
    /// List and count.
    pub const LIST: Self = Self(1);
    /// Fetch one record.
    pub const GET: Self = Self(1 << 1);
    /// Create.
    pub const CREATE: Self = Self(1 << 2);
    /// Update.
    pub const UPDATE: Self = Self(1 << 3);
    /// Delete.
    pub const DELETE: Self = Self(1 << 4);
    /// Export.
    pub const EXPORT: Self = Self(1 << 5);
    /// Every action of the resource (each action still checks its own roles).
    pub const ACTIONS: Self = Self(1 << 6);
    /// Restore trashed records (soft-deleting resources).
    pub const RESTORE: Self = Self(1 << 7);
    /// Delete trashed records permanently (soft-deleting resources).
    pub const FORCE_DELETE: Self = Self(1 << 8);
    /// List, get, and export.
    pub const READ: Self = Self(Self::LIST.0 | Self::GET.0 | Self::EXPORT.0);
    /// Create, update, and delete (on a soft-deleting resource, delete moves to trash).
    pub const WRITE: Self = Self(Self::CREATE.0 | Self::UPDATE.0 | Self::DELETE.0);
    /// Every operation, the trash ones included.
    pub const ALL: Self = Self(Self::READ.0 | Self::WRITE.0 | Self::ACTIONS.0 | Self::RESTORE.0 | Self::FORCE_DELETE.0);

    /// Whether the set holds `op`. Widgets are never resource operations.
    pub const fn contains(self, op: &Op) -> bool {
        let bit = match op {
            Op::List => Self::LIST,
            Op::Get => Self::GET,
            Op::Create => Self::CREATE,
            Op::Update => Self::UPDATE,
            Op::Delete => Self::DELETE,
            Op::Export => Self::EXPORT,
            Op::Restore => Self::RESTORE,
            Op::ForceDelete => Self::FORCE_DELETE,
            Op::Action(_) => Self::ACTIONS,
            Op::Widget(_) => return false,
        };
        self.0 & bit.0 != 0
    }
}

impl BitOr for Ops {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// Who a policy rule matches.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Who {
    /// The panel's admin roles, of any actor kind.
    Admins,
    /// The panel's admin roles, humans only.
    HumanAdmins,
    /// Every agent and service.
    NonHuman,
    /// Any actor holding one of the roles.
    Roles(Vec<String>),
}

#[derive(Clone, Debug)]
enum Effect {
    Allow,
    Deny,
    Scope(FilterExpr),
    /// A scope computed from the actor on every decision.
    Dynamic(Dynamic),
}

/// A `scope_with` function, erased: the clause's expression, or `None` for no rows.
type ScopeFn = Arc<dyn Fn(&Actor) -> Option<Result<Option<FilterExpr>, String>> + Send + Sync>;

/// The dynamic rules.
#[derive(Clone)]
enum Dynamic {
    /// `column = the human's user key`, decoded exactly as the column's type.
    Owner {
        column: &'static str,
        key: fn(&Actor) -> Option<FilterValue>,
    },
    /// `column = claim` (`IN` for a list), each value decoded exactly as the column's type.
    Tenant {
        column: &'static str,
        claim: String,
        decode: fn(&Value) -> Option<FilterValue>,
    },
    /// The app's clause, checked on its own before it joins the OR.
    With(ScopeFn),
}

impl std::fmt::Debug for Dynamic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.describe())
    }
}

impl Dynamic {
    /// Whether the rule can give `actor` rows at all: an owner rule only a person or a delegated
    /// agent (its owner's).
    fn applies_to(&self, actor: &Actor) -> bool {
        !matches!(self, Self::Owner { .. }) || actor.owner_id().is_some()
    }

    /// The rule as `inspect` prints it for a hypothetical actor.
    fn describe(&self) -> String {
        match self {
            Self::Owner { column, .. } => format!("owner: {column} = user key"),
            Self::Tenant { column, claim, .. } => format!("tenant: {column} = claim {claim}"),
            Self::With(_) => "dynamic (scope_with)".to_owned(),
        }
    }

    /// The placeholder a hypothetical actor gets.
    fn symbolic(&self) -> FilterExpr {
        let reads = match self {
            Self::Owner { column, .. } | Self::Tenant { column, .. } => vec![(*column).to_owned()],
            Self::With(_) => Vec::new(),
        };
        FilterExpr::Sql(crate::security::SqlCondition::symbolic(reads, self.describe()))
    }

    /// The scope for `actor`, or `None` for no rows.
    fn resolve(&self, actor: &Actor, env: &Env<'_>, op: &Op) -> Option<FilterExpr> {
        match self {
            Self::Owner { column, key } => Some(FilterExpr::Eq {
                col: (*column).to_owned(),
                val: key(actor)?,
            }),
            Self::Tenant { column, claim, decode } => {
                let col = (*column).to_owned();
                match actor.claim(claim)?.to_json() {
                    Value::Array(items) => {
                        let vals = items.iter().map(decode).collect::<Option<Vec<_>>>()?;
                        (!vals.is_empty()).then_some(FilterExpr::In { col, vals })
                    }
                    scalar => Some(FilterExpr::Eq {
                        col,
                        val: decode(&scalar)?,
                    }),
                }
            }
            Self::With(scope) => match checked(scope(actor)?, env) {
                Ok(expr) => expr,
                Err(problem) => {
                    refused_once(env.slug, op, &problem);
                    None
                }
            },
        }
    }
}

/// What a decision knows about the resource beyond the actor: its slug (for logs), its columns'
/// types (to check a `scope_with` clause), and whether the actor is hypothetical.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Env<'a> {
    pub(crate) slug: &'a str,
    pub(crate) columns: Option<&'a BTreeMap<String, crate::schema::FieldType>>,
    pub(crate) symbolic: bool,
}

/// A `scope_with` clause, checked on its own: `Ok(None)` is no rows (an empty `IN`
/// included), `Err` a refused clause.
fn checked(clause: Result<Option<FilterExpr>, String>, env: &Env<'_>) -> Result<Option<FilterExpr>, String> {
    let expr = clause?.ok_or_else(|| "a bare `Clause::all()` isn't a scope".to_owned())?;
    if expr.has_related() {
        return Err("a relation predicate isn't a scope".to_owned());
    }
    if expr.has_relative() {
        return Err("a day relative to today isn't a scope".to_owned());
    }
    if expr.is_opaque() {
        return Err("an opaque `Clause::sql` isn't a dynamic scope".to_owned());
    }
    // Checked before an empty `IN` drops out, so a typo or an empty group in it still refuses.
    if has_empty_group(&expr) {
        return Err("an empty `and` / `or` group isn't a scope".to_owned());
    }
    if let Some(columns) = env.columns
        && let Some(col) = expr.columns().into_iter().find(|col| !columns.contains_key(*col))
    {
        return Err(format!("`{col}` isn't a column of this resource"));
    }
    // A null operand is never a value to compare with (`is_null()` says what it means), and a
    // non-finite number serializes as null.
    if let Some((col, _)) = leaves(&expr)
        .into_iter()
        .find(|(_, value)| matches!(value, Some(FilterValue::Null)))
    {
        return Err(format!("`{col}` is compared with null; use `is_null()`"));
    }
    // A NUL ends the text some databases see (SQLite's `LIKE` pattern would match everything).
    if let Some(col) = nul_operand(&expr) {
        return Err(format!("`{col}` is compared with text holding a NUL"));
    }
    // Every operand binds exactly, also one an empty `IN` beside it would drop.
    if let Some(columns) = env.columns {
        for (col, value) in leaves(&expr) {
            let Some(kind) = columns.get(col) else {
                return Err(format!("`{col}` isn't a column of this resource"));
            };
            if let Some(value) = value
                && !crate::model_store::binds_losslessly(col, kind, value)
            {
                return Err(format!("`{col}` can't hold {value:?} without conversion"));
            }
        }
        if let Some(col) = contains_on_non_text(&expr, columns) {
            return Err(format!("`{col}` isn't text, so `contains` can't match it"));
        }
    }
    let Some(expr) = without_empty_in(expr) else {
        return Ok(None);
    };
    expr.validate().map_err(|error| error.to_string())?;
    Ok(Some(expr))
}

/// The column of the first text operand holding a NUL.
fn nul_operand(expr: &FilterExpr) -> Option<&str> {
    match expr {
        FilterExpr::Contains { col, val } if val.contains('\0') => Some(col),
        FilterExpr::And(items) | FilterExpr::Or(items) => items.iter().find_map(nul_operand),
        _ => leaves(expr)
            .into_iter()
            .find(|(_, value)| matches!(value, Some(FilterValue::Str(text)) if text.contains('\0')))
            .map(|(col, _)| col),
    }
}

/// Whether an `and` / `or` group anywhere is empty.
fn has_empty_group(expr: &FilterExpr) -> bool {
    match expr {
        FilterExpr::And(items) | FilterExpr::Or(items) => items.is_empty() || items.iter().any(has_empty_group),
        _ => false,
    }
}

/// The expression with every empty `IN` as "no rows": `None` when nothing can match.
fn without_empty_in(expr: FilterExpr) -> Option<FilterExpr> {
    match expr {
        FilterExpr::In { vals, .. } if vals.is_empty() => None,
        FilterExpr::And(items) => items
            .into_iter()
            .map(without_empty_in)
            .collect::<Option<Vec<_>>>()
            .map(FilterExpr::And),
        FilterExpr::Or(items) => {
            let items: Vec<FilterExpr> = items.into_iter().filter_map(without_empty_in).collect();
            (!items.is_empty()).then_some(FilterExpr::Or(items))
        }
        other => Some(other),
    }
}

/// Each comparison's column and value (`None` for `IS NULL`, `contains`).
fn leaves(expr: &FilterExpr) -> Vec<(&str, Option<&FilterValue>)> {
    match expr {
        FilterExpr::Eq { col, val }
        | FilterExpr::Ne { col, val }
        | FilterExpr::Gt { col, val }
        | FilterExpr::Gte { col, val }
        | FilterExpr::Lt { col, val }
        | FilterExpr::Lte { col, val } => vec![(col.as_str(), Some(val))],
        FilterExpr::In { col, vals } => vals.iter().map(|val| (col.as_str(), Some(val))).collect(),
        FilterExpr::Contains { col, .. } | FilterExpr::IsNull { col, .. } => vec![(col.as_str(), None)],
        FilterExpr::And(items) | FilterExpr::Or(items) => items.iter().flat_map(leaves).collect(),
        FilterExpr::Sql(_) | FilterExpr::Related { .. } | FilterExpr::Columns { .. } => Vec::new(),
    }
}

fn contains_on_non_text<'a>(
    expr: &'a FilterExpr,
    columns: &BTreeMap<String, crate::schema::FieldType>,
) -> Option<&'a str> {
    use crate::schema::FieldType;
    match expr {
        FilterExpr::Contains { col, .. } if !matches!(columns.get(col), Some(FieldType::String | FieldType::Text)) => {
            Some(col)
        }
        FilterExpr::And(items) | FilterExpr::Or(items) => {
            items.iter().find_map(|item| contains_on_non_text(item, columns))
        }
        _ => None,
    }
}

/// Logs a refused `scope_with` clause once per resource and operation per process.
fn refused_once(slug: &str, op: &Op, problem: &str) {
    static LOGGED: std::sync::Mutex<std::collections::BTreeSet<(String, String)>> =
        std::sync::Mutex::new(std::collections::BTreeSet::new());
    let key = (slug.to_owned(), format!("{op:?}"));
    let first = LOGGED.lock().map(|mut logged| logged.insert(key)).unwrap_or(true);
    if first {
        tracing::error!(
            resource = slug,
            op = ?op,
            problem,
            "backroom: a `scope_with` clause was refused; it gives no rows"
        );
    }
}

/// A value decoded exactly as `K` and written back, never `null`. A number must come back as the
/// same number: an integer a float type can't hold exactly is refused.
fn exact<K: DeserializeOwned + Serialize>(value: &Value) -> Option<FilterValue> {
    to_filter_value(exact_json::<K>(value)?)
        .ok()
        .filter(|value| !matches!(value, FilterValue::Null))
}

/// [`exact`] as JSON: the value written back, never `null`.
fn exact_json<K: DeserializeOwned + Serialize>(value: &Value) -> Option<Value> {
    let decoded: K = serde_json::from_value(value.clone()).ok()?;
    let back = serde_json::to_value(decoded).ok()?;
    if let (Value::Number(given), Value::Number(written)) = (value, &back)
        && !same_number(given, written)
    {
        return None;
    }
    // An integer above `i64::MAX` would bind as a float: no key matches it exactly.
    if matches!(&back, Value::Number(number) if number.is_u64() && number.as_i64().is_none()) {
        return None;
    }
    (!back.is_null()).then_some(back)
}

/// Whether two JSON numbers are the same value (`7` and `7.0` are; `2^53 + 1` and `2^53` aren't).
fn same_number(a: &serde_json::Number, b: &serde_json::Number) -> bool {
    if let (Some(x), Some(y)) = (a.as_i64(), b.as_i64()) {
        return x == y;
    }
    if let (Some(x), Some(y)) = (a.as_u64(), b.as_u64()) {
        return x == y;
    }
    // A float on one side: an integer on the other must be one `f64` holds exactly.
    let fits = |n: &serde_json::Number| {
        n.as_i64().is_none_or(|int| int.unsigned_abs() <= 1 << 53) && n.as_u64().is_none_or(|int| int <= 1 << 53)
    };
    fits(a) && fits(b) && a.as_f64() == b.as_f64()
}

fn owner_key<K: DeserializeOwned + Serialize>(actor: &Actor) -> Option<FilterValue> {
    // A delegated agent's key is its owner's.
    exact::<K>(&crate::parse_human_actor_id(actor.owner_id()?)?)
}

/// `col = the actor's key` (decoded exactly as `K`), or, for an actor without a usable
/// key, a non-empty contradiction that matches no row on every database, `NULL` owners included
/// (an empty `IN` or group is refused by the store, and no clause would mean every row).
pub(crate) fn owned_expr<K: DeserializeOwned + Serialize>(actor: &Actor, col: &str) -> FilterExpr {
    match owner_key::<K>(actor) {
        Some(val) => FilterExpr::Eq {
            col: col.to_owned(),
            val,
        },
        None => FilterExpr::And(vec![
            FilterExpr::IsNull {
                col: col.to_owned(),
                is_null: true,
            },
            FilterExpr::IsNull {
                col: col.to_owned(),
                is_null: false,
            },
        ]),
    }
}

/// Whether `actor` has a user key that decodes exactly as `K` (`o.owned_by`).
pub(crate) fn has_owner_key<K: DeserializeOwned + Serialize>(actor: &Actor) -> bool {
    owner_key::<K>(actor).is_some()
}

/// The user key as `owned_by` stamps it (`null` without one), decoded
/// exactly, as `.owner(..)` and the actor-key stamps decode it.
pub(crate) fn owner_value<K: DeserializeOwned + Serialize>(actor: &Actor) -> Value {
    match actor_key::<K>(actor) {
        ActorKey::Key(key) => key,
        ActorKey::Keyless | ActorKey::Undecodable => Value::Null,
    }
}

/// The actor's key for a column of type `K`.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq)]
pub enum ActorKey {
    /// No owner id: a service, or an agent acting for nobody.
    Keyless,
    /// An owner id that isn't a user key decoding exactly as `K`.
    Undecodable,
    /// The key, as written back.
    Key(Value),
}

/// The actor's key as `K`, telling a keyless actor from an undecodable key before
/// decoding (which [`owner_key`]'s `Option` conflates).
/// An actor-key server value's decoder, for the column's type.
#[doc(hidden)]
pub type ActorKeyFn = fn(&Actor) -> ActorKey;

#[doc(hidden)]
pub fn actor_key<K: DeserializeOwned + Serialize>(actor: &Actor) -> ActorKey {
    let Some(owner) = actor.owner_id() else {
        return ActorKey::Keyless;
    };
    crate::parse_human_actor_id(owner)
        .and_then(|id| exact_json::<K>(&id))
        .map_or(ActorKey::Undecodable, ActorKey::Key)
}

#[derive(Clone, Debug)]
struct PolicyRule {
    who: Who,
    ops: Ops,
    effect: Effect,
}

/// A resource policy over model `M`. Unmatched actors are denied.
///
/// For an actor and an operation: a matching `deny` wins; else a matching `allow` allows; else the
/// matching `scope`s allow rows matching any of their filters; else the operation is denied.
pub struct Policy<M> {
    rules: Vec<PolicyRule>,
    error: Option<String>,
    /// Whether this is the policy a resource gets by not writing `fn policy()`: the panel's
    /// `default_policy` replaces it at boot. Only the trait's default (and a derived model's)
    /// sets it, so every policy a resource file writes, `admins()` included, stays its own.
    pub(crate) is_trait_default: bool,
    _model: PhantomData<fn() -> M>,
}

impl<M> Clone for Policy<M> {
    fn clone(&self) -> Self {
        Self {
            rules: self.rules.clone(),
            error: self.error.clone(),
            is_trait_default: self.is_trait_default,
            _model: PhantomData,
        }
    }
}

impl<M> std::fmt::Debug for Policy<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Policy").field("rules", &self.rules).finish()
    }
}

impl<M> Default for Policy<M> {
    fn default() -> Self {
        Self::admins()
    }
}

impl<M> Policy<M> {
    /// Denies everyone.
    pub const fn none() -> Self {
        Self {
            rules: Vec::new(),
            error: None,
            is_trait_default: false,
            _model: PhantomData,
        }
    }

    /// What a resource file without `fn policy()` gets: [`admins`](Self::admins),
    /// marked so the panel's `default_policy` can take its place.
    pub(crate) fn trait_default() -> Self {
        Self {
            is_trait_default: true,
            ..Self::admins()
        }
    }

    /// The same rules over another model. A panel's default policy is a `Policy<()>`: its rules
    /// name no columns of `M` at compile time, and the resource's own boot checks still run on
    /// whatever it reads.
    pub(crate) fn into_for<N>(self) -> Policy<N> {
        Policy {
            rules: self.rules,
            error: self.error,
            is_trait_default: false,
            _model: PhantomData,
        }
    }

    /// Denies everyone: the same as [`none`](Self::none), for a resource that stays shut whatever
    /// the panel's `default_policy` grants.
    pub const fn deny_all() -> Self {
        Self::none()
    }

    /// Why the policy can't be used (a filter compared a column with an array or object); boot
    /// fails with it.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Human actors holding one of the panel's admin roles get every operation. Agents and
    /// services get nothing, an admin's own agent included: for a resource only people may touch.
    pub fn human_admins() -> Self {
        Self::none().rule(Who::HumanAdmins, Ops::ALL, Effect::Allow)
    }

    /// Actors holding one of the panel's admin roles get every operation (the zero-config
    /// default): admins, and agents acting for one, within what that admin may do at the time.
    /// `.human_only()` and `.redact()` fields stay closed to agents, and a bot that acts for
    /// nobody can't hold an admin role.
    pub fn admins() -> Self {
        Self::none().rule(Who::Admins, Ops::ALL, Effect::Allow)
    }

    /// Allows `ops` to actors holding one of `roles`.
    #[must_use]
    pub fn allow<S: Into<String>>(self, roles: impl IntoIterator<Item = S>, ops: Ops) -> Self {
        self.rule(Who::roles(roles), ops, Effect::Allow)
    }

    /// Denies `ops` to actors holding one of `roles`, whatever else allows them.
    #[must_use]
    pub fn deny<S: Into<String>>(self, roles: impl IntoIterator<Item = S>, ops: Ops) -> Self {
        self.rule(Who::roles(roles), ops, Effect::Deny)
    }

    /// Denies `ops` to every agent and service, whatever else allows them: people keep what the
    /// other rules give them. [`Ops::WRITE`] is create, update and delete only; add
    /// [`Ops::ACTIONS`], or use [`Ops::ALL`], to keep actions and the trash to people too.
    #[must_use]
    pub fn deny_agents(self, ops: Ops) -> Self {
        self.rule(Who::NonHuman, ops, Effect::Deny)
    }

    /// Allows `ops` to actors holding one of `roles` on rows matching `filter`.
    #[must_use]
    pub fn scope<S: Into<String>>(mut self, roles: impl IntoIterator<Item = S>, ops: Ops, filter: Clause<M>) -> Self {
        let refused = match filter.expr {
            Ok(Some(expr)) if expr.has_relative() => {
                "a day relative to today resolves on the panel clock and can't be used in a policy scope; use a view, \
                 a named filter, a metric filter or a row tone"
                    .to_owned()
            }
            Ok(Some(expr)) if !expr.has_related() => {
                return self.rule(Who::roles(roles), ops, Effect::Scope(expr));
            }
            // A scope is enforced by every store on every path, and a relation predicate
            // reads another resource; and `Clause::all()` alone would be a scope that narrows
            // nothing.
            Ok(Some(_)) => {
                "a relation predicate can't be a policy scope; put it in a view or a named filter".to_owned()
            }
            Ok(None) => {
                "a bare `Clause::all()` can't be a policy scope; allow the operations with `.allow(..)`".to_owned()
            }
            Err(error) => error,
        };
        self.error.get_or_insert(refused);
        self.is_trait_default = false;
        self
    }

    /// Allows `ops` to actors holding one of `roles` on the rows whose `column` is their
    /// user key, decoded exactly as the column's type (the user `"42"` never matches the integer
    /// `42`). An agent acting for a person has that person's key. A bot or service acting for
    /// nobody, and anyone whose key doesn't decode, gets no rows from it.
    #[must_use]
    pub fn owner<S: Into<String>, K: DeserializeOwned + Serialize + 'static>(
        self,
        roles: impl IntoIterator<Item = S>,
        ops: Ops,
        column: Column<M, K>,
    ) -> Self {
        let dynamic = Dynamic::Owner {
            column: column.name(),
            key: owner_key::<K>,
        };
        self.rule(Who::roles(roles), ops, Effect::Dynamic(dynamic))
    }

    /// Allows `ops` to actors holding one of `roles` on the rows whose `column` equals
    /// their claim `claim` (`IN` for a list). Each value decodes exactly as the column's type; a
    /// missing claim, an empty list, or a value that doesn't decode gives no rows.
    #[must_use]
    pub fn tenant<S: Into<String>, K: DeserializeOwned + Serialize + 'static>(
        mut self,
        roles: impl IntoIterator<Item = S>,
        ops: Ops,
        column: Column<M, K>,
        claim: &str,
    ) -> Self {
        if !crate::claims::valid_name(claim) {
            self.error.get_or_insert(format!(
                "`tenant(..)`: `{claim}` isn't a claim name (a lowercase letter, then up to 63 of a–z, 0–9 and _)"
            ));
            self.is_trait_default = false;
            return self;
        }
        let dynamic = Dynamic::Tenant {
            column: column.name(),
            claim: claim.to_owned(),
            decode: exact::<K>,
        };
        self.rule(Who::roles(roles), ops, Effect::Dynamic(dynamic))
    }

    /// Allows `ops` to actors holding one of `roles` on the rows matching the clause `f`
    /// returns for them (`None`: no rows). `f` reads the actor only. Each clause is checked on its
    /// own: an error, a bare `Clause::all()`, a relation predicate, an opaque `Clause::sql`, an
    /// undeclared column, or a value its column can't hold exactly gives no rows (and is logged
    /// once). An empty `is_in` is no rows.
    #[must_use]
    pub fn scope_with<S, F>(self, roles: impl IntoIterator<Item = S>, ops: Ops, f: F) -> Self
    where
        S: Into<String>,
        F: Fn(&Actor) -> Option<Clause<M>> + Send + Sync + 'static,
    {
        let scope: ScopeFn = Arc::new(move |actor| f(actor).map(|clause| clause.expr));
        self.rule(Who::roles(roles), ops, Effect::Dynamic(Dynamic::With(scope)))
    }

    /// Whether any rule is dynamic (the manifest's `scope_dynamic`).
    pub(crate) fn is_dynamic(&self) -> bool {
        self.rules.iter().any(|rule| matches!(rule.effect, Effect::Dynamic(_)))
    }

    /// The clauses of the `scope` rules, for the boot check.
    pub(crate) fn static_scopes(&self) -> impl Iterator<Item = &FilterExpr> {
        self.rules.iter().filter_map(|rule| match &rule.effect {
            Effect::Scope(expr) => Some(expr),
            _ => None,
        })
    }

    /// The columns `scope`, `owner` and `tenant` rules read, for the boot check.
    pub(crate) fn referenced_columns(&self) -> Vec<&str> {
        let mut columns = Vec::new();
        for rule in &self.rules {
            match &rule.effect {
                Effect::Scope(expr) => columns.extend(expr.columns()),
                Effect::Dynamic(Dynamic::Owner { column, .. } | Dynamic::Tenant { column, .. }) => {
                    columns.push(*column);
                }
                _ => {}
            }
        }
        columns
    }

    fn rule(mut self, who: Who, ops: Ops, effect: Effect) -> Self {
        self.rules.push(PolicyRule { who, ops, effect });
        self.is_trait_default = false;
        self
    }

    /// The decision for `actor` attempting `op`, given the panel's admin roles.
    ///
    /// A `scope_with` clause is checked here without the resource's column types; the kernel's
    /// own decisions check those too.
    pub fn decide(&self, actor: &Actor, op: &Op, admin_roles: &[String]) -> Access {
        self.decide_in(actor, op, admin_roles, &Env::default())
    }

    fn matching<'a>(&'a self, actor: &'a Actor, op: &'a Op, admin_roles: &'a [String]) -> Vec<&'a PolicyRule> {
        self.rules
            .iter()
            .filter(|rule| rule.ops.contains(op) && rule.who.matches(actor, admin_roles))
            .collect()
    }

    /// [`decide`](Self::decide) with what the resource knows.
    pub(crate) fn decide_in(&self, actor: &Actor, op: &Op, admin_roles: &[String], env: &Env<'_>) -> Access {
        self.decide_traced(actor, op, admin_roles, env, &mut NoTrace)
    }

    /// [`decide_in`](Self::decide_in), recording the rules that decided into `trace`: the first
    /// matching `deny`, else the first matching `allow`, else every matching scope rule.
    pub(crate) fn decide_traced<T: Trace>(
        &self,
        actor: &Actor,
        op: &Op,
        admin_roles: &[String],
        env: &Env<'_>,
        trace: &mut T,
    ) -> Access {
        let matching = self.matching(actor, op, admin_roles);
        if let Some(rule) = matching.iter().find(|rule| matches!(rule.effect, Effect::Deny)) {
            trace.decides(CheckKind::Policy, Verdict::Denied, || {
                format!("`deny` for {} matches `{}`", rule.who.describe(), op_name(op))
            });
            return Access::Deny;
        }
        if let Some(rule) = matching.iter().find(|rule| matches!(rule.effect, Effect::Allow)) {
            trace.check(CheckKind::Policy, Verdict::Allowed, || {
                format!("`allow` for {} matches `{}`", rule.who.describe(), op_name(op))
            });
            return Access::Allow;
        }
        // A scope rule's rows for this actor: `None` for a rule that isn't one, `Some(None)` for
        // one that gives no rows.
        let rows = |rule: &PolicyRule| match &rule.effect {
            Effect::Scope(filter) => Some(Some(filter.clone())),
            // A hypothetical actor's dynamic rule is a placeholder that matches no row
            // and that `inspect` prints as the rule.
            Effect::Dynamic(dynamic) if env.symbolic => Some(dynamic.applies_to(actor).then(|| dynamic.symbolic())),
            Effect::Dynamic(dynamic) => Some(dynamic.resolve(actor, env, op)),
            _ => None,
        };
        if trace.explain().is_none() {
            // Nothing to record: the scopes alone, collected once.
            let scopes: Vec<FilterExpr> = matching.iter().filter_map(|rule| rows(rule).flatten()).collect();
            return combine(scopes);
        }
        // Each scope rule's outcome, in rule order, before any is recorded: whether one gives
        // rows decides which check controls.
        let outcomes: Vec<(&PolicyRule, Option<FilterExpr>)> = matching
            .iter()
            .filter_map(|rule| rows(rule).map(|scope| (*rule, scope)))
            .collect();
        let any_rows = outcomes.iter().any(|(_, scope)| scope.is_some());
        let mut decided = false;
        let mut scopes = Vec::new();
        for (rule, scope) in outcomes {
            match (&rule.effect, scope) {
                (Effect::Scope(_), Some(scope)) => {
                    let detail = || {
                        format!(
                            "`scope` for {}: {}",
                            rule.who.describe(),
                            crate::inspect::describe(&scope)
                        )
                    };
                    record(trace, &mut decided, Verdict::Conditional, detail);
                    scopes.push(scope);
                }
                (Effect::Dynamic(dynamic), Some(scope)) if env.symbolic => {
                    record(trace, &mut decided, Verdict::Conditional, || {
                        format!("{} (needs a concrete actor)", dynamic.describe())
                    });
                    scopes.push(scope);
                }
                (Effect::Dynamic(dynamic), Some(scope)) => {
                    let detail = || format!("{}: {}", dynamic.describe(), crate::inspect::describe(&scope));
                    record(trace, &mut decided, Verdict::Conditional, detail);
                    scopes.push(scope);
                }
                (Effect::Dynamic(dynamic), None) => {
                    let detail = || format!("{} matches no rows for this actor", dynamic.describe());
                    if any_rows {
                        trace.check(CheckKind::Policy, Verdict::Denied, detail);
                    } else {
                        record(trace, &mut decided, Verdict::Denied, detail);
                    }
                }
                _ => {}
            }
        }
        if scopes.is_empty() && !decided {
            trace.decides(CheckKind::Policy, Verdict::Denied, || {
                let mut roles = actor.roles.clone();
                roles.sort();
                format!(
                    "no rule matches `{}` for {} [{}]",
                    op_name(op),
                    kind_name(actor.kind),
                    roles.join(", ")
                )
            });
        }
        combine(scopes)
    }
}

/// The access the matching scope rules' rows give: none, one, or any of them.
fn combine(mut scopes: Vec<FilterExpr>) -> Access {
    match scopes.len() {
        0 => Access::Deny,
        1 => Access::Scope(scopes.remove(0)),
        _ => Access::Scope(FilterExpr::Or(scopes)),
    }
}

/// Records a policy check; the first one recorded this way decides.
fn record<T: Trace>(trace: &mut T, decided: &mut bool, verdict: Verdict, detail: impl FnOnce() -> String) {
    if *decided {
        trace.check(CheckKind::Policy, verdict, detail);
    } else {
        *decided = true;
        trace.decides(CheckKind::Policy, verdict, detail);
    }
}

/// An actor kind as details name it.
pub(crate) fn kind_name(kind: ActorKind) -> &'static str {
    match kind {
        ActorKind::Human => "human",
        ActorKind::Agent => "agent",
        ActorKind::Service => "service",
    }
}

impl Who {
    fn roles<S: Into<String>>(roles: impl IntoIterator<Item = S>) -> Self {
        Self::Roles(roles.into_iter().map(Into::into).collect())
    }

    /// Who the rule matches, as a detail names it.
    fn describe(&self) -> String {
        match self {
            Self::Admins => "admins".to_owned(),
            Self::HumanAdmins => "human admins".to_owned(),
            Self::NonHuman => "agents and services".to_owned(),
            Self::Roles(roles) => format!("roles [{}]", roles.join(", ")),
        }
    }

    fn matches(&self, actor: &Actor, admin_roles: &[String]) -> bool {
        match self {
            Self::Admins => actor.has_any_role(admin_roles),
            Self::HumanAdmins => actor.kind == ActorKind::Human && actor.has_any_role(admin_roles),
            Self::NonHuman => actor.kind != ActorKind::Human,
            Self::Roles(roles) => actor.has_any_role(roles),
        }
    }
}

/// A typed row filter over model `M`, built with [`field`] and combined with `&` and `|`.
pub struct Clause<M> {
    /// The expression; `Ok(None)` is [`Clause::all`].
    expr: Result<Option<FilterExpr>, String>,
    _model: PhantomData<fn() -> M>,
}

impl<M> Clone for Clause<M> {
    fn clone(&self) -> Self {
        Self {
            expr: self.expr.clone(),
            _model: PhantomData,
        }
    }
}

impl<M> std::fmt::Debug for Clause<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.expr.fmt(f)
    }
}

impl<M> Clause<M> {
    fn new(expr: Result<FilterExpr, String>) -> Self {
        Self {
            expr: expr.map(Some),
            _model: PhantomData,
        }
    }

    /// The kernel expression.
    ///
    /// # Errors
    ///
    /// Fails when a comparison used an array or object value, or for a bare [`Clause::all`] (it is
    /// only the inner clause of a relation predicate).
    pub fn into_expr(self) -> Result<FilterExpr, String> {
        self.expr?.ok_or_else(|| {
            "`Clause::all()` matches every row; it only goes inside `Clause::has`, `doesnt_have`, `related` or \
             `not_related`"
                .to_owned()
        })
    }

    /// The expression as built: `Ok(None)` for [`Clause::all`].
    pub(crate) fn into_parts(self) -> Result<Option<FilterExpr>, String> {
        self.expr
    }

    /// The empty clause: every row. It is the inner clause of a relation predicate that asks only
    /// whether a related row exists (`Clause::doesnt_have(Article::tags, Clause::all())`); `&`
    /// with another clause is that clause. On its own it is no filter, and as a policy scope a
    /// boot error.
    pub const fn all() -> Self {
        Self {
            expr: Ok(None),
            _model: PhantomData,
        }
    }

    /// This clause, refused when it compares two columns or a day relative to today: it filters
    /// another resource's rows (`site`), whose field kinds the kernel doesn't resolve against.
    pub(crate) fn on_other_rows(self, site: &str) -> Self {
        Self {
            expr: self.expr.and_then(|expr| match &expr {
                Some(inner) if inner.has_relative() => Err(format!(
                    "a day relative to today can't be used in {site}; use a view, a named filter, a metric filter or a row tone"
                )),
                Some(inner) if inner.has_columns() => Err(format!("a column comparison can't be used in {site}")),
                _ => Ok(expr),
            }),
            _model: PhantomData,
        }
    }

    /// The relation node over `predicate` with `inner` (refused past two levels of nesting).
    fn relation<N>(predicate: crate::relations::Predicate, negate: bool, inner: Clause<N>) -> Self {
        let inner = inner.on_other_rows("a relation predicate's inner clause");
        Self {
            expr: inner.expr.and_then(|inner| {
                if inner.as_ref().map_or(0, FilterExpr::related_depth) >= crate::relations::MAX_PREDICATE_DEPTH {
                    return Err("relation predicates nest at most two deep; flatten the clause".to_owned());
                }
                Ok(Some(FilterExpr::Related {
                    decl: crate::relations::DeclId::unbound(predicate),
                    negate,
                    inner: inner.map(Box::new),
                }))
            }),
            _model: PhantomData,
        }
    }

    /// An opaque operand: a database condition over **this row's** declared columns, such as a JSON
    /// path, which the kernel can't inspect. `reads` names every column it reads (at least one);
    /// they are gated like any other column, and `inspect` prints "opaque (reads …)".
    ///
    /// ```ignore
    /// Clause::sql((Product::specs,), Product::specs.path("color").eq(color))
    /// ```
    ///
    /// Subqueries into other tables are out of contract (they'd read another resource without its
    /// scope); metrics refuse opaque clauses.
    pub fn sql(reads: impl crate::model_resource::IntoColumns<M>, condition: laravel::db::Condition) -> Self {
        let reads: Vec<String> = reads.column_names().into_iter().map(str::to_owned).collect();
        if reads.is_empty() {
            return Self::new(Err("an opaque clause must declare the columns it reads".to_owned()));
        }
        let name = reads.join(", ");
        Self::new(Ok(FilterExpr::Sql(crate::security::SqlCondition::new(
            reads, condition, name,
        ))))
    }

    /// Every clause at once (`&` over them all); none is [`Clause::all`].
    #[must_use]
    pub fn all_of(clauses: impl IntoIterator<Item = Self>) -> Self {
        clauses.into_iter().fold(Self::all(), |all, clause| all & clause)
    }

    /// The kernel expression, `None` for [`Clause::all`] (the scoped reader reads it as
    /// no extra predicate).
    pub(crate) fn into_optional_expr(self) -> Result<Option<FilterExpr>, String> {
        self.expr
    }

    /// A clause from a kernel expression (for custom resources and stores).
    pub const fn from_expr(expr: FilterExpr) -> Self {
        Self {
            expr: Ok(Some(expr)),
            _model: PhantomData,
        }
    }
}

// Relation predicates.
impl<M: laravel::model::Model> Clause<M> {
    /// Rows with at least one related row the viewer can see that matches `inner`, through a
    /// many-to-many method (`Clause::has(Article::tags, field(Tag::featured).eq(true))`) or a
    /// child's belongs-to column (`Clause::has(Product::supplier_id, ..)` on suppliers). `inner`
    /// may itself hold one more relation predicate (two levels at most).
    ///
    /// Only static clauses take one: `Filter::toggle`, `View::filter`, and an `f.count` / `f.sum`
    /// filter (`.filter`, or `.filter_with`'s shape). It is never a policy scope, a base query, a
    /// default filter or a metric's filter (a boot error each).
    pub fn has<S: crate::relations::AggregateSource<M>>(source: S, inner: Clause<S::Target>) -> Self {
        Self::relation(Self::through(source), false, inner)
    }

    /// Rows with no related row the viewer can see that matches `inner` (`NOT EXISTS`): see
    /// [`has`](Self::has). Related rows the viewer can't see are ignored, as if they didn't exist.
    pub fn doesnt_have<S: crate::relations::AggregateSource<M>>(source: S, inner: Clause<S::Target>) -> Self {
        Self::relation(Self::through(source), true, inner)
    }

    /// Rows whose belongs-to column `fk` points at a row the viewer can see that matches `inner`
    /// (`Clause::related(Order::product_id, field(Product::active).eq(true))`). With
    /// [`Clause::all`] as `inner`, name the target: `Clause::<Product>::all()`.
    pub fn related<K, N: laravel::model::Model>(fk: laravel::model::Column<M, K>, inner: Clause<N>) -> Self {
        Self::relation(Self::belongs_to::<K, N>(fk), false, inner)
    }

    /// The negation of [`related`](Self::related): `fk IS NULL OR NOT EXISTS (..)`, so a row with no
    /// key, or whose related row the viewer can't see, matches.
    pub fn not_related<K, N: laravel::model::Model>(fk: laravel::model::Column<M, K>, inner: Clause<N>) -> Self {
        Self::relation(Self::belongs_to::<K, N>(fk), true, inner)
    }

    fn through<S: crate::relations::AggregateSource<M>>(source: S) -> crate::relations::Predicate {
        crate::relations::Predicate {
            source: crate::relations::ModelRef::of::<M>(),
            kind: crate::relations::PredicateKind::Source(source.__source()),
        }
    }

    fn belongs_to<K, N: laravel::model::Model>(fk: laravel::model::Column<M, K>) -> crate::relations::Predicate {
        crate::relations::Predicate {
            source: crate::relations::ModelRef::of::<M>(),
            kind: crate::relations::PredicateKind::BelongsTo {
                fk: crate::relations::ColumnRef::of(fk),
                target: crate::relations::ModelRef::of::<N>(),
            },
        }
    }
}

/// The old name of [`Clause`], kept for internal callers.
#[doc(hidden)]
pub type Filter<M> = Clause<M>;

impl<M> BitAnd for Clause<M> {
    type Output = Self;

    /// Both clauses; [`Clause::all`] narrows nothing.
    fn bitand(self, other: Self) -> Self {
        Self {
            expr: self.expr.and_then(|left| {
                other.expr.map(|right| match (left, right) {
                    (Some(left), Some(right)) => Some(left.and(right)),
                    (one, other) => one.or(other),
                })
            }),
            _model: PhantomData,
        }
    }
}

impl<M> BitOr for Clause<M> {
    type Output = Self;

    /// Either clause; with [`Clause::all`] on either side, every row.
    fn bitor(self, other: Self) -> Self {
        Self {
            expr: self.expr.and_then(|left| {
                other.expr.map(|right| {
                    let (left, right) = (left?, right?);
                    let mut items = Vec::new();
                    for expr in [left, right] {
                        match expr {
                            // An empty group stays, so validation still refuses it.
                            FilterExpr::Or(inner) if !inner.is_empty() => items.extend(inner),
                            other => items.push(other),
                        }
                    }
                    Some(FilterExpr::Or(items))
                })
            }),
            _model: PhantomData,
        }
    }
}

/// A value for a column of type `T`: `T` itself, or the inner value of an `Option<T>` column.
pub trait ColumnArg<T> {
    /// The value as JSON.
    fn into_json(self) -> Value;
}

impl<T: Serialize> ColumnArg<T> for T {
    fn into_json(self) -> Value {
        serde_json::to_value(&self).unwrap_or(Value::Null)
    }
}

impl<T: Serialize> ColumnArg<Option<T>> for T {
    fn into_json(self) -> Value {
        serde_json::to_value(&self).unwrap_or(Value::Null)
    }
}

impl ColumnArg<String> for &str {
    fn into_json(self) -> Value {
        Value::String(self.to_owned())
    }
}

impl ColumnArg<Option<String>> for &str {
    fn into_json(self) -> Value {
        Value::String(self.to_owned())
    }
}

pub(crate) fn to_filter_value(value: Value) -> Result<FilterValue, String> {
    Ok(match value {
        Value::Bool(flag) => FilterValue::Bool(flag),
        Value::Number(number) => number.as_i64().map_or_else(
            || FilterValue::Float(number.as_f64().unwrap_or(f64::NAN)),
            FilterValue::Int,
        ),
        Value::String(text) => FilterValue::Str(text),
        Value::Null => FilterValue::Null,
        Value::Array(_) | Value::Object(_) => {
            return Err("a filter compares a column with a scalar, not an array or object".to_owned());
        }
    })
}

/// A column to filter on: `field(Article::status).ne(ArticleStatus::Published)`.
pub const fn field<M, T>(column: Column<M, T>) -> FieldFilter<M, T> {
    FieldFilter {
        name: column.name(),
        _types: PhantomData,
    }
}

/// See [`field`].
pub struct FieldFilter<M, T> {
    name: &'static str,
    _types: PhantomData<fn() -> (M, T)>,
}

impl<M, T> FieldFilter<M, T> {
    fn compare(&self, value: Value, build: impl FnOnce(String, FilterValue) -> FilterExpr) -> Clause<M> {
        let name = self.name;
        Clause::new(
            to_filter_value(value)
                .map(|val| build(name.to_owned(), val))
                .map_err(|error| format!("`{name}`: {error}")),
        )
    }

    /// `column = value`.
    pub fn eq(&self, value: impl ColumnArg<T>) -> Clause<M> {
        self.compare(value.into_json(), |col, val| FilterExpr::Eq { col, val })
    }

    /// `column <> value`.
    pub fn ne(&self, value: impl ColumnArg<T>) -> Clause<M> {
        self.compare(value.into_json(), |col, val| FilterExpr::Ne { col, val })
    }

    /// `column > value`.
    pub fn gt(&self, value: impl ColumnArg<T>) -> Clause<M> {
        self.compare(value.into_json(), |col, val| FilterExpr::Gt { col, val })
    }

    /// `column >= value`.
    pub fn ge(&self, value: impl ColumnArg<T>) -> Clause<M> {
        self.compare(value.into_json(), |col, val| FilterExpr::Gte { col, val })
    }

    /// `column < value`.
    pub fn lt(&self, value: impl ColumnArg<T>) -> Clause<M> {
        self.compare(value.into_json(), |col, val| FilterExpr::Lt { col, val })
    }

    /// `column <= value`.
    pub fn le(&self, value: impl ColumnArg<T>) -> Clause<M> {
        self.compare(value.into_json(), |col, val| FilterExpr::Lte { col, val })
    }

    /// `column IN (values)`.
    pub fn is_in<V: ColumnArg<T>>(&self, values: impl IntoIterator<Item = V>) -> Clause<M> {
        let name = self.name;
        Clause::new(
            values
                .into_iter()
                .map(|value| to_filter_value(value.into_json()))
                .collect::<Result<Vec<_>, _>>()
                .map(|vals| FilterExpr::In {
                    col: name.to_owned(),
                    vals,
                })
                .map_err(|error| format!("`{name}`: {error}")),
        )
    }

    /// `column IS NULL`.
    pub fn is_null(&self) -> Clause<M> {
        Clause::new(Ok(FilterExpr::IsNull {
            col: self.name.to_owned(),
            is_null: true,
        }))
    }

    /// `column IS NOT NULL`.
    pub fn is_not_null(&self) -> Clause<M> {
        Clause::new(Ok(FilterExpr::IsNull {
            col: self.name.to_owned(),
            is_null: false,
        }))
    }
}

/// The farthest a [`RelativeDate`] reaches from today, in days (two years, as `within`).
pub const MAX_RELATIVE_DAYS: u16 = 730;

/// A day counted from today on the panel's clock ([`BackroomPanel::timezone`]). A clause holding
/// one is resolved each time a request uses it, so "placed in the last 7 days" stays true tomorrow.
///
/// [`BackroomPanel::timezone`]: crate::BackroomPanel::timezone
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RelativeDate {
    /// Today, moved by `offset_days` (negative: in the past).
    Today {
        /// Days from today.
        offset_days: i16,
    },
}

impl RelativeDate {
    /// Today.
    pub const fn today() -> Self {
        Self::Today { offset_days: 0 }
    }

    /// The day `days` days before today (past [`MAX_RELATIVE_DAYS`], the clause is refused).
    pub const fn days_ago(days: u16) -> Self {
        Self::Today {
            offset_days: if days > i16::MAX as u16 {
                i16::MIN
            } else {
                -(days as i16)
            },
        }
    }

    /// The day `days` days after today (past [`MAX_RELATIVE_DAYS`], the clause is refused).
    pub const fn days_ahead(days: u16) -> Self {
        Self::Today {
            offset_days: if days > i16::MAX as u16 { i16::MAX } else { days as i16 },
        }
    }

    /// Days from today.
    pub const fn offset_days(self) -> i16 {
        match self {
            Self::Today { offset_days } => offset_days,
        }
    }

    /// This day moved by `days`.
    const fn shifted(self, days: i16) -> Self {
        Self::Today {
            offset_days: self.offset_days().saturating_add(days),
        }
    }

    /// The day on `today`.
    pub(crate) fn on(self, today: jiff::civil::Date) -> jiff::civil::Date {
        today
            .checked_add(jiff::Span::new().days(i64::from(self.offset_days())))
            .unwrap_or(today)
    }
}

impl Serialize for RelativeDate {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(1))?;
        map.serialize_entry("today", &self.offset_days())?;
        map.end()
    }
}

mod sealed {
    pub trait Sealed {
        fn date_only() -> bool
        where
            Self: Sized,
        {
            false
        }
    }
    impl Sealed for jiff::civil::Date {
        fn date_only() -> bool {
            true
        }
    }
    impl Sealed for jiff::civil::DateTime {}
    impl Sealed for jiff::Timestamp {}
    impl<T: Sealed> Sealed for Option<T> {
        fn date_only() -> bool {
            T::date_only()
        }
    }
}

/// The column types a [`RelativeDate`] compares with: `Date`, `DateTime` and `Timestamp` (from
/// `laravel::time`), or an `Option` of one.
pub trait DateColumn: sealed::Sealed {}
impl DateColumn for jiff::civil::Date {}
impl DateColumn for jiff::civil::DateTime {}
impl DateColumn for jiff::Timestamp {}
impl<T: DateColumn> DateColumn for Option<T> {}

impl<M, T: DateColumn> FieldFilter<M, T> {
    /// `build` over `day` moved by `shift`: the limit applies to the day the caller wrote, so
    /// `on_or_before(days_ahead(730))` holds and `after(days_ago(731))` doesn't, though their
    /// bounds are the day after.
    fn relative(
        &self,
        day: RelativeDate,
        shift: i16,
        build: impl FnOnce(String, FilterValue) -> FilterExpr,
    ) -> Clause<M> {
        let name = self.name;
        if day.offset_days().unsigned_abs() > MAX_RELATIVE_DAYS {
            return Clause::new(Err(format!(
                "`{name}`: a relative day reaches at most {MAX_RELATIVE_DAYS} days from today"
            )));
        }
        Clause::new(Ok(build(name.to_owned(), FilterValue::Relative(day.shifted(shift)))))
    }

    /// The column's day is before `day`: `column < the start of day`. On 10 December,
    /// `field(Order::placed_on).before(RelativeDate::days_ago(7))` holds for 2 December and earlier.
    pub fn before(&self, day: RelativeDate) -> Clause<M> {
        self.relative(day, 0, |col, val| FilterExpr::Lt { col, val })
    }

    /// The column's day is `day` or earlier: `column < the start of the day after`.
    pub fn on_or_before(&self, day: RelativeDate) -> Clause<M> {
        self.relative(day, 1, |col, val| FilterExpr::Lt { col, val })
    }

    /// The column's day is after `day`: `column >= the start of the day after`.
    pub fn after(&self, day: RelativeDate) -> Clause<M> {
        self.relative(day, 1, |col, val| FilterExpr::Gte { col, val })
    }

    /// The column's day is `day` or later: `column >= the start of day`.
    pub fn on_or_after(&self, day: RelativeDate) -> Clause<M> {
        self.relative(day, 0, |col, val| FilterExpr::Gte { col, val })
    }
}

impl<M> Clause<M> {
    /// The column falls on today's civil day in the panel time zone.
    pub fn eq_today<T: DateColumn>(column: Column<M, T>) -> Self {
        let f = field(column);
        if T::date_only() {
            f.relative(RelativeDate::today(), 0, |col, val| FilterExpr::Eq { col, val })
        } else {
            f.on_or_after(RelativeDate::today()) & f.on_or_before(RelativeDate::today())
        }
    }

    /// The column's day is before today (on the panel's clock): `field(col).before(today())`.
    pub fn lt_today<T: DateColumn>(column: Column<M, T>) -> Self {
        field(column).before(RelativeDate::today())
    }

    /// The column's day is today or earlier.
    pub fn lte_today<T: DateColumn>(column: Column<M, T>) -> Self {
        field(column).on_or_before(RelativeDate::today())
    }

    /// The column's day is after today.
    pub fn gt_today<T: DateColumn>(column: Column<M, T>) -> Self {
        field(column).after(RelativeDate::today())
    }

    /// The column's day is today or later.
    pub fn gte_today<T: DateColumn>(column: Column<M, T>) -> Self {
        field(column).on_or_after(RelativeDate::today())
    }

    /// The column's day is before the day `days` days ago: on 10 December,
    /// `Clause::before_days(Order::placed_on, 7)` holds for 2 December and earlier. The same as
    /// `field(col).before(RelativeDate::days_ago(days))`.
    pub fn before_days<T: DateColumn>(column: Column<M, T>, days: u16) -> Self {
        field(column).before(RelativeDate::days_ago(days))
    }

    /// The column's day is after the day `days` days ahead: on 10 December,
    /// `Clause::after_days(Task::due_on, 7)` holds for 18 December and later. The same as
    /// `field(col).after(RelativeDate::days_ahead(days))`.
    pub fn after_days<T: DateColumn>(column: Column<M, T>, days: u16) -> Self {
        field(column).after(RelativeDate::days_ahead(days))
    }

    fn columns<T, U>(left: Column<M, T>, op: crate::security::ColumnOp, right: Column<M, U>) -> Self {
        Self::new(Ok(FilterExpr::Columns {
            left: left.name().to_owned(),
            op,
            right: right.name().to_owned(),
        }))
    }

    /// `left = right`: two stored columns of the same row. A row where either is null never
    /// matches. Bools, enums with the same values, UUIDs and keys of the same target compare for
    /// equality; a string key compares case-insensitively on MySQL's default collation, as a
    /// filter on it does.
    pub fn col_eq<T, U>(left: Column<M, T>, right: Column<M, U>) -> Self {
        Self::columns(left, crate::security::ColumnOp::Eq, right)
    }

    /// `left <> right` (a null on either side never matches).
    pub fn col_ne<T, U>(left: Column<M, T>, right: Column<M, U>) -> Self {
        Self::columns(left, crate::security::ColumnOp::Ne, right)
    }

    /// `left < right`: numbers with numbers, or dates with the same kind of date. Text is refused
    /// (databases order it differently).
    pub fn col_lt<T, U>(left: Column<M, T>, right: Column<M, U>) -> Self {
        Self::columns(left, crate::security::ColumnOp::Lt, right)
    }

    /// `left <= right`.
    pub fn col_lte<T, U>(left: Column<M, T>, right: Column<M, U>) -> Self {
        Self::columns(left, crate::security::ColumnOp::Lte, right)
    }

    /// `left > right`.
    pub fn col_gt<T, U>(left: Column<M, T>, right: Column<M, U>) -> Self {
        Self::columns(left, crate::security::ColumnOp::Gt, right)
    }

    /// `left >= right`.
    pub fn col_gte<T, U>(left: Column<M, T>, right: Column<M, U>) -> Self {
        Self::columns(left, crate::security::ColumnOp::Gte, right)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn actor(kind: ActorKind, roles: &[&str]) -> Actor {
        Actor {
            id: "x".into(),
            kind,
            roles: roles.iter().map(|role| (*role).to_owned()).collect(),
            token_id: None,
            on_behalf_of: None,
            access_mode: crate::AccessMode::Full,
            claims: Default::default(),
        }
    }

    fn scope(col: &str) -> Clause<()> {
        Clause::new(Ok(FilterExpr::eq(col, "x")))
    }

    #[test]
    fn only_the_trait_default_gives_way_to_the_panel_default() {
        let inherited = Policy::<()>::trait_default();
        assert!(inherited.is_trait_default);
        let admin = actor(ActorKind::Human, &["admin"]);
        let admins = ["admin".to_owned()];
        assert!(matches!(inherited.decide(&admin, &Op::List, &admins), Access::Allow));
        // Every policy a resource writes is its own, the same rules included.
        assert!(!Policy::<()>::human_admins().is_trait_default);
        assert!(!Policy::<()>::default().is_trait_default);
        assert!(
            !Policy::<()>::trait_default()
                .allow(["viewer"], Ops::READ)
                .is_trait_default
        );
        // The panel's default carries its rules (and its error) over to any model.
        let viewer = actor(ActorKind::Human, &["viewer"]);
        let default = Policy::<()>::human_admins().allow(["viewer"], Ops::READ);
        let moved: Policy<String> = default.into_for();
        assert!(!moved.is_trait_default);
        assert!(matches!(moved.decide(&viewer, &Op::List, &admins), Access::Allow));
        assert!(matches!(moved.decide(&viewer, &Op::Update, &admins), Access::Deny));
        let broken: Policy<String> = Policy::<()>::none().scope(["x"], Ops::READ, Clause::all()).into_for();
        assert!(
            broken
                .error()
                .is_some_and(|error| error.contains("bare `Clause::all()`"))
        );
        // `deny_all` shuts out admins too.
        assert!(matches!(
            Policy::<()>::deny_all().decide(&admin, &Op::List, &admins),
            Access::Deny
        ));
    }

    #[test]
    fn ops_sets() {
        assert!(Ops::READ.contains(&Op::Export));
        assert!(!Ops::READ.contains(&Op::Update));
        assert!((Ops::READ | Ops::ACTIONS).contains(&Op::Action("publish".into())));
        assert!(!Ops::ALL.contains(&Op::Widget("w".into())));
    }

    #[test]
    fn trash_ops_are_in_all_but_not_in_write() {
        for op in [Op::Restore, Op::ForceDelete] {
            assert!(Ops::ALL.contains(&op), "{op:?}");
            assert!(!Ops::WRITE.contains(&op), "{op:?}");
            assert!(!Ops::READ.contains(&op), "{op:?}");
            assert!(op.is_write(), "{op:?}");
        }
        assert!(Ops::RESTORE.contains(&Op::Restore) && !Ops::RESTORE.contains(&Op::ForceDelete));
        assert!(Ops::FORCE_DELETE.contains(&Op::ForceDelete));
        assert!(!Op::Export.is_write() && Op::Delete.is_write());
    }

    #[test]
    fn admin_kinds() {
        let admins = ["admin".to_owned()];
        let agent = actor(ActorKind::Agent, &["admin"]);
        let human = actor(ActorKind::Human, &["admin"]);
        assert!(matches!(
            Policy::<()>::human_admins().decide(&agent, &Op::List, &admins),
            Access::Deny
        ));
        assert!(matches!(
            Policy::<()>::human_admins().decide(&human, &Op::Delete, &admins),
            Access::Allow
        ));
        assert!(matches!(
            Policy::<()>::admins().decide(&agent, &Op::Delete, &admins),
            Access::Allow
        ));
    }

    #[test]
    fn precedence_is_deny_then_allow_then_scopes() {
        let admins = ["admin".to_owned()];
        let policy = Policy::<()>::admins()
            .deny(["suspended"], Ops::WRITE)
            .scope(["a"], Ops::READ, scope("x"))
            .scope(["b"], Ops::READ, scope("y"));
        let both = actor(ActorKind::Human, &["a", "b"]);
        let Access::Scope(FilterExpr::Or(items)) = policy.decide(&both, &Op::List, &admins) else {
            panic!("scopes combine with OR");
        };
        assert_eq!(items.len(), 2);
        let suspended_admin = actor(ActorKind::Human, &["admin", "suspended"]);
        assert!(matches!(
            policy.decide(&suspended_admin, &Op::Update, &admins),
            Access::Deny
        ));
        assert!(matches!(
            policy.decide(&suspended_admin, &Op::Get, &admins),
            Access::Allow
        ));
        assert!(matches!(
            policy.decide(&actor(ActorKind::Human, &["a"]), &Op::Update, &admins),
            Access::Deny
        ));
    }

    #[test]
    fn filter_values_serialize() {
        let value = |v: Value| to_filter_value(v).expect("scalar");
        assert_eq!(
            value(ColumnArg::<String>::into_json("published".to_owned())),
            FilterValue::Str("published".into())
        );
        assert_eq!(value(ColumnArg::<Option<i64>>::into_json(7_i64)), FilterValue::Int(7));
        assert_eq!(value(ColumnArg::<bool>::into_json(true)), FilterValue::Bool(true));
        assert!(to_filter_value(serde_json::json!(["private"])).is_err());
        let policy = Policy::<()>::admins().scope(["a"], Ops::READ, Clause::new(Err("bad".into())));
        assert_eq!(policy.error(), Some("bad"));
    }

    // ---- Dynamic rules -------------------------------------------------------------

    #[derive(Default)]
    struct Row {
        author_id: i64,
        email: String,
        team_id: Option<i64>,
        score: Option<f64>,
        big: u64,
    }

    const AUTHOR: Column<Row, i64> = Column::__new("rows", "author_id", |r| &r.author_id, |r| &mut r.author_id);
    const EMAIL: Column<Row, String> = Column::__new("rows", "email", |r| &r.email, |r| &mut r.email);
    const TEAM: Column<Row, Option<i64>> = Column::__new("rows", "team_id", |r| &r.team_id, |r| &mut r.team_id);
    const SCORE: Column<Row, Option<f64>> = Column::__new("rows", "score", |r| &r.score, |r| &mut r.score);
    const BIG: Column<Row, u64> = Column::__new("rows", "big", |r| &r.big, |r| &mut r.big);

    fn person(id: &str, roles: &[&str], claims: Value) -> Actor {
        Actor {
            id: id.into(),
            kind: if id.starts_with("user:") {
                ActorKind::Human
            } else {
                ActorKind::Agent
            },
            roles: roles.iter().map(|role| (*role).to_owned()).collect(),
            token_id: None,
            on_behalf_of: None,
            access_mode: crate::AccessMode::Full,
            claims: crate::claims::Claims::from_json(&claims).expect("claims"),
        }
    }

    fn columns() -> BTreeMap<String, crate::schema::FieldType> {
        use crate::schema::FieldType;
        [
            ("author_id", FieldType::Integer),
            ("email", FieldType::String),
            ("team_id", FieldType::Integer),
            ("region", FieldType::String),
            ("score", FieldType::Float),
            ("price", FieldType::Decimal),
            ("big", FieldType::Integer),
        ]
        .into_iter()
        .map(|(name, kind)| (name.to_owned(), kind))
        .collect()
    }

    fn decided(policy: &Policy<Row>, actor: &Actor, op: &Op) -> Access {
        let columns = columns();
        let env = Env {
            slug: "rows",
            columns: Some(&columns),
            symbolic: false,
        };
        policy.decide_in(actor, op, &[], &env)
    }

    fn scope_of(access: Access) -> Option<FilterExpr> {
        match access {
            Access::Scope(scope) => Some(scope),
            Access::Deny => None,
            Access::Allow => panic!("unexpected allow"),
        }
    }

    #[test]
    fn owner_rules_take_the_exact_user_key() {
        let policy = Policy::<Row>::none().owner(["writer"], Ops::READ, AUTHOR);
        let ada = person("user:42", &["writer"], json!({}));
        assert_eq!(
            scope_of(decided(&policy, &ada, &Op::List)),
            Some(FilterExpr::Eq {
                col: "author_id".into(),
                val: FilterValue::Int(42)
            })
        );
        // A string id never becomes an integer; agents have no key; nor does `user:null`.
        for actor in [
            person("user:\"42\"", &["writer"], json!({})),
            person("agent:bot", &["writer"], json!({})),
            person("user:null", &["writer"], json!({})),
        ] {
            assert!(scope_of(decided(&policy, &actor, &Op::List)).is_none(), "{}", actor.id);
        }
        assert!(
            scope_of(decided(&policy, &ada, &Op::Update)).is_none(),
            "not in its ops"
        );
        // An `Option<K>` column decodes `K`.
        let optional = Policy::<Row>::none().owner(["writer"], Ops::READ, TEAM);
        assert!(scope_of(decided(&optional, &ada, &Op::Get)).is_some());
        assert!(
            scope_of(decided(
                &optional,
                &person("user:null", &["writer"], json!({})),
                &Op::Get
            ))
            .is_none()
        );
    }

    #[test]
    fn tenant_rules_take_scalars_and_lists_exactly() {
        let policy = Policy::<Row>::none()
            .tenant(["customer"], Ops::READ, EMAIL, "email")
            .tenant(["member"], Ops::READ, TEAM, "teams");
        let customer = |claims: Value| person("user:1", &["customer"], claims);
        assert_eq!(
            scope_of(decided(
                &policy,
                &customer(json!({ "email": "o'neil@example.com" })),
                &Op::List
            )),
            Some(FilterExpr::eq("email", "o'neil@example.com"))
        );
        let member = |claims: Value| person("agent:x", &["member"], claims);
        assert_eq!(
            scope_of(decided(&policy, &member(json!({ "teams": [1, 2] })), &Op::List)),
            Some(FilterExpr::is_in("team_id", [1_i64, 2]))
        );
        for (who, claims) in [
            ("missing", customer(json!({}))),
            ("an integer for a string column", customer(json!({ "email": 7 }))),
            ("an empty list", member(json!({ "teams": [] }))),
            ("a string for an integer column", member(json!({ "teams": "7" }))),
            ("a list of strings", member(json!({ "teams": ["1", "2"] }))),
        ] {
            assert!(scope_of(decided(&policy, &claims, &Op::List)).is_none(), "{who}");
        }
        assert!(
            Policy::<Row>::none()
                .tenant(["c"], Ops::READ, EMAIL, "Bad-Name")
                .error()
                .is_some()
        );
    }

    type ClauseFn = fn(&Actor) -> Option<Clause<Row>>;

    #[test]
    fn scope_with_checks_each_clause_and_keeps_valid_siblings() {
        let region = |actor: &Actor| -> Option<Clause<Row>> {
            let regions: Vec<String> = actor.claim_as("regions")?;
            Some(Clause::from_expr(FilterExpr::is_in("region", regions)))
        };
        let refused: Vec<(&str, ClauseFn)> = vec![
            ("opaque", |_| {
                Some(Clause::sql((EMAIL,), laravel::db::col("email").eq("x")))
            }),
            ("lossy", |_| Some(Clause::from_expr(FilterExpr::eq("team_id", "7")))),
            ("undeclared", |_| Some(Clause::from_expr(FilterExpr::eq("secret", "x")))),
            ("bare all", |_| Some(Clause::all())),
            ("an error", |_| Some(Clause::new(Err("bad".into())))),
            ("none", |_| None),
            ("an integer for text", |_| {
                Some(Clause::from_expr(FilterExpr::eq("email", 7_i64)))
            }),
        ];
        let actor = person("user:1", &["regional", "bad"], json!({ "regions": ["eu", "us"] }));
        for (name, bad) in refused {
            let policy = Policy::<Row>::none()
                .scope_with(["regional"], Ops::READ, region)
                .scope_with(["bad"], Ops::READ, bad);
            assert_eq!(
                scope_of(decided(&policy, &actor, &Op::List)),
                Some(FilterExpr::is_in("region", ["eu", "us"])),
                "{name}: no rows from the bad branch, the valid one stays"
            );
        }
        // An empty `IN` is no rows, never a store error; inside an OR the other side stays.
        let empty = Policy::<Row>::none().scope_with(["regional"], Ops::READ, region);
        let none = person("user:1", &["regional"], json!({ "regions": [] }));
        assert!(matches!(decided(&empty, &none, &Op::List), Access::Deny));
        let or = Policy::<Row>::none().scope_with(["regional"], Ops::READ, |_: &Actor| {
            Some(Clause::from_expr(FilterExpr::Or(vec![
                FilterExpr::is_in("region", Vec::<String>::new()),
                FilterExpr::eq("email", "x"),
            ])))
        });
        assert_eq!(
            scope_of(decided(&or, &none, &Op::List)),
            Some(FilterExpr::Or(vec![FilterExpr::eq("email", "x")]))
        );
    }

    #[test]
    fn dynamic_rules_keep_the_precedence() {
        let policy = Policy::<Row>::none()
            .owner(["writer"], Ops::READ, AUTHOR)
            .scope(
                ["writer"],
                Ops::READ,
                Clause::from_expr(FilterExpr::eq("email", "shared")),
            )
            .allow(["editor"], Ops::READ)
            .deny(["banned"], Ops::ALL);
        let ada = person("user:42", &["writer"], json!({}));
        let Some(FilterExpr::Or(items)) = scope_of(decided(&policy, &ada, &Op::List)) else {
            panic!("static and dynamic scopes OR together");
        };
        assert_eq!(items.len(), 2);
        // An agent writer has only the static scope; with no static scope it is denied.
        let bot = person("agent:bot", &["writer"], json!({}));
        assert_eq!(
            scope_of(decided(&policy, &bot, &Op::List)),
            Some(FilterExpr::eq("email", "shared"))
        );
        let owner_only = Policy::<Row>::none().owner(["writer"], Ops::READ, AUTHOR);
        assert!(matches!(decided(&owner_only, &bot, &Op::List), Access::Deny));
        let editor = person("user:42", &["writer", "editor"], json!({}));
        assert!(matches!(decided(&policy, &editor, &Op::List), Access::Allow));
        let banned = person("user:42", &["writer", "banned"], json!({}));
        assert!(matches!(decided(&policy, &banned, &Op::List), Access::Deny));
        assert!(policy.is_dynamic() && !Policy::<Row>::admins().is_dynamic());
        assert_eq!(policy.referenced_columns(), ["author_id", "email"]);
    }

    #[test]
    fn symbolic_mode_grants_and_describes_dynamic_rules() {
        let policy = Policy::<Row>::none()
            .owner(["writer"], Ops::READ, AUTHOR)
            .tenant(["customer"], Ops::READ, EMAIL, "email")
            .scope_with(["regional"], Ops::READ, |_: &Actor| None)
            .scope(
                ["writer"],
                Ops::READ,
                Clause::from_expr(FilterExpr::eq("email", "shared")),
            );
        let env = Env {
            symbolic: true,
            ..Env::default()
        };
        let hypothetical = |kind: ActorKind, roles: &[&str]| Actor {
            kind,
            ..person("inspect:x", roles, json!({}))
        };
        // A dynamic rule is a placeholder that matches no row and prints as the rule.
        let shown = |actor: &Actor, op: &Op| match policy.decide_in(actor, op, &[], &env) {
            Access::Scope(expr) => Some(crate::inspect::describe(&expr)),
            Access::Allow => Some("allow".to_owned()),
            Access::Deny => None,
        };
        let writer = hypothetical(ActorKind::Human, &["writer"]);
        assert_eq!(
            shown(&writer, &Op::List).as_deref(),
            Some("(owner: author_id = user key or email = \"shared\")")
        );
        // An agent gets nothing from an owner rule, symbolic or not.
        let bot = hypothetical(ActorKind::Agent, &["writer"]);
        assert_eq!(shown(&bot, &Op::List).as_deref(), Some("email = \"shared\""));
        let customer = hypothetical(ActorKind::Agent, &["customer", "regional"]);
        assert_eq!(
            shown(&customer, &Op::Get).as_deref(),
            Some("(tenant: email = claim email or dynamic (scope_with))")
        );
        assert_eq!(shown(&customer, &Op::Update), None);
        let Access::Scope(placeholder) = policy.decide_in(&customer, &Op::Get, &[], &env) else {
            panic!("a scope");
        };
        assert!(placeholder.is_opaque() && placeholder.validate().is_ok());
    }

    /// A clause operand that isn't exactly a value never reaches the store, and its sibling stays.
    #[test]
    fn scope_with_refuses_null_lossy_and_empty_group_operands() {
        let region = |actor: &Actor| -> Option<Clause<Row>> {
            let regions: Vec<String> = actor.claim_as("regions")?;
            Some(Clause::from_expr(FilterExpr::is_in("region", regions)))
        };
        let big = 9_007_199_254_740_993_i64;
        let refused: Vec<(&str, ClauseFn)> = vec![
            ("NaN", |_| Some(field(SCORE).eq(f64::NAN))),
            ("an integer a float can't hold", |_| {
                Some(Clause::from_expr(FilterExpr::eq("score", 9_007_199_254_740_993_i64)))
            }),
            ("in (null)", |_| Some(field(TEAM).is_in([None::<i64>]))),
            ("> null", |_| Some(field(TEAM).gt(None::<i64>))),
            ("= null", |_| Some(field(TEAM).eq(None::<i64>))),
            ("an empty group", |_| {
                Some(Clause::from_expr(FilterExpr::Or(vec![
                    FilterExpr::Or(Vec::new()),
                    FilterExpr::eq("team_id", 7_i64),
                ])))
            }),
            ("an undeclared column in an empty in", |_| {
                Some(Clause::from_expr(FilterExpr::Or(vec![
                    FilterExpr::is_in("typo", Vec::<String>::new()),
                    FilterExpr::eq("team_id", 7_i64),
                ])))
            }),
            ("a lossy operand beside an empty in", |_| {
                Some(Clause::from_expr(FilterExpr::Or(vec![
                    FilterExpr::And(vec![
                        FilterExpr::is_in("team_id", Vec::<i64>::new()),
                        FilterExpr::eq("score", 9_007_199_254_740_993_i64),
                    ]),
                    FilterExpr::eq("team_id", 7_i64),
                ])))
            }),
            ("an empty group joined with `|`", |_| {
                Some(Clause::from_expr(FilterExpr::Or(Vec::new())) | field(TEAM).eq(7))
            }),
            ("a NUL in a comparison", |_| {
                Some(Clause::from_expr(FilterExpr::eq("region", "eu\0")))
            }),
            ("a NUL in contains", |_| {
                Some(Clause::from_expr(FilterExpr::Contains {
                    col: "region".to_owned(),
                    val: "\0missing".to_owned(),
                }))
            }),
            ("a decimal a double can't tell apart", |_| {
                Some(Clause::from_expr(FilterExpr::eq("price", "9007199254740992.25")))
            }),
        ];
        let actor = person("user:1", &["regional", "bad"], json!({ "regions": ["eu"] }));
        for (name, bad) in refused {
            let policy = Policy::<Row>::none()
                .scope_with(["regional"], Ops::READ, region)
                .scope_with(["bad"], Ops::READ, bad);
            assert_eq!(
                scope_of(decided(&policy, &actor, &Op::List)),
                Some(FilterExpr::is_in("region", ["eu"])),
                "{name}"
            );
        }
        // A float column's tenant decodes only values a float holds exactly.
        let policy = Policy::<Row>::none().tenant(["member"], Ops::READ, SCORE, "score");
        let member = |claims: Value| person("agent:x", &["member"], claims);
        assert!(scope_of(decided(&policy, &member(json!({ "score": big })), &Op::List)).is_none());
        assert!(scope_of(decided(&policy, &member(json!({ "score": 7 })), &Op::List)).is_some());
        // A decimal of up to 15 significant digits binds.
        let priced = Policy::<Row>::none().scope_with(["regional"], Ops::READ, |_: &Actor| {
            Some(Clause::from_expr(FilterExpr::eq("price", "-0012345678901234.5000")))
        });
        assert!(scope_of(decided(&priced, &actor, &Op::List)).is_some());
        // A user key above `i64::MAX` would bind as a float: no owner scope, no `owned_by` key.
        let owners = Policy::<Row>::none().owner(["writer"], Ops::READ, BIG);
        let huge = person("user:9223372036854775809", &["writer"], json!({}));
        assert!(matches!(decided(&owners, &huge, &Op::List), Access::Deny));
        assert!(!has_owner_key::<u64>(&huge));
        let fits = person("user:9223372036854775807", &["writer"], json!({}));
        assert!(scope_of(decided(&owners, &fits, &Op::List)).is_some() && has_owner_key::<u64>(&fits));
    }

    #[test]
    fn each_effect_names_the_rule_that_decided() {
        use crate::explain::Explain;
        use crate::wire::explain::Verdict;

        let policy = Policy::<Row>::none()
            .deny(["banned"], Ops::ALL)
            .allow(["banned", "editor"], Ops::READ)
            .owner(["writer"], Ops::READ, AUTHOR)
            .scope(["clerk"], Ops::READ, Clause::from_expr(FilterExpr::eq("team", "a")));
        let decided = |actor: &Actor, symbolic: bool| {
            let env = Env {
                symbolic,
                ..Env::default()
            };
            let mut trace = Explain::default();
            let access = policy.decide_traced(actor, &Op::List, &[], &env, &mut trace);
            let controlling = trace.controlling().map(|index| trace.checks()[index].clone());
            (access, controlling, trace.checks().to_vec())
        };
        let detail =
            |check: &Option<crate::explain::Check>| check.as_ref().map(|check| (check.verdict, check.detail.clone()));

        // A matching `deny` decides, whatever else matches.
        let (access, controlling, _) = decided(&person("user:1", &["banned"], json!({})), false);
        assert!(matches!(access, Access::Deny));
        assert_eq!(
            detail(&controlling),
            Some((Verdict::Denied, "`deny` for roles [banned] matches `List`".to_owned()))
        );
        // An `allow` grants with nothing to control.
        let (access, controlling, checks) = decided(&person("user:2", &["editor"], json!({})), false);
        assert!(matches!(access, Access::Allow));
        assert!(controlling.is_none());
        assert_eq!(checks[0].detail, "`allow` for roles [banned, editor] matches `List`");
        // A static scope.
        let (_, controlling, _) = decided(&person("user:3", &["clerk"], json!({})), false);
        assert_eq!(
            detail(&controlling),
            Some((
                Verdict::Conditional,
                "`scope` for roles [clerk]: team = \"a\"".to_owned()
            ))
        );
        // A dynamic rule: symbolic for nobody in particular, resolved for a person.
        let (_, controlling, _) = decided(&person("user:4", &["writer"], json!({})), true);
        assert_eq!(
            detail(&controlling),
            Some((
                Verdict::Conditional,
                "owner: author_id = user key (needs a concrete actor)".to_owned()
            ))
        );
        let (_, controlling, _) = decided(&person("user:4", &["writer"], json!({})), false);
        assert_eq!(
            controlling.as_ref().map(|check| check.verdict),
            Some(Verdict::Conditional)
        );
        assert!(
            controlling
                .as_ref()
                .is_some_and(|check| check.detail.starts_with("owner: author_id = user key: ")),
            "{controlling:?}"
        );
        // No rule.
        let (access, controlling, _) = decided(&person("user:5", &["nobody"], json!({})), false);
        assert!(matches!(access, Access::Deny));
        assert_eq!(
            detail(&controlling),
            Some((Verdict::Denied, "no rule matches `List` for human [nobody]".to_owned()))
        );
        // An owner rule for an agent matches no rows.
        let mut agent = person("agent:1", &["writer"], json!({}));
        agent.kind = ActorKind::Agent;
        let (access, controlling, _) = decided(&agent, false);
        assert!(matches!(access, Access::Deny), "{access:?}");
        assert_eq!(
            controlling.as_ref().map(|check| check.verdict),
            Some(Verdict::Denied),
            "{controlling:?}"
        );
    }
}
