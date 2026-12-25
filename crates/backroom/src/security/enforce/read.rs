//! Reading records: lists, counts, single records and duplicates, inside the actor's scopes.

use super::*;

/// A list page with what the kernel knows about the rows past it.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
// Flattened into `ListReply` and `RelatedPage`, which name the schema.
#[non_exhaustive]
pub struct ListPage {
    /// The page (its `total` is capped by the resource's [`Totals`], or `null`).
    #[serde(flatten)]
    #[cfg_attr(feature = "wire-contract", schemars(description = "1-based page."))]
    #[cfg_attr(feature = "wire-contract", schemars(with = "crate::wire::records::PageRows"))]
    pub page: crate::resource::ListPage<Value>,
    /// Whether rows follow this page.
    pub has_more: bool,
    /// Whether `has_more` is exact (only custom stores without peek and without an exact total
    /// guess it from a full page).
    #[cfg_attr(feature = "wire-contract", schemars(description = "Whether `has_more` is exact."))]
    pub has_more_exact: bool,
    /// Whether `total` is exact (`false` for a capped or missing total).
    #[cfg_attr(feature = "wire-contract", schemars(description = "Whether `total` is exact."))]
    pub total_exact: bool,
    /// On a list read with `trashed=with` or `only`, the keys of the rows in trash, from each
    /// state row's trash marker (so actors who can't read the soft-delete column still tell them
    /// apart). Absent otherwise, and empty when the actor can't read the key.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "On a read with trash, the keys of the rows in trash.")
    )]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Vec<Value>"))]
    pub trashed: Option<Vec<Value>>,
    /// By row key (as a string), the actions the actor may run on that row, each with why it
    /// can't (`null` when it can), checked per row like a record page's `actions`: each trashed
    /// row's built-ins (`@restore`, `@force_delete`) on a read with trash, and each live row's
    /// own row actions on `with=row_actions`. Every row with a readable key is in it.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(
            description = "By row key, the actions the actor may run on that row, each with why it can't (`null` when it can)."
        )
    )]
    #[cfg_attr(feature = "wire-contract", schemars(with = "RowActions"))]
    pub row_actions: Option<crate::security::enforce::RowActions>,
    /// On a resource with field links, the links the viewer may follow, by record key and
    /// field. Absent on resources without field links.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "On a resource with field links, the links the viewer may follow.")
    )]
    #[cfg_attr(feature = "wire-contract", schemars(with = "crate::link::Links"))]
    pub links: Option<crate::link::Links>,
    /// By row key (as a string), the many fields with more than `max_items` visible keys
    /// (`{"1": ["tags"]}`). Empty (and left out) when none is, or the actor can't read the key.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "By row key, the many fields with more than `max_items` visible keys.")
    )]
    pub truncated: std::collections::BTreeMap<String, Vec<String>>,
    /// On the user resource, for someone who may impersonate, the row keys they may
    /// view as. Absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "On the user resource, the row keys the viewer may view the panel as.")
    )]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Vec<String>"))]
    pub impersonatable: Option<Vec<String>>,
    /// Each row's version by key, when the main list reply asked for them; the reply sends them
    /// beside the page.
    #[serde(skip)]
    #[cfg_attr(feature = "wire-contract", schemars(skip))]
    pub(crate) versions: Option<std::collections::BTreeMap<String, String>>,
    /// By row key (as a string), the tone of each row a declared row tone matches, with its
    /// label in the reader's language. Rows no tone matches are absent.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "By row key, the tone of each row a declared row tone matches.")
    )]
    pub tones: std::collections::BTreeMap<String, crate::list_shape::RowTone>,
    /// With `group_by`: the page's runs of rows with the same key, each with its count and
    /// summaries over the whole list when the total is exact.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub groups: Option<crate::list_shape::ListGroups>,
    /// The column summaries the main list reply asked for; the reply sends them beside the page.
    #[serde(skip)]
    #[cfg_attr(feature = "wire-contract", schemars(skip))]
    pub(crate) summaries: Option<std::collections::BTreeMap<String, crate::list_shape::SummaryValue>>,
    /// An opaque cursor for the next page of the same list (send it back as
    /// [`ListRequest::cursor`]), when another page follows and the list can continue that way; the
    /// main list reply sends it beside the page.
    #[serde(skip)]
    #[cfg_attr(feature = "wire-contract", schemars(skip))]
    pub next_cursor: Option<String>,
}

/// A list page's `row_actions`: by row key (as text), each action the actor may run on that row,
/// with why it can't (`null` when it can). Every row with a readable key is in it, with `{}` when
/// nothing applies; an action out of the actor's reach is left out.
pub type RowActions = std::collections::BTreeMap<String, std::collections::BTreeMap<String, Option<String>>>;

/// Lists records: `Op::List` scope ANDed with the validated user query, projected per actor.
///
/// # Errors
///
/// As [`validate_list`], or the store's error.
pub async fn list(rt: &PanelRuntime, ctx: &AdminContext, slug: &str, request: ListRequest) -> BackroomResult<ListPage> {
    let res = resource(rt, slug)?.as_ref();
    let row_actions = request.with_row_actions;
    let mut listed = cursor::listed(rt, res, ctx, request).await?;
    listed.row_actions = row_actions;
    read_page(rt, res, listed).await
}

/// A list request as [`validate_list_query`] accepted it: the context it reads in (its trash
/// mode), the validated query, and the `Op::List` scope (with the trash rule).
#[derive(Clone, Debug)]
pub(crate) struct ListScope {
    /// `ctx` in the request's trash mode.
    pub(crate) ctx: AdminContext,
    /// The validated request.
    pub(crate) validated: Validated,
    /// The `Op::List` scope rows must also match.
    pub(crate) scope: Option<FilterExpr>,
    /// The relation side (relation-derived sort and search, relation predicates), with
    /// its terms built for `ctx`; the `CheckedListQuery` is this struct.
    pub(crate) relations: crate::relations::RelationSpec,
    /// Whether the page carries each row's version (the main list reply only).
    pub(crate) versions: bool,
    /// Whether the page carries each live row's actions (`with=row_actions`).
    pub(crate) row_actions: bool,
    /// The grouping the list request asked for, already gated (the list itself only).
    pub(crate) group: Option<crate::list_shape::groups::GroupRequest>,
    /// Whether the reply carries the column summaries (`with=summaries`, the main list only).
    pub(crate) summaries: bool,
    /// How the list seals its next page's cursor, when it can hand one out (the list itself only).
    pub(crate) cursor: Option<cursor::Minting>,
    /// The page number an incoming cursor leads to (the store reads it as page 1 after its bound).
    pub(crate) cursor_page: Option<u64>,
}

