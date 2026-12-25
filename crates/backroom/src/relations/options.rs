//! Many-field options: the records a many field can point at, for one `purpose`.
//!
//! | `purpose` | Gate | Set listed |
//! | --- | --- | --- |
//! | `display` | the field's read, `T`'s `List`, `T`'s key readable (the display plan) | the live display set |
//! | `create` / `set` / `attach` | [`eligible`](super::eligible::eligible) | the eligible set |
//!
//! A failed gate is `403 You can't read this relation's options.` Labels never gate: when `T`'s
//! display field is unreadable, the label is the key and a search matches the key only, typed as
//! `ModelStore::search_one` types a term (an exact match for integer and UUID keys, a substring for
//! string keys); the display field is then never read.

use serde_json::Value;

use super::eligible;
use super::plan::{Purpose, plan, target_set};
use crate::PanelRuntime;
use crate::context::{AdminContext, BackroomError, BackroomResult};
use crate::resource::{ErasedResource, ListQuery, Sort};
use crate::schema::{FieldDef, FieldType, ManyDef};
use crate::security::enforce::{self, OptionsPurpose, RelationOption};
use crate::security::{FilterExpr, FilterValue, can_read_field};

/// The most options one many-field request lists (the HTTP route clamps `limit` to 1–200; MCP
/// follows the limit of up to 200).
pub(crate) const MANY_OPTIONS_LIMIT: u64 = 200;

pub(crate) fn denied() -> BackroomError {
    BackroomError::Forbidden("You can't read this relation's options.".into())
}

/// The options of `source`'s many field `field` (its definition `many`) for `purpose`, searched by
/// `q`, at most `limit` (clamped to 1–[`MANY_OPTIONS_LIMIT`]).
///
/// # Errors
///
/// `403` when the purpose's gate fails, or a store's error.
#[allow(
    clippy::too_many_arguments,
    reason = "one request's parts, as `enforce::options` takes them"
)]
pub(crate) async fn many_options(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    source: &dyn ErasedResource,
    field: &FieldDef,
    many: &ManyDef,
    purpose: OptionsPurpose,
    q: Option<&str>,
    limit: u64,
    exact: Option<&Value>,
) -> BackroomResult<Vec<RelationOption>> {
    let decl = eligible::decl(rt, source, &field.name).ok_or_else(denied)?;
    let planned = match purpose.eligible_op() {
        None => match plan(rt, ctx, decl, Purpose::Display).await {
            Ok(found) => found,
            Err(error) if error.is_forbidden() => None,
            Err(error) => return Err(error),
        },
        Some(op) => super::eligible(rt, ctx, source, &field.name, op).await?,
    };
    let planned = planned.ok_or_else(denied)?;
    let target = enforce::resource(rt, decl.target())?.as_ref();
    // The plan's own target set, as `T`'s store lists it (its base clause and trash slot come
    // from the store and the context).
    let (mode, mut scopes) = target_set(target, ctx, planned.purpose).await?.ok_or_else(denied)?;
    // The eligible set's `relatable_scope`, as the plan applied it.
    let mut terms = crate::resource::RelationTerms::default();
    if let Purpose::Eligible(_) = planned.purpose {
        let (clause, planned) = super::writable::scope_terms(rt, ctx, field, target.slug())
            .await?
            .ok_or_else(denied)?;
        scopes.extend(clause);
        terms = planned;
    }
    let scope = match scopes.len() {
        0 => None,
        1 => scopes.into_iter().next(),
        _ => Some(FilterExpr::And(scopes)),
    };
    let actor = &ctx.actor;
    let readable = |name: &str| target.field(name).filter(|field| can_read_field(actor, field));
    // The plan read the key; the display field is read only when the actor may.
    let key = readable(target.id_field()).ok_or_else(denied)?;
    let display = readable(&many.display_field);
    // One exact key (the inline-create probe) instead of a search.
    let filter = match q.map(str::trim).filter(|term| !term.is_empty()) {
        None if exact.is_some() => match exact.and_then(|exact| super::writable::operand(key, exact)) {
            Some(val) => Some(FilterExpr::Eq {
                col: target.id_field().to_owned(),
                val,
            }),
            None => return Ok(Vec::new()),
        },
        None => None,
        Some(term) => match term_filter(display.unwrap_or(key), term) {
            Some(filter) => Some(filter),
            // A term that isn't a value of the searched field's kind matches nothing.
            None => return Ok(Vec::new()),
        },
    };
    // By the label when the actor may sort by it, else the store's order (newest keys first).
    let sort = display
        .filter(|field| enforce::can_sort(target, actor, &field.name) && target.store().capabilities().sortable)
        .map(|field| Sort {
            field: field.name.clone(),
            descending: false,
            by_key: false,
        });
    let query = ListQuery {
        page: 1,
        per_page: limit.clamp(1, MANY_OPTIONS_LIMIT),
        sort,
        filter,
        ..ListQuery::default()
    };
    let rows = super::writable::list_in(&ctx.with_trashed(mode), target, query, scope, &terms).await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            let value = row.get(&key.name).cloned().unwrap_or(Value::Null);
            let label = match display {
                Some(display) => row.get(&display.name).cloned().unwrap_or(Value::Null),
                None => value.clone(),
            };
            RelationOption { value, label }
        })
        .collect())
}

/// The search filter of `term` on `field`, typed by the field's kind as `ModelStore::search_one`
/// types a search: a substring for text, an exact match for an integer or a UUID (`None` when the
/// term isn't one, so it matches nothing). Never a substring match on a non-text field.
pub(crate) fn term_filter(field: &FieldDef, term: &str) -> Option<FilterExpr> {
    let col = field.name.clone();
    match &field.kind {
        FieldType::String | FieldType::Text | FieldType::Enum(_) => Some(FilterExpr::Contains {
            col,
            val: term.to_owned(),
        }),
        FieldType::Integer => term.parse::<i64>().ok().map(|int| FilterExpr::Eq {
            col,
            val: FilterValue::Int(int),
        }),
        FieldType::Uuid => term.parse::<uuid::Uuid>().ok().map(|uuid| FilterExpr::Eq {
            col,
            val: FilterValue::Uuid(uuid),
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_only_search_is_typed_and_never_a_substring_on_a_non_text_key() {
        let int = FieldDef::new("id", FieldType::Integer);
        assert_eq!(
            term_filter(&int, "12"),
            Some(FilterExpr::Eq {
                col: "id".into(),
                val: FilterValue::Int(12)
            })
        );
        assert_eq!(term_filter(&int, "abc"), None);
        assert_eq!(term_filter(&int, "1.5"), None);

        let uuid = FieldDef::new("id", FieldType::Uuid);
        let valid = "0190f0c2-8a4e-7b1a-9c3d-2e4f6a8b0c1d";
        assert_eq!(
            term_filter(&uuid, valid),
            Some(FilterExpr::Eq {
                col: "id".into(),
                val: FilterValue::Uuid(valid.parse().expect("uuid"))
            })
        );
        // A partial or malformed UUID matches nothing (no `ILIKE` on the key).
        assert_eq!(term_filter(&uuid, "0190f0c2"), None);
        assert_eq!(term_filter(&uuid, "%"), None);

        let text = FieldDef::new("code", FieldType::String);
        assert_eq!(
            term_filter(&text, "ab"),
            Some(FilterExpr::Contains {
                col: "code".into(),
                val: "ab".into()
            })
        );
        assert_eq!(term_filter(&FieldDef::new("at", FieldType::Timestamp), "2026"), None);
    }
}
