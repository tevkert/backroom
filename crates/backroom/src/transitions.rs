//! Declared status transitions (`o.transitions(..)`): an action bound to one edge of one column
//! moves that column itself, through one conditional update per target, before its body runs.
//!
//! The declaration compiles to a [`Transition`] per column. At resource build every bound action
//! is wrapped in `Bound`, which derives its `can_run` and preview from the edge. The kernel then
//! runs the guard at the one point each path shares: after the targets are locked and checked and
//! the tenant snapshot is taken, before the body. The body sees only the rows that moved, loaded
//! by their keys alone ([`pinned`]).

mod binding;
mod boot;
mod execution;
mod manifest;

pub(crate) use binding::{bind, unusable};
pub(crate) use boot::{check_tables, problems};
#[cfg(feature = "testing")]
pub(crate) use execution::all_or_none;
pub(crate) use execution::{guard_each, pinned, prepare, verify_keys};
pub(crate) use manifest::{graphs, sentence};

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::marker::PhantomData;
use std::sync::{Arc, Mutex, OnceLock};

use futures::future::BoxFuture;
use laravel::db::IntoExpr;
use laravel::model::{Column, Model};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::action::{ErasedAction, ModelAction, Refusal};
use crate::context::{Actor, AdminContext, BackroomError, BackroomResult};
use crate::i18n::{Text, msg};
use crate::policy::ActorKey;
use crate::resource::{ErasedResource, Row};
use crate::schema::{FieldDef, FieldType, ServerValue};

/// One end of an edge: a value of the column, empty (`NULL`), or the acting user's key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Endpoint {
    /// This value.
    Value(Value),
    /// `NULL`.
    Null,
    /// The actor's user key (a delegated agent's owner's).
    Actor,
}

impl Endpoint {
    /// A declared value: `null` is the empty endpoint, so `.from([None])` means `.from_null()`.
    fn of(value: Value) -> Self {
        if value.is_null() {
            Self::Null
        } else {
            Self::Value(value)
        }
    }

    /// The canonical descriptor text of the endpoint.
    fn descriptor(&self) -> Value {
        match self {
            Self::Value(value) => json!({ "value": value }),
            Self::Null => json!({ "null": true }),
            Self::Actor => json!({ "actor": true }),
        }
    }
}

/// One bound action: the states it moves from and the one it moves to.
#[derive(Clone, Debug)]
pub(crate) struct Edge {
    pub(crate) action: &'static str,
    pub(crate) from: Vec<Endpoint>,
    /// Every destination declared (boot refuses anything but exactly one).
    pub(crate) to: Vec<Endpoint>,
    /// What went wrong while the edge was declared (a value that didn't serialize).
    pub(crate) problems: Vec<String>,
}

impl Edge {
    /// The one destination.
    pub(crate) fn destination(&self) -> &Endpoint {
        self.to.first().unwrap_or(&Endpoint::Null)
    }

    fn involves_actor(&self) -> bool {
        self.from.contains(&Endpoint::Actor) || self.to.contains(&Endpoint::Actor)
    }

    /// The sources without repeats, sorted by their descriptor text.
    fn canonical_from(&self) -> Vec<Value> {
        let mut seen = BTreeMap::new();
        for endpoint in &self.from {
            let descriptor = endpoint.descriptor();
            seen.insert(descriptor.to_string(), descriptor);
        }
        seen.into_values().collect()
    }
}

/// The column's typed side: decoding values as the column's Rust type and the conditional update.
pub(crate) trait Guard: Send + Sync {
    /// Verify that the exact moved set is loadable before handing control to application code.
    fn verify<'a>(&'a self, ids: &'a [String]) -> BoxFuture<'a, BackroomResult<()>>;
    /// The actor's key, decoded exactly as the column's type.
    fn actor_key(&self, actor: &Actor) -> ActorKey;
    /// One conditional update per id: `col = to` where the key matches and the column holds one
    /// of `from` (`actor` is the resolved actor key for an actor endpoint). Returns the ids whose
    /// row changed, in order.
    fn moves<'a>(
        &'a self,
        from: &'a [Endpoint],
        to: &'a Value,
        actor: Option<&'a Value>,
        ids: &'a [String],
    ) -> BoxFuture<'a, BackroomResult<Vec<String>>>;
}

struct TypedGuard<M: Model, T> {
    column: Column<M, T>,
    values: Vec<(Value, T)>,
}

