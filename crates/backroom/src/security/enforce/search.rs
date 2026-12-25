//! Global search across the resources the actor may list.

use super::*;

/// One global search hit.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "One global search hit (`backroom::security::enforce::SearchHit`).")
)]
#[non_exhaustive]
pub struct SearchHit {
    /// The resource's slug.
    pub resource: String,
    /// The record's key.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The record's key, in its JSON type.")
    )]
    pub id: Value,
    /// The title field's value (the key when the title isn't readable).
    pub title: Value,
    /// The subtitle field's value, when readable.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The subtitle field's value, `null` when it isn't readable.")
    )]
    pub subtitle: Option<Value>,
}

/// Hits per resource when the caller doesn't say.
pub const SEARCH_DEFAULT_LIMIT: u64 = 5;
/// The most hits per resource.
pub const SEARCH_MAX_LIMIT: u64 = 10;
/// How many resources global search reads at once.
const SEARCH_CONCURRENCY: usize = 4;

/// Searches every globally searchable resource `ctx`'s actor may list, through the same
/// authorized, validated, projected read path, at most `limit` hits per resource (newest keys
/// first, never by an unindexed default sort). Up to four resources run at once; hits come back in
/// manifest order. Resources the actor can't list, whose key the actor can't read, whose store
/// can't search, or with no searchable field the actor can read are skipped. Queries under 2
/// characters find nothing.
///
/// # Errors
///
/// Returns a store's error.
pub async fn search(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    q: &str,
    limit: Option<u64>,
) -> BackroomResult<Vec<SearchHit>> {
    search_in(rt, ctx, q, limit, None).await
}

/// Whether global search reads `res` for `actor` (it's searchable and its key and some searchable
/// field are readable).
pub(crate) fn searchable_for(res: &dyn ErasedResource, actor: &crate::Actor) -> bool {
    let readable = |name: &str| res.field(name).is_some_and(|field| can_read_field(actor, field));
    res.globally_searchable()
        && res.store().capabilities().searchable
        && readable(res.id_field())
        // A belongs-to that searches its target's title reads through a relation plan, which
        // global search doesn't build.
        && readable_fields(res, actor).any(|field| field.searchable && !field.by_title.title_search())
}

/// [`search`] over the resources in `only` (all when `None`), chosen before any query.
pub(crate) async fn search_in(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    q: &str,
    limit: Option<u64>,
    only: Option<&std::collections::BTreeSet<String>>,
) -> BackroomResult<Vec<SearchHit>> {
    let q = q.trim();
    if q.chars().count() < 2 {
        return Ok(Vec::new());
    }
    let limit = limit.unwrap_or(SEARCH_DEFAULT_LIMIT).clamp(1, SEARCH_MAX_LIMIT);
    let actor = &ctx.actor;
    let candidates: Vec<(usize, &dyn ErasedResource)> = rt
        .resources()
        .iter()
        .map(AsRef::as_ref)
        .enumerate()
        .filter(|(_, res)| only.is_none_or(|only| only.contains(res.slug())) && searchable_for(*res, actor))
        .collect();
    type Found = (usize, BackroomResult<Vec<SearchHit>>);
    let searches: Vec<futures::future::BoxFuture<'_, Found>> = candidates
        .into_iter()
        .map(|(index, res)| -> futures::future::BoxFuture<'_, Found> {
            Box::pin(async move { (index, search_resource(rt, ctx, res, q, limit).await) })
        })
        .collect();
    let mut found: Vec<Found> = futures::stream::iter(searches)
        .buffer_unordered(SEARCH_CONCURRENCY)
        .collect()
        .await;
    found.sort_by_key(|(index, _)| *index);
    let mut hits = Vec::new();
    for (_, result) in found {
        match result {
            Ok(found) => hits.extend(found),
            Err(BackroomError::NotFound) => {}
            Err(error) if error.is_forbidden() => {}
            Err(error) => return Err(error),
        }
    }
    Ok(hits)
}

/// One resource's global search hits.
async fn search_resource(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    q: &str,
    limit: u64,
) -> BackroomResult<Vec<SearchHit>> {
    let actor = &ctx.actor;
    let scope = authorize(res, ctx, Op::List).await?;
    let request = ListRequest {
        page: Some(1),
        per_page: Some(limit),
        search: Some(q.to_owned()),
        ..ListRequest::default()
    };
    let mut query = validate(res, ctx, request)?.query;
    // Newest keys first: the default sort may be unindexed.
    query.sort = None;
    query.then_sort.clear();
    let mut rows = res.store().list(ctx, query, scope).await?.data;
    // A title or subtitle that is another tenant's (legacy) link key doesn't show.
    crate::tenancy::LinkGuard::new(rt, ctx, res)
        .hide(ctx, &mut rows)
        .await?;
    let readable = |name: &str| res.field(name).is_some_and(|field| can_read_field(actor, field));
    let title = res.title_field().filter(|name| readable(name));
    let subtitle = res.subtitle_field().filter(|name| readable(name));
    Ok(rows
        .into_iter()
        .take(usize::try_from(limit).unwrap_or(usize::MAX))
        .map(|row| project(res, actor, row))
        .map(|row| {
            let id = row.get(res.id_field()).cloned().unwrap_or(Value::Null);
            SearchHit {
                resource: res.slug().to_owned(),
                title: title
                    .and_then(|name| row.get(name).cloned())
                    .unwrap_or_else(|| id.clone()),
                subtitle: subtitle.and_then(|name| row.get(name).cloned()),
                id,
            }
        })
        .collect())
}
