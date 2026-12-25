//! What the actor sees and may do on a resource: visible fields, related lists and tabs, and
//! abilities.

use super::*;
use crate::explain::{NoTrace, Trace};
use crate::wire::explain::{CheckKind, Verdict};

/// The fields `ctx`'s actor sees in the manifest and `inspect`: the readable ones, and write-only
/// ones it may write through an operation it may perform.
pub async fn visible_fields<'a>(res: &'a dyn ErasedResource, ctx: &AdminContext) -> Vec<&'a FieldDef> {
    visible_fields_with(res, ctx, &crate::relations::Availability::none()).await
}

/// [`visible_fields`] plus the relation-derived fields `availability` lets the actor use,
/// in field order.
pub(crate) async fn visible_fields_with<'a>(
    res: &'a dyn ErasedResource,
    ctx: &AdminContext,
    availability: &crate::relations::Availability,
) -> Vec<&'a FieldDef> {
    let actor = &ctx.actor;
    let derived = |field: &FieldDef| {
        field.is_relation_derived() && (availability.has(&field.name) || availability.inline(&field.name))
    };
    if !res.fields().iter().any(FieldDef::is_write_only) {
        return res
            .fields()
            .iter()
            .filter(|field| derived(field) || (!field.is_relation_derived() && can_read_field(actor, field)))
            .collect();
    }
    let gates = WriteGates::of(res, ctx).await;
    res.fields()
        .iter()
        .filter(|field| derived(field) || (!field.is_relation_derived() && gates.knows(actor, field)))
        .collect()
}

/// A related list as an actor sees it in the manifest.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "A related list as an actor sees it (`backroom::security::enforce::RelatedView`).")
)]
#[non_exhaustive]
pub struct RelatedView {
    /// The tab key: `related.<resource>.<field>` for a has-many list, `many.<rel>` for a many tab.
    #[cfg_attr(feature = "wire-contract", schemars(description = "The tab key."))]
    pub key: String,
    /// `has_many`, or `many` for a tab-mode many relation.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(
            with = "crate::wire::manifest::RelatedKind",
            description = "What kind of list it is."
        )
    )]
    pub kind: &'static str,
    /// For `many`, the relation's field name (the tab reads the relation route).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(with = "String", description = "For `many`, the relation's field name.")
    )]
    pub relation: Option<String>,
    /// The child resource's slug (a many tab's target).
    #[cfg_attr(feature = "wire-contract", schemars(description = "The child resource's slug."))]
    pub resource: String,
    /// The child's relation field that points at the parent (a many tab's own field).
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The child's field that points at the parent.")
    )]
    pub field: String,
    /// The tab's label: the child's plural label, plus the field's label when two visible lists
    /// share a child.
    #[cfg_attr(feature = "wire-contract", schemars(description = "The tab's label."))]
    pub label: String,
    /// The declared columns the viewer reads, or `null`.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The declared columns the viewer reads, or `null`.")
    )]
    pub columns: Option<Vec<String>>,
    /// For `latest`, the child-list query with `{key}` for the parent's key; it's
    /// absent on a morph or filtered list, which reads through the tab route.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(
            with = "String",
            description = "For a latest panel, the child-list query with `{key}` for the parent's key."
        )
    )]
    pub query_template: Option<String>,
    /// The child list's query for this tab, with `{key}` for the parent's key.
    /// Omitted when the child list can't express the tab's rows for this actor.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view_all: Option<String>,
    /// The tab's id on `GET /resources/{slug}/records/{id}/tabs/{tab}` (absent on a many tab).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(with = "String", description = "The tab's id on the tab route.")
    )]
    pub tab: Option<String>,
    /// Whether the SPA reads it through the tab route (a morph or filtered list).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "Whether the SPA reads it through the tab route (present only when it does).")
    )]
    pub via_tab: bool,
    /// A latest panel read through the tab route: its sort (`-column`).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(with = "String", description = "A latest panel's sort (`-column`).")
    )]
    pub sort: Option<String>,
    /// A through tab's intermediate resource's slug (the tab's "via" subtitle).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(with = "String", description = "A through tab's intermediate resource's slug.")
    )]
    pub through: Option<String>,
}

