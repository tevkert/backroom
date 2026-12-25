//! The tab route, `GET /resources/{slug}/records/{id}/tabs/{tab}`: one page of a declared
//! related tab (has-many, filtered or polymorphic) of one record. MCP's `{slug}_tab` and the CLI's
//! `tab` are the same read.
//!
//! 1. The parent loads under its `Get` scope (`404` otherwise).
//! 2. The tab must be published for the viewer, by the manifest's own test
//!    ([`published_list`](crate::security::enforce::published_list)); otherwise `403` "You can't
//!    read `{tab}`.", as an unknown tab.
//! 3. The child's own list runs under its `List` scope, ANDed with the fixed predicate the kernel
//!    builds (the foreign key, or the morph pair, bound to the checked parent's key, then the
//!    static clause); no client can send it.
//! 4. Paging and totals are the child list's; a latest panel's tab defaults to its newest row.

use serde_json::Value;

use crate::PanelRuntime;
use crate::context::{AdminContext, BackroomError, BackroomResult, Trashed};
use crate::i18n::msg;
use crate::resource::{ErasedResource, RelatedList, Through};
use crate::schema::FieldType;
use crate::security::enforce::{self, ListRequest, ListResponse, authorize};
use crate::security::{FilterExpr, FilterValue, Op};

/// One page of the tab under the parent's fixed predicate.
///
/// # Errors
///
/// `404` for a parent outside the `Get` scope; `403` for a tab the actor can't read (or none by
/// that id); as the child's list otherwise.
pub(crate) async fn tab(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    id: &str,
    tab: &str,
    request: ListRequest,
) -> BackroomResult<ListResponse> {
    let res = enforce::resource(rt, slug)?.as_ref();
    // 1. The parent, live, under its scoped `Get`.
    let scope = authorize(res, ctx, Op::Get).await?;
    let live = ctx.with_trashed(Trashed::Without);
    let parent = res
        .store()
        .get(&live, id.to_owned(), scope)
        .await?
        .ok_or(BackroomError::NotFound)?;
    // 2. Published for this viewer.
    let refused = || BackroomError::Forbidden(msg!("refusal.read_tab", tab = tab));
    let list = res.related().iter().find(|list| list.tab == tab).ok_or_else(refused)?;
    let (child, _) = enforce::published_list(rt, ctx, res, list).await?.ok_or_else(refused)?;
    let child = child.as_ref();
    // 3. The child's list under its `List` scope, with the kernel's fixed predicate.
    let key = parent.get(res.id_field()).cloned().unwrap_or(Value::Null);
    let pin = list
        .through
        .as_ref()
        .and_then(|through| tenant_pin(rt, res, child, through, Some(&parent)));
    let fixed = fixed_predicate(child, list, &key, pin.as_ref()).ok_or(BackroomError::NotFound)?;
    // A latest panel's tab is its newest row, as the panel and its `query_template` show it:
    // newest first by its column and one row, unless the caller pages or sorts it otherwise.
    let sort = request.sort.filter(|sort| !sort.is_empty());
    let (sort, per_page) = match &list.latest {
        Some(column) => (
            sort.or_else(|| Some(format!("-{column}"))),
            request.per_page.or(Some(1)),
        ),
        None => (sort, request.per_page),
    };
    let request = ListRequest {
        trashed: None,
        filter: None,
        view: None,
        sort,
        per_page,
        ..request
    };
    let (mode, scope) = enforce::trash_scope(child, ctx, Op::List, Trashed::Without).await?;
    let listed = enforce::checked_list_query_fixed(rt, child, ctx.with_trashed(mode), scope, request, fixed).await?;
    let child_ctx = listed.ctx.clone();
    let page = enforce::read_page(rt, child, listed).await?;
    let labels = enforce::labels(rt, &child_ctx, child, &page.page.data).await?;
    // A tab's rows carry no versions: actions read them from the resource's own list.
    Ok(ListResponse {
        page,
        labels,
        versions: None,
        summaries: None,
        next_cursor: None,
    })
}