impl ListScope {
    /// The list's rows as one opaque membership: the trash-adjusted scope ANDed with the
    /// validated filter (view and named filters included), the search, and the relation terms
    /// without a derived sort (a membership never orders).
    pub(crate) fn membership(&self) -> crate::resource::ListMembership {
        let mut terms = self.relations.terms.clone();
        terms.sort = None;
        crate::resource::ListMembership {
            filter: FilterExpr::and_opt(self.validated.query.filter.clone(), self.scope.clone()),
            search: self.validated.query.search.clone(),
            terms,
        }
    }
}

/// Whether `request` narrows the list at all: a filter or named-filter input, a view, a
/// search, or a trash mode other than the default. A synced item never caches then.
pub(crate) fn narrows_list(request: &ListRequest) -> bool {
    request.filter.is_some()
        || !request.conditions.is_empty()
        || !request.inputs.is_empty()
        || request.view.is_some()
        || request.search.as_deref().is_some_and(|term| !term.trim().is_empty())
        || request
            .trashed
            .is_some_and(|mode| mode != crate::context::Trashed::Without)
}

/// How many rows of the list `membership` matches: `count_matching`, or `count_related`
/// with relation terms, uncapped, as the list's own total counts them. A store that can't count
/// the predicate is `Unsupported`.
///
/// # Errors
///
/// The store's error, `403` for relation terms it can't apply, or `Unsupported`.
pub(crate) async fn count_members(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    membership: &crate::resource::ListMembership,
) -> BackroomResult<u64> {
    let count = CountQuery {
        filter: membership.filter.clone(),
        search: membership.search.clone(),
        cap: None,
    };
    let terms = &membership.terms;
    let total = if terms.narrows() {
        res.store()
            .count_related(ctx, &count, terms)
            .await?
            .ok_or_else(|| refuse_terms(terms))?
    } else {
        res.store().count_matching(ctx, count).await?
    };
    match total {
        Total::Exact(n) => Ok(n),
        _ => Err(BackroomError::Unsupported("count_matching")),
    }
}

/// The full list validation [`list`] applies, shared with "all matching" actions and
/// the views that show their frozen query: `Op::List` (and trash access for `trashed`), then the
/// search, filters, operators, named filters and their inputs, the view, and the store's
/// abilities. The same `403` / `422` as the list.
///
/// Relation-derived fields, relation filters and views, and `has` / `has_none` are
/// accepted as the actor's relation availability allows (an unavailable one is the unknown name's
/// `403`), and recorded in the result's [`RelationSpec`](crate::relations::RelationSpec).
///
/// # Errors
///
/// As [`list`] before it reads.
pub(crate) async fn validate_list_query(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    request: ListRequest,
) -> BackroomResult<ListScope> {
    let (mode, scope) = trash_scope(res, ctx, Op::List, request.trashed.unwrap_or_default()).await?;
    let ctx = ctx.with_trashed(mode);
    // Boxed: the relation side is a large future, and the request and run checks await this one
    // (a test thread's stack overflowed).
    Box::pin(checked_list_query(rt, res, ctx, scope, request, None)).await
}

// The body of `validate_list_query` once the scope is known ---------------------------

/// [`validate_list_query`] for a caller that already holds the read's scope and context: export
/// (`Op::Export`'s scope), and `/views` counts and `/badges` (one [`Availability`] for every view).
/// The validation over the actor's relation availability (`availability`, or computed for `ctx`),
/// then the request's [`RelationSpec`](crate::relations::RelationSpec), built for `ctx`.
///
/// [`Availability`]: crate::relations::Availability
///
/// # Errors
///
/// As [`validate_list_query`] after its scope, or a relation plan's error.
pub(crate) async fn checked_list_query(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    ctx: AdminContext,
    scope: Option<FilterExpr>,
    request: ListRequest,
    availability: Option<&crate::relations::Availability>,
) -> BackroomResult<ListScope> {
    checked_list_query_with(rt, res, ctx, scope, request, availability, None).await
}

/// [`checked_list_query`] with a kernel-built `fixed` clause ANDed into the validated
/// filter (a related tab's predicate): trusted like a view's clause, never a client's.
///
/// # Errors
///
/// As [`checked_list_query`].
pub(crate) async fn checked_list_query_fixed(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    ctx: AdminContext,
    scope: Option<FilterExpr>,
    request: ListRequest,
    fixed: FilterExpr,
) -> BackroomResult<ListScope> {
    Box::pin(checked_list_query_with(rt, res, ctx, scope, request, None, Some(fixed))).await
}

async fn checked_list_query_with(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    ctx: AdminContext,
    scope: Option<FilterExpr>,
    request: ListRequest,
    availability: Option<&crate::relations::Availability>,
    fixed: Option<FilterExpr>,
) -> BackroomResult<ListScope> {
    let availability = match availability {
        Some(availability) => availability.clone(),
        None => crate::relations::availability(rt, &ctx, res).await?,
    };
    crate::filters::prefetch_options(res, &ctx, &request, &availability).await?;
    let mut validated = validate_with(Some(rt), res, &ctx, request, &availability)?;
    if let Some(fixed) = fixed {
        validated.query.filter = FilterExpr::and_opt(Some(fixed), validated.query.filter.take());
    }
    let relations = crate::relations::RelationSpec::checked(rt, &ctx, res, &mut validated, availability).await?;
    Ok(ListScope {
        ctx,
        validated,
        scope,
        relations,
        versions: false,
        row_actions: false,
        group: None,
        summaries: false,
        cursor: None,
        cursor_page: None,
    })
}

/// The trash mode and row scope a read of `res` through `base` (`List`, `Get`, or `Export`) runs
/// in, for the requested `mode`:
///
/// * `Without`: the operation's own scope (live rows only).
/// * `Only`: the operation's scope ∩ the lifecycle scope (`Restore` ∪ `ForceDelete`).
/// * `With`: the operation's scope ∩ (live ∪ the lifecycle scope): the lifecycle scope narrows
///   only the trashed rows.
///
/// The operation's own refusal first, then `422` on a resource without soft deletes, then
/// `403 You can't see deleted records.` without trash access (read-only actors never have it).
///
/// # Errors
///
/// As above, or the operation's own refusal.
pub async fn trash_scope(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    base: Op,
    mode: crate::context::Trashed,
) -> BackroomResult<(crate::context::Trashed, Option<FilterExpr>)> {
    use crate::context::Trashed;

    // Authorized first: an actor who can't read the resource learns nothing about it, not even
    // whether it soft-deletes.
    let scope = authorize(res, ctx, base).await?;
    let column = res.store().soft_delete_column().map(str::to_owned);
    if mode != Trashed::Without && column.is_none() {
        let message = msg!("refusal.no_trash");
        return Err(BackroomError::Validation {
            message: message.clone(),
            fields: [("trashed".to_owned(), vec![message])].into(),
        });
    }
    let Some(column) = column.filter(|_| mode != Trashed::Without) else {
        return Ok((Trashed::Without, scope));
    };
    let lifecycle = lifecycle_scope(res, ctx)
        .await?
        .ok_or_else(|| BackroomError::Forbidden(msg!("refusal.see_deleted")))?;
    let scope = match (mode, lifecycle) {
        (Trashed::With, Some(trash)) => FilterExpr::and_opt(
            scope,
            Some(FilterExpr::Or(vec![
                FilterExpr::IsNull {
                    col: column,
                    is_null: true,
                },
                trash,
            ])),
        ),
        (_, trash) => FilterExpr::and_opt(scope, trash),
    };
    Ok((mode, scope))
}

