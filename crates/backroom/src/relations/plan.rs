//! The relation plan: for one actor and one declaration, the target sets of every
//! hop, compiled and alias-qualified, or `None` when the actor can't read the field at all.
//!
//! [`plan`] is the only constructor. Every reader renders the plan it returns through
//! `relations::sql`; no reader builds its own join, and no plan exists unless the actor reads the
//! field and every target column.

#![allow(
    dead_code,
    reason = "the readers (list, count, sort, search, predicates, tabs) use only some of these"
)]

use laravel::db::{Condition, Driver};

use super::DeclId;
use super::paths::{Decl, Feature, HopKind};
use super::sql::{Aliases, KeyKind, Layout};
use crate::PanelRuntime;
use crate::context::{AdminContext, BackroomError, BackroomResult, Trashed};
use crate::resource::{ErasedResource, RelationSideRequest};
use crate::schema::FieldType;
use crate::security::enforce::{authorize, has_trash_access, trash_scope};
use crate::security::{FilterExpr, Op, can_read_field};

/// What a plan is for, which picks its target set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Purpose {
    /// The display set, live rows only: counts, sums, many keys, predicates, sorts and search.
    Display,
    /// The display set as via values and many-field labels show it: trashed targets too
    /// for an actor with trash access on the target, live rows only for everyone else.
    DisplayValues,
    /// The eligible set for a write: `Op::List` ∩ `Op::Get` ∩ base clause ∩ live rows.
    Eligible(EligibleOp),
}

/// The write an eligible set serves (the options route's `purpose=create|set|attach`). The set itself is the
/// same for all three; the operation gates `S`, which `relations::eligible` checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EligibleOp {
    Create,
    Set,
    Attach,
}