/// A through tab's parent tenant, bound on the intermediate and the child where each is
/// tenant-bound: an exempt actor's scopes name no tenant, and only rows linked across tenants
/// outside the kernel could otherwise reach the record.
#[derive(Clone, Debug)]
pub(crate) struct TenantPin {
    middle: Option<String>,
    child: Option<String>,
    value: FilterValue,
}

/// The [`TenantPin`] of the through tab `through` of `res` for the parent row `parent` (`None`
/// for a placeholder value, when publishing): none on a parent that isn't tenant-bound, or whose
/// tenant is neither a number nor a string.
pub(crate) fn tenant_pin(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    child: &dyn ErasedResource,
    through: &Through,
    parent: Option<&Value>,
) -> Option<TenantPin> {
    let column = res.declared_tenancy().column()?.to_owned();
    let value = match parent.map(|row| row.get(&column)) {
        None => placeholder(res.field(&column).map(|field| &field.kind)),
        Some(Some(Value::Number(number))) => FilterValue::Int(number.as_i64()?),
        Some(Some(Value::String(text))) => FilterValue::Str(text.clone()),
        Some(_) => return None,
    };
    let middle = rt
        .resource(&through.resource)
        .and_then(|middle| middle.declared_tenancy().column().map(str::to_owned));
    let child = child.declared_tenancy().column().map(str::to_owned);
    Some(TenantPin { middle, child, value })
}

/// A value a column of `kind` takes, for planning a predicate before its parent row is known: the
/// nil UUID for a UUID column, else zero (which a text column takes as `"0"`).
pub(crate) fn placeholder(kind: Option<&FieldType>) -> FilterValue {
    match kind {
        Some(FieldType::Uuid) => FilterValue::Uuid(uuid::Uuid::nil()),
        _ => FilterValue::Int(0),
    }
}

/// A through tab's relation predicate: the child's column points at an intermediate row whose own
/// column holds `bound`, under the intermediate's `List` scope and, pinned, the kernel's scope to
/// the parent's tenant (which the reader needn't be able to read).
pub(crate) fn through_node(through: &Through, bound: FilterValue, pin: Option<&TenantPin>) -> FilterExpr {
    let decl = match pin {
        Some(TenantPin {
            middle: Some(column),
            value,
            ..
        }) => through.decl.pinned(FilterExpr::Eq {
            col: column.clone(),
            val: value.clone(),
        }),
        _ => through.decl.clone(),
    };
    FilterExpr::Related {
        decl,
        negate: false,
        inner: Some(Box::new(FilterExpr::Eq {
            col: through.field.clone(),
            val: bound,
        })),
    }
}

/// The rows of `child` the tab `list` holds for the parent key `key`: the foreign key (or the
/// morph discriminator and id column, or a through tab's predicate on its intermediate) bound to
/// it, then the static clause. `None` for a key no column can hold (no row matches).
pub(crate) fn fixed_predicate(
    child: &dyn ErasedResource,
    list: &RelatedList,
    key: &Value,
    pin: Option<&TenantPin>,
) -> Option<FilterExpr> {
    let column = child.field(&list.field)?;
    let bound = match (key, &list.morph, &column.kind) {
        // An integer key against a text id column binds its decimal text, so PostgreSQL
        // never compares `varchar = bigint`.
        (Value::Number(number), Some(_), FieldType::String | FieldType::Text) => FilterValue::Str(number.to_string()),
        (Value::Number(number), _, _) => FilterValue::Int(number.as_i64()?),
        (Value::String(text), _, _) => FilterValue::Str(text.clone()),
        _ => return None,
    };
    let mut items = Vec::new();
    if let Some(morph) = &list.morph {
        items.push(FilterExpr::Eq {
            col: morph.discriminator.clone(),
            val: FilterValue::Str(morph.value.clone()),
        });
    }
    match &list.through {
        Some(through) => {
            if let Some(TenantPin {
                child: Some(column),
                value,
                ..
            }) = pin
            {
                items.push(FilterExpr::Eq {
                    col: column.clone(),
                    val: value.clone(),
                });
            }
            items.push(through_node(through, bound, pin));
        }
        None => items.push(FilterExpr::Eq {
            col: list.field.clone(),
            val: bound,
        }),
    }
    items.extend(list.filter.clone());
    Some(FilterExpr::And(items))
}