/// Whether the related list `list` of `res` is published to `ctx`'s actor (the manifest,
/// the tab route and MCP alike): its child exists and allows `List`; a has-many list's field is
/// filterable and readable, a morph tab's discriminator and id column are readable; every column
/// of its static clause is readable and each relation predicate in it has the viewer's plan; a
/// latest panel's sort is allowed. Returns the child and the list's field on the child.
///
/// # Errors
///
/// A relation plan's error (a refusal is `None`).
pub(crate) async fn published_list<'a>(
    rt: &'a PanelRuntime,
    ctx: &AdminContext,
    parent: &dyn ErasedResource,
    list: &crate::resource::RelatedList,
) -> BackroomResult<Option<(&'a Arc<dyn ErasedResource>, &'a FieldDef)>> {
    published_list_traced(rt, ctx, parent, list, &mut NoTrace).await
}

/// [`published_list`], recording each requirement into `trace`.
pub(crate) async fn published_list_traced<'a, T: Trace>(
    rt: &'a PanelRuntime,
    ctx: &AdminContext,
    parent: &dyn ErasedResource,
    list: &crate::resource::RelatedList,
    trace: &mut T,
) -> BackroomResult<Option<(&'a Arc<dyn ErasedResource>, &'a FieldDef)>> {
    let refused = |trace: &mut T, why: &dyn Fn() -> String| {
        trace.decides(CheckKind::Relation, Verdict::Denied, why);
        Ok(None)
    };
    let Some(child) = rt.resource(&list.resource) else {
        return refused(trace, &|| format!("the panel has no resource `{}`", list.resource));
    };
    let field = match &list.morph {
        Some(morph) => {
            let readable = |name: &str| child.field(name).filter(|field| can_read_field(&ctx.actor, field));
            match (readable(&morph.discriminator), readable(&list.field)) {
                (Some(_), Some(field)) => field,
                _ => {
                    return refused(trace, &|| {
                        format!(
                            "the actor can't read `{}` and `{}` on `{}`",
                            morph.discriminator, list.field, list.resource
                        )
                    });
                }
            }
        }
        // A through tab's column to its intermediate is the kernel's own predicate, like a policy
        // scope: it needn't be filterable, and the predicate's plan below checks it's readable.
        None if list.through.is_some() => match child.field(&list.field) {
            Some(field) => field,
            None => return refused(trace, &|| format!("`{}` has no field `{}`", list.resource, list.field)),
        },
        None => match usable_field(
            child.as_ref(),
            &ctx.actor,
            &list.field,
            |field| field.filterable,
            "filter",
        ) {
            Ok(field) => field,
            Err(_) => {
                return refused(trace, &|| {
                    format!("the actor can't filter `{}` by `{}`", list.resource, list.field)
                });
            }
        },
    };
    if let Some(through) = &list.through {
        // The whole path must be readable: the child's column, the intermediate's key and its
        // column to the parent, planned with placeholders of the parent's key and tenant kinds
        // under the intermediate's `List` scope (and the kernel's tenant pin, which needn't be).
        let pin = crate::tabs::tenant_pin(rt, parent, child.as_ref(), through, None);
        let key = crate::relations::sql::KeyKind::of(parent).field_type();
        let probe = crate::tabs::through_node(through, crate::tabs::placeholder(Some(&key)), pin.as_ref());
        if !crate::relations::plans_clause(rt, ctx, child.as_ref(), &probe).await? {
            return refused(trace, &|| "the through path isn't readable".to_owned());
        }
        trace.check(CheckKind::Relation, Verdict::Allowed, || {
            "the through path is readable".to_owned()
        });
    }
    if let Some(filter) = &list.filter {
        let readable = filter.columns().into_iter().all(|column| {
            child
                .field(column)
                .is_some_and(|field| can_read_field(&ctx.actor, field))
        });
        if !readable || !crate::relations::plans_clause(rt, ctx, child.as_ref(), filter).await? {
            return refused(trace, &|| "the tab's filter isn't readable".to_owned());
        }
    }
    let mut listed = T::default();
    let lists = authorize_traced(child.as_ref(), ctx, Op::List, false, &mut listed).await;
    trace.absorb(&listed, lists.is_err());
    if lists.is_err() {
        return Ok(None);
    }
    if let Some(column) = &list.latest
        && !latest_sorts(rt, ctx, child.as_ref(), column).await
    {
        return refused(trace, &|| {
            format!("the actor can't sort `{}` by `{column}`", list.resource)
        });
    }
    Ok(Some((child, field)))
}