/// What the plan reads at the end of its hops.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Reads {
    /// A column of the last target, of the target field's kind.
    Via { column: &'static str, kind: FieldType },
    /// The number of target rows.
    Count,
    /// The sum of a target column, of the sum's kind (integer, float or decimal).
    Sum { column: &'static str, kind: FieldType },
    /// The related keys, at most `max_items` of them per parent.
    Keys { max_items: u32 },
}

/// The source side of a plan: the outer query's qualifier (the source table, or the outer plan's
/// alias at depth 2 of a predicate), its key and the key's binding kind.
#[derive(Clone, Debug)]
pub(crate) struct SourceSide {
    pub(crate) qualifier: String,
    pub(crate) key: &'static str,
    pub(crate) key_kind: KeyKind,
}

/// A table under an alias the plan owns.
#[derive(Clone, Debug)]
pub(crate) struct TableRef {
    pub(crate) table: &'static str,
    pub(crate) alias: String,
    pub(crate) key: &'static str,
    pub(crate) key_kind: KeyKind,
}

/// A many hop's join table under its alias.
#[derive(Clone, Debug)]
pub(crate) struct PivotRef {
    pub(crate) table: &'static str,
    pub(crate) alias: String,
    pub(crate) parent_col: &'static str,
    pub(crate) related_col: &'static str,
}

/// How a hop correlates with the side before it.
#[derive(Clone, Debug)]
pub(crate) enum Link {
    /// `outer.fk = target.key`; `fk` is a column of the side before (the source or the last target).
    BelongsTo { fk: &'static str },
    /// `outer.key = target.fk`.
    HasMany { fk: &'static str },
    /// `outer.key = pivot.parent_col` and `pivot.related_col = target.key`.
    Many,
}

/// One planned hop: its target set `Cn`, compiled.
#[derive(Clone, Debug)]
pub(crate) struct PlannedHop {
    pub(crate) link: Link,
    pub(crate) target: TableRef,
    pub(crate) pivot: Option<PivotRef>,
    /// `Cn`: the trash slot, base clause and authorized scopes, qualified by `target.alias`, opaque
    /// operands isolated.
    pub(crate) condition: Condition,
}

/// A relation plan. Built only by [`plan`] / [`plan_with`].
#[derive(Clone, Debug)]
pub(crate) struct RelationPlan {
    pub(crate) decl: DeclId,
    pub(crate) purpose: Purpose,
    /// The one connection every side reads, `None` for the default.
    pub(crate) connection: Option<&'static str>,
    /// The connection's dialect, for the identifiers `relations::sql` writes into raw SQL.
    pub(crate) driver: Driver,
    pub(crate) source: SourceSide,
    pub(crate) hops: Vec<PlannedHop>,
    /// `F`: a count's or sum's filter and a predicate's inner clause, on the last target.
    pub(crate) feature: Option<Condition>,
    /// The search term on the via column: `Some(None)` when the term isn't a value of its kind.
    pub(crate) search: Option<Option<Condition>>,
    pub(crate) reads: Reads,
}

impl RelationPlan {
    /// The last hop (every plan has one).
    pub(crate) fn last(&self) -> &PlannedHop {
        // A resolved declaration has one or two hops; `plan_with` refuses an empty one.
        &self.hops[self.hops.len() - 1]
    }

    /// The aliases the plan owns, in hop order (each target, then its pivot).
    pub(crate) fn aliases(&self) -> Vec<&str> {
        let mut aliases = Vec::new();
        for hop in &self.hops {
            aliases.push(hop.target.alias.as_str());
            if let Some(pivot) = &hop.pivot {
                aliases.push(pivot.alias.as_str());
            }
        }
        aliases
    }

    /// ANDs `condition` into `F` (a predicate's nested relation term, depth 2, rendered against the
    /// last target's alias).
    pub(crate) fn and_feature(&mut self, condition: Condition) {
        self.feature = Some(match self.feature.take() {
            Some(feature) => feature & condition,
            None => condition,
        });
    }
}

/// What a reader adds to a plan beyond its declaration.
#[derive(Default)]
pub(crate) struct Extra<'a> {
    /// A predicate's inner clause on the last target, ANDed into `F`; the actor must read its columns.
    pub(crate) inner: Option<&'a FilterExpr>,
    /// A search term on a via column (the column must be readable, as every column a plan reads).
    pub(crate) search: Option<&'a str>,
    /// The statement's relation `EXISTS` opt out of semijoins ([`super::sql::exists`]); nested
    /// predicates inherit it.
    pub(crate) no_semijoin: bool,
    /// Nesting inside another plan (depth 2 of a predicate).
    pub(crate) nest: Option<Nest<'a>>,
    /// The kernel's own scope on the last target ([`DeclId::pin`](super::DeclId::pin)): added to
    /// its set like a `List` scope, so the reader needn't be able to read its columns.
    pub(crate) pin: Option<&'a FilterExpr>,
}

/// An outer plan this one nests in: the qualifier its correlation uses (the outer plan's last
/// alias), and the outer statement's aliases, which this plan's must not shadow.
pub(crate) struct Nest<'a> {
    pub(crate) outer: &'a str,
    pub(crate) aliases: &'a mut Aliases,
}

/// The plan of `decl` for `ctx`'s actor, or `None` when the actor can't read the field or a
/// target column, or a hop target
/// denies `Op::List` (or, for an eligible set, `Op::Get`): the field is then absent for them.
///
/// # Errors
///
/// A store that can't be a relation target (`403`, as `check_store`), or a scope or clause that
/// doesn't compile.
pub(crate) async fn plan(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    decl: &Decl,
    purpose: Purpose,
) -> BackroomResult<Option<RelationPlan>> {
    plan_with(rt, ctx, decl, purpose, Extra::default()).await
}

/// [`plan`], with a predicate's inner clause, a search term, or an outer plan to nest in.
///
/// # Errors
///
/// As [`plan`].
pub(crate) async fn plan_with(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    decl: &Decl,
    purpose: Purpose,
    extra: Extra<'_>,
) -> BackroomResult<Option<RelationPlan>> {
    let actor = &ctx.actor;
    let source = rt.resource(decl.id.resource()).ok_or(BackroomError::NotFound)?.as_ref();
    if decl.hops.is_empty() {
        return Err(BackroomError::Internal(format!("`{}` has no hops", decl.id)));
    }
    // The field's own read gate (with the gates of the source columns it reads). A predicate's
    // relation that isn't a field has no gate of its own; its callers gate the filter or view.
    if source
        .field(decl.id.field())
        .is_some_and(|field| !can_read_field(actor, field))
    {
        return Ok(None);
    }

    // Each hop target: `Op::List` (and `Op::Get` for an eligible set), its trash slot, and the read of the
    // key and every FK crossed.
    let mut sides: Vec<(&dyn ErasedResource, AdminContext, Vec<FilterExpr>)> = Vec::new();
    let mut previous = source;
    for hop in &decl.hops {
        let Some(target) = rt.resource(&hop.target).map(AsRef::as_ref) else {
            return Ok(None);
        };
        let readable = |res: &dyn ErasedResource, column: &str| {
            res.field(column).is_some_and(|field| can_read_field(actor, field))
        };
        let crossed = match &hop.kind {
            HopKind::BelongsTo { fk } => readable(previous, fk),
            HopKind::HasMany { fk } => readable(target, fk),
            HopKind::Many(_) => true,
        };
        if !crossed || !readable(target, target.id_field()) {
            return Ok(None);
        }
        let Some((mode, scopes)) = target_set(target, ctx, purpose).await? else {
            return Ok(None);
        };
        sides.push((target, ctx.with_trashed(mode), scopes));
        previous = target;
    }
    if let (Some(pin), Some((_, _, scopes))) = (extra.pin, sides.last_mut()) {
        scopes.push(pin.clone());
    }

    // The read of what the plan reads at the end, and of every column of `F`.
    let (last, _, _) = sides[sides.len() - 1];
    let (reads, filter, per_actor) = match &decl.feature {
        // A predicate reads nothing at the end: `EXISTS` selects `1`.
        Feature::Exists => (Reads::Count, None, None),
        Feature::Via { column } => {
            let kind = last
                .field(column)
                .map(|field| field.kind.clone())
                .ok_or_else(|| BackroomError::Internal(format!("`{}` reads a missing column", decl.id)))?;
            (Reads::Via { column, kind }, None, None)
        }
        Feature::Count { filter, per_actor } => (Reads::Count, filter.as_ref(), per_actor.as_deref()),
        Feature::Sum {
            column,
            kind,
            filter,
            per_actor,
        } => (
            Reads::Sum {
                column,
                kind: kind.clone(),
            },
            filter.as_ref(),
            per_actor.as_deref(),
        ),
        Feature::Many { max_items, .. } => (Reads::Keys { max_items: *max_items }, None, None),
    };
    // The actor's own filter, built and checked once per request; none hides the field.
    let mut built: Option<FilterExpr> = None;
    let filter = match per_actor {
        None => filter,
        Some(per_actor) => match aggregate_filter(rt, ctx, decl, per_actor, last) {
            Some(clause) => Some(&*built.insert(clause)),
            None => return Ok(None),
        },
    };
    let mut columns: Vec<&str> = match &reads {
        Reads::Via { column, .. } | Reads::Sum { column, .. } => vec![column],
        Reads::Count | Reads::Keys { .. } => Vec::new(),
    };
    if let Some(per_actor) = per_actor {
        columns.extend(per_actor.reads.iter().copied());
    }
    for clause in [filter, extra.inner].into_iter().flatten() {
        columns.extend(clause.columns());
    }
    if !columns
        .iter()
        .all(|column| last.field(column).is_some_and(|field| can_read_field(actor, field)))
    {
        return Ok(None);
    }
    if extra.search.is_some() && !matches!(reads, Reads::Via { .. }) {
        return Err(BackroomError::Unsupported("relation search"));
    }
    // A count's or sum's filter names its relation predicates unbound; they're bound to
    // the aggregate's target (a predicate's inner clause was bound with it).
    let filter = match filter {
        Some(filter) if filter.has_related() => Some(super::read::bind(rt, filter, decl.target())?),
        other => other.cloned(),
    };
    let mut feature = match (filter, extra.inner) {
        (Some(filter), Some(inner)) => Some(filter.and(inner.clone())),
        (one, other) => one.or_else(|| other.cloned()),
    };
    // A many field's `relatable_scope` joins its eligible set on the last target, its
    // relation predicates planned inside this statement with the inner clause's.
    if let Purpose::Eligible(_) = purpose
        && let Some(field) = source.field(decl.id.field())
    {
        match super::writable::clause(rt, field, last.slug()) {
            Ok(Some(clause)) => {
                feature = Some(match feature.take() {
                    Some(feature) => feature.and(clause),
                    None => clause,
                });
            }
            Ok(None) => {}
            Err(()) => return Ok(None),
        }
    }

    // Aliases, then each side compiled by its own store under its alias.
    let mut own = None;
    let (outer, aliases) = match extra.nest {
        Some(Nest { outer, aliases }) => {
            for table in Layout::tables(decl) {
                aliases.reserve(table);
            }
            (outer.to_owned(), aliases)
        }
        None => {
            let aliases = own.insert(Aliases::for_decl(decl));
            (decl.hops[0].source_model.table.to_owned(), aliases)
        }
    };
    let layout = Layout::allocate(decl, &outer, aliases);
    // Depth 2: each relation predicate in the inner clause, planned for the same actor
    // inside this statement (correlated with the last target's alias, its aliases distinct from
    // every one handed out so far). One without a plan leaves this one without a plan too.
    // Likewise each one in a count's or sum's filter, against the aggregate's aliased target.
    let mut nested = Vec::new();
    if let (Some(feature), Some(last)) = (&feature, layout.hops.last()) {
        // An inner clause of many predicates (an eligibility scope's, say) opts them out of
        // MySQL's semijoins too, whatever the outer statement holds.
        let no_semijoin = extra.no_semijoin || super::read::relation_count(feature) > super::sql::SEMIJOIN_MAX;
        for node in feature.related_nodes() {
            let nest = Nest {
                outer: &last.alias,
                aliases: &mut *aliases,
            };
            match predicate(rt, ctx, node, Some(nest), no_semijoin).await? {
                Some(condition) => nested.push((node.clone(), condition)),
                None => return Ok(None),
            }
        }
    }
    let mut hops = Vec::new();
    let mut compiled_feature = None;
    let mut search = None;
    for (index, (hop, (target, hop_ctx, scopes))) in decl.hops.iter().zip(&sides).enumerate() {
        let planned = &layout.hops[index];
        let is_last = index + 1 == decl.hops.len();
        let search_on = match (&reads, extra.search) {
            (Reads::Via { column, .. }, Some(term)) if is_last => Some((*column, term)),
            _ => None,
        };
        let request = RelationSideRequest {
            alias: &planned.alias,
            scopes,
            feature: if is_last { feature.as_ref() } else { None },
            search: search_on,
            related: if is_last { &nested } else { &[] },
        };
        let side = target
            .store()
            .relation_side(hop_ctx, &request)?
            .ok_or_else(|| BackroomError::Forbidden("This resource can't serve relation fields.".into()))?;
        if is_last {
            compiled_feature = side.feature;
            search = side.search;
        }
        let (link, pivot) = match &hop.kind {
            HopKind::BelongsTo { fk } => (Link::BelongsTo { fk }, None),
            HopKind::HasMany { fk } => (Link::HasMany { fk }, None),
            HopKind::Many(pivot) => (
                Link::Many,
                planned.pivot.clone().map(|alias| PivotRef {
                    table: pivot.table,
                    alias,
                    parent_col: pivot.parent_column,
                    related_col: pivot.related_column,
                }),
            ),
        };
        hops.push(PlannedHop {
            link,
            target: TableRef {
                table: hop.target_model.table,
                alias: planned.alias.clone(),
                key: hop.target_model.key,
                key_kind: KeyKind::of(*target),
            },
            pivot,
            condition: side.condition,
        });
    }
    let driver = driver(decl.connection)?;
    Ok(Some(RelationPlan {
        decl: decl.id.clone(),
        purpose,
        connection: decl.connection,
        driver,
        source: SourceSide {
            qualifier: outer,
            key: decl.hops[0].source_model.key,
            key_kind: KeyKind::of(source),
        },
        hops,
        feature: compiled_feature,
        search,
        reads,
    }))
}

/// The per-actor filter of the aggregate `decl` for `ctx`'s request, built by its
/// closure at most once per request and kept on the context, so availability, projection and
/// sorting read the one result. `None` when the closure returns none, or a clause that fails a
/// check (logged as an error): the field is then unavailable, never unfiltered. The clause must
/// - have the reference shape;
/// - pass `validate()` (structure only);
/// - compile on the target's store, which binds each operand to its column's type;
/// - bind its relation predicates, each inner clause compiling on that predicate's own target, at
///   any depth (review: a bad nested operand hides this field, never fails the whole read).
///
/// The read of its columns, nested targets included, is the plan's own check, as for a static filter.
fn aggregate_filter(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    decl: &Decl,
    per_actor: &super::paths::PerActor,
    target: &dyn ErasedResource,
) -> Option<FilterExpr> {
    ctx.aggregate_filter(&decl.id.to_string(), || {
        let refused = |reason: &str| {
            tracing::error!(
                field = %decl.id,
                reason,
                "backroom: a `filter_with` clause was refused; the field is unavailable for this request"
            );
            None
        };
        let clause = match (per_actor.build)(ctx)? {
            Err(error) => return refused(&format!("the clause didn't build: {error}")),
            Ok(None) => return refused("the clause is `Clause::all()`, not the declared shape"),
            Ok(Some(clause)) => clause,
        };
        if !super::shape::same_shape(&per_actor.shape, &clause) {
            return refused("the clause doesn't have the declared shape");
        }
        if let Err(error) = clause.validate() {
            return refused(&format!("the clause is malformed: {error}"));
        }
        if let Err(error) = target.store().check_clause(&clause) {
            return refused(&format!("the clause doesn't compile on `{}`: {error}", target.slug()));
        }
        let clause = match super::read::bind(rt, &clause, target.slug()) {
            Ok(clause) => clause,
            Err(error) => return refused(&format!("a relation predicate didn't bind: {error}")),
        };
        if let Err(error) = check_nested(rt, &clause) {
            return refused(&error);
        }
        Some(clause)
    })
}

/// Each bound relation predicate's inner clause in `clause`, compiled on its own target, at any
/// depth: the error names the target that refused it.
pub(crate) fn check_nested(rt: &PanelRuntime, clause: &FilterExpr) -> Result<(), String> {
    for node in clause.related_nodes() {
        let FilterExpr::Related {
            decl,
            inner: Some(inner),
            ..
        } = node
        else {
            continue;
        };
        let slug = rt
            .relations()
            .related(decl)
            .map(|relation| relation.target().to_owned())
            .ok_or_else(|| format!("`{decl}` names no relation"))?;
        let target = rt
            .resource(&slug)
            .ok_or_else(|| format!("`{decl}` names no resource `{slug}`"))?;
        target
            .store()
            .check_clause(inner)
            .map_err(|error| format!("the clause doesn't compile on `{slug}`: {error}"))?;
        check_nested(rt, inner)?;
    }
    Ok(())
}

/// The condition of the bound relation predicate `node` for `ctx`'s actor: its
/// relation planned under the live display set with the inner clause as `F` (every inner column read,
/// column, nested predicates planned inside it), rendered as `EXISTS (..)`, `NOT EXISTS (..)` or
/// `fk IS NULL OR NOT EXISTS (..)`, correlated with the source table or, nested, with `nest`'s
/// outer alias. `None` when the actor has no plan (a column's read or a target's `List`): the clause that holds
/// it is then unavailable, never rewritten to always-true or always-false.
///
/// # Errors
///
/// A node that isn't a bound relation predicate boot resolved (`403`), or a plan's error.
pub(crate) fn predicate<'a>(
    rt: &'a PanelRuntime,
    ctx: &'a AdminContext,
    node: &'a FilterExpr,
    nest: Option<Nest<'a>>,
    no_semijoin: bool,
) -> futures::future::BoxFuture<'a, BackroomResult<Option<Condition>>> {
    Box::pin(async move {
        let refused = || BackroomError::Forbidden("This resource can't apply that filter.".into());
        let FilterExpr::Related { decl, negate, inner } = node else {
            return Err(refused());
        };
        if !decl.is_bound() {
            return Err(refused());
        }
        let pin = decl.pin();
        let decl = rt.relations().related(decl).ok_or_else(refused)?;
        let extra = Extra {
            inner: inner.as_deref(),
            search: None,
            nest,
            no_semijoin,
            pin,
        };
        match plan_with(rt, ctx, decl, Purpose::Display, extra).await? {
            Some(plan) => Ok(Some(super::sql::exists(&plan, *negate, no_semijoin)?)),
            None => Ok(None),
        }
    })
}