/// Whether `ctx`'s actor may see `res`'s trash (it soft-deletes, and the actor may restore or
/// delete permanently some of its records).
pub async fn has_trash_access(res: &dyn ErasedResource, ctx: &AdminContext) -> bool {
    res.store().soft_delete_column().is_some() && matches!(lifecycle_scope(res, ctx).await, Ok(Some(_)))
}

/// The keys among `keys` whose records `ctx`'s actor may open now (see [`visible_rows`]); none when
/// the read fails.
pub(crate) async fn visible_keys(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    keys: &[Value],
) -> std::collections::BTreeSet<String> {
    visible_rows(res, ctx, keys)
        .await
        .unwrap_or_default()
        .into_keys()
        .collect()
}

/// The records among `keys` that `ctx`'s actor may open now, in their current trash state, by key:
/// a live record under `Op::Get`, a trashed one under `Op::Get` ∩ the lifecycle scope (actors
/// without trash access see live records only). A purged record isn't there. The rows are as the
/// store holds them: project them before anyone sees them. `None` when a read fails.
pub(crate) async fn visible_rows(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    keys: &[Value],
) -> Option<std::collections::BTreeMap<String, Value>> {
    use crate::context::Trashed;

    let mut visible = std::collections::BTreeMap::new();
    let values: Vec<crate::security::FilterValue> = keys.iter().filter_map(key_value).collect();
    if values.is_empty() {
        return Some(visible);
    }
    let wanted = if res.store().soft_delete_column().is_some() {
        Trashed::With
    } else {
        Trashed::Without
    };
    let (mode, scope) = match trash_scope(res, ctx, Op::Get, wanted).await {
        Ok(found) => found,
        Err(error) if error.is_forbidden() && wanted == Trashed::With => match authorize(res, ctx, Op::Get).await {
            Ok(scope) => (Trashed::Without, scope),
            Err(error) => return error.is_forbidden().then_some(visible),
        },
        Err(error) => return error.is_forbidden().then_some(visible),
    };
    let key = res.id_field();
    let read = ctx.with_trashed(mode);
    for batch in values.chunks(LABEL_BATCH) {
        let query = ListQuery {
            page: 1,
            per_page: batch.len() as u64,
            filter: Some(FilterExpr::In {
                col: key.to_owned(),
                vals: batch.to_vec(),
            }),
            ..ListQuery::default()
        };
        let found = res.store().list(&read, query, scope.clone()).await.ok()?;
        visible.extend(
            found
                .data
                .into_iter()
                .filter_map(|row| Some((row.get(key).and_then(key_text)?, row))),
        );
    }
    Some(visible)
}

/// The rows `ctx`'s actor may restore or delete permanently: `Some(None)` for every row,
/// `Some(Some(scope))` for some, `None` for no trash access.
async fn lifecycle_scope(res: &dyn ErasedResource, ctx: &AdminContext) -> BackroomResult<Option<Option<FilterExpr>>> {
    let mut scopes = Vec::new();
    let mut allowed = false;
    for op in [Op::Restore, Op::ForceDelete] {
        match authorize(res, ctx, op).await {
            Ok(None) => return Ok(Some(None)),
            Ok(Some(scope)) => {
                allowed = true;
                scopes.push(scope);
            }
            Err(error) if error.is_forbidden() => {}
            Err(error) => return Err(error),
        }
    }
    Ok(allowed.then(|| match scopes.len() {
        1 => scopes.pop(),
        _ => Some(FilterExpr::Or(scopes)),
    }))
}

