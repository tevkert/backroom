//! The relation route: `GET /resources/{slug}/records/{id}/relations/{relation}`, any readable many
//! relation of `S`, in field or tab mode, paged as `T` lists it. Agents page past a field's
//! truncation with it; MCP's `{slug}_related` and the CLI's `related` are the same read.
//!
//! 1. The parent loads under `S`'s scoped `Op::Get` (`404` otherwise, as `get`); the field's read gate needs the
//!    relation readable (an absent one is the unknown name's `403`).
//! 2. The kernel builds the **membership** term for the *checked* parent's key. It travels in
//!    [`RelationTerms`](crate::resource::RelationTerms), which no client can fill.
//! 3. `T`'s own list runs under `T`'s own `Op::List`: the `enforce::validate_list_query` (live
//!    rows) with the membership term, then the same page read and projection as `T`'s list.
//! 4. The reply adds `pivot` (the declared join-row columns, typed and read-only, by target key)
//!    and `relations.<rel>` (the parent's affordances, as on its record).

use std::collections::BTreeMap;

use laravel::db::{self, col};
use serde_json::{Map, Value};

use super::eligible::{self, Availability};
use super::paths::{Decl, HopKind};
use super::plan::{Purpose, RelationPlan, plan};
use super::sql;
use crate::PanelRuntime;
use crate::context::{AdminContext, BackroomError, BackroomResult, Trashed};
use crate::schema::{FieldType, PivotDef};
use crate::security::Op;
use crate::security::enforce::{self, Labels, ListPage, ListRequest, authorize, key_text};

/// The relation route's reply: `T`'s page as `T`'s list returns it (its rows projected for the
/// actor, `T`'s labels and truncation), with the pivot columns by target key and the parent's
/// affordances for the relation.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(
        description = "`GET /resources/{slug}/records/{id}/relations/{relation}`: a page of a many relation as its target lists it\n(`backroom::relations::RelatedPage`)."
    )
)]
#[non_exhaustive]
pub struct RelatedPage {
    /// The page of related records.
    #[serde(flatten)]
    #[cfg_attr(feature = "wire-contract", schemars(description = "1-based page."))]
    pub page: ListPage,
    /// `T`'s relation labels for the page's rows.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The target's relation labels for the page's rows.")
    )]
    pub labels: Labels,
    /// By target key (as a string): the relation's declared pivot columns of that link. Empty when
    /// the relation declares none.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "By target key, the relation's pivot columns of that link.")
    )]
    pub pivot: BTreeMap<String, Map<String, Value>>,
    /// The parent's affordances for the relation (`relations.<rel>`, as on its record).
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The parent's affordances for the relation.")
    )]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(with = "BTreeMap<String, crate::wire::records::RelationAffordance>")
    )]
    pub relations: BTreeMap<String, Value>,
}