/// The plan of a many declaration with every target set unrestricted (no actor, no scope, no
/// trash slot). Only for the async boot check's probe of the many-keys window, which reads
/// no rows; every reader plans with [`plan`].
///
/// # Errors
///
/// A declaration that isn't a many field, or a hop target with no resource.
pub(crate) fn unrestricted(rt: &PanelRuntime, decl: &Decl) -> BackroomResult<RelationPlan> {
    let Feature::Many { max_items, .. } = decl.feature else {
        return Err(BackroomError::Unsupported(
            "probing the window of a field that isn't many",
        ));
    };
    let resource = |slug: &str| {
        rt.resource(slug)
            .map(AsRef::as_ref)
            .ok_or_else(|| BackroomError::Internal(format!("`{}` names no resource `{slug}`", decl.id)))
    };
    let source = resource(decl.id.resource())?;
    let Some(first) = decl.hops.first() else {
        return Err(BackroomError::Internal(format!("`{}` has no hops", decl.id)));
    };
    let outer = first.source_model.table.to_owned();
    let layout = Layout::allocate(decl, &outer, &mut Aliases::for_decl(decl));
    let mut hops = Vec::new();
    for (hop, planned) in decl.hops.iter().zip(&layout.hops) {
        let (link, pivot) = match &hop.kind {
            HopKind::BelongsTo { fk } => (Link::BelongsTo { fk }, None),
            HopKind::HasMany { fk } => (Link::HasMany { fk }, None),
            HopKind::Many(pivot) => (
                Link::Many,
                planned.pivot.clone().map(|alias| PivotRef {
                    table: pivot.table,
                    alias,
                    parent_col: pivot.parent_column,
                    related_col: pivot.related_column,
                }),
            ),
        };
        hops.push(PlannedHop {
            link,
            target: TableRef {
                table: hop.target_model.table,
                alias: planned.alias.clone(),
                key: hop.target_model.key,
                key_kind: KeyKind::of(resource(&hop.target)?),
            },
            pivot,
            condition: laravel::db::all(Vec::<Condition>::new()),
        });
    }
    Ok(RelationPlan {
        decl: decl.id.clone(),
        purpose: Purpose::Display,
        connection: decl.connection,
        driver: driver(decl.connection)?,
        source: SourceSide {
            qualifier: outer,
            key: first.source_model.key,
            key_kind: KeyKind::of(source),
        },
        hops,
        feature: None,
        search: None,
        reads: Reads::Keys { max_items },
    })
}