/// The related lists of `res` that `ctx`'s actor may open: the child resource is listable and its
/// field filterable and readable (the same checks a list with that filter passes). Labels are
/// told apart over these lists only, so a hidden list leaves no trace.
///
/// A latest panel also needs the actor's sort by its column on the child, and is published
/// with its child-list query as a parent-key template. Declared columns are published as far as
/// the actor reads them.
pub async fn related_lists(rt: &PanelRuntime, ctx: &AdminContext, res: &dyn ErasedResource) -> Vec<RelatedView> {
    let mut visible = Vec::new();
    for list in res.related() {
        let (child, field) = match published_list(rt, ctx, res, list).await {
            Ok(Some(found)) => found,
            Ok(None) => continue,
            Err(error) => {
                tracing::warn!(resource = res.slug(), tab = %list.tab, %error, "backroom: a related tab couldn't be planned; it's hidden");
                continue;
            }
        };
        let columns = match &list.columns {
            Some(declared) => Some(readable_columns(rt, ctx, child.as_ref(), declared).await),
            None => None,
        };
        visible.push((list, child, field, columns));
    }
    visible
        .iter()
        .map(|(list, child, field, columns)| {
            let latest = list.latest.is_some();
            let shared = visible
                .iter()
                .filter(|(other, ..)| other.resource == list.resource && other.latest.is_some() == latest)
                .count()
                > 1;
            let base = if latest {
                format!("Latest {}", child.label().to_lowercase())
            } else {
                child.plural_label().to_owned()
            };
            let label = match &list.label {
                Some(label) => label.clone(),
                None if shared => format!("{base} ({})", field.label),
                None => base,
            };
            RelatedView {
                key: list.key(),
                kind: match (latest, list.morph.is_some(), list.through.is_some()) {
                    (true, ..) => crate::wire::manifest::RelatedKind::Latest.name(),
                    (false, true, _) => crate::wire::manifest::RelatedKind::Morph.name(),
                    (false, false, true) => crate::wire::manifest::RelatedKind::Through.name(),
                    (false, false, false) => crate::wire::manifest::RelatedKind::HasMany.name(),
                },
                relation: None,
                resource: list.resource.clone(),
                field: list.field.clone(),
                label,
                columns: columns.clone(),
                query_template: list.query_template(),
                view_all: view_all(list, child.as_ref(), ctx),
                tab: Some(list.tab.clone()),
                via_tab: list.uses_tab_route(),
                sort: list
                    .latest
                    .as_ref()
                    .filter(|_| list.uses_tab_route())
                    .map(|column| format!("-{column}")),
                through: list.through.as_ref().map(|through| through.resource.clone()),
            }
        })
        .chain(many_tabs(rt, ctx, res).await)
        .collect()
}

// A tab can impose a predicate that a caller of the child list cannot.
fn view_all(list: &crate::resource::RelatedList, child: &dyn ErasedResource, ctx: &AdminContext) -> Option<String> {
    let usable = |name| usable_field(child, &ctx.actor, name, |field| field.filterable, "filter").is_ok();
    if list.filter.is_some() || list.through.is_some() || !usable(&list.field) {
        return None;
    }
    let mut query = String::new();
    if let Some(morph) = &list.morph {
        if !usable(&morph.discriminator) {
            return None;
        }
        let value: String = form_urlencoded::byte_serialize(morph.value.as_bytes()).collect();
        query = format!("filter[{}][eq]={value}&", morph.discriminator);
    }
    query.push_str(&format!("filter[{}][eq]={{key}}", list.field));
    if let Some(sort) = &list.latest {
        query.push_str(&format!("&sort=-{sort}"));
    }
    Some(query)
}