/// Reads one page through the projection order: state rows, then the total (a separate
/// `count_matching` over the same predicate), then sidecars, projection, and the `fields` trim.
pub(crate) async fn read_page(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    listed: ListScope,
) -> BackroomResult<ListPage> {
    // The list's rows as one membership, for the group counts and the footers.
    let membership = (listed.group.is_some() || listed.summaries).then(|| listed.membership());
    let ListScope {
        ctx,
        validated:
            Validated {
                mut query,
                view,
                fields,
                count,
                today,
                ..
            },
        scope,
        relations,
        versions,
        row_actions: live_actions,
        group,
        summaries,
        cursor: minting,
        cursor_page,
    } = listed;
    let ctx = &ctx;
    let terms = &relations.terms;
    let store = res.store();
    let peek = store.supports_peek();
    query.peek = peek;
    // Grouping orders by the grouped column first; a sort by that column sets the groups'
    // direction. Group counts need an exact total, so a grouped page always counts.
    let count = count || group.is_some();
    let descending = group.as_ref().is_some_and(|group| {
        query
            .sort
            .as_ref()
            .is_some_and(|sort| sort.field == group.field && sort.descending)
    });
    query.group = group
        .as_ref()
        .map(|group| crate::resource::GroupOrder::new(group.field.clone(), descending));
    let per_page = query.per_page;
    query.bounds = minting.is_some();
    let mut page = list_store(res, ctx, &query, scope.clone(), terms).await?;
    // What the list applied to every row it read, for the row actions' checks below.
    let listed_by: Vec<FilterExpr> = scope.iter().chain(query.filter.iter()).cloned().collect();
    let peeked = peek.then_some(page.data.len() as u64 > per_page);
    // A store's bounds count only when it gave one for every row.
    let aligned = page.bounds.len() == page.data.len();
    page.data.truncate(usize::try_from(per_page).unwrap_or(usize::MAX));
    if let Some(number) = cursor_page {
        page.page = number;
    }
    // From the last state row, before anything below hides or adds a value.
    let next_cursor = match (&minting, peeked, page.data.last(), page.page.checked_add(1)) {
        (Some(minting), Some(true), Some(last), Some(next)) => {
            let bound = page
                .bounds
                .get(page.data.len() - 1)
                .filter(|_| aligned)
                .and_then(Option::as_ref);
            minting.seal_after(last, bound, next)
        }
        _ => None,
    };
    // The bounds are the state rows' unprojected values: they go with the cursor, never into the
    // reply.
    page.bounds = Vec::new();
    let total = if count && res.totals() != Totals::Off {
        count_total(res, ctx, &query, scope, page.total, terms).await?
    } else {
        Total::Unavailable
    };
    let exact_total = match total {
        Total::Exact(n) => Some(n),
        _ => page
            .total
            .filter(|_| query.search.is_none() && res.totals() == Totals::Exact),
    };
    let (has_more, has_more_exact) = match (peeked, exact_total) {
        (Some(more), _) => (more, true),
        (None, Some(total)) => (page.page.saturating_mul(per_page) < total, true),
        (None, None) => (page.data.len() as u64 == per_page, false),
    };
    let key_readable = res
        .field(res.id_field())
        .is_some_and(|field| can_read_field(&ctx.actor, field));
    let trashed = (ctx.trashed() != crate::context::Trashed::Without).then(|| {
        page.data
            .iter()
            .filter(|row| key_readable && crate::lifecycle::is_trashed(res, row))
            .filter_map(|row| row.get(res.id_field()).cloned())
            .collect()
    });
    // Each row's actions, checked as a run checks its targets (`Op::Get` ∩ the action's scope,
    // in the run's own contexts), so a list offers per row what a run would accept: a trashed
    // row's built-ins whenever the list reads trash, a live row's own actions when asked. The rows
    // passed `List`, not `Get`. The sidecar never fails the list: rows it can't check offer
    // nothing.
    let row_actions = if key_readable && (trashed.is_some() || live_actions) {
        let listed: Vec<&FilterExpr> = listed_by.iter().collect();
        let mut map = crate::security::enforce::RowActions::new();
        let mut failed = false;
        for kind in [crate::approvals::RowKind::Trashed, crate::approvals::RowKind::Live] {
            let in_trash = kind == crate::approvals::RowKind::Trashed;
            if !in_trash && !live_actions {
                continue;
            }
            let rows: Vec<&Value> = page
                .data
                .iter()
                .filter(|row| crate::lifecycle::is_trashed(res, row) == in_trash)
                .collect();
            if rows.is_empty() {
                continue;
            }
            match crate::approvals::list_row_actions(res, ctx, &listed, &rows, kind, view.as_deref()).await {
                Ok(part) => map.extend(part),
                Err(error) => {
                    tracing::warn!(resource = res.slug(), error = %error, "backroom: a list page's row actions couldn't be checked");
                    failed = true;
                }
            }
        }
        if failed {
            // Fail closed: every row answers, with nothing offered.
            map = page
                .data
                .iter()
                .filter(|row| live_actions || crate::lifecycle::is_trashed(res, row))
                .filter_map(|row| row.get(res.id_field()).and_then(key_text))
                .map(|id| (id, std::collections::BTreeMap::new()))
                .collect();
        }
        Some(map)
    } else {
        None
    };
    // Another tenant's (legacy) link keys don't show, in the rows or in what is derived from them
    // below: such a key reads as empty to the tones and the groups.
    let keyed = |rows: &[Value], field: &str| -> Vec<bool> {
        rows.iter()
            .map(|row| row.get(field).is_some_and(|value| !value.is_null()))
            .collect()
    };
    let keyed_before = group.as_ref().map(|group| keyed(&page.data, &group.field));
    crate::tenancy::LinkGuard::new(rt, ctx, res)
        .hide(ctx, &mut page.data)
        .await?;
    // Each row's version, as a read of the record answers it: from the state rows, before any
    // relation value or computed field is added and before the `fields` trim.
    let versions = (versions && key_readable).then(|| {
        page.data
            .iter()
            .filter_map(|row| Some((key_text(row.get(res.id_field())?)?, version(res, &ctx.actor, row))))
            .collect()
    });
    // A hidden key leaves its row in the empty group while the store still counts it under the
    // key: that group's count and summaries would be another group's, so it answers none.
    let hid_group_keys = match (&group, keyed_before) {
        (Some(group), Some(before)) => before != keyed(&page.data, &group.field),
        _ => false,
    };
    let tones = crate::list_shape::eval::tones(res, ctx, &page.data, today);
    let summary_cells = if group.is_some() || summaries {
        crate::list_shape::summaries::cells(res, &ctx.actor, fields.as_deref())
    } else {
        Vec::new()
    };
    let groups = match &group {
        Some(asked) => Some(
            crate::list_shape::groups::page_groups(
                res,
                ctx,
                asked,
                descending,
                &page.data,
                membership.as_ref(),
                exact_total.is_some() && total.is_exact(),
                summary_cells.clone(),
                hid_group_keys,
            )
            .await,
        ),
        None => None,
    };
    // Footers cover the whole list, so they cost a scan like its count: only over an exact total.
    let summaries = if summaries {
        Some(match membership {
            Some(membership) if total.is_exact() => {
                crate::list_shape::summaries::footer(res, ctx, membership, summary_cells).await
            }
            _ => std::collections::BTreeMap::new(),
        })
    } else {
        None
    };
    // Field links: a sidecar built from the state rows, for the fields that survive the trim.
    // And the row record links.
    let links = crate::link::links(
        rt,
        ctx,
        res,
        &page.data,
        fields.as_deref(),
        crate::link::LinkPlacement::Row,
    )
    .await;
    // Relation values for the fields shown or named, one batched query per field.
    let names = crate::relations::fill_names(res, &relations.availability, fields.as_deref(), true);
    let mut truncated = std::collections::BTreeMap::new();
    if !names.is_empty() {
        let filler = crate::relations::Filler::new(rt, ctx, res, &names).await?;
        truncated = filler.fill(&mut page.data).await?;
        if !key_readable {
            truncated.clear();
        }
    }
    // The rows the viewer may view as, from the state rows.
    let impersonatable = if key_readable {
        crate::impersonation::impersonatable(rt, ctx, res, &page.data).await
    } else {
        None
    };
    let kept = group.as_ref().map(|group| group.field.as_str());
    page.data = finish_rows(rt, res, ctx, page.data, fields.as_deref(), TenancyCheck::Done, kept).await?;
    page.total = total.value();
    Ok(ListPage {
        page,
        has_more,
        has_more_exact,
        total_exact: total.is_exact(),
        trashed,
        row_actions,
        links,
        truncated,
        impersonatable,
        versions,
        tones,
        groups,
        summaries,
        next_cursor,
    })
}

/// A page from the store: [`ResourceStore::list`], or `list_related` when the request has relation
/// terms. A store that can't apply them gets `check_store`'s `403`.
///
/// [`ResourceStore::list`]: crate::resource::ResourceStore::list
pub(crate) async fn list_store(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    query: &ListQuery,
    scope: Option<FilterExpr>,
    terms: &crate::resource::RelationTerms,
) -> BackroomResult<crate::resource::ListPage<Value>> {
    if terms.is_empty() {
        return res.store().list(ctx, query.clone(), scope).await;
    }
    res.store()
        .list_related(ctx, query, scope, terms)
        .await?
        .ok_or_else(|| refuse_terms(terms))
}