impl<M, T> Guard for TypedGuard<M, T>
where
    M: Model,
    T: Serialize + DeserializeOwned + Clone + Send + Sync + 'static + Into<laravel::db::Value<'static>>,
{
    fn verify<'a>(&'a self, ids: &'a [String]) -> BoxFuture<'a, BackroomResult<()>> {
        Box::pin(async move {
            let keys = ids
                .iter()
                .map(|id| crate::model_store::parse_key::<M::Key>(id))
                .collect::<Result<Vec<_>, _>>()?;
            let models = pinned().load::<M>(&keys).await?;
            verify_keys(&keys, &models)
        })
    }

    fn actor_key(&self, actor: &Actor) -> ActorKey {
        crate::policy::actor_key::<T>(actor)
    }

    fn moves<'a>(
        &'a self,
        from: &'a [Endpoint],
        to: &'a Value,
        actor: Option<&'a Value>,
        ids: &'a [String],
    ) -> BoxFuture<'a, BackroomResult<Vec<String>>> {
        Box::pin(async move {
            let decode = |value: &Value| {
                if let Some((_, typed)) = self.values.iter().find(|(json, _)| json == value) {
                    return Ok(typed.clone());
                }
                // Only an actor endpoint depends on the request.
                serde_json::from_value::<T>(value.clone()).map_err(|error| {
                    BackroomError::Internal(format!("bad transition value for `{}`: {error}", self.column.name()))
                })
            };
            let destination = decode(to)?;
            let mut values = Vec::new();
            let mut empty = false;
            let mut mine = None;
            for endpoint in from {
                match endpoint {
                    Endpoint::Value(value) => values.push(decode(value)?.into_expr()),
                    Endpoint::Null => empty = true,
                    Endpoint::Actor => {
                        let key = actor.ok_or_else(|| BackroomError::Forbidden(msg!("refusal.no_actor_key")))?;
                        mine = Some(decode(key)?);
                    }
                }
            }
            let mut moved = Vec::new();
            for id in ids {
                let key = crate::model_store::parse_key::<M::Key>(id)?;
                let mut sources = Vec::new();
                if !values.is_empty() {
                    sources.push(self.column.expr().is_in(values.clone()));
                }
                if empty {
                    sources.push(self.column.expr().is_null());
                }
                if let Some(mine) = &mine {
                    sources.push(self.column.expr().eq(mine.clone()));
                }
                // The column by its own name: `values!` would take a literal identifier.
                let changed = crate::model_shim::query::<M>()
                    .filter(M::META.key.expr().eq(key) & laravel::db::any(sources))
                    .update_values(laravel::db::Values::new().set(self.column.name(), destination.clone()))
                    .await?;
                if changed > 0 {
                    moved.push(id.clone());
                }
            }
            Ok(moved)
        })
    }
}

/// The declared transitions of one column (`o.transitions(..)`).
#[doc(hidden)]
#[derive(Clone)]
pub struct Transition {
    pub(crate) column: &'static str,
    pub(crate) edges: Vec<Edge>,
    pub(crate) guard: Arc<dyn Guard>,
}

impl std::fmt::Debug for Transition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Transition")
            .field("column", &self.column)
            .field("edges", &self.edges)
            .finish_non_exhaustive()
    }
}

/// The edges of one column, declared one action at a time (`o.transitions(Order::status, |t| ..)`).
///
/// ```ignore
/// o.transitions(Order::status, |t| {
///     t.action(confirm).from([Status::Pending]).to(Status::Confirmed);
///     t.action(cancel).from([Status::Pending, Status::Confirmed]).to(Status::Cancelled);
/// });
/// o.transitions(Ticket::assignee_id, |t| {
///     t.action(claim).from_null().to_actor();
///     t.action(release).from_actor().to_null();
/// });
/// ```
pub struct Transitions<M, T> {
    edges: Vec<Edge>,
    _column: PhantomData<fn() -> (M, T)>,
}

impl<M, T: Serialize> Transitions<M, T> {
    pub(crate) fn new() -> Self {
        Self {
            edges: Vec::new(),
            _column: PhantomData,
        }
    }

    /// Binds `action` (also listed in the resource's `actions()`) to an edge of this column.
    /// Give its sources and its one destination on the returned patch.
    pub fn action<A: ModelAction<M>>(&mut self, action: A) -> TransitionPatch<'_, M, T> {
        self.edges.push(Edge {
            action: action.name(),
            from: Vec::new(),
            to: Vec::new(),
            problems: Vec::new(),
        });
        let index = self.edges.len() - 1;
        TransitionPatch {
            edge: &mut self.edges[index],
            _column: PhantomData,
        }
    }
}