/// Whether `ctx`'s actor may sort `child` by a latest panel's `column` (a
/// relation-derived column through its plan), on a store that sorts. A plan's error hides the
/// panel (logged).
async fn latest_sorts(rt: &PanelRuntime, ctx: &AdminContext, child: &dyn ErasedResource, column: &str) -> bool {
    if !child.store().capabilities().sortable {
        return false;
    }
    match crate::relations::eligible::can_sort(rt, ctx, child, column).await {
        Ok(sorts) => sorts,
        Err(error) => {
            tracing::warn!(resource = child.slug(), column, %error, "backroom: a latest panel's sort couldn't be planned; it's hidden");
            false
        }
    }
}

/// The declared `columns` of `child` that `ctx`'s actor reads (a relation-derived one
/// through its plan), in declared order.
async fn readable_columns(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    child: &dyn ErasedResource,
    declared: &[String],
) -> Vec<String> {
    let derived = declared
        .iter()
        .any(|name| child.field(name).is_some_and(FieldDef::is_relation_derived));
    let availability = if derived {
        crate::relations::availability_or_none(rt, ctx, child).await
    } else {
        crate::relations::Availability::none()
    };
    declared
        .iter()
        .filter(|name| {
            child
                .field(name)
                .is_some_and(|field| availability.reads(&ctx.actor, field))
        })
        .cloned()
        .collect()
}

/// `res`'s tab-mode many relations the actor reads (a display plan needs field and column reads and
/// the target's `List`), as `kind: "many"` related lists. Per-parent affordances are never here.
async fn many_tabs(rt: &PanelRuntime, ctx: &AdminContext, res: &dyn ErasedResource) -> Vec<RelatedView> {
    let tabs: Vec<&FieldDef> = res
        .fields()
        .iter()
        .filter(|field| matches!(&field.kind, FieldType::Many(many) if many.mode == crate::schema::ManyMode::Tab))
        .collect();
    if tabs.is_empty() {
        return Vec::new();
    }
    let availability = crate::relations::availability_or_none(rt, ctx, res).await;
    let mut views = Vec::new();
    for field in tabs.into_iter().filter(|field| availability.has(&field.name)) {
        let FieldType::Many(many) = &field.kind else {
            continue;
        };
        // `.columns(..)`, the ones this actor reads on the target.
        let columns = match resource(rt, &many.target_resource) {
            Ok(target) if !many.columns.is_empty() => {
                Some(readable_columns(rt, ctx, target.as_ref(), &many.columns).await)
            }
            _ => None,
        };
        views.push(RelatedView {
            key: format!("many.{}", field.name),
            kind: crate::wire::manifest::RelatedKind::Many.name(),
            relation: Some(field.name.clone()),
            resource: many.target_resource.clone(),
            field: field.name.clone(),
            label: field.label.clone(),
            columns,
            query_template: None,
            view_all: None,
            tab: None,
            via_tab: false,
            sort: None,
            through: None,
        });
    }
    views
}

/// Whether `actor` can set every field a create requires (and at least one field at all).
pub(crate) fn can_create_with_fields(
    res: &dyn ErasedResource,
    actor: &Actor,
    inline: &std::collections::BTreeSet<String>,
) -> bool {
    can_create_with_fields_traced(res, actor, inline, &mut NoTrace)
}