/// `check_store`'s `403` for relation terms a store can't apply.
pub(crate) fn refuse_terms(terms: &crate::resource::RelationTerms) -> BackroomError {
    let what = if terms.membership.is_some() {
        "relation"
    } else if terms.sort.is_some() {
        "sort"
    } else if terms.predicates.is_empty() {
        "search"
    } else {
        "filter"
    };
    BackroomError::Forbidden(format!("This resource can't apply that {what}.").into())
}

/// The total under `scope`, including filter, view and relation terms. This keeps
/// `/views` counts and `/badges` consistent with the list.
///
/// # Errors
///
/// The store's error, or `403` for relation terms it can't apply.
pub(crate) async fn count_checked(res: &dyn ErasedResource, listed: &ListScope) -> BackroomResult<Total> {
    let query = &listed.validated.query;
    count_total(
        res,
        &listed.ctx,
        query,
        listed.scope.clone(),
        None,
        &listed.relations.terms,
    )
    .await
}

/// The total of `query` under `scope`, capped by the resource's [`Totals`]. A store that can't
/// count the predicate falls back to its own `resource::ListPage.total` (only without a search), clamped to the
/// same cap.
async fn count_total(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    query: &ListQuery,
    scope: Option<FilterExpr>,
    store_total: Option<u64>,
    terms: &crate::resource::RelationTerms,
) -> BackroomResult<Total> {
    let cap = res.totals().cap();
    let count = CountQuery {
        filter: FilterExpr::and_opt(query.filter.clone(), scope),
        search: query.search.clone(),
        cap,
    };
    // A derived sort doesn't change a count; a derived search and a relation predicate
    //  do.
    let total = if terms.narrows() {
        res.store()
            .count_related(ctx, &count, terms)
            .await?
            .ok_or_else(|| refuse_terms(terms))?
    } else {
        res.store().count_matching(ctx, count).await?
    };
    Ok(match (total, store_total) {
        (Total::Unavailable, Some(n)) if query.search.is_none() => Total::capped(n, cap),
        (total, _) => total,
    })
}

/// The computed fields to fill for `actor`: the readable ones, or those named in `fields`.
fn computed_names(res: &dyn ErasedResource, actor: &Actor, fields: Option<&[String]>) -> Vec<String> {
    readable_fields(res, actor)
        .filter(|field| field.computed && fields.is_none_or(|fields| fields.contains(&field.name)))
        .map(|field| field.name.clone())
        .collect()
}

/// The projection order's last steps for state rows: sidecars (computed values for the requested
/// fields), projection, and the `fields` trim (the key and the title stay when readable).
pub(super) async fn finish_rows(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    mut rows: Vec<Value>,
    fields: Option<&[String]>,
    guard: TenancyCheck,
    kept: Option<&str>,
) -> BackroomResult<Vec<Value>> {
    // Another tenant's (legacy) link keys don't show.
    if guard == TenancyCheck::Run {
        crate::tenancy::LinkGuard::new(rt, ctx, res)
            .hide(ctx, &mut rows)
            .await?;
    }
    let names = computed_names(res, &ctx.actor, fields);
    if !names.is_empty() {
        res.store().fill_computed(ctx, &mut rows, &names).await?;
    }
    // File columns become read values; a key never reaches a reply.
    crate::files::read_values(ctx, res, &mut rows).await;
    Ok(rows
        .into_iter()
        .map(|row| trim(res, project(res, &ctx.actor, row), fields, kept))
        .collect())
}

/// Whether [`finish_rows`] still runs the tenancy guard on its rows.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TenancyCheck {
    Run,
    /// The list page ran it before its sidecars.
    Done,
}

/// Keeps the named fields, plus the key, the title and `kept` (a grouped list's field) (a
/// projected row only has readable ones).
fn trim(res: &dyn ErasedResource, row: Value, fields: Option<&[String]>, kept: Option<&str>) -> Value {
    let (Some(fields), Value::Object(object)) = (fields, &row) else {
        return row;
    };
    let keep = |name: &str| {
        fields.iter().any(|field| field == name)
            || name == res.id_field()
            || res.title_field() == Some(name)
            || kept == Some(name)
    };
    Value::Object(
        object
            .iter()
            .filter(|(name, _)| keep(name))
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect(),
    )
}

/// `GET /resources/{slug}/count`: the total of a list request (its filters, search, and view),
/// authorized and validated like the list, capped by the resource's [`Totals`].
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(
        description = "`GET /resources/{slug}/count`: a list request's total\n(`backroom::security::enforce::CountResponse`).",
        rename = "CountReply"
    )
)]
#[non_exhaustive]
pub struct CountResponse {
    /// The total, or `null` when it isn't counted or can't be.
    pub total: Option<u64>,
    /// Whether `total` is exact.
    pub exact: bool,
    /// With `with=summaries`: the column summaries over every row the list selects, by field;
    /// empty when the total isn't exact.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summaries: Option<std::collections::BTreeMap<String, crate::list_shape::SummaryValue>>,
}

/// The deferred count of a list request.
///
/// # Errors
///
/// As [`list`].
pub async fn list_count(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    request: ListRequest,
) -> BackroomResult<CountResponse> {
    let res = resource(rt, slug)?.as_ref();
    let with_summaries = request.with_summaries;
    let listed = validate_list_query(rt, res, ctx, request).await?;
    let membership = with_summaries.then(|| listed.membership());
    let cells = if with_summaries {
        crate::list_shape::summaries::cells(res, &listed.ctx.actor, listed.validated.fields.as_deref())
    } else {
        Vec::new()
    };
    let ListScope {
        ctx,
        validated,
        scope,
        relations,
        ..
    } = listed;
    let (ctx, terms) = (&ctx, relations.terms);
    if res.totals() == Totals::Off {
        return Ok(CountResponse {
            total: None,
            exact: false,
            summaries: with_summaries.then(std::collections::BTreeMap::new),
        });
    }
    let mut total = count_total(res, ctx, &validated.query, scope.clone(), None, &terms).await?;
    if total == Total::Unavailable && validated.query.search.is_none() && terms.predicates.is_empty() {
        // A store that can't count the predicate may still report a total with its rows: the
        // list falls back to it, so the count does too (clamped to the same cap). The order
        // doesn't matter to a total, so a derived sort is left out.
        let mut probe = ListQuery {
            page: 1,
            per_page: 1,
            ..validated.query.clone()
        };
        if terms.sort.is_some() {
            probe.sort = None;
        }
        // The predicate count already said it can't: the store total stands without asking again.
        if let Some(n) = res.store().list(ctx, probe, scope).await?.total {
            total = Total::capped(n, res.totals().cap());
        }
    }
    // Footers cover the whole list, so they cost a scan like its count: only over an exact total.
    let summaries = match membership {
        Some(membership) if total.is_exact() => {
            Some(crate::list_shape::summaries::footer(res, ctx, membership, cells).await)
        }
        Some(_) => Some(std::collections::BTreeMap::new()),
        None => None,
    };
    Ok(CountResponse {
        total: total.value(),
        exact: total.is_exact(),
        summaries,
    })
}