/// The trash mode and scopes of `target`'s set for `purpose`, or `None` when the actor may not
/// list it (or, for an eligible set, open it).
pub(crate) async fn target_set(
    target: &dyn ErasedResource,
    ctx: &AdminContext,
    purpose: Purpose,
) -> BackroomResult<Option<(Trashed, Vec<FilterExpr>)>> {
    let denied = |error: &BackroomError| error.is_forbidden();
    let list = match authorize(target, ctx, Op::List).await {
        Ok(scope) => scope,
        Err(error) if denied(&error) => return Ok(None),
        Err(error) => return Err(error),
    };
    Ok(Some(match purpose {
        Purpose::Display => (Trashed::Without, list.into_iter().collect()),
        Purpose::DisplayValues if has_trash_access(target, ctx).await => {
            // `Op::List` ∩ (live ∪ the trash this actor may see), as the `trashed=with`.
            let (mode, scope) = trash_scope(target, ctx, Op::List, Trashed::With).await?;
            (mode, scope.into_iter().collect())
        }
        Purpose::DisplayValues => (Trashed::Without, list.into_iter().collect()),
        Purpose::Eligible(_) => {
            let get = match authorize(target, ctx, Op::Get).await {
                Ok(scope) => scope,
                Err(error) if denied(&error) => return Ok(None),
                Err(error) => return Err(error),
            };
            (Trashed::Without, list.into_iter().chain(get).collect())
        }
    }))
}

/// The dialect of `connection` (the default connection for `None`).
pub(crate) fn driver(connection: Option<&str>) -> BackroomResult<Driver> {
    let connection = match connection {
        Some(name) => laravel::db::connection(name)?,
        None => laravel::db::default_connection()?,
    };
    Ok(connection.driver())
}