/// [`can_create_with_fields`], recording the field that left a create uncovered into `trace`.
pub(crate) fn can_create_with_fields_traced<T: Trace>(
    res: &dyn ErasedResource,
    actor: &Actor,
    inline: &std::collections::BTreeSet<String>,
    trace: &mut T,
) -> bool {
    let writable = |field: &FieldDef| writes_on(actor, field, WriteOp::Create, inline);
    let filled = |field: &FieldDef| field.filled_by_server(WriteOp::Create);
    if !(res.fields().iter().any(writable) || res.fields().iter().any(filled)) {
        trace.decides(CheckKind::RequiredFields, Verdict::Denied, || {
            "no field is writable on create and none is filled by the server".to_owned()
        });
        return false;
    }
    // A field shown on a condition doesn't count as required.
    let uncovered = res
        .fields()
        .iter()
        .filter(|field| field.required && field.visible_when.is_none())
        .find(|field| !(writable(field) || filled(field)));
    if let Some(field) = uncovered {
        // The field's own gate, as evidence (only when explaining), then the coverage that decided.
        if trace.explain().is_some() {
            writes_on_traced(actor, field, WriteOp::Create, inline, trace);
        }
        trace.decides(CheckKind::RequiredFields, Verdict::Denied, || {
            format!(
                "required field `{}` isn't writable on create and the server doesn't fill it",
                field.name
            )
        });
        return false;
    }
    trace.check(CheckKind::RequiredFields, Verdict::Allowed, || {
        "every required field is writable or filled by the server".to_owned()
    });
    true
}

/// Whether `actor` writes `field` through `op`; an inline field counts only when its rows are
/// within reach (`inline`, from [`readable_inline`](super::readable_inline)).
pub(crate) fn writes_on(
    actor: &Actor,
    field: &FieldDef,
    op: WriteOp,
    inline: &std::collections::BTreeSet<String>,
) -> bool {
    writes_on_traced(actor, field, op, inline, &mut NoTrace)
}

/// [`writes_on`], recording the field's gates and its inline reach into `trace`.
pub(crate) fn writes_on_traced<T: Trace>(
    actor: &Actor,
    field: &FieldDef,
    op: WriteOp,
    inline: &std::collections::BTreeSet<String>,
    trace: &mut T,
) -> bool {
    if !crate::security::can_write_field_on_traced(actor, field, op, trace) {
        return false;
    }
    let FieldType::Inline(def) = &field.kind else {
        return true;
    };
    if inline.contains(&field.name) {
        trace.check(CheckKind::Inline, Verdict::Allowed, || {
            format!("its rows (`{}`) are within reach", def.child)
        });
        true
    } else {
        trace.decides(CheckKind::Inline, Verdict::Denied, || {
            format!(
                "its rows (`{}`) aren't within reach: the actor can't list them",
                def.child
            )
        });
        false
    }
}

/// [`can_create_with_fields`], counting the fields `given` as filled: an inline child row's foreign
/// key and position, which its parent's write fills.
pub(crate) fn can_create_with_fields_given(res: &dyn ErasedResource, actor: &Actor, given: &[&str]) -> bool {
    let writable = |field: &FieldDef| can_write_field_on(actor, field, WriteOp::Create);
    let filled = |field: &FieldDef| field.filled_by_server(WriteOp::Create) || given.contains(&field.name.as_str());
    (res.fields().iter().any(writable) || res.fields().iter().any(filled))
        && res
            .fields()
            .iter()
            .filter(|field| field.required && field.visible_when.is_none())
            .all(|field| writable(field) || filled(field))
}

/// What `ctx`'s actor may do with a resource's records, for the SPA's buttons and menus.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(
        description = "What an actor may do with a resource's records (`backroom::security::enforce::Abilities`)."
    )
)]
#[non_exhaustive]
pub struct Abilities {
    /// Open a record (`Get`): record links and the peek need it.
    #[cfg_attr(feature = "wire-contract", schemars(description = "Open a record."))]
    pub get: bool,
    /// Create records.
    pub create: bool,
    /// Update records.
    pub update: bool,
    /// Delete records.
    pub delete: bool,
    /// Deleting moves records to trash (they can be restored).
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "Deleting moves records to trash.")
    )]
    pub soft_delete: bool,
    /// Start a new record from a copy of an existing one.
    #[cfg_attr(feature = "wire-contract", schemars(description = "Start a new record from a copy."))]
    pub duplicate: bool,
}