/// One record as `get` returns it: its values, relation labels, and version.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
// Flattened into the wire `RecordReply`, which names the schema.
#[non_exhaustive]
pub struct RecordResponse {
    /// The record, projected for the actor.
    #[cfg_attr(feature = "wire-contract", schemars(with = "serde_json::Map<String, Value>"))]
    pub data: Value,
    /// Relation labels, by field and key.
    pub labels: Labels,
    /// The record's version for the actor.
    pub version: String,
    /// The record and single-record actions the actor may run on it, each with why it can't
    /// (`null` when it can).
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The actions the actor may run on it, each with why it can't (`null` when it can).")
    )]
    pub actions: std::collections::BTreeMap<String, Option<String>>,
    /// `true` when the record is in trash (read with `trashed=with`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The record is in trash (sent only when it is).")
    )]
    #[cfg_attr(feature = "wire-contract", schemars(with = "bool", extend("const" = true)))]
    pub trashed: bool,
    /// On a resource with field links, the links the viewer may follow, keyed by the
    /// record key and field. Absent on resources without field links.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "On a resource with field links, the links the viewer may follow.")
    )]
    #[cfg_attr(feature = "wire-contract", schemars(with = "crate::link::Links"))]
    pub links: Option<crate::link::Links>,
    /// The per-viewer relation affordances, by many field the actor reads: `can_edit`,
    /// `can_attach`, `can_detach`, `approval`, and (with `can_edit`) `selected` and
    /// `selected_truncated`.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The per-viewer relation affordances, by many field.")
    )]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(with = "std::collections::BTreeMap<String, crate::wire::records::RelationAffordance>")
    )]
    pub relations: std::collections::BTreeMap<String, Value>,
    /// The many fields with more than `max_items` visible keys.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The many fields with more than `max_items` visible keys.")
    )]
    pub truncated: Vec<String>,
    /// On the user resource, whether the viewer may view the panel as this person.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "On the user resource, whether the viewer may view the panel as this person.")
    )]
    #[cfg_attr(feature = "wire-contract", schemars(with = "bool"))]
    pub can_impersonate: Option<bool>,
    /// On the user resource, the other panels the viewer may view as this person.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "On the user resource, the other panels the viewer may view as this person.")
    )]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Vec<crate::wire::records::ViewAsPanel>"))]
    pub view_as_in: Option<Vec<Value>>,
    /// The record's inline child rows, by inline field the actor reads.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The record's inline child rows, by inline field the actor reads.")
    )]
    pub inline: std::collections::BTreeMap<String, crate::wire::records::InlineRows>,
}

/// [`get`] with the record's relation labels and version.
///
/// # Errors
///
/// As [`get`].
pub async fn get_labelled(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    id: &str,
) -> BackroomResult<RecordResponse> {
    get_fields(rt, ctx, slug, id, None).await
}

/// [`get_labelled`] trimmed to `fields` (the key and the title stay). The version and the record
/// actions come from the full state row, so they match a full `get`.
///
/// # Errors
///
/// `403` for a field the actor can't read, `422` for an empty list, or as [`get`].
pub async fn get_fields(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    id: &str,
    fields: Option<Vec<String>>,
) -> BackroomResult<RecordResponse> {
    get_trashed(rt, ctx, slug, id, fields, crate::context::Trashed::Without).await
}

/// [`get_fields`] in a trash mode (`With` finds trashed records too, for actors with trash
/// access; see [`trash_scope`]). The response says `trashed: true` for a record in trash, from
/// its state row, whether or not the soft-delete column is readable.
///
/// # Errors
///
/// As [`get_fields`] and [`trash_scope`].
pub async fn get_trashed(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    id: &str,
    fields: Option<Vec<String>>,
    mode: crate::context::Trashed,
) -> BackroomResult<RecordResponse> {
    let res = resource(rt, slug)?.as_ref();
    // Authorized first, so a caller without `Op::Get` learns nothing from the field names.
    let scope = authorize(res, ctx, Op::Get).await?;
    let availability = crate::relations::availability(rt, ctx, res).await?;
    // Inline fields are read apart from the row: `fields=` may name them beside its columns.
    // One whose child the actor can't list stays with the columns, where `check_fields` answers it
    // as a name that isn't a field.
    let mut inline_named: Option<Vec<String>> = None;
    let fields = match fields {
        Some(fields) => {
            let readable = super::inline::readable_inline(rt, ctx, res).await;
            let (inline, mut rest): (Vec<String>, Vec<String>) =
                fields.into_iter().partition(|name| readable.contains(name));
            if rest.is_empty() && !inline.is_empty() {
                rest.push(res.id_field().to_owned());
            }
            inline_named = Some(inline);
            Some(check_fields(res, &ctx.actor, rest, &availability)?)
        }
        None => None,
    };
    // Trash access narrows the get scope further (it was authorized above, before the fields).
    let (mode, scope) = match mode {
        crate::context::Trashed::Without => (mode, scope),
        _ => trash_scope(res, ctx, Op::Get, mode).await?,
    };
    let read = ctx.with_trashed(mode);
    let row = res
        .store()
        .get(&read, id.to_owned(), scope)
        .await?
        .ok_or(BackroomError::NotFound)?;
    let trashed = crate::lifecycle::is_trashed(res, &row);
    let state = project(res, &ctx.actor, row.clone());

    let actions = crate::approvals::record_actions(res, ctx, id, &state, trashed, true).await?;
    // And the detail record links (none on a trashed record).
    let links = crate::link::links(
        rt,
        &read,
        res,
        std::slice::from_ref(&row),
        fields.as_deref(),
        crate::link::LinkPlacement::Detail,
    )
    .await;
    // Relation values, after the version and the actions read the state row.
    let state_row = row.clone();
    let mut row = row;
    crate::tenancy::LinkGuard::new(rt, ctx, res)
        .hide(ctx, std::slice::from_mut(&mut row))
        .await?;
    let version = version(res, &ctx.actor, &row);
    let names = crate::relations::fill_names(res, &availability, fields.as_deref(), false);
    let truncated = crate::relations::Filler::new(rt, ctx, res, &names)
        .await?
        .fill_one(&mut row)
        .await?;
    let data = finish_rows(rt, res, ctx, vec![row], fields.as_deref(), TenancyCheck::Done, None)
        .await?
        .pop()
        .unwrap_or(Value::Null);
    let labels = labels(rt, ctx, res, std::slice::from_ref(&data)).await?;
    // The per-viewer relation affordances, from the state row.
    let relations = crate::relations::affordances(rt, ctx, res, &state_row, &availability, fields.as_deref()).await?;
    let can_impersonate = crate::impersonation::can_view_as(rt, ctx, res, id).await;
    let view_as_in = crate::view_as::view_as_in(rt, ctx, res, id).await;
    let inline = super::inline::inline_replies(rt, ctx, res, &state_row, inline_named.as_deref()).await?;
    Ok(RecordResponse {
        data,
        labels,
        version,
        actions,
        trashed,
        links,
        relations,
        truncated,
        can_impersonate,
        view_as_in,
        inline,
    })
}

