//! `options_from::<M>(clause)`: an action input's choices from another resource's records, read as
//! the caller lists them.

use futures::future::BoxFuture;
use serde_json::Value;

use crate::action::{Choice, MAX_CHOICES};
use crate::context::{AdminContext, BackroomError, BackroomResult};
use crate::policy::Clause;
use crate::resource::{ListQuery, Sort};
use crate::security::FilterExpr;
use crate::security::enforce::{authorize, can_sort};
use crate::security::{Op, can_read_field};

/// From this many records on, a provider logs that it nears the cap.
const WARN_AT: usize = 180;

/// An option provider listing the records of `M`'s resource in the caller's panel that `clause`
/// matches (every record for `None`), as the caller may list them: inside its `List` scope and the
/// resource's base query, live rows only. Each choice sends the record's key (typed: an integer
/// for an integer key) and shows its title (the key when the title is empty), ordered by the
/// title when the caller may sort by it, else by key.
///
/// ```ignore
/// #[backroom::action(mutating, roles("admin"),
///     options(supplier = options_from::<Supplier>(field(Supplier::active).eq(true))))]
/// pub async fn reassign(order: One<Order>, #[input] supplier: i64) -> backroom::Result<ActionResponse> { .. }
/// ```
///
/// A caller who can't list `M`, or read its key or title, gets `403` from the options route and
/// can't submit the input. Deferred work (an approval, a queued start) lists again as the
/// requester, so a record that left their scope refuses the request.
///
/// More than 200 matching records is an error (`500`) naming the model, as for any provider: it
/// starts when the 201st record appears, so narrow the clause to a set that stays small (a
/// warning is logged from 180 on). The clause can't hold a relation predicate.
pub fn options_from<M: 'static>(
    clause: impl Into<Option<Clause<M>>>,
) -> impl for<'a> Fn(&'a AdminContext) -> BoxFuture<'a, BackroomResult<Vec<Choice>>> + Clone + Send + Sync {
    let filter: Result<Option<FilterExpr>, String> = clause
        .into()
        .map_or(Ok(None), Clause::into_optional_expr)
        .and_then(|expr| match expr {
            Some(expr) if expr.has_related() => Err("a relation predicate can't pick options".to_owned()),
            other => Ok(other),
        });
    move |ctx: &AdminContext| -> BoxFuture<'_, BackroomResult<Vec<Choice>>> {
        let filter = filter.clone();
        Box::pin(async move { list::<M>(ctx, filter).await })
    }
}

async fn list<M: 'static>(
    ctx: &AdminContext,
    filter: Result<Option<FilterExpr>, String>,
) -> BackroomResult<Vec<Choice>> {
    let model = std::any::type_name::<M>().rsplit("::").next().unwrap_or("?");
    let filter = filter.map_err(|why| BackroomError::Internal(format!("`options_from::<{model}>`: {why}")))?;
    let rt = ctx.runtime().await?;
    let slug = crate::link::resource_of(&rt, std::any::TypeId::of::<M>(), model)?;
    let res = rt
        .resource(&slug)
        .ok_or_else(|| BackroomError::Internal(format!("no resource is registered for `{model}`")))?
        .as_ref();
    let denied = || BackroomError::Forbidden(crate::i18n::msg!("refusal.options_unreadable"));
    let readable = |name: &str| res.field(name).is_some_and(|field| can_read_field(&ctx.actor, field));
    let title = res.title_field().map(str::to_owned);
    if !readable(res.id_field()) || title.as_deref().is_some_and(|title| !readable(title)) {
        return Err(denied());
    }
    let scope = match authorize(res, ctx, Op::List).await {
        Err(error) if error.is_forbidden() => return Err(denied()),
        other => other?,
    };
    let sortable = res.store().capabilities().sortable;
    let sort = match &title {
        Some(title) if sortable && can_sort(res, &ctx.actor, title) => Some(Sort::asc(title.clone())),
        _ if sortable => Some(Sort::asc(res.id_field().to_owned())),
        _ => None,
    };
    // A day relative to today resolves each time the options are listed.
    let filter =
        crate::security::relative::resolve_opt(res, filter, crate::metric::today_in(ctx.timezone()), ctx.timezone());
    if filter.as_ref().is_some_and(FilterExpr::has_columns) && !res.store().supports_column_compare() {
        return Err(BackroomError::Internal(format!(
            "`options_from::<{model}>`: its store can't compare two columns"
        )));
    }
    crate::security::relative::refuse_unresolved(filter.as_ref())?;
    let query = ListQuery {
        page: 1,
        per_page: MAX_CHOICES as u64 + 1,
        sort,
        filter,
        ..ListQuery::default()
    };
    let ctx = ctx.with_trashed(crate::context::Trashed::Without);
    let rows = res.store().list(&ctx, query, scope).await?.data;
    if rows.len() > MAX_CHOICES {
        tracing::error!(model, "backroom: `options_from` matched more than 200 records");
        return Err(BackroomError::Internal(format!(
            "`options_from::<{model}>` matched more than {MAX_CHOICES} records; narrow its clause"
        )));
    }
    if rows.len() >= WARN_AT {
        tracing::warn!(
            model,
            count = rows.len(),
            "backroom: `options_from` nears its 200-record cap; narrow its clause"
        );
    }
    Ok(rows
        .into_iter()
        .map(|row| {
            let key = row.get(res.id_field()).cloned().unwrap_or(Value::Null);
            let label = match title.as_deref().and_then(|title| row.get(title)) {
                Some(Value::String(text)) => text.clone(),
                Some(Value::Null) | None => text(&key),
                Some(other) => other.to_string(),
            };
            Choice { value: key, label }
        })
        .collect())
}

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}