/// The actor's abilities on `res`: the store capability, the policy, and the fields the actor may
/// write.
pub async fn abilities(res: &dyn ErasedResource, ctx: &AdminContext) -> Abilities {
    abilities_traced::<NoTrace>(res, ctx, &mut |_, _, _| {}).await
}

/// One of [`Abilities`]' answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ability {
    Get,
    Create,
    Update,
    Delete,
    SoftDelete,
    Duplicate,
}

/// What one ability came to: whether it's granted, and whether authorization scoped it to rows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct AbilityOutcome {
    pub(crate) granted: bool,
    pub(crate) scoped: bool,
}

/// [`abilities`], handing each answer's trace to `sink`.
pub(crate) async fn abilities_traced<T: Trace>(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    sink: &mut impl FnMut(Ability, AbilityOutcome, T),
) -> Abilities {
    let capabilities = res.store().capabilities();
    let actor = &ctx.actor;
    // The inline fields count only where one is all the actor writes (their check authorizes).
    let only_inline = |op: WriteOp| {
        !res.fields()
            .iter()
            .any(|field| !matches!(field.kind, FieldType::Inline(_)) && can_write_field_on(actor, field, op))
    };
    let inline = if only_inline(WriteOp::Create) || only_inline(WriteOp::Update) {
        super::readable_inline_of(None, ctx, res).await
    } else {
        std::collections::BTreeSet::new()
    };

    let mut get_trace = T::default();
    let get_scope = authorize_traced(res, ctx, Op::Get, false, &mut get_trace).await;
    let get = AbilityOutcome {
        granted: get_scope.is_ok(),
        scoped: matches!(get_scope, Ok(Some(_))),
    };

    let mut create_trace = T::default();
    let mut create = AbilityOutcome {
        granted: false,
        scoped: false,
    };
    if store_check(res, Verb::Create, capabilities.create, &mut create_trace)
        && can_create_with_fields_traced(res, actor, &inline, &mut create_trace)
    {
        create = authorized(res, ctx, Op::Create, &mut create_trace).await;
    }

    let mut update_trace = T::default();
    let mut update = AbilityOutcome {
        granted: false,
        scoped: false,
    };
    if store_check(res, Verb::Update, capabilities.update, &mut update_trace) {
        {
            let field = res
                .fields()
                .iter()
                .find(|field| writes_on(actor, field, WriteOp::Update, &inline));
            let writes = match field {
                Some(field) => {
                    // The field that made the probe pass, as evidence (only when explaining).
                    if update_trace.explain().is_some() {
                        writes_on_traced(actor, field, WriteOp::Update, &inline, &mut update_trace);
                    }
                    true
                }
                // A field-mode many field the actor may set counts, so a writer of only a many
                // field keeps `update`.
                None => crate::relations::sets_any_many_traced(None, ctx, res, &mut update_trace).await,
            };
            if writes {
                update = authorized(res, ctx, Op::Update, &mut update_trace).await;
            } else {
                update_trace.decides(CheckKind::Field, Verdict::Denied, || {
                    "no field is writable on update and no many field may be set".to_owned()
                });
            }
        }
    }

    let mut delete_trace = T::default();
    let mut delete = AbilityOutcome {
        granted: false,
        scoped: false,
    };
    if store_check(res, Verb::Delete, capabilities.delete, &mut delete_trace) {
        delete = authorized(res, ctx, Op::Delete, &mut delete_trace).await;
    }

    let mut soft_trace = T::default();
    soft_trace.absorb(&delete_trace, !delete.granted || delete.scoped);
    let soft_delete = AbilityOutcome {
        granted: delete.granted && {
            let soft = res.store().soft_delete_column().is_some();
            if soft {
                soft_trace.check(CheckKind::Declaration, Verdict::Allowed, || {
                    "the store has a soft-delete column".to_owned()
                });
            } else {
                soft_trace.decides(CheckKind::Declaration, Verdict::Denied, || {
                    "the store has no soft-delete column".to_owned()
                });
            }
            soft
        },
        scoped: delete.scoped,
    };

    // A copy needs create, a declared `duplicate`, and the source record: `get`'s scope makes it
    // per record.
    let mut duplicate_trace = T::default();
    duplicate_trace.absorb(&create_trace, !create.granted);
    let declared = create.granted && {
        let declared = res.duplicate().is_some();
        if declared {
            duplicate_trace.check(CheckKind::Declaration, Verdict::Allowed, || {
                "the resource declares `duplicate`".to_owned()
            });
        } else {
            duplicate_trace.decides(CheckKind::Declaration, Verdict::Denied, || {
                "the resource declares no `duplicate`".to_owned()
            });
        }
        declared
    };
    if declared {
        duplicate_trace.absorb(&get_trace, !get.granted || get.scoped);
    }
    let duplicate = AbilityOutcome {
        granted: declared && get.granted,
        scoped: declared && get.scoped,
    };

    let abilities = Abilities {
        get: get.granted,
        create: create.granted,
        update: update.granted,
        delete: delete.granted,
        soft_delete: soft_delete.granted,
        duplicate: duplicate.granted,
    };
    sink(Ability::Get, get, get_trace);
    sink(Ability::Create, create, create_trace);
    sink(Ability::Update, update, update_trace);
    sink(Ability::Delete, delete, delete_trace);
    sink(Ability::SoftDelete, soft_delete, soft_trace);
    sink(Ability::Duplicate, duplicate, duplicate_trace);
    abilities
}