/// Counts records matching `filter` inside the `Op::List` scope.
///
/// # Errors
///
/// `403` for a filter the actor can't use, or the store's error.
pub async fn count(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    filter: Option<FilterExpr>,
) -> BackroomResult<u64> {
    let res = resource(rt, slug)?.as_ref();
    let scope = authorize(res, ctx, Op::List).await?;
    if let Some(filter) = &filter {
        check_filter(res, &ctx.actor, filter)?;
    }
    res.store().count(ctx, FilterExpr::and_opt(filter, scope)).await
}

/// Fetches one record inside the `Op::Get` scope (out of scope: `404`), projected per actor.
///
/// # Errors
///
/// `404` outside the scope, or the store's error.
pub async fn get(rt: &PanelRuntime, ctx: &AdminContext, slug: &str, id: &str) -> BackroomResult<Value> {
    let res = resource(rt, slug)?.as_ref();
    let row = get_unprojected(res, ctx, id).await?;
    Ok(finish_rows(rt, res, ctx, vec![row], None, TenancyCheck::Run, None)
        .await?
        .pop()
        .unwrap_or(Value::Null))
}

/// Fetches one *unprojected* record inside the `Op::Get` scope. Kernel-internal: callers must
/// project before returning data to an actor.
///
/// # Errors
///
/// `404` outside the scope, or the store's error.
pub async fn get_unprojected(res: &dyn ErasedResource, ctx: &AdminContext, id: &str) -> BackroomResult<Value> {
    get_unprojected_traced(res, ctx, id, &mut crate::explain::NoTrace).await
}

/// [`get_unprojected`], recording the authorization and whether the record is in its scope into
/// `trace`. For a hypothetical actor, a record a rule's placeholder kept out is a conditional
/// check, not a refusal.
pub(crate) async fn get_unprojected_traced<T: crate::explain::Trace>(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    id: &str,
    trace: &mut T,
) -> BackroomResult<Value> {
    let scope = authorize_traced(res, ctx, Op::Get, false, trace).await?;
    let unresolved = match trace.explain() {
        Some(_) => scope.as_ref().map(symbolic_rules_text).unwrap_or_default(),
        None => String::new(),
    };
    let found = res
        .store()
        .get(ctx, id.to_owned(), scope)
        .await
        .map_err(|error| store_failed(trace, id, error))?;
    record_in_scope(trace, id, "Get", found.is_some(), &unresolved);
    found.ok_or(BackroomError::NotFound)
}

/// How an explanation reads record `id` for `get`: live, as [`get_unprojected_traced`] does, or
/// with `trashed` in the trash, under the `Get` scope ∩ the lifecycle scope, as
/// `GET …/{id}?trashed=only` reads it. A live read that finds nothing looks in the trash the same
/// way, and a record found there says so instead of the scope's refusal. Both trash reads stay in
/// the actor's own scopes, so a record they keep out reads as one that doesn't exist.
pub(crate) async fn get_explained_traced<T: crate::explain::Trace>(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    id: &str,
    trashed: bool,
    trace: &mut T,
) -> BackroomResult<Value> {
    use crate::wire::explain::{CheckKind, Verdict};

    let scope = authorize_traced(res, ctx, Op::Get, false, trace).await?;
    if trashed {
        let Ok(Some(lifecycle)) = lifecycle_scope(res, ctx).await else {
            trace.decides(CheckKind::RowScope, Verdict::Denied, || {
                "the actor can't see deleted records".to_owned()
            });
            return Err(BackroomError::Forbidden(msg!("refusal.see_deleted")));
        };
        let scope = FilterExpr::and_opt(scope, lifecycle);
        let unresolved = match trace.explain() {
            Some(_) => scope.as_ref().map(symbolic_rules_text).unwrap_or_default(),
            None => String::new(),
        };
        let found = res
            .store()
            .get(&ctx.with_trashed(crate::context::Trashed::Only), id.to_owned(), scope)
            .await
            .map_err(|error| store_failed(trace, id, error))?;
        match (&found, unresolved.is_empty()) {
            (Some(_), _) => trace.check(CheckKind::RowScope, Verdict::Allowed, || {
                format!("record `{id}` is in the trash, in the `Get` and lifecycle scopes")
            }),
            (None, false) => trace.decides(CheckKind::RowScope, Verdict::Conditional, || {
                format!("record `{id}` depends on {unresolved} (needs a concrete actor)")
            }),
            (None, true) => trace.decides(CheckKind::RowScope, Verdict::Denied, || {
                format!("record `{id}` isn't in the trash in the `Get` and lifecycle scopes (or doesn't exist)")
            }),
        }
        return found.ok_or(BackroomError::NotFound);
    }
    let unresolved = match trace.explain() {
        Some(_) => scope.as_ref().map(symbolic_rules_text).unwrap_or_default(),
        None => String::new(),
    };
    let found = res
        .store()
        .get(ctx, id.to_owned(), scope.clone())
        .await
        .map_err(|error| store_failed(trace, id, error))?;
    if found.is_none() && unresolved.is_empty() && in_trash(res, ctx, id, scope).await {
        trace.decides(CheckKind::RowScope, Verdict::Denied, || {
            format!("record `{id}` is in the trash (`--trashed` checks it there)")
        });
        return Err(BackroomError::NotFound);
    }
    record_in_scope(trace, id, "Get", found.is_some(), &unresolved);
    found.ok_or(BackroomError::NotFound)
}