/// One action's edge: where it moves from and to ([`Transitions::action`]).
pub struct TransitionPatch<'a, M, T> {
    edge: &'a mut Edge,
    _column: PhantomData<fn() -> (M, T)>,
}

impl<M, T: Serialize> TransitionPatch<'_, M, T> {
    /// Runs on records whose column holds one of `values` (`None` on a nullable column means
    /// empty, as [`from_null`](Self::from_null)).
    pub fn from<V: crate::policy::ColumnArg<T>>(self, values: impl IntoIterator<Item = V>) -> Self {
        self.edge
            .from
            .extend(values.into_iter().map(|value| Endpoint::of(value.into_json())));
        self
    }

    /// Runs on records whose column is empty.
    pub fn from_null(self) -> Self {
        self.edge.from.push(Endpoint::Null);
        self
    }

    /// Runs on records whose column holds the acting user's key (a delegated agent's owner's).
    pub fn from_actor(self) -> Self {
        self.edge.from.push(Endpoint::Actor);
        self
    }

    /// Moves the column to `value`.
    pub fn to(self, value: impl crate::policy::ColumnArg<T>) -> Self {
        self.edge.to.push(Endpoint::of(value.into_json()));
        self
    }

    /// Empties the column.
    pub fn to_null(self) -> Self {
        self.edge.to.push(Endpoint::Null);
        self
    }

    /// Sets the column to the acting user's key (a delegated agent's owner's).
    pub fn to_actor(self) -> Self {
        self.edge.to.push(Endpoint::Actor);
        self
    }
}

/// Compiles one `o.transitions(column, build)` call.
pub(crate) fn declare<M, T>(column: Column<M, T>, build: impl FnOnce(&mut Transitions<M, T>)) -> Transition
where
    M: Model,
    T: Serialize + DeserializeOwned + Clone + Send + Sync + 'static + Into<laravel::db::Value<'static>>,
{
    let mut transitions = Transitions::<M, T>::new();
    build(&mut transitions);
    let mut values = Vec::new();
    for edge in &mut transitions.edges {
        for endpoint in edge.from.iter().chain(&edge.to) {
            if let Endpoint::Value(value) = endpoint {
                match serde_json::from_value::<T>(value.clone()) {
                    Ok(typed) => values.push((value.clone(), typed)),
                    Err(error) => edge.problems.push(format!("cannot decode {value}: {error}")),
                }
            }
        }
        if edge.to.contains(&Endpoint::Null) {
            match serde_json::from_value::<T>(Value::Null) {
                Ok(typed) => values.push((Value::Null, typed)),
                Err(_) => edge.problems.push("cannot store null".into()),
            }
        }
    }
    Transition {
        column: column.name(),
        edges: transitions.edges,
        guard: Arc::new(TypedGuard { column, values }),
    }
}

/// The transition and edge `action` of `res` is bound to.
pub(crate) fn bound<'a>(res: &'a dyn ErasedResource, action: &str) -> Option<(&'a Transition, &'a Edge)> {
    res.transitions().iter().find_map(|transition| {
        transition
            .edges
            .iter()
            .find(|edge| edge.action == action)
            .map(|edge| (transition, edge))
    })
}

/// The contract descriptor of `action`'s edge, when it is bound.
pub(crate) fn descriptor(res: &dyn ErasedResource, action: &str) -> Option<Value> {
    let (transition, edge) = bound(res, action)?;
    Some(json!({
        "column": transition.column,
        "from": edge.canonical_from(),
        "to": edge.destination().descriptor(),
    }))
}

// --- The column lock -----------------------------------------------------------------------

/// The columns a write on `res` may not change on update: bound by any registration of its table
/// (set at boot), else by `res` itself.
pub(crate) fn protected(res: &dyn ErasedResource, name: &str) -> bool {
    res.protected_cell().and_then(OnceLock::get).map_or_else(
        || res.transitions().iter().any(|transition| transition.column == name),
        |columns| columns.iter().any(|column| column == name),
    )
}

/// The last check before an update reaches a store, including server-generated data.
pub(crate) fn check_update(res: &dyn ErasedResource, data: &Row) -> BackroomResult<()> {
    if let Some(name) = data.keys().find(|name| protected(res, name)) {
        return Err(BackroomError::Internal(format!(
            "an update of `{}` would write transition column `{name}`",
            res.slug()
        )));
    }
    Ok(())
}