/// A write verb a store may or may not support.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Verb {
    Create,
    Update,
    Delete,
}

impl Verb {
    fn as_str(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Update => "update",
            Self::Delete => "delete",
        }
    }
}

/// Whether `res`'s store does `verb`, recording why not into `trace` (for a model, what its build
/// decided).
pub(crate) fn store_check<T: Trace>(res: &dyn ErasedResource, verb: Verb, supported: bool, trace: &mut T) -> bool {
    if supported {
        trace.check(CheckKind::Store, Verdict::Allowed, || {
            format!("the store {}s records", verb.as_str())
        });
        return true;
    }
    let applies = |gap: &&crate::model_resource::WriteGap| match gap {
        crate::model_resource::WriteGap::CreateColumn(_) => verb == Verb::Create,
        _ => true,
    };
    let mut decided = false;
    for gap in res.write_gaps().iter().filter(applies) {
        let detail = || match gap {
            crate::model_resource::WriteGap::CreateColumn(blocker) => format!(
                "create is off: required column `{}` has no writable field, default or server value ({})",
                blocker.column,
                blocker.blocker.why()
            ),
            crate::model_resource::WriteGap::NamedConnection { connection } => {
                format!("writes are off: the model is on the named connection `{connection}`")
            }
        };
        if decided {
            trace.check(CheckKind::Store, Verdict::Denied, detail);
        } else {
            decided = true;
            trace.decides(CheckKind::Store, Verdict::Denied, detail);
        }
    }
    if !decided {
        trace.decides(CheckKind::Store, Verdict::Denied, || {
            format!("the store doesn't {} records", verb.as_str())
        });
    }
    false
}

/// Whether `op` is authorized, absorbing its trace: the authorization controls when it refused or
/// scoped the answer to rows.
async fn authorized<T: Trace>(res: &dyn ErasedResource, ctx: &AdminContext, op: Op, trace: &mut T) -> AbilityOutcome {
    let mut sub = T::default();
    let scope = authorize_traced(res, ctx, op, false, &mut sub).await;
    let outcome = AbilityOutcome {
        granted: scope.is_ok(),
        scoped: matches!(scope, Ok(Some(_))),
    };
    trace.absorb(&sub, !outcome.granted || outcome.scoped);
    outcome
}