/// Whether record `id` is in `res`'s trash within `get_scope` ∩ the actor's lifecycle scope (false
/// without trash access, or when the read fails).
async fn in_trash(res: &dyn ErasedResource, ctx: &AdminContext, id: &str, get_scope: Option<FilterExpr>) -> bool {
    if res.store().soft_delete_column().is_none() {
        return false;
    }
    let Ok(Some(lifecycle)) = lifecycle_scope(res, ctx).await else {
        return false;
    };
    let read = ctx.with_trashed(crate::context::Trashed::Only);
    matches!(
        res.store()
            .get(&read, id.to_owned(), FilterExpr::and_opt(get_scope, lifecycle))
            .await,
        Ok(Some(_))
    )
}

/// Records that the store failed to read record `id` as what decided, and hands the error on.
pub(crate) fn store_failed<T: crate::explain::Trace>(trace: &mut T, id: &str, error: BackroomError) -> BackroomError {
    use crate::wire::explain::{CheckKind, Verdict};
    trace.decides(CheckKind::Store, Verdict::Error, || {
        format!("the store failed to read record `{id}`: {error}")
    });
    error
}

/// The placeholders of a hypothetical actor's rules in `scope`, joined for a detail (empty when it
/// has none).
pub(crate) fn symbolic_rules_text(scope: &FilterExpr) -> String {
    let mut rules = scope.symbolic_rules();
    // Two scopes together (a run's and `Get`'s) often name the same rule.
    let mut seen = std::collections::BTreeSet::new();
    rules.retain(|rule| seen.insert(*rule));
    rules.join(", ")
}

/// Records whether record `id` was found in `op`'s scope: allowed, a conditional check when a
/// placeholder (`unresolved`) may have kept it out, else denied.
pub(crate) fn record_in_scope<T: crate::explain::Trace>(
    trace: &mut T,
    id: &str,
    op: &str,
    found: bool,
    unresolved: &str,
) {
    use crate::wire::explain::{CheckKind, Verdict};
    if found {
        trace.check(CheckKind::RowScope, Verdict::Allowed, || {
            format!("record `{id}` is in the `{op}` scope")
        });
    } else if !unresolved.is_empty() {
        trace.decides(CheckKind::RowScope, Verdict::Conditional, || {
            format!("record `{id}` depends on {unresolved} (needs a concrete actor)")
        });
    } else {
        trace.decides(CheckKind::RowScope, Verdict::Denied, || {
            format!("record `{id}` isn't in the `{op}` scope (or doesn't exist)")
        });
    }
}

/// A create form's prefill copied from a record: nothing is written until the create.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(
        description = "`GET /resources/{slug}/records/{id}/duplicate`: a create form's prefill (`backroom::enforce::Draft`)."
    )
)]
#[non_exhaustive]
pub struct Draft {
    /// The values to prefill.
    #[cfg_attr(feature = "wire-contract", schemars(with = "serde_json::Map<String, Value>"))]
    pub data: Value,
    /// Relation labels for the prefilled values.
    pub labels: Labels,
    /// The source record's title, when the actor may read the title field.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The source record's title, or `null` when the actor may not read the title field.")
    )]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Value"))]
    pub title: Option<Value>,
    /// The fields the actor reads that the copy leaves out (unique, generated, file and relation
    /// fields, many fields, fields a create can't write, and the resource's own exceptions): a
    /// create sets those it needs, unique ones with new values, and links many fields afresh.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The readable fields the copy leaves out, which a create sets anew.")
    )]
    pub omitted: Vec<String>,
}

/// The prefill for a copy of record `id`: the fields the actor may write on create, without the
/// key, timestamps, the soft-delete column, write-only and unique fields, generated slugs, the
/// resource's `except` columns, and relation values whose target isn't visible and live.
/// Requires `abilities.create` and `Op::Get` on the source; writes nothing (no audit row).
///
/// # Errors
///
/// `404` when the resource doesn't offer duplicating or the source isn't visible, `403` without
/// the create ability.
pub async fn duplicate(rt: &PanelRuntime, ctx: &AdminContext, slug: &str, id: &str) -> BackroomResult<Draft> {
    use crate::schema::{Rule, ServerValue};

    let res = resource(rt, slug)?.as_ref();
    let except = res.duplicate().ok_or(BackroomError::NotFound)?;
    if !abilities(res, ctx).await.create {
        return Err(BackroomError::Forbidden(ctx.read_only_refusal(msg!("refusal.create"))));
    }
    let live = ctx.with_trashed(crate::context::Trashed::Without);
    let row = get_unprojected(res, &live, id).await?;
    let actor = &ctx.actor;
    let mut data = Map::new();
    for field in res.fields() {
        let name = field.name.as_str();
        let left_out = name == res.id_field()
            || field.stamp
            || matches!(name, "created_at" | "updated_at")
            || res.store().soft_delete_column() == Some(name)
            || except.contains(&name)
            || field.is_write_only()
            || field.computed
            // Relation-derived and many fields aren't copied; a copy starts with no links.
            || field.is_relation_derived()
            || matches!(field.kind, FieldType::Many(_))
            || matches!(field.server, Some(ServerValue::SlugFrom { .. }))
            // Two records sharing one stored object would let one delete the other's file.
            || matches!(field.kind, FieldType::File(_))
            || field
                .rules
                .iter()
                .any(|rule| matches!(rule.rule, Rule::Unique { .. } | Rule::UniqueWithin { .. }))
            || !can_write_field_on(actor, field, WriteOp::Create);
        let Some(value) = row.get(name).filter(|_| !left_out) else {
            continue;
        };
        if let (Some(relation), false) = (field.relation(), value.is_null()) {
            let target = rt.resource(&relation.target_resource);
            let visible = match (target, key_text(value)) {
                (Some(target), Some(key)) => get_unprojected(target.as_ref(), &live, &key).await.is_ok(),
                _ => false,
            };
            if !visible {
                continue;
            }
        }
        data.insert(name.to_owned(), value.clone());
    }
    let omitted: Vec<String> = res
        .fields()
        .iter()
        .filter(|field| {
            let name = field.name.as_str();
            name != res.id_field()
                && !field.stamp
                && !matches!(name, "created_at" | "updated_at")
                && res.store().soft_delete_column() != Some(name)
                && !field.computed
                // A many field is a relation the copy leaves out (it starts with no links); via,
                // count and sum fields are derived, never written.
                && (!field.is_relation_derived() || matches!(field.kind, FieldType::Many(_)))
                && can_read_field(actor, field)
                && !data.contains_key(name)
        })
        .map(|field| field.name.clone())
        .collect();
    let data = Value::Object(data);
    let labels = labels(rt, &live, res, std::slice::from_ref(&data)).await?;
    let title = res
        .title_field()
        .filter(|name| res.field(name).is_some_and(|field| can_read_field(actor, field)))
        .and_then(|name| row.get(name).cloned());
    Ok(Draft {
        data,
        labels,
        title,
        omitted,
    })
}
