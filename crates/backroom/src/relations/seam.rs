//! Relation terms in the "all matching" seams: the initial selection and every
//! membership check select keys with `list_keys_related` when the query has relation terms; a
//! frozen query whose relation terms no longer build for the live requester matches nothing (its
//! keys are skipped as "No longer matches."). A run's checked targets carry the frozen query's
//! predicate, relation terms included, through the one builder (`approvals::narrow_to_query`,
//! fed by the `ListScope` [`frozen_list_query`] validates for the live requester).

use crate::PanelRuntime;
use crate::approvals::TargetQuery;
use crate::context::{AdminContext, BackroomResult};
use crate::resource::{ErasedResource, ListQuery};
use crate::security::enforce::{self, ListScope};
use crate::security::{FilterExpr, Op};

use super::eligible::Availability;
use super::read::RelationSpec;

/// The keys of at most `limit` rows `query` (`listed`'s query, possibly narrowed by the caller)
/// selects under `scope`, ordered by key, as the `list_keys` selects them: through
/// `list_keys_related` when `listed`'s relation terms narrow the rows, with the authorized
/// source scope either way. A lost query selects nothing.
///
/// # Errors
///
/// The store's error, or `403` for relation terms it can't apply.
pub(crate) async fn list_keys(
    res: &dyn ErasedResource,
    listed: &ListScope,
    query: ListQuery,
    scope: Option<FilterExpr>,
    limit: u64,
) -> BackroomResult<Vec<String>> {
    if listed.relations.is_lost() {
        return Ok(Vec::new());
    }
    let terms = &listed.relations.terms;
    if !terms.narrows() {
        // A derived sort alone doesn't change the selection, and the keys are in key order.
        return res.store().list_keys(&listed.ctx, query, scope, limit).await;
    }
    res.store()
        .list_keys_related(&listed.ctx, &query, scope, limit, terms)
        .await?
        .ok_or_else(|| enforce::refuse_terms(terms))
}

/// The frozen query, validated for the live requester `ctx` as `enforce::validate_list_query`
/// validates it (at approval, run start and every chunk). A refusal caused by relation terms
/// alone (the requester lost `List` on a target, or a column; the query still passes `Op::List`
/// and the `S`-local validation with every relation term of `res` taken as usable) isn't a
/// refusal: the query then matches nothing, so its keys are skipped as "No longer matches."
/// (a revocation during a run). Any other refusal stands.
///
/// # Errors
///
/// As `enforce::validate_list_query`.
///
/// Boxed here, not by its callers: the chunk fence and every unlocked load run it deep inside an
/// action's run, and the validation's future stays out of their futures and poll frames (a debug
/// build's stack on a 2 MiB test thread).
pub(crate) fn frozen_list_query<'a>(
    rt: &'a PanelRuntime,
    res: &'a dyn ErasedResource,
    ctx: &'a AdminContext,
    query: &'a TargetQuery,
) -> futures::future::BoxFuture<'a, BackroomResult<ListScope>> {
    Box::pin(async move {
        let mut listed = match enforce::validate_list_query(rt, res, ctx, query.list_request()?).await {
            Ok(listed) => listed,
            Err(error) if error.is_forbidden() => Box::pin(lost_terms(rt, res, ctx, query, error)).await?,
            Err(error) => return Err(error),
        };
        // The query travels with what it validated to, so each unlocked
        // load validates it again ([`at_load`]).
        listed.relations.frozen = Some(Box::new(query.clone()));
        Ok(listed)
    })
}

/// [`frozen_list_query`] after `error`, a refusal: the query matching nothing when only its
/// relation terms were refused, else `error`.
async fn lost_terms(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    query: &TargetQuery,
    error: crate::context::BackroomError,
) -> BackroomResult<ListScope> {
    let request = query.list_request()?;
    let Ok((mode, scope)) = enforce::trash_scope(res, ctx, Op::List, request.trashed.unwrap_or_default()).await else {
        return Err(error);
    };
    let ctx = ctx.with_trashed(mode);
    let declared = Availability::declared(rt, res);
    match enforce::validate_with(Some(rt), res, &ctx, request, &declared) {
        Ok(validated) => Ok(ListScope {
            ctx,
            validated,
            scope,
            relations: RelationSpec::lost(res, declared),
            versions: false,
            row_actions: false,
            group: None,
            summaries: false,
            cursor: None,
            cursor_page: None,
        }),
        Err(_) => Err(error),
    }
}

/// The frozen query of an "all matching" run as one of the unlocked loads (`approvals::loadable`)
/// applies it: the `TargetQuery` that `listed` (its validation at run
/// start) carries, validated again for the requester through [`frozen_list_query`] **at this
/// load**, as the chunk fence validates it. The `List` scope, the validation and the relation terms
/// are the access policy's answers now: relation terms the requester may no longer plan make the
/// query match nothing (a revocation during a run); nothing is copied from the run start.
///
/// # Errors
///
/// As [`frozen_list_query`]: `403` when the requester may no longer list `res`; `500` for a
/// `listed` that carries no query (never built by [`frozen_list_query`]).
///
/// Boxed here, not by the caller: the load runs deep inside an action's run, and the validation's
/// future stays off the caller's poll frame (a debug build's stack on a 2 MiB test thread).
pub(crate) fn at_load<'a>(
    rt: &'a PanelRuntime,
    res: &'a dyn ErasedResource,
    listed: &'a ListScope,
) -> futures::future::BoxFuture<'a, BackroomResult<ListScope>> {
    Box::pin(async move {
        let query = listed.relations.frozen.as_ref().ok_or_else(|| {
            crate::context::BackroomError::Internal("an all-matching run's query wasn't kept for its loads".to_owned())
        })?;
        frozen_list_query(rt, res, &listed.ctx, query).await
    })
}