/// One filtered page within the checked parent's membership.
///
/// # Errors
///
/// `403` for an operation the actor may not perform, a relation it can't read (the unknown name's
/// body), or a pivot sort ("You can't sort by `pivot.<col>`."); `404` for a parent outside `S`'s
/// `Get` scope; as `T`'s list otherwise.
pub(crate) async fn related(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    id: &str,
    rel: &str,
    request: ListRequest,
) -> BackroomResult<RelatedPage> {
    let res = enforce::resource(rt, slug)?.as_ref();
    // 1. The parent, live, under `S`'s scoped `Get`.
    let scope = authorize(res, ctx, Op::Get).await?;
    let live = ctx.with_trashed(Trashed::Without);
    let parent = res
        .store()
        .get(&live, id.to_owned(), scope)
        .await?
        .ok_or(BackroomError::NotFound)?;
    let unknown = || BackroomError::Forbidden(format!("You can't read `{rel}`.").into());
    let field = res
        .field(rel)
        .filter(|field| matches!(field.kind, FieldType::Many(_)))
        .ok_or_else(unknown)?;
    let decl = eligible::decl(rt, res, rel).ok_or_else(unknown)?;
    // The field's read, every target column's read and `T`'s `List`: the display plan (the same
    // one `get`'s value reads).
    let planned = match plan(rt, &live, decl, Purpose::Display).await {
        Ok(Some(planned)) => planned,
        Ok(None) => return Err(unknown()),
        Err(error) if error.is_forbidden() => return Err(unknown()),
        Err(error) => return Err(error),
    };
    // Pivot columns aren't sortable: the unknown sort's body.
    if let Some(name) = request
        .sort
        .as_deref()
        .map(|sort| sort.trim_start_matches('-'))
        .filter(|name| name.starts_with("pivot."))
    {
        return Err(BackroomError::Forbidden(format!("You can't sort by `{name}`.").into()));
    }
    // 2. The membership of the checked parent's key.
    let parent_key = parent.get(res.id_field()).cloned().unwrap_or(Value::Null);
    let membership = sql::membership(&planned, &parent_key)?.ok_or(BackroomError::NotFound)?;
    // 3. `T`'s own list, under `T`'s own `List`.
    let target = enforce::resource(rt, decl.target())?.as_ref();
    let request = ListRequest {
        trashed: None,
        ..request
    };
    let mut listed = enforce::validate_list_query(rt, target, ctx, request).await?;
    listed.relations.terms.membership = Some(membership);
    let target_ctx = listed.ctx.clone();
    let mut page = enforce::read_page(rt, target, listed).await?;
    let labels = enforce::labels(rt, &target_ctx, target, &page.page.data).await?;
    // 4. The pivot sidecar and the parent's affordances.
    let pivot = match &field.kind {
        FieldType::Many(many) if !many.pivot.is_empty() => {
            pivot_columns(
                &planned,
                decl,
                &many.pivot,
                &parent_key,
                &page.page.data,
                target.id_field(),
            )
            .await?
        }
        _ => BTreeMap::new(),
    };
    let relations = eligible::affordances(rt, &live, res, &parent, &Availability::planned(rel), None).await?;
    // `@detach.<rel>` per row, from one eligible-set query over the page's keys.
    page.row_actions = Some(
        Box::pin(super::builtin::row_actions(
            rt,
            &live,
            res,
            rel,
            &relations,
            target,
            &page.page.data,
        ))
        .await?,
    );
    Ok(RelatedPage {
        page,
        labels,
        pivot,
        relations,
    })
}

/// The declared pivot columns of the links from `parent` to the page's rows (`rows`, projected:
/// their keys are readable, since the plan read the key), by target key text:
/// `SELECT related_col, c1, .. FROM P WHERE parent_col = :parent AND related_col IN (:keys)`.
async fn pivot_columns(
    planned: &RelationPlan,
    decl: &Decl,
    columns: &[PivotDef],
    parent: &Value,
    rows: &[Value],
    key: &str,
) -> BackroomResult<BTreeMap<String, Map<String, Value>>> {
    let mut found = BTreeMap::new();
    let Some(HopKind::Many(pivot)) = decl.hops.first().map(|hop| &hop.kind) else {
        return Ok(found);
    };
    let target_kind = planned.last().target.key_kind;
    let keys: Vec<_> = rows
        .iter()
        .filter_map(|row| row.get(key))
        .filter_map(|key| target_kind.bind(key))
        .collect();
    let Some(parent) = planned.source.key_kind.bind(parent) else {
        return Ok(found);
    };
    if keys.is_empty() {
        return Ok(found);
    }
    let mut selected = vec![col(pivot.related_column)];
    selected.extend(columns.iter().map(|column| col(column.name.as_str())));
    let mut query = db::table(pivot.table)
        .select(selected)
        .filter(col(pivot.parent_column).eq(parent))
        .filter(col(pivot.related_column).is_in(keys));
    if let Some(connection) = planned.connection {
        query = query.connection(connection);
    }
    for row in query.into_query().select().await? {
        let Some(id) = target_kind.decode(&row, 0)?.as_ref().and_then(key_text) else {
            continue;
        };
        let mut values = Map::new();
        for (index, column) in columns.iter().enumerate() {
            values.insert(column.name.clone(), sql::decode_value(&row, index + 1, &column.kind)?);
        }
        found.insert(id, values);
    }
    Ok(found)
}
