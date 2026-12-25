//! `ModelResource` (the resource file) and the resource it builds.

use std::any::TypeId;
use std::collections::BTreeMap;
use std::sync::Arc;

use futures::future::BoxFuture;

use super::config::{Config, Fields, Options};
use super::{AdminModel, files, infer};
use crate::action::{Actions, ErasedAction};
use crate::context::{AdminContext, BackroomError};
use crate::discovery::BuildContext;
use crate::explain::{Explain, NoTrace, Trace};
use crate::model_store::ModelStore;
use crate::policy::Policy;
use crate::resource::{ErasedResource, ResourceStore};
use crate::schema::{FieldDef, FieldType, RelationDef};
use crate::security::{Access, Op};
use crate::wire::explain::{CheckKind, Verdict};

/// A resource file: `#[backroom::resource] impl ModelResource for Article { .. }`. Every method is
/// optional and defaults to the zero-config inference.
///
/// `impl ModelResource<Portal> for Article` is a resource file for the panel whose
/// [`PanelMarker`](crate::PanelMarker) is `Portal` only; the unmarked `impl ModelResource for
/// Article` (`ModelResource<()>`) serves every other panel that discovers it.
///
/// # Imports
///
/// Each row an import commits ([`Options::import`](super::Options::import)) is one create or
/// update through the same hooks as a single write: `before_save`, the rules, `validate`, then
/// `after_create` or `after_update`. A row's hooks may run more than once: `before_save` up to
/// four times (the check's dry run, then the commit's chunk, which is retried up to twice after a
/// lock timeout or deadlock), `validate` and the `after_*` hooks up to three times (the commit's
/// attempts). So keep them free of external effects: those go in `laravel::db::after_commit`,
/// which runs once per committed row. [`AdminContext::write_origin`](crate::AdminContext::write_origin) says
/// which write a hook is in (`WriteOrigin::Import` for an import's row), so a hook can skip
/// per-row work that the import's `after_import` does once for the whole file.
pub trait ModelResource<P: crate::panels::PanelMarker = ()>: AdminModel {
    /// Set by `#[backroom::resource]` when the impl defines [`access`](Self::access).
    #[doc(hidden)]
    const __HAS_ACCESS_HOOK: bool = false;

    /// The rows this resource is about: every read and write path starts here. A static clause
    /// (no context): it narrows every actor, surface, and request alike, so boot checks and
    /// `inspect` are exact. Per-actor narrowing belongs in the policy or [`access`](Self::access).
    ///
    /// ```ignore
    /// fn base_query() -> Option<Clause<Self>> {
    ///     Some(field(Supplier::archived_at).is_null())
    /// }
    /// ```
    fn base_query() -> Option<crate::policy::Clause<Self>> {
        None
    }

    /// The named filters: `filters![Filter::toggle("low_stock", ..), ..]`.
    fn filters() -> crate::filters::Filters<Self> {
        crate::filters::Filters::new()
    }

    /// The preset views: `views![View::new("unpaid", "Unpaid").filter(..), ..]`.
    fn views() -> crate::filters::Views<Self> {
        crate::filters::Views::new()
    }

    /// Resource-level options: slug, labels, icon, title, search.
    fn options(options: &mut Options<Self>) {
        let _ = options;
    }

    /// Patches over the inferred fields.
    fn fields(fields: &mut Fields<Self>) {
        let _ = fields;
    }

    /// The policy. Without it, the panel's
    /// [`default_policy`](crate::BackroomPanel::default_policy) applies, and without that, admins
    /// and the agents acting for them get everything ([`Policy::admins`]). Writing it, even as
    /// `Policy::admins()`, keeps the panel's default off this resource.
    fn policy() -> Policy<Self> {
        Policy::trait_default()
    }

    /// The actions.
    fn actions() -> Actions<Self> {
        Actions::new()
    }

    /// The metrics shown above the list (and, with `.on_dashboard()`, on the dashboard).
    fn metrics() -> crate::metric::Metrics<Self> {
        crate::metric::Metrics::new()
    }

    /// Refines the policy's decision for one actor and operation, for rules a static policy
    /// can't express (the actor's own records, request context). `decided` is the policy's
    /// decision; the default keeps it. Write it as an `async fn`.
    fn access(
        ctx: &AdminContext,
        op: Op,
        decided: Access,
    ) -> impl std::future::Future<Output = Result<Access, BackroomError>> + Send {
        let _ = (ctx, op);
        std::future::ready(Ok(decided))
    }

    /// Completes a create or update on every surface before it is checked and stored: set the
    /// columns derived from the rest with [`Save::set`](super::Save::set).
    ///
    /// It runs inside the write's transaction, after authorization, the write gates, the version
    /// check, server values and conditions, and before required fields, server-value checks,
    /// record rules, `validate`, the store write and the audit row, so the one write stores the
    /// derived values and every check sees them. It runs in dry runs too (they roll back), so a
    /// preview shows what the write would store, and again on a retried attempt: keep it free of
    /// external effects (those go in `laravel::db::after_commit`).
    ///
    /// It may set any stored column but the key, the tenant and soft-delete columns, a column a
    /// server value stamps (`set_on_create`, `set_on_save`, `slug_from`, the actor stamps),
    /// computed, relation-derived, many and file fields, a condition's controller, and a
    /// conditional field whose condition doesn't hold: those are a programming error (`500`). A
    /// declared belongs-to key it sets is checked like a submitted one. Writes an action makes
    /// through models, restores and deletes don't run it.
    fn before_save(
        ctx: &AdminContext,
        save: &mut super::Save<'_, Self>,
    ) -> impl Future<Output = BackroomResult<()>> + Send {
        let _ = (ctx, save);
        std::future::ready(Ok(()))
    }

    /// Checks a create or update on every surface, inside its transaction, after the kernel's
    /// own checks and before the store write. Refuse with [`Invalid`](super::Invalid):
    /// `Err(Invalid::field(Order::status, "Refunded orders can't change status.").into())`.
    fn validate(ctx: &AdminContext, write: &super::Write<'_, Self>) -> impl Future<Output = BackroomResult<()>> + Send {
        let _ = (ctx, write);
        std::future::ready(Ok(()))
    }

    /// Runs after a create, inside its transaction: an error rolls the record and its audit row
    /// back. Mail, webhooks, and jobs belong in `laravel::db::after_commit`, whose work must not
    /// fail.
    fn after_create(ctx: &AdminContext, record: &Self) -> impl Future<Output = BackroomResult<()>> + Send {
        let _ = (ctx, record);
        std::future::ready(Ok(()))
    }

    /// Runs after an update, inside its transaction, with the record before and after.
    fn after_update(
        ctx: &AdminContext,
        before: &Self,
        after: &Self,
    ) -> impl Future<Output = BackroomResult<()>> + Send {
        let _ = (ctx, before, after);
        std::future::ready(Ok(()))
    }

    /// Runs after a delete (or a move to trash), inside its transaction, with the record as it
    /// was.
    fn after_delete(ctx: &AdminContext, record: &Self) -> impl Future<Output = BackroomResult<()>> + Send {
        let _ = (ctx, record);
        std::future::ready(Ok(()))
    }

    /// Runs after links were attached through the many field `relation` of `parent` (a field
    /// delta or `@attach`), inside the write's transaction, with the target keys actually attached:
    /// an error rolls the links and their audit rows back. A retried write runs it again, so do
    /// transactional work only; mail, webhooks, and jobs belong in `laravel::db::after_commit`,
    /// which runs once, after the commit that sticks.
    fn after_attach(
        ctx: &AdminContext,
        parent: &Self,
        relation: &str,
        keys: &[serde_json::Value],
    ) -> impl Future<Output = BackroomResult<()>> + Send {
        let _ = (ctx, parent, relation, keys);
        std::future::ready(Ok(()))
    }

    /// Runs after links were detached through the many field `relation` of `parent`, as
    /// [`after_attach`](Self::after_attach), with the target keys actually detached.
    fn after_detach(
        ctx: &AdminContext,
        parent: &Self,
        relation: &str,
        keys: &[serde_json::Value],
    ) -> impl Future<Output = BackroomResult<()>> + Send {
        let _ = (ctx, parent, relation, keys);
        std::future::ready(Ok(()))
    }

    /// The hooks the resource file declares. `#[backroom::resource]` sets it.
    #[doc(hidden)]
    const __BACKROOM_HOOKS: super::Hooks = super::Hooks::NONE;
}

use std::future::Future;

use crate::context::BackroomResult;

impl<M: AdminModel> Config<M> {
    /// The configuration a resource file declares (its impl for panel marker `P`).
    pub fn of_resource<P: crate::panels::PanelMarker>() -> Self
    where
        M: ModelResource<P>,
    {
        let mut config = Self {
            policy: <M as ModelResource<P>>::policy(),
            actions: <M as ModelResource<P>>::actions(),
            metrics: <M as ModelResource<P>>::metrics(),
            configured: true,
            access: Some(Arc::new(|ctx, op, decided| {
                Box::pin(<M as ModelResource<P>>::access(ctx, op, decided))
            })),
            has_access_hook: <M as ModelResource<P>>::__HAS_ACCESS_HOOK,
            base_query: <M as ModelResource<P>>::base_query().map(crate::policy::Clause::into_expr),
            filters: <M as ModelResource<P>>::filters().list,
            views: <M as ModelResource<P>>::views().list,
            hooks: super::writes::HookFns::of_resource::<P>(),
            ..Self::default()
        };
        <M as ModelResource<P>>::options(&mut config.options);
        <M as ModelResource<P>>::fields(&mut config.fields);
        config
    }
}

/// A resource built from a model, before belongs-to targets are linked.
pub trait Draft: Send {
    /// The slug.
    fn slug(&self) -> &str;
    /// The model.
    fn model_type(&self) -> TypeId;
    /// The model's name.
    fn model_name(&self) -> &'static str;
    /// The field other resources' belongs-to fields show.
    fn display_field(&self) -> &str;
    /// Links belongs-to fields (`target` maps a model to its resource's slug and display field)
    /// and finishes the resource.
    fn finish(self: Box<Self>, target: &dyn Fn(TypeId) -> Option<(String, String)>) -> Arc<dyn ErasedResource>;

    /// The fields as built, before linking: other drafts' via fields copy their kinds.
    #[doc(hidden)]
    fn draft_fields(&self) -> &[FieldDef] {
        &[]
    }

    /// The table the resource reads (`connection:table`, the connection empty for the default).
    #[doc(hidden)]
    fn table_identity(&self) -> Option<String> {
        None
    }

    /// [`finish`](Self::finish), also linking relation fields: `lookup(slug)` gives a resource's
    /// display field and fields.
    #[doc(hidden)]
    fn finish_linked(
        self: Box<Self>,
        target: &dyn Fn(TypeId) -> Option<(String, String)>,
        lookup: &dyn Fn(&str) -> Option<LinkedTarget>,
    ) -> Arc<dyn ErasedResource> {
        let _ = lookup;
        self.finish(target)
    }
}

/// What linking needs of a target resource: its display field and its fields.
pub(crate) type LinkedTarget = (String, Vec<FieldDef>);

struct DraftOf<M: AdminModel> {
    resource: DerivedResource,
    relations: Vec<(String, TypeId)>,
    related: Vec<super::config::PendingRelated>,
    rust_fields: Vec<(&'static str, &'static str)>,
    writes: (bool, bool, bool),
    model_name: &'static str,
    computed: Vec<crate::model_store::Computed>,
    after: Option<AfterFn<M>>,
    soft_delete: Option<&'static str>,
    _model: std::marker::PhantomData<fn() -> M>,
}

/// The inferred slots a list fills from conventional columns.
const LIST_SLOTS: usize = 6;

/// The large-table preset's totals cap.
const LARGE_TABLE_CAP: u64 = 10_000;

/// A `sort_by_path` path: `key`, then `->key` or `[n]` steps.
pub(crate) fn valid_json_path(path: &str) -> bool {
    let word = |text: &str| !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    let first_end = path.find(['-', '[']).unwrap_or(path.len());
    if !word(&path[..first_end]) {
        return false;
    }
    let mut rest = &path[first_end..];
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("->") {
            let end = after.find(['-', '[']).unwrap_or(after.len());
            if !word(&after[..end]) {
                return false;
            }
            rest = &after[end..];
        } else if let Some(after) = rest.strip_prefix('[') {
            let Some(end) = after.find(']') else {
                return false;
            };
            if end == 0 || !after[..end].chars().all(|c| c.is_ascii_digit()) {
                return false;
            }
            rest = &after[end + 1..];
        } else {
            return false;
        }
    }
    true
}

/// The field links of `patches` over the final `fields`: the linked field and every
/// declared column are fields, and the key and every column read-cover the linked field (which
/// also rejects write-only and `redact()` columns). A computed field's own `reads` already gate
/// it, so a link column among them only has to be readable.
fn check_field_links<'p>(
    patches: impl IntoIterator<Item = (&'p super::config::Patch, &'p [&'static str])>,
    fields: &[FieldDef],
    key: &str,
) -> Result<Vec<crate::link::FieldLink>, String> {
    let mut links = Vec::new();
    for (patch, reads) in patches {
        let Some(link) = &patch.link else {
            continue;
        };
        let name = patch.name;
        let find = |column: &str| fields.iter().find(|field| field.name == column);
        let Some(field) = find(name) else {
            return Err(format!("field `{name}` has a link but isn't a field of the resource"));
        };
        if field.is_write_only() {
            return Err(format!("field `{name}` is write-only, so nobody would see its link"));
        }
        if let Some(key_field) = find(key)
            && !super::writes::read_covers(key_field, field)
        {
            return Err(format!(
                "field `{name}`: everyone who can read it must be able to read the key `{key}`, which links need; widen the key's read roles or drop its `.human_only()`"
            ));
        }
        for column in &link.columns {
            let Some(source) = find(column) else {
                return Err(format!(
                    "field `{name}`: its link reads `{column}`, which isn't a field of the resource"
                ));
            };
            // A computed field is already gated by every column it reads (their roles and
            // `.human_only()`), so one of its reads only has to be readable at all.
            let covered = if reads.contains(column) {
                !source.is_write_only() && !source.redact_in_audit
            } else {
                super::writes::read_covers(source, field)
            };
            if !covered {
                return Err(format!(
                    "field `{name}`: its link reads `{column}`, so everyone who can read `{name}` must be able to read `{column}` (not write-only or `redact()`, the same read roles or wider, agent-readable when `{name}` is)"
                ));
            }
        }
        links.push(crate::link::FieldLink::new(
            name,
            link.columns.iter().map(|column| (*column).to_owned()).collect(),
            Arc::clone(&link.build),
        ));
    }
    Ok(links)
}

/// Builds the draft resource for `M` from `config`.
///
/// # Errors
///
/// Returns a configuration error (an unsupported model, or a resource file that drops its title).
pub(crate) fn build_draft<M: AdminModel>(ctx: &BuildContext, config: Config<M>) -> Result<Box<dyn Draft>, String> {
    // A boot error names its model, so a panel with many resources points at the right file.
    let name = config.options.slug.clone().unwrap_or_else(|| {
        let path = std::any::type_name::<M>();
        path.rsplit("::").next().unwrap_or(path).to_owned()
    });
    build_named::<M>(ctx, config).map_err(|error| format!("resource `{name}`: {error}"))
}

#[expect(
    clippy::too_many_lines,
    reason = "one pass over the resource file's settings, in order"
)]
fn build_named<M: AdminModel>(ctx: &BuildContext, config: Config<M>) -> Result<Box<dyn Draft>, String> {
    let inferred = infer::<M>()?;
    let Config {
        options,
        fields: patches,
        policy,
        actions,
        metrics,
        configured,
        access,
        has_access_hook,
        base_query,
        filters,
        views,
        hooks,
    } = config;

    // The columns another resource over this table owns (its file and the name and size it
    // stores) are left out here; naming one is refused.
    files::refuse_owned(&ctx.owned_elsewhere, &options, &patches, &filters, &views)?;
    // Compared case-insensitively: a column name's case may not tell two columns apart.
    let owned_elsewhere: Vec<String> = ctx
        .owned_elsewhere
        .iter()
        .flat_map(|binding| binding.columns.iter().map(|column| column.to_lowercase()))
        .collect();

    // A resource that doesn't write `fn policy()` takes the panel's default policy, if it has one.
    let policy = match &ctx.default_policy {
        Some(default) if policy.is_trait_default => default.clone().into_for(),
        _ => policy,
    };

    let mut value_fns = super::ValueFns::new();
    let mut actor_keys = super::writes::ActorKeyFns::new();
    for patch in &patches.patches {
        if patch.server_twice {
            return Err(format!(
                "field `{}` has two server values; keep one of `default_with`, `set_on_create`, `set_on_save`, `slug_from`, `default_actor_key`, `stamp_actor_on_create`, and `stamp_actor_on_save`",
                patch.name
            ));
        }
        if let Some(value) = &patch.value_fn {
            value_fns.insert(patch.name.to_owned(), Arc::clone(&value.0));
        }
        if let Some(decode) = patch.actor_key {
            actor_keys.insert(patch.name.to_owned(), decode);
        }
    }
    let mut fields = inferred.fields;
    for patch in patches.patches.iter().filter(|patch| patch.password) {
        let Some((column, nullable)) = inferred
            .password_columns
            .iter()
            .find(|(column, _)| *column == patch.name)
        else {
            return Err(format!(
                "`{}` isn't a `PasswordHash` column, so it can't be `.password()`",
                patch.name
            ));
        };
        let mut field = FieldDef::new(*column, FieldType::Password)
            .hide_from_list()
            .hide_on_detail();
        field.nullable = *nullable;
        field.required = !*nullable;
        field.redact_in_audit = true;
        fields.push(field);
    }
    // The soft-delete column: `o.soft_deletes(col)`, else an inferred nullable `deleted_at`
    // timestamp (unless `o.hard_deletes()`). Its defaults apply before the user's patches.
    if options.soft_deletes.is_some() && options.hard_deletes {
        return Err("`o.soft_deletes(..)` and `o.hard_deletes()` contradict each other; keep one".to_owned());
    }
    let soft_delete: Option<&'static str> = match (options.soft_deletes, options.hard_deletes) {
        (Some(column), _) => Some(column),
        (None, true) => None,
        (None, false) => fields
            .iter()
            .find(|field| field.name == "deleted_at" && field.kind == FieldType::Timestamp && field.nullable)
            .and_then(|_| M::META.columns.iter().find(|column| column.name == "deleted_at"))
            .map(|column| column.name),
    };
    if let Some(column) = soft_delete {
        let Some(field) = fields.iter_mut().find(|field| field.name == column) else {
            return Err(format!("`o.soft_deletes(..)`: `{column}` isn't a field of this model"));
        };
        if field.kind != FieldType::Timestamp || !field.nullable {
            return Err(format!("`o.soft_deletes(..)`: `{column}` must be a nullable timestamp"));
        }
        field.read_only = true;
        field.show_in_list = false;
        field.hide_on_create = true;
        field.hide_on_update = true;
        field.hide_on_detail = false;
        field.filterable = false;
        field.sortable = false;
        field.searchable = false;
    }
    let key = inferred.key;
    let is_relation = |name: &str| inferred.relations.iter().any(|(column, _)| column == name);
    if options.large_table {
        let default_sort = options.default_sort.as_ref().map(|sort| sort.field.as_str());
        for field in &mut fields {
            let name = field.name.as_str();
            field.searchable = false;
            field.sortable = name == key || Some(name) == default_sort;
            field.filterable = name == key || is_relation(name);
        }
    }
    if let Some(search) = &options.search {
        for field in &mut fields {
            field.searchable = search.contains(&field.name.as_str());
        }
    }
    if let Some(sortable) = &options.sortable {
        if let Some(unknown) = sortable
            .iter()
            .find(|name| !fields.iter().any(|field| field.name == **name))
        {
            return Err(format!("`o.sortable` names `{unknown}`, which isn't a field"));
        }
        for field in &mut fields {
            field.sortable = sortable.contains(&field.name.as_str());
        }
    }
    let mut ordered: Vec<FieldDef> = Vec::new();
    // A patch only the batch agent flags made keeps the field's inferred position.
    for patch in patches.patches.iter().filter(|patch| !patch.batch_only) {
        if let Some(index) = fields.iter().position(|field| field.name == patch.name) {
            let mut field = fields.remove(index);
            patch.apply(&mut field);
            files::apply(patch, &mut field);
            ordered.push(field);
        }
    }
    for field in &mut fields {
        if let Some(patch) = patches
            .patches
            .iter()
            .find(|patch| patch.batch_only && patch.name == field.name)
        {
            patch.apply(field);
        }
    }
    ordered.append(&mut fields);
    // A belongs-to declared sortable or searchable (on the field, or in `o.sortable` / `o.search`)
    // sorts and searches by its target's title. One that is only the default sort stays sortable
    // by its key, and its default order stays by the key.
    let default_sort = options.default_sort.as_ref().map(|sort| sort.field.as_str());
    for field in ordered.iter_mut().filter(|field| is_relation(&field.name)) {
        let patch = patches
            .patches
            .iter()
            .find(|patch| patch.name == field.name && !patch.batch_only);
        let declared_sort = patch.is_some_and(|patch| patch.sortable == Some(true))
            || options
                .sortable
                .as_ref()
                .is_some_and(|names| names.contains(&field.name.as_str()));
        let declared_search = patch.is_some_and(|patch| patch.searchable == Some(true))
            || options
                .search
                .as_ref()
                .is_some_and(|names| names.contains(&field.name.as_str()));
        field.by_title =
            crate::schema::TitleIntent::new(declared_sort && field.sortable, declared_search && field.searchable);
        if Some(field.name.as_str()) == default_sort && patch.is_none_or(|patch| patch.sortable.is_none()) {
            field.sortable = true;
        }
    }
    // `.raw_json()` and the shape caps (boot errors 1 and 2).
    for field in &mut ordered {
        let patch = patches.patches.iter().find(|patch| patch.name == field.name);
        super::forms::apply_shape(patch, field)?;
        // `visible_when` and `clear_when_hidden`.
        super::forms::apply_condition(patch, field)?;
        // Markdown, the toggle, the span and the tab.
        super::forms::apply_forms(patch, field)?;
    }
    // `o.search(..)` / `o.sortable(..)` can't name a file field.
    files::check_options(&ordered, options.search.as_deref(), options.sortable.as_deref())?;
    ordered.retain(|field| {
        field.name == key
            || (!patches.removed.contains(&field.name.as_str())
                && !owned_elsewhere.contains(&field.name.to_lowercase())
                && patches
                    .only
                    .as_ref()
                    .is_none_or(|only| only.contains(&field.name.as_str())))
    });
    // The batch flag names fields of the resource.
    if let Some(name) = patches
        .human_only_batch
        .iter()
        .find(|name| !ordered.iter().any(|field| field.name == **name))
    {
        return Err(format!(
            "`f.human_only` names `{name}`, which isn't a field (removed, or not one)"
        ));
    }

    // A file field's stored name and size: read-only columns only its uploads fill, read where
    // the file is. Bound before the computed fields, which inherit what their columns' reads need.
    {
        let tenant = match options.tenancy.as_slice() {
            [crate::tenancy::ResourceTenancy::Column(column)] => Some(*column),
            _ => None,
        };
        let owner = options.owned_by.as_ref().map(|owner| owner.column);
        let claimed: Vec<&str> = [Some(key), soft_delete, tenant, owner].into_iter().flatten().collect();
        files::bind_meta(&patches.patches, &mut ordered, &claimed)?;
    }
    // Computed fields, after the columns they read.
    let mut computed = Vec::new();
    for (index, pending) in patches.computed.iter().enumerate() {
        let name = pending.patch.name;
        if patches.computed[..index]
            .iter()
            .any(|earlier| earlier.patch.name == name)
        {
            return Err(format!("the computed field `{name}` is declared twice"));
        }
        if name.contains('.')
            || M::META.columns.iter().any(|column| column.name == name)
            || ordered.iter().any(|field| field.name == name)
        {
            return Err(format!(
                "the computed field `{name}` clashes with a column or field (or contains `.`); rename it"
            ));
        }
        let mut field = FieldDef::new(name, pending.kind.clone());
        field.nullable = pending.nullable;
        field.computed = true;
        pending.patch.apply(&mut field);
        field.read_only = true;
        field.hide_on_create = true;
        field.hide_on_update = true;
        field.filterable = false;
        field.sortable = !field.sort_order.is_empty();
        field.search_in = pending.search_in.iter().map(|column| (*column).to_owned()).collect();
        field.searchable = !field.search_in.is_empty();
        let mut gates = Vec::new();
        for read in &pending.reads {
            let Some(source) = ordered.iter().find(|field| field.name == *read) else {
                return Err(format!(
                    "the computed field `{name}` reads `{read}`, which isn't a field of the resource"
                ));
            };
            if source.is_write_only() || source.redact_in_audit {
                return Err(format!(
                    "the computed field `{name}` reads `{read}`, which is write-only or redacted; a derived value would leak it"
                ));
            }
            gates.push(crate::schema::ReadGate {
                column: (*read).to_owned(),
                human_only: source.is_agent_hidden(),
                read_roles: source.read_roles.clone(),
            });
            // A column read only where another is (a file's stored name) passes that on, as a
            // gate of the column this field reads.
            gates.extend(source.read_gates.iter().map(|gate| crate::schema::ReadGate {
                column: (*read).to_owned(),
                human_only: gate.human_only,
                read_roles: gate.read_roles.clone(),
            }));
        }
        if let Some(outside) = field
            .sort_reads
            .iter()
            .find(|column| !pending.reads.contains(&column.as_str()))
        {
            return Err(format!(
                "the computed field `{name}` sorts by `{outside}`, which it doesn't read"
            ));
        }
        for column in &field.search_in {
            if !pending.reads.contains(&column.as_str()) {
                return Err(format!(
                    "the computed field `{name}` searches `{column}`, which it doesn't read"
                ));
            }
            let source = ordered.iter().find(|field| field.name == *column);
            if !source.is_some_and(|source| crate::security::enforce::searchable_kind(&source.kind)) {
                return Err(format!(
                    "the computed field `{name}` searches `{column}`, which free-text search can't match"
                ));
            }
        }
        field.read_gates = gates;
        computed.push(crate::model_store::Computed {
            name: name.to_owned(),
            compute: Arc::clone(&pending.compute),
            logged: Arc::default(),
        });
        ordered.push(field);
    }

    // Relation fields, after the columns and computed fields.
    for pending in &patches.relations {
        ordered.push(relation_field(pending, &ordered));
    }
    // Inline child rows, after them; boot checks the name doesn't collide with a column.
    for pending in &patches.inline {
        ordered.push(inline_field(pending));
    }

    // Computed and relation fields take their tab, span and displays too; then the
    // layout, its nesting errors, and every field's tab by the placement rules.
    for patch in patches
        .computed
        .iter()
        .map(|pending| &pending.patch)
        .chain(patches.relations.iter().map(|pending| &pending.patch))
        .chain(patches.inline.iter().map(|pending| &pending.patch))
    {
        if let Some(field) = ordered.iter_mut().find(|field| field.name == patch.name) {
            super::forms::apply_forms(Some(patch), field)?;
        }
    }
    if let Some(error) = patches.layout.errors.first() {
        return Err(error.clone());
    }
    if let Some(error) = patches.layout.clash() {
        return Err(error);
    }
    let form_layout = patches.layout.build();
    crate::fields::layout::place(&form_layout, &mut ordered);
    // A computed, via, count or sum field placed in an aside shows on the edit form, as a
    // value (it stays read-only, and the read gates still decide whether it's sent). This lifts
    // only the inferred hiding: an explicit `.hide_on_update()` / `.except_on_forms()` stays.
    let kept_off: std::collections::HashSet<&str> = patches
        .computed
        .iter()
        .map(|pending| &pending.patch)
        .chain(patches.relations.iter().map(|pending| &pending.patch))
        .filter(|patch| patch.hide_on_update == Some(true))
        .map(|patch| patch.name)
        .collect();
    for field in &mut ordered {
        if kept_off.contains(field.name.as_str()) {
            continue;
        }
        let derived = field.computed
            || matches!(
                field.relation_derived,
                Some(
                    crate::schema::RelationDerived::Via
                        | crate::schema::RelationDerived::Count
                        | crate::schema::RelationDerived::Sum
                )
            );
        if derived
            && field
                .panel
                .as_deref()
                .and_then(|name| form_layout.panel(name))
                .is_some_and(|panel| panel.aside)
        {
            field.hide_on_update = false;
        }
    }

    // Sorts that read other columns: each must be a declared, readable, unredacted field.
    for field in &ordered {
        // Everything a sort reads: the field itself for a plain sort, and every `sort_by` column.
        let columns: Vec<String> = if field.sortable {
            field.order_columns().into_iter().map(str::to_owned).collect()
        } else {
            field.sort_reads.clone()
        };
        for column in &columns {
            match ordered.iter().find(|other| other.name == *column) {
                None => {
                    return Err(format!(
                        "field `{}` sorts by `{column}`, which isn't a field",
                        field.name
                    ));
                }
                Some(source) if source.is_write_only() || source.redact_in_audit => {
                    return Err(format!(
                        "field `{}` sorts by `{column}`, which is write-only or redacted; its order would leak it",
                        field.name
                    ));
                }
                Some(_) => {}
            }
        }
        for order in &field.sort_order {
            if let Some((column, path)) = order.split_once("->") {
                if !valid_json_path(path) {
                    return Err(format!(
                        "field `{}`: the sort path `{path}` must be keys and `->key` or `[n]` steps",
                        field.name
                    ));
                }
                // A shaped source keeps its raw JSON sort only with `.raw_json()`.
                if ordered
                    .iter()
                    .any(|other| other.name == column && other.kind.is_shaped())
                {
                    return Err(format!(
                        "field `{}`: `sort_by_path` reads `{column}`, now a shaped field; add `.raw_json()` to keep the raw JSON field",
                        field.name
                    ));
                }
                if !ordered
                    .iter()
                    .any(|other| other.name == column && other.kind == FieldType::RawJson)
                {
                    return Err(format!(
                        "field `{}`: `sort_by_path` needs a JSON column, and `{column}` isn't one",
                        field.name
                    ));
                }
            }
        }
    }

    // Enum labels: the type's titles, then `.labels(..)` overrides (a boolean has only these).
    let labelled: Vec<&super::config::Patch> = patches
        .patches
        .iter()
        .filter(|patch| !patch.labels.is_empty())
        .collect();
    for patch in labelled {
        let Some(field) = ordered.iter_mut().find(|field| field.name == patch.name) else {
            continue;
        };
        let values = match &field.kind {
            FieldType::Enum(values) => values.clone(),
            // A boolean's two values, as `OptionLabel` keys them (the JSON text).
            FieldType::Bool => vec!["true".to_owned(), "false".to_owned()],
            _ => {
                return Err(format!(
                    "`.labels` goes on enum and boolean fields, and `{}` isn't one",
                    field.name
                ));
            }
        };
        let boolean = field.kind == FieldType::Bool;
        let mut seen: Vec<String> = Vec::new();
        for (value, label) in &patch.labels {
            let key = match value {
                serde_json::Value::Bool(value) if boolean => Some(value.to_string()),
                serde_json::Value::String(value) if !boolean => Some(value.clone()),
                _ => None,
            };
            let Some(value) = key.as_deref().filter(|value| values.iter().any(|known| known == value)) else {
                let values = if boolean { "`true` or `false`" } else { "a value" };
                return Err(format!(
                    "`{}`: `.labels` names {value}, which isn't {values}",
                    field.name
                ));
            };
            if seen.iter().any(|known| known == value) {
                return Err(format!("`{}`: `.labels` names `{value}` twice", field.name));
            }
            seen.push(value.to_owned());
            if label.trim().is_empty() {
                return Err(format!("`{}`: the label of `{value}` is empty", field.name));
            }
            match field.option_labels.iter_mut().find(|option| option.value == value) {
                Some(option) => option.label = Some(label.clone()),
                None => field.option_labels.push(crate::schema::OptionLabel {
                    value: value.to_owned(),
                    label: Some(label.clone()),
                    description: None,
                }),
            }
        }
    }

    // `.choices(..)`: a one-of rule over the values, and their labels.
    const MAX_CHOICES: usize = 100;
    for patch in &patches.patches {
        let Some(choices) = &patch.choices else {
            continue;
        };
        let Some(field) = ordered.iter_mut().find(|field| field.name == patch.name) else {
            continue;
        };
        if field.kind != FieldType::Integer {
            return Err(format!(
                "`.choices` goes on integer fields, and `{}` isn't one (a relation's key has a picker)",
                field.name
            ));
        }
        if choices.is_empty() {
            return Err(format!(
                "`{}`: `.choices` lists no values; drop it or list them",
                field.name
            ));
        }
        if choices.len() > MAX_CHOICES {
            return Err(format!(
                "`{}`: `.choices` takes at most {MAX_CHOICES} values, not {}",
                field.name,
                choices.len()
            ));
        }
        let mut values = Vec::new();
        for (value, label) in choices {
            if values.contains(value) {
                return Err(format!("`{}`: `.choices` names {value} twice", field.name));
            }
            if label.trim().is_empty() {
                return Err(format!("`{}`: the label of {value} is empty", field.name));
            }
            values.push(*value);
            field.option_labels.push(crate::schema::OptionLabel {
                value: value.to_string(),
                label: Some(label.clone()),
                description: None,
            });
        }
        field.rules.push(crate::schema::rules::FieldRule {
            rule: crate::schema::rules::Rule::OneOf(values.into_iter().map(serde_json::Value::from).collect()),
            on: None,
        });
    }

    for patch in patches.patches.iter().filter(|p| !p.dependent.is_empty()) {
        let field = ordered
            .iter_mut()
            .find(|f| f.name == patch.name)
            .ok_or_else(|| format!("unknown dependent field `{}`", patch.name))?;
        if patch.dependent.len() != 1
            || patch.options_with.is_some()
            || patch.choices.is_some()
            || !patch.labels.is_empty()
        {
            return Err(format!(
                "field `{}`: options_depends_on needs one provider and no other choices or labels",
                field.name
            ));
        }
        field.dependent = patch.dependent.first().cloned();
    }
    // `.options_with(provider)` on a string or integer column, alone.
    for patch in patches.patches.iter().filter(|patch| patch.options_with.is_some()) {
        let Some(field) = ordered.iter_mut().find(|field| field.name == patch.name) else {
            continue;
        };
        // (A relation's key is refused once the relation is linked: `fields::check`.)
        if !matches!(field.kind, FieldType::String | FieldType::Integer) {
            return Err(format!(
                "`.options_with` goes on text and integer fields, and `{}` isn't one (an enum has its values, a \
                 relation's key a picker)",
                field.name
            ));
        }
        if patch.choices.is_some() || !patch.labels.is_empty() {
            return Err(format!(
                "`{}`: `.options_with` can't go with `.choices` or `.labels`; the provider gives the labels",
                field.name
            ));
        }
        field.options_with.clone_from(&patch.options_with);
    }

    // List states: the columns `f.list` names, else six inferred slots after the patches.
    let explicit = |name: &str| {
        patches
            .patches
            .iter()
            .chain(patches.computed.iter().map(|pending| &pending.patch))
            .chain(patches.relations.iter().map(|pending| &pending.patch))
            .find(|patch| patch.name == name)
            .and_then(|patch| patch.list)
    };
    let list_columns = match &patches.list {
        Some(list) => {
            let mut seen: Vec<&str> = Vec::new();
            for name in list {
                let Some(field) = ordered.iter().find(|field| field.name == *name) else {
                    return Err(format!(
                        "`f.list` names `{name}`, which isn't a field; name a column or a computed field"
                    ));
                };
                if field.is_write_only() {
                    return Err(format!(
                        "`f.list` names `{name}`, a write-only field; drop it from the list"
                    ));
                }
                if seen.contains(name) {
                    return Err(format!("`f.list` names `{name}` twice"));
                }
                seen.push(name);
            }
            for field in &mut ordered {
                let shown = list.contains(&field.name.as_str());
                field.show_in_list = shown;
                field.list_optional = !shown && explicit(&field.name) == Some(super::config::ListState::Optional);
            }
            Some(list.iter().map(|name| (*name).to_owned()).collect())
        }
        None => {
            let mut slots = LIST_SLOTS;
            for field in &mut ordered {
                if explicit(&field.name).is_some() {
                    continue;
                }
                let candidate = inferred.list_candidates.contains(&field.name);
                field.show_in_list = candidate && slots > 0;
                field.list_optional = candidate && !field.show_in_list;
                if field.show_in_list {
                    slots -= 1;
                }
            }
            None
        }
    };
    for field in &mut ordered {
        if field.is_write_only() {
            if explicit(&field.name).is_some_and(|state| state != super::config::ListState::Hidden) {
                return Err(format!(
                    "`{}` is write-only, so it can't be shown or optional in the list",
                    field.name
                ));
            }
            field.show_in_list = false;
            field.list_optional = false;
        }
    }
    if (patches.only.as_ref().is_some_and(|only| !only.contains(&key)) || patches.removed.contains(&key))
        && let Some(field) = ordered.iter_mut().find(|field| field.name == key)
    {
        field.show_in_list = false;
        field.list_optional = false;
    }

    if let Some(field) = soft_delete.and_then(|column| ordered.iter().find(|field| field.name == column))
        && (field.filterable || !field.read_only)
    {
        return Err(format!(
            "the soft-delete column `{}` stays read-only and unfilterable; drop the patch that changes it",
            field.name
        ));
    }
    // Computed and relation patches link too.
    let field_links = check_field_links(
        patches
            .patches
            .iter()
            .map(|patch| (patch, &[][..]))
            .chain(
                patches
                    .computed
                    .iter()
                    .map(|pending| (&pending.patch, pending.reads.as_slice())),
            )
            .chain(patches.relations.iter().map(|pending| (&pending.patch, &[][..]))),
        &ordered,
        key,
    )?;
    let has = |name: &str| ordered.iter().any(|field| field.name == name);
    let title = match options.title {
        Some(title) if !has(title) => {
            return Err(format!("the title field `{title}` was removed from the field list"));
        }
        Some(title) => Some(title.to_owned()),
        None => inferred
            .title
            .filter(|title| has(title))
            // A file column is never an inferred title.
            .filter(|title| !files::is_file(&ordered, title))
            .or_else(|| super::infer::pick_title(&ordered, &inferred.rust_fields))
            .or_else(|| has(key).then(|| key.to_owned())),
    };
    if let Some(error) = policy.error() {
        return Err(format!("policy: {error}"));
    }
    // Dynamic rules read declared columns (a model store always filters).
    let is_column = |name: &str| {
        ordered
            .iter()
            .any(|field| field.name == name && !field.computed && !field.is_relation_derived())
    };
    if let Some(column) = policy
        .referenced_columns()
        .into_iter()
        .find(|column| !is_column(column))
    {
        return Err(format!("policy: `{column}` isn't a field of this resource"));
    }
    let field = |name: &str| ordered.iter().find(|field| field.name == name);
    if let Some(problem) = policy
        .static_scopes()
        .find_map(|scope| crate::security::columns::comparison_problem(&field, scope))
    {
        return Err(format!("policy: a scope {problem}"));
    }
    // `owned_by` stamps its column as a server value nobody writes.
    if let Some(owner) = options.owned_by {
        let Some(field) = ordered
            .iter_mut()
            .find(|field| field.name == owner.column && !field.computed && !field.is_relation_derived())
        else {
            return Err(format!(
                "`o.owned_by(..)`: `{}` isn't a field of this resource",
                owner.column
            ));
        };
        if let Some(server) = &field.server {
            return Err(format!(
                "field `{}`: `o.owned_by(..)` sets it, and so does `{}`; keep one",
                owner.column,
                server.name()
            ));
        }
        field.server = Some(crate::schema::ServerValue::SetOnCreate);
        let value: super::ValueFn = Arc::new(move |ctx: &AdminContext| (owner.value)(&ctx.actor));
        value_fns.insert(owner.column.to_owned(), value);
    }
    // The tenancy declaration; a tenant column is stamped from the
    // creator's claim as a server value nobody writes.
    let declared = match options.tenancy.as_slice() {
        [] => crate::tenancy::Declared::Unset,
        [crate::tenancy::ResourceTenancy::Global] => crate::tenancy::Declared::Global,
        [crate::tenancy::ResourceTenancy::Column(column)] => {
            let column = *column;
            let Some(tenancy) = &ctx.tenancy else {
                return Err("`o.tenant(..)` needs panel tenancy (`BackroomPanel::tenancy(..)`)".to_owned());
            };
            if options.owned_by.as_ref().is_some_and(|owner| owner.column == column) {
                return Err(format!("`{column}` can't be both the owner and the tenant column"));
            }
            let Some(field) = ordered
                .iter_mut()
                .find(|field| field.name == column && !field.computed && !field.is_relation_derived())
            else {
                return Err(format!("`o.tenant(..)`: `{column}` isn't a field of this resource"));
            };
            let Some(kind) = crate::tenancy::kind_of(&field.kind) else {
                return Err(format!(
                    "the tenant column `{column}` must be an integer or UUID column"
                ));
            };
            if column == key || field.nullable {
                return Err(format!(
                    "the tenant column `{column}` must be a non-null column other than the key"
                ));
            }
            if let Some(server) = &field.server {
                return Err(format!(
                    "field `{column}`: `o.tenant(..)` stamps it, and so does `{}`; keep one",
                    server.name()
                ));
            }
            if field.default.is_some() || field.is_conditional() || field.clear_when_hidden {
                return Err(format!(
                    "field `{column}`: the tenant column takes no default, condition (`visible_when`, \
                     `readonly_when`, `required_when`) or `clear_when_hidden`"
                ));
            }
            field.server = Some(crate::schema::ServerValue::SetOnCreate);
            let claim = tenancy.claim_name().to_owned();
            let value: super::ValueFn = Arc::new(move |ctx: &AdminContext| {
                ctx.actor
                    .claim(&claim)
                    .and_then(|value| crate::tenancy::TenantKey::from_claim(kind, value))
                    .map_or(serde_json::Value::Null, |key| match key {
                        crate::tenancy::TenantKey::Int(int) => serde_json::Value::from(int),
                        crate::tenancy::TenantKey::Uuid(uuid) => serde_json::Value::from(uuid.hyphenated().to_string()),
                    })
            });
            value_fns.insert(column.to_owned(), value);
            crate::tenancy::Declared::Column {
                column: column.to_owned(),
                kind: Some(kind),
            }
        }
        _ => return Err("declare one of `o.tenant(..)` and `o.global()`, once".to_owned()),
    };
    // `.writable()` opens only what the inference closed: never a column the model, the
    // resource or the kernel fills itself.
    for patch in patches.patches.iter().filter(|patch| patch.writable) {
        let name = patch.name;
        let refusal = if patch.read_only == Some(true) {
            Some("it is also `.read_only()`; keep one")
        } else if let Some(why) = super::infer::writable_refusal::<M>(name) {
            Some(why)
        } else if soft_delete == Some(name) {
            Some("it is the soft-delete column")
        } else if declared.column() == Some(name) {
            Some("it is the tenant column, which the kernel stamps")
        } else if options.owned_by.as_ref().is_some_and(|owner| owner.column == name) {
            Some("it is the owner column, which the kernel stamps")
        } else if ordered.iter().any(|field| field.name == name && field.server.is_some()) {
            Some("a server value fills it")
        } else if ordered
            .iter()
            .any(|field| field.name == name && field.file_meta_of.is_some())
        {
            Some("it holds a file's stored name or size, which only its uploads set")
        } else {
            None
        };
        if let Some(why) = refusal {
            return Err(format!("field `{name}`: `.writable()` can't open it: {why}"));
        }
    }
    let base_query = match base_query {
        Some(Ok(expr)) => Some(expr),
        Some(Err(error)) => return Err(format!("base_query: {error}")),
        None => None,
    };
    let default_filters = match options.default_filters {
        Some(Ok(expr)) => Some(expr),
        Some(Err(error)) => return Err(format!("default_filters: {error}")),
        None => None,
    };

    // Unique rules name laravel's index for their columns unless they name one themselves, so a
    // database violation maps back to its field without a table lookup at run time.
    // On a tenant-bound resource the tenant column leads (`orders_team_id_code_unique`).
    for field in &mut ordered {
        let name = field.name.clone();
        let tenant = declared.column().filter(|column| *column != name);
        for rule in &mut field.rules {
            match &mut rule.rule {
                crate::schema::Rule::Unique { index, across_tenants } if index.is_none() => {
                    *index = Some(match tenant.filter(|_| !*across_tenants) {
                        Some(tenant) => format!("{}_{tenant}_{name}_unique", M::META.table),
                        None => format!("{}_{name}_unique", M::META.table),
                    });
                }
                crate::schema::Rule::UniqueWithin {
                    columns,
                    index,
                    across_tenants,
                } if index.is_none() => {
                    let mut named: Vec<&str> = Vec::new();
                    if let Some(tenant) =
                        tenant.filter(|tenant| !*across_tenants && !columns.iter().any(|c| c == tenant))
                    {
                        named.push(tenant);
                    }
                    named.extend(columns.iter().map(String::as_str));
                    *index = Some(format!("{}_{}_{name}_unique", M::META.table, named.join("_")));
                }
                _ => {}
            }
        }
    }
    // A reorderable list's position column is filled by the kernel on create.
    if let Some(reorder) = options.reorder.first()
        && let Some(field) = ordered.iter_mut().find(|field| field.name == reorder.column)
    {
        field.reorder_fill = true;
    }
    let creatable = inferred.creatable
        && inferred.create_requires.iter().all(|column| {
            ordered.iter().any(|field| {
                field.name == *column
                    && ((!field.read_only && !field.hide_on_create)
                        || field.filled_by_server(crate::schema::WriteOp::Create))
            })
        });
    let writable = !inferred.named_connection;
    let writes = (writable && creatable, writable, writable);
    // Why a write the store would do is off, for `inspect --explain`: the same columns, in the
    // same order, as the checks above.
    let mut write_gaps: Vec<WriteGap> = Vec::new();
    if let Some(connection) = inferred.connection.filter(|_| inferred.named_connection) {
        write_gaps.push(WriteGap::NamedConnection { connection });
    }
    write_gaps.extend(inferred.create_blockers.iter().cloned().map(WriteGap::CreateColumn));
    if inferred.creatable {
        for column in &inferred.create_requires {
            let field = ordered.iter().find(|field| field.name == *column);
            let blocker = match field {
                None => Some(super::Blocker::NoField),
                Some(field) if field.filled_by_server(crate::schema::WriteOp::Create) => None,
                Some(field) if field.read_only => Some(super::Blocker::ReadOnlyField),
                Some(field) if field.hide_on_create => Some(super::Blocker::HiddenOnCreate),
                Some(_) => None,
            };
            if let Some(blocker) = blocker {
                write_gaps.push(WriteGap::CreateColumn(super::CreateBlocker { column, blocker }));
            }
        }
    }
    if options.then_sort_early {
        return Err("`o.then_sort(..)` breaks the default sort's ties; call it after `o.default_sort(..)`".to_owned());
    }
    let default_sort = options.default_sort.clone().or_else(|| {
        if options.large_table {
            return ordered
                .iter()
                .any(|field| field.name == key && field.sortable)
                .then(|| crate::resource::Sort {
                    field: key.to_owned(),
                    descending: true,
                    by_key: false,
                });
        }
        ordered
            .iter()
            .any(|field| field.name == "created_at" && field.sortable)
            .then(|| crate::resource::Sort {
                field: "created_at".to_owned(),
                descending: true,
                by_key: false,
            })
    });
    let totals = options.totals.unwrap_or(if options.large_table {
        crate::resource::Totals::UpTo(LARGE_TABLE_CAP)
    } else {
        crate::resource::Totals::default()
    });
    let admin_roles = ctx.admin_roles.clone();
    let slug = options.slug.clone().unwrap_or_else(|| inferred.slug.clone());
    // Every resource file has an `access` (the default passes the policy's decision through);
    // an explanation names only one the resource declares.
    let declares_access = has_access_hook;
    let has_access_hook = has_access_hook || policy.is_dynamic();
    let columns: BTreeMap<String, FieldType> = ordered
        .iter()
        .filter(|field| !field.computed && !field.is_relation_derived())
        .map(|field| (field.name.clone(), field.kind.clone()))
        .collect();
    let decide = Decide {
        policy: Arc::new(policy.into_for()),
        slug,
        columns,
        admin_roles,
    };
    // `@attach.<rel>` / `@detach.<rel>` for each writable many field.
    let import = options.import.clone();
    let relation_builtins =
        crate::relations::builtin::actions(patches.relations.iter().map(|pending| &pending.declared), &ordered);
    let aggregates = super::config::Options::<M>::aggregates_def(options.aggregates, options.aggregates_off);
    // A bound action derives its checks and preview from its edge.
    let declared_actions = crate::transitions::bind(actions.into_erased(), &options.transitions, &ordered, key);
    Ok(Box::new(DraftOf::<M> {
        resource: DerivedResource {
            slug: options.slug.unwrap_or(inferred.slug),
            label: options.label.unwrap_or(inferred.label),
            plural_label: options.plural_label.unwrap_or(inferred.plural_label),
            id_field: key.to_owned(),
            icon: options.icon,
            default_sort,
            then_sort: options.then_sort,
            per_page_options: options.per_page.unwrap_or_else(|| vec![25, 50, 100]),
            group: options.group,
            nav_order: options.nav_order,
            in_navigation: options.navigation.unwrap_or(true),
            subtitle_field: options.subtitle.map(str::to_owned),
            globally_searchable: options.global_search.unwrap_or(!options.large_table),
            preview_changes: options.preview_changes,
            related: Vec::new(),
            metrics: metrics.into_defs(),
            aggregates,
            title_field: title,
            fields: ordered,
            displays: patches.displays,
            store: None,
            atomic: None,
            actions: {
                let mut list = declared_actions;
                if soft_delete.is_some() {
                    list.extend(crate::lifecycle::builtins());
                }
                list.extend(relation_builtins);
                if let Some(config) = &import {
                    list.extend(crate::import::actions(config));
                }
                list
            },
            decide,
            write_gaps,
            owned_by: options.owned_by,
            declared,
            tenancy_cell: std::sync::OnceLock::new(),
            access,
            model: ModelInfo {
                name: inferred.name,
                module_path: inferred.module_path,
                rust_fields: inferred.rust_fields.clone(),
                configured,
            },
            base_query,
            totals,
            list_columns,
            row_buttons: options.row_buttons,
            row_button_look: options.row_button_look,
            reorder: options.reorder,
            list_shape: options.list_shape,
            export_columns: patches
                .export
                .as_ref()
                .map(|columns| columns.iter().map(|name| (*name).to_owned()).collect()),
            agent_export_limit: options
                .agent_export_limit
                .unwrap_or(Some(crate::resource::DEFAULT_AGENT_EXPORT_LIMIT)),
            large_table: options.large_table,
            has_access_hook,
            declares_access,
            named_filters: filters
                .into_iter()
                .map(|mut def| {
                    // An opaque clause without `.roles` is for the panel's admins.
                    if def.opaque && def.roles.is_none() {
                        def.roles = Some(ctx.admin_roles.clone());
                    }
                    def
                })
                .collect(),
            views: views
                .into_iter()
                .map(|mut def| {
                    if def.opaque() && def.roles.is_none() {
                        def.roles = Some(ctx.admin_roles.clone());
                    }
                    def
                })
                .collect(),
            badge: options.badge,
            quick_filters: options
                .quick_filters
                .map(|names| names.into_iter().map(str::to_owned).collect()),
            default_filters,
            config_errors: Vec::new(),
            value_fns,
            actor_keys,
            hooks: hooks.flags,
            validate: hooks.validate,
            before_save: hooks.before_save,
            typed: None,
            duplicate: options.duplicate,
            field_links,
            relation_decls: patches
                .relations
                .iter()
                .map(|pending| pending.declared.clone())
                .collect(),
            form_layout,
            record_widgets: options.record_widgets,
            record_links: options.record_links,
            list_widgets: options.list_widgets,
            screens: options.screens,
            transitions: options.transitions,
            protected: std::sync::OnceLock::new(),
            import,
        },
        relations: inferred.relations,
        related: {
            // `f.related` after `o.related`, each foreign key once.
            let mut related = options.related;
            for pending in patches.related {
                if related
                    .iter()
                    .any(|earlier| earlier.model == pending.model && earlier.field == pending.field)
                {
                    return Err(format!(
                        "the related list over `{}::{}` is declared in both `o.related(..)` and `f.related(..)`; keep one",
                        pending.model_name.rsplit("::").next().unwrap_or(pending.model_name),
                        pending.field
                    ));
                }
                related.push(pending);
            }
            related
        },
        rust_fields: inferred.rust_fields,
        writes,
        model_name: inferred.name,
        computed,
        after: hooks.after,
        soft_delete,
        _model: std::marker::PhantomData,
    }))
}

/// The field a relation declaration adds. In this phase it is read-only and neither sortable,
/// searchable nor filterable: the readers that honour the declaration's intent come later. A via
/// field's kind and a many field's target are linked at boot ([`link_relations`]).
fn relation_field(pending: &super::config::PendingRelation, fields: &[FieldDef]) -> FieldDef {
    use crate::relations::DeclaredKind;
    use crate::schema::{ManyDef, ManyMode, RelationDerived};

    let declared = &pending.declared;
    let (kind, derived) = match &declared.kind {
        DeclaredKind::Via { .. } => (FieldType::String, RelationDerived::Via),
        DeclaredKind::Count { .. } => (FieldType::Integer, RelationDerived::Count),
        DeclaredKind::Sum { kind, .. } => (kind.as_ref().clone(), RelationDerived::Sum),
        DeclaredKind::Many(many) => (
            FieldType::Many(ManyDef {
                target_resource: String::new(),
                display_field: String::new(),
                mode: many.mode,
                max_items: many.max_items,
                pivot: many.pivot.clone(),
                columns: many.columns.iter().map(|column| (*column).to_owned()).collect(),
            }),
            RelationDerived::Many,
        ),
    };
    let mut field = FieldDef::new(declared.field, kind);
    field.relation_derived = Some(derived);
    // Like a computed field: in the Columns menu, off, unless the file says otherwise.
    field.show_in_list = false;
    field.list_optional = true;
    // A null key or an unseen target reads as `null`.
    field.nullable = derived == RelationDerived::Via;
    pending.patch.apply(&mut field);
    field.read_only = true;
    field.hide_on_create = true;
    field.hide_on_update = true;
    field.sortable = false;
    field.filterable = false;
    field.searchable = false;
    if let DeclaredKind::Many(many) = &declared.kind
        && many.mode == ManyMode::Tab
    {
        field.show_in_list = false;
        field.list_optional = false;
    }
    // A via field reads its first foreign key on the source, so it carries that key's gates.
    if let DeclaredKind::Via { path, .. } = &declared.kind
        && let Some(source) = path
            .first()
            .and_then(|fk| fields.iter().find(|field| field.name == fk.column))
    {
        field.read_gates.push(crate::schema::ReadGate {
            column: source.name.clone(),
            human_only: source.is_agent_hidden(),
            read_roles: source.read_roles.clone(),
        });
    }
    field
}

/// The field an `f.inline_related` declaration adds: written through the inline stages, never a
/// column, never listed, sorted, filtered or searched. Its child is resolved at boot.
fn inline_field(pending: &super::config::PendingInline) -> FieldDef {
    let mut field = FieldDef::new(pending.patch.name, FieldType::Inline(Box::new(pending.def.clone())));
    field.relation_derived = Some(crate::schema::RelationDerived::Inline);
    field.show_in_list = false;
    field.list_optional = false;
    pending.patch.apply(&mut field);
    field.show_in_list = false;
    field.list_optional = false;
    field.sortable = false;
    field.filterable = false;
    field.searchable = false;
    field.read_only = false;
    field.nullable = false;
    field.required = false;
    field
}

/// Resolves each inline field's child: its slug (`.target(..)` or the model's one resource) and,
/// without `.fields(..)`, the child's form fields. What can't be resolved stays empty; boot says
/// why.
fn link_inline(
    fields: &mut [FieldDef],
    target: &dyn Fn(TypeId) -> Option<(String, String)>,
    lookup: &dyn Fn(&str) -> Option<LinkedTarget>,
) {
    for field in fields.iter_mut() {
        let FieldType::Inline(def) = &mut field.kind else {
            continue;
        };
        let Some(model) = def.model else { continue };
        let slug = def.target.clone().or_else(|| target(model.id).map(|(slug, _)| slug));
        let Some(slug) = slug else { continue };
        if !def.declared_fields
            && let Some((_, child_fields)) = lookup(&slug)
        {
            let order_by = def.order_by.as_deref();
            def.fields = child_fields
                .iter()
                .filter(|child| {
                    child.name != model.key
                        && child.name != def.fk
                        && Some(child.name.as_str()) != order_by
                        && !child.computed
                        && !child.is_relation_derived()
                        && !child.read_only
                        && !child.is_stamped()
                        && child.server.is_none()
                        && (!child.hide_on_create || !child.hide_on_update)
                })
                .map(|child| child.name.clone())
                .collect();
        }
        def.child = slug;
    }
}

/// A related list as declared, resolved to the child's slug. A `.latest` or `.columns` of
/// a model other than the child's is kept as `refused`, which boot reports.
fn resolve_related(
    target: &dyn Fn(TypeId) -> Option<(String, String)>,
    pending: super::config::PendingRelated,
) -> crate::resource::RelatedList {
    let short = |name: &'static str| name.rsplit("::").next().unwrap_or(name);
    let slug = target(pending.model).map_or_else(|| pending.model_name.to_owned(), |(slug, _)| slug);
    let mut list = crate::resource::RelatedList::new(slug, pending.field);
    let child = short(pending.model_name);
    if let Some(latest) = pending.latest {
        if latest.model != pending.model {
            list.refused = Some(format!(
                "`.latest(..)` names a column of `{}`; give a column of `{child}`",
                short(latest.model_name)
            ));
        }
        list.latest = latest.names.first().map(|name| (*name).to_owned());
    }
    if let Some(columns) = pending.columns {
        if columns.model != pending.model && list.refused.is_none() {
            list.refused = Some(format!(
                "`.columns(..)` names columns of `{}`; give columns of `{child}`",
                short(columns.model_name)
            ));
        }
        list.columns = Some(columns.names.iter().map(|name| (*name).to_owned()).collect());
    }
    list.label = pending.label;
    // The id, the morph match and the static clause (its model checked like the columns').
    list.name = pending.name;
    if let Some((id, discriminator, value)) = pending.morph {
        list.tab = id;
        list.morph = Some(crate::resource::MorphTab {
            discriminator: discriminator.to_owned(),
            value,
        });
    }
    if let Some(through) = pending.through {
        let resource = target(through.model).map_or_else(|| through.model_name.to_owned(), |(slug, _)| slug);
        list.through = Some(crate::resource::Through {
            resource,
            field: through.through_fk.to_owned(),
            decl: through.decl,
        });
    }
    if let Some(filter) = pending.filter {
        if filter.model != pending.model && list.refused.is_none() {
            list.refused = Some(format!(
                "`.filter(..)` is a clause on `{}`; give one on `{child}`",
                short(filter.model_name)
            ));
        }
        match filter.expr {
            Ok(expr) => list.filter = Some(expr),
            Err(error) if list.refused.is_none() => list.refused = Some(format!("`.filter(..)`: {error}")),
            Err(_) => {}
        }
    }
    list
}

/// Links relation fields to their targets, once every resource's slug is known: a many field's
/// target resource and display field, and a via field's kind, labels and display hints (copied
/// from the target field). What can't be linked stays as built; boot's relation check says why.
fn link_relations(
    fields: &mut [FieldDef],
    decls: &[crate::relations::Declared],
    target: &dyn Fn(TypeId) -> Option<(String, String)>,
    lookup: &dyn Fn(&str) -> Option<LinkedTarget>,
) {
    use crate::relations::DeclaredKind;

    for declared in decls {
        let Some(field) = fields.iter_mut().find(|field| field.name == declared.field) else {
            continue;
        };
        let model = match &declared.kind {
            DeclaredKind::Via { column, .. } => column.model.id,
            DeclaredKind::Many(many) => many.relation.related.id,
            DeclaredKind::Count { .. } | DeclaredKind::Sum { .. } => continue,
        };
        let Some(slug) = declared.target.clone().or_else(|| target(model).map(|(slug, _)| slug)) else {
            continue;
        };
        let Some((display, target_fields)) = lookup(&slug) else {
            continue;
        };
        match (&declared.kind, &mut field.kind) {
            (DeclaredKind::Many(_), FieldType::Many(def)) => {
                def.target_resource = slug;
                def.display_field = display;
            }
            (DeclaredKind::Via { column, .. }, _) => {
                if let Some(source) = target_fields.iter().find(|source| source.name == column.column) {
                    field.kind = source.kind.clone();
                    field.option_labels.clone_from(&source.option_labels);
                    if field.display.is_none() {
                        field.display.clone_from(&source.display);
                    }
                }
            }
            _ => {}
        }
    }
}

/// Typed models for a resource file's after-hooks, read through the store's query constructor.
trait TypedHooks: Send + Sync {
    fn load<'a>(
        &'a self,
        ctx: &'a AdminContext,
        id: &'a str,
    ) -> BoxFuture<'a, BackroomResult<Option<Box<dyn Any + Send>>>>;

    fn after<'a>(
        &'a self,
        ctx: &'a AdminContext,
        event: WriteEvent<'a>,
        typed_before: Option<Box<dyn Any + Send>>,
    ) -> BoxFuture<'a, BackroomResult<()>>;
}

struct Typed<M: AdminModel> {
    store: Arc<ModelStore<M>>,
    after: Option<AfterFn<M>>,
    flags: Hooks,
    key: String,
}

impl<M: AdminModel> Typed<M> {
    async fn model(&self, ctx: &AdminContext, row: &serde_json::Value) -> BackroomResult<M> {
        let id = match row.get(&self.key) {
            Some(serde_json::Value::String(id)) => id.clone(),
            Some(other) => other.to_string(),
            None => return Err(BackroomError::NotFound),
        };
        self.store.typed_by_key(ctx, &id).await?.ok_or(BackroomError::NotFound)
    }
}

fn typed_before<M: 'static>(typed: Option<Box<dyn Any + Send>>) -> BackroomResult<M> {
    typed
        .and_then(|typed| typed.downcast::<M>().ok())
        .map(|typed| *typed)
        .ok_or_else(|| BackroomError::Internal("the hook's record before the write wasn't loaded".to_owned()))
}

impl<M: AdminModel> TypedHooks for Typed<M> {
    fn load<'a>(
        &'a self,
        ctx: &'a AdminContext,
        id: &'a str,
    ) -> BoxFuture<'a, BackroomResult<Option<Box<dyn Any + Send>>>> {
        Box::pin(async move {
            Ok(self
                .store
                .typed_by_key(ctx, id)
                .await?
                .map(|model| Box::new(model) as Box<dyn Any + Send>))
        })
    }

    fn after<'a>(
        &'a self,
        ctx: &'a AdminContext,
        event: WriteEvent<'a>,
        typed: Option<Box<dyn Any + Send>>,
    ) -> BoxFuture<'a, BackroomResult<()>> {
        Box::pin(async move {
            let Some(after_fn) = &self.after else {
                return Ok(());
            };
            match event {
                WriteEvent::Created { after } if self.flags.after_create => {
                    let record = self.model(ctx, after).await?;
                    after_fn(ctx, TypedEvent::Created(&record)).await
                }
                WriteEvent::Updated { after, .. } if self.flags.after_update => {
                    let before = typed_before::<M>(typed)?;
                    let record = self.model(ctx, after).await?;
                    after_fn(ctx, TypedEvent::Updated(&before, &record)).await
                }
                WriteEvent::Deleted { .. } if self.flags.after_delete => {
                    let before = typed_before::<M>(typed)?;
                    after_fn(ctx, TypedEvent::Deleted(&before)).await
                }
                WriteEvent::Attached {
                    parent, relation, keys, ..
                } if self.flags.after_attach => {
                    let record = self.model(ctx, parent).await?;
                    after_fn(ctx, TypedEvent::Attached(&record, relation, keys)).await
                }
                WriteEvent::Detached {
                    parent, relation, keys, ..
                } if self.flags.after_detach => {
                    let record = self.model(ctx, parent).await?;
                    after_fn(ctx, TypedEvent::Detached(&record, relation, keys)).await
                }
                _ => Ok(()),
            }
        })
    }
}

use std::any::Any;

use super::writes::{AfterFn, TypedEvent, ValidateFn};
use super::{Hooks, ValueFns, WriteEvent, WriteRows};

impl<M: AdminModel> Draft for DraftOf<M> {
    fn slug(&self) -> &str {
        &self.resource.slug
    }

    fn model_type(&self) -> TypeId {
        TypeId::of::<M>()
    }

    fn model_name(&self) -> &'static str {
        self.model_name
    }

    fn display_field(&self) -> &str {
        self.resource.title_field.as_deref().unwrap_or(&self.resource.id_field)
    }

    fn draft_fields(&self) -> &[FieldDef] {
        &self.resource.fields
    }

    fn table_identity(&self) -> Option<String> {
        Some(format!("{}:{}", M::META.connection.unwrap_or(""), M::META.table))
    }

    fn finish(self: Box<Self>, target: &dyn Fn(TypeId) -> Option<(String, String)>) -> Arc<dyn ErasedResource> {
        self.finish_linked(target, &|_| None)
    }

    fn finish_linked(
        mut self: Box<Self>,
        target: &dyn Fn(TypeId) -> Option<(String, String)>,
        lookup: &dyn Fn(&str) -> Option<LinkedTarget>,
    ) -> Arc<dyn ErasedResource> {
        link_relations(&mut self.resource.fields, &self.resource.relation_decls, target, lookup);
        link_inline(&mut self.resource.fields, target, lookup);
        let Self {
            mut resource,
            relations,
            related,
            rust_fields,
            writes: (create, update, delete),
            computed,
            after,
            soft_delete,
            ..
        } = *self;
        let trash_fields = rust_fields.clone();
        resource.related = related
            .into_iter()
            .map(|pending| resolve_related(target, pending))
            .collect();
        crate::resource::assign_tab_ids(&mut resource.related);
        // Each foreign key's storage kind, before its kind becomes `Relation`: search, filters, and
        // labels bind it strictly as that kind.
        let mut key_kinds = std::collections::BTreeMap::new();
        for (column, model) in relations {
            if let Some((slug, display)) = target(model)
                && let Some(field) = resource.fields.iter_mut().find(|field| field.name == column)
            {
                key_kinds.insert(column.clone(), field.kind.clone());
                field.kind = FieldType::Relation(RelationDef::new(slug, display));
            }
        }
        let store = ModelStore::<M>::derived(resource.fields.clone(), rust_fields, create, update, delete)
            .with_derived(
                resource.base_query.clone(),
                key_kinds,
                super::infer::column_kinds::<M>(),
                computed,
            );
        let store = Arc::new(match soft_delete {
            Some(column) => store.with_soft_deletes(column, &trash_fields),
            None => store,
        });
        let mut clauses: Vec<(String, &crate::security::FilterExpr)> = Vec::new();
        if let Some(base) = &resource.base_query {
            clauses.push(("base_query".to_owned(), base));
        }
        for view in &resource.views {
            if let crate::filters::ViewClause::Static(Some(Ok(clause))) = &view.clause {
                clauses.push((format!("view `{}`", view.name), clause));
            }
        }
        if let Some(defaults) = &resource.default_filters {
            clauses.push(("default_filters".to_owned(), defaults));
        }
        for (what, clause) in clauses {
            if clause.has_relative() && what == "base_query" {
                resource.config_errors.push(
                    "base_query: a day relative to today resolves on the panel clock and can't be used here; use a \
                     view, a named filter, a metric filter or a row tone"
                        .to_owned(),
                );
                continue;
            }
            // The default filters' own check names a relative day there.
            if clause.has_relative() && what == "default_filters" {
                continue;
            }
            // A relative day compiles as the literal it becomes on some day.
            let resolved;
            let clause = if clause.has_relative() {
                let fields = &resource.fields;
                resolved = crate::security::relative::resolve_with(
                    &|name: &str| fields.iter().find(|field| field.name == name).map(|field| &field.kind),
                    clause.clone(),
                    crate::security::relative::boot_day(),
                    &jiff::tz::TimeZone::UTC,
                );
                &resolved
            } else {
                clause
            };
            if let Err(error) = store.check_compiles(clause) {
                resource
                    .config_errors
                    .push(format!("{what} doesn't compile for the store: {error}"));
            }
        }
        let hooks = resource.hooks;
        // The relation hooks need the typed parent too.
        let relation_hooks = hooks.after_attach || hooks.after_detach;
        if hooks.after_create || hooks.after_update || hooks.after_delete || relation_hooks {
            resource.typed = Some(Arc::new(Typed {
                store: Arc::clone(&store),
                after,
                flags: resource.hooks,
                key: resource.id_field.clone(),
            }));
        }
        // The atomic handle, on the default connection only (named ones are LATER).
        if M::META.connection.is_none() {
            resource.atomic = Some(Arc::clone(&store) as Arc<dyn crate::resource::AtomicStore>);
        }
        resource.store = Some(store);
        Arc::new(resource)
    }
}

/// Why a derived resource's store doesn't do a write it otherwise would, decided when the model's
/// resource is built.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum WriteGap {
    /// Create, update and delete are off: the model lives on a named connection.
    NamedConnection {
        /// The connection.
        connection: &'static str,
    },
    /// Create is off: nothing fills this column.
    CreateColumn(super::CreateBlocker),
}

/// What a derived resource's policy decision reads besides the actor: the policy, the slug (for
/// logs), the column types (to check a `scope_with` clause) and the panel's admin roles.
struct Decide {
    policy: Arc<Policy<()>>,
    slug: String,
    columns: BTreeMap<String, FieldType>,
    admin_roles: Vec<String>,
}

/// The model behind a `#[derive(Admin)]` resource, for ejecting it into a resource file.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ModelInfo {
    /// The struct's name.
    pub name: &'static str,
    /// The module that defines it.
    pub module_path: &'static str,
    /// Column name → Rust field name.
    pub rust_fields: Vec<(&'static str, &'static str)>,
    /// Whether a resource file configures it.
    pub configured: bool,
}

/// A resource built from a model and its resource file.
struct DerivedResource {
    displays: Vec<crate::draft::Display>,
    slug: String,
    label: String,
    plural_label: String,
    id_field: String,
    icon: Option<String>,
    default_sort: Option<crate::resource::Sort>,
    then_sort: Vec<crate::resource::Sort>,
    per_page_options: Vec<u64>,
    group: Option<String>,
    nav_order: i32,
    in_navigation: bool,
    subtitle_field: Option<String>,
    globally_searchable: bool,
    preview_changes: bool,
    related: Vec<crate::resource::RelatedList>,
    metrics: Vec<crate::metric::MetricDef>,
    aggregates: crate::explore::AggregatesDef,
    title_field: Option<String>,
    fields: Vec<FieldDef>,
    store: Option<Arc<dyn ResourceStore>>,
    /// The same `ModelStore` as `store`, as an `AtomicStore`, on the default
    /// connection only.
    atomic: Option<Arc<dyn crate::resource::AtomicStore>>,
    actions: Vec<Arc<dyn ErasedAction>>,
    decide: Decide,
    /// Why a write the store would otherwise do is off.
    write_gaps: Vec<WriteGap>,
    owned_by: Option<super::config::OwnedBy>,
    declared: crate::tenancy::Declared,
    tenancy_cell: std::sync::OnceLock<Arc<crate::tenancy::Settled>>,
    access: Option<super::config::AccessHook>,
    model: ModelInfo,
    base_query: Option<crate::security::FilterExpr>,
    totals: crate::resource::Totals,
    list_columns: Option<Vec<String>>,
    row_buttons: Vec<crate::row_buttons::RowSlot>,
    row_button_look: crate::row_buttons::RowButtonLook,
    reorder: Vec<crate::reorder::Reorder>,
    list_shape: crate::list_shape::ListShape,
    export_columns: Option<Vec<String>>,
    agent_export_limit: Option<u64>,
    large_table: bool,
    has_access_hook: bool,
    /// Whether the resource declares its own `access` (an explanation records only that one).
    declares_access: bool,
    named_filters: Vec<crate::filters::FilterDef>,
    views: Vec<crate::filters::ViewDef>,
    badge: Option<crate::widget::Tone>,
    quick_filters: Option<Vec<String>>,
    default_filters: Option<crate::security::FilterExpr>,
    /// Each clause that doesn't compile for the store, reported at boot.
    config_errors: Vec<String>,
    value_fns: ValueFns,
    actor_keys: super::writes::ActorKeyFns,
    hooks: Hooks,
    validate: Option<ValidateFn>,
    before_save: Option<super::writes::BeforeSaveFn>,
    typed: Option<Arc<dyn TypedHooks>>,
    duplicate: Option<Vec<&'static str>>,
    field_links: Vec<crate::link::FieldLink>,
    relation_decls: Vec<crate::relations::Declared>,
    form_layout: crate::fields::layout::FormLayout,
    // Record widgets.
    record_widgets: Vec<Arc<dyn crate::record_widget::ErasedRecordWidget>>,
    // The record links.
    record_links: Vec<crate::link::RecordLink>,
    // The list widgets.
    list_widgets: Vec<crate::list_widget::ListWidget>,
    screens: crate::screens::ScreenDecl,
    transitions: Vec<crate::transitions::Transition>,
    /// The columns boot found bound on this table by any registration.
    protected: std::sync::OnceLock<Vec<String>>,
    import: Option<crate::import::ImportConfig>,
}

impl DerivedResource {
    /// The decision before the app's `access` hook: the owner column's refusal of a create, then
    /// the policy.
    fn decide_before_hook<T: Trace>(
        &self,
        ctx: &AdminContext,
        op: &Op,
        trace: &mut T,
    ) -> Result<Access, BackroomError> {
        // A create the owner column can't be stamped for is refused whatever allows it.
        if matches!(op, Op::Create)
            && let Some(owner) = &self.owned_by
        {
            let has_key = if ctx.is_symbolic() {
                ctx.actor.owner_id().is_some()
            } else {
                (owner.has_key)(&ctx.actor)
            };
            if !has_key {
                trace.decides(CheckKind::Policy, Verdict::Denied, || {
                    format!("`Create` on `{}` needs an owner key: the actor has none", self.slug)
                });
                return Err(BackroomError::Forbidden(crate::i18n::msg!("refusal.no_owner")));
            }
        }
        let decide = &self.decide;
        let env = crate::policy::Env {
            slug: &decide.slug,
            columns: Some(&decide.columns),
            symbolic: ctx.is_symbolic(),
        };
        Ok(decide
            .policy
            .decide_traced(&ctx.actor, op, &decide.admin_roles, &env, trace))
    }

    /// The app's `access` hook on `decided`, or `decided` without one.
    fn call_hook<'a>(
        &'a self,
        ctx: &'a AdminContext,
        op: Op,
        decided: Access,
    ) -> BoxFuture<'a, Result<Access, BackroomError>> {
        match &self.access {
            // A hook may read other resources, so it never sees the
            // hypothetical grant (which would read real rows as unrestricted).
            Some(hook) if ctx.is_symbolic() => {
                let (hook, concrete) = (Arc::clone(hook), ctx.concrete());
                Box::pin(async move { hook(&concrete, op, decided).await })
            }
            Some(hook) => hook(ctx, op, decided),
            None => Box::pin(async move { Ok(decided) }),
        }
    }
}

impl ErasedResource for DerivedResource {
    fn slug(&self) -> &str {
        &self.slug
    }

    fn label(&self) -> &str {
        &self.label
    }

    fn plural_label(&self) -> &str {
        &self.plural_label
    }

    fn id_field(&self) -> &str {
        &self.id_field
    }

    fn icon(&self) -> Option<&str> {
        self.icon.as_deref()
    }

    fn title_field(&self) -> Option<&str> {
        self.title_field.as_deref()
    }

    fn default_sort(&self) -> Option<crate::resource::Sort> {
        self.default_sort.clone()
    }

    fn default_sorts(&self) -> Vec<crate::resource::Sort> {
        self.default_sort.iter().chain(&self.then_sort).cloned().collect()
    }

    fn per_page_options(&self) -> &[u64] {
        &self.per_page_options
    }

    fn group(&self) -> Option<&str> {
        self.group.as_deref()
    }

    fn nav_order(&self) -> i32 {
        self.nav_order
    }

    fn display_in_navigation(&self) -> bool {
        self.in_navigation
    }

    fn subtitle_field(&self) -> Option<&str> {
        self.subtitle_field.as_deref()
    }

    fn globally_searchable(&self) -> bool {
        self.globally_searchable
    }

    fn preview_changes(&self) -> bool {
        self.preview_changes
    }

    fn related(&self) -> &[crate::resource::RelatedList] {
        &self.related
    }

    fn metrics(&self) -> &[crate::metric::MetricDef] {
        &self.metrics
    }

    fn aggregates(&self) -> &crate::explore::AggregatesDef {
        &self.aggregates
    }
    fn import_config(&self) -> Option<&crate::import::ImportConfig> {
        self.import.as_ref()
    }

    fn draft_displays(&self) -> &[crate::draft::Display] {
        &self.displays
    }
    fn fields(&self) -> &[FieldDef] {
        &self.fields
    }

    fn access<'a>(&'a self, ctx: &'a AdminContext, op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        match self.decide_before_hook(ctx, &op, &mut NoTrace) {
            Ok(decided) => self.call_hook(ctx, op, decided),
            Err(error) => Box::pin(async { Err(error) }),
        }
    }

    fn access_explained<'a>(
        &'a self,
        ctx: &'a AdminContext,
        op: Op,
        trace: &'a mut Explain,
    ) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async move {
            let decided = self.decide_before_hook(ctx, &op, trace)?;
            if self.access.is_none() {
                return Ok(decided);
            }
            if !self.declares_access {
                return self.call_hook(ctx, op, decided).await;
            }
            let policy = decided.clone();
            let hooked = self.call_hook(ctx, op.clone(), decided).await;
            crate::explain::hook_access(trace, &op, &policy, &hooked);
            hooked
        })
    }

    fn store(&self) -> &dyn ResourceStore {
        self.store.as_deref().expect("a finished resource has a store")
    }

    fn atomic_store(&self) -> Option<&dyn crate::resource::AtomicStore> {
        self.atomic.as_deref()
    }

    fn layout(&self) -> crate::fields::layout::FormLayout {
        self.form_layout.clone()
    }

    fn actions(&self) -> &[Arc<dyn ErasedAction>] {
        &self.actions
    }

    fn model_info(&self) -> Option<&ModelInfo> {
        Some(&self.model)
    }

    fn totals(&self) -> crate::resource::Totals {
        self.totals
    }

    fn list_columns(&self) -> Option<&[String]> {
        self.list_columns.as_deref()
    }

    fn row_buttons(&self) -> &[crate::row_buttons::RowSlot] {
        &self.row_buttons
    }

    fn row_button_look(&self) -> crate::row_buttons::RowButtonLook {
        self.row_button_look
    }

    fn reorders(&self) -> &[crate::reorder::Reorder] {
        &self.reorder
    }

    fn list_shape(&self) -> &crate::list_shape::ListShape {
        &self.list_shape
    }

    fn export_columns(&self) -> Option<&[String]> {
        self.export_columns.as_deref()
    }

    fn agent_export_limit(&self) -> Option<u64> {
        self.agent_export_limit
    }

    fn base_query(&self) -> Option<crate::security::FilterExpr> {
        self.base_query.clone()
    }

    fn large_table(&self) -> bool {
        self.large_table
    }

    fn has_access_hook(&self) -> bool {
        self.has_access_hook
    }

    fn write_gaps(&self) -> &[WriteGap] {
        &self.write_gaps
    }

    fn declared_tenancy(&self) -> crate::tenancy::Declared {
        self.declared.clone()
    }

    fn tenancy_cell(&self) -> Option<&std::sync::OnceLock<Arc<crate::tenancy::Settled>>> {
        Some(&self.tenancy_cell)
    }

    fn named_filters(&self) -> &[crate::filters::FilterDef] {
        &self.named_filters
    }

    fn views(&self) -> &[crate::filters::ViewDef] {
        &self.views
    }

    fn badge(&self) -> Option<crate::widget::Tone> {
        self.badge
    }

    fn quick_filters(&self) -> Option<&[String]> {
        self.quick_filters.as_deref()
    }

    fn default_filters(&self) -> Option<&crate::security::FilterExpr> {
        self.default_filters.as_ref()
    }

    fn config_error(&self) -> Option<&str> {
        self.config_errors.first().map(String::as_str)
    }

    fn check(&self, problems: &mut crate::boot::Problems) {
        for error in &self.config_errors {
            problems.push(crate::boot::codes::RESOURCE_CONFIG, error.as_str());
        }
    }

    fn actor_key(&self, field: &str) -> Option<crate::policy::ActorKeyFn> {
        self.actor_keys.get(field).copied()
    }

    fn value_fns(&self) -> &ValueFns {
        &self.value_fns
    }

    fn duplicate(&self) -> Option<&[&'static str]> {
        self.duplicate.as_deref()
    }

    fn field_links(&self) -> &[crate::link::FieldLink] {
        &self.field_links
    }

    fn record_widgets(&self) -> &[Arc<dyn crate::record_widget::ErasedRecordWidget>] {
        &self.record_widgets
    }

    fn list_widgets(&self) -> &[crate::list_widget::ListWidget] {
        &self.list_widgets
    }

    fn screens(&self) -> &crate::screens::ScreenDecl {
        &self.screens
    }

    fn transitions(&self) -> &[crate::transitions::Transition] {
        &self.transitions
    }

    fn protected_cell(&self) -> Option<&std::sync::OnceLock<Vec<String>>> {
        Some(&self.protected)
    }

    fn record_links(&self) -> &[crate::link::RecordLink] {
        &self.record_links
    }

    fn relation_decls(&self) -> &[crate::relations::Declared] {
        &self.relation_decls
    }

    fn hooks(&self) -> Hooks {
        self.hooks
    }

    fn validate_write<'a>(
        &'a self,
        ctx: &'a AdminContext,
        write: &'a WriteRows<'a>,
    ) -> BoxFuture<'a, BackroomResult<()>> {
        match &self.validate {
            Some(validate) => validate(ctx, write),
            None => Box::pin(async { Ok(()) }),
        }
    }

    fn has_before_save(&self) -> bool {
        self.before_save.is_some()
    }

    fn before_save_write<'a>(
        &'a self,
        ctx: &'a AdminContext,
        save: &'a mut crate::model_resource::SaveRows,
    ) -> BoxFuture<'a, BackroomResult<()>> {
        match &self.before_save {
            Some(before_save) => before_save(ctx, save),
            None => Box::pin(async { Ok(()) }),
        }
    }

    fn load_typed<'a>(
        &'a self,
        ctx: &'a AdminContext,
        id: &'a str,
    ) -> BoxFuture<'a, BackroomResult<Option<Box<dyn Any + Send>>>> {
        match &self.typed {
            Some(typed) => typed.load(ctx, id),
            None => Box::pin(async { Ok(None) }),
        }
    }

    fn after_write<'a>(
        &'a self,
        ctx: &'a AdminContext,
        event: WriteEvent<'a>,
        typed_before: Option<Box<dyn Any + Send>>,
    ) -> BoxFuture<'a, BackroomResult<()>> {
        match &self.typed {
            Some(typed) => typed.after(ctx, event, typed_before),
            None => Box::pin(async { Ok(()) }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::valid_json_path;

    #[test]
    fn json_path_grammar() {
        for good in ["color", "a->b", "tags[0]", "a_1->b2[3]->c"] {
            assert!(valid_json_path(good), "{good}");
        }
        for bad in ["", "->a", "a->", "a[]", "a[x]", "a.b", "a-b", "a->b c", "a'"] {
            assert!(!valid_json_path(bad), "{bad}");
        }
    }

    use super::build_draft;
    use crate::discovery::BuildContext;
    use crate::model_resource::Config;
    use crate::schema::SearchMode;
    use laravel::model::model;
    use laravel::time::Timestamp;

    #[model]
    #[derive(crate::Admin)]
    pub struct Probe {
        pub id: i64,
        pub name: String,
        pub secret: Option<String>,
        pub specs: Option<serde_json::Value>,
        pub stock: i64,
        pub flag: Option<bool>,
        pub created_at: Timestamp,
        pub updated_at: Timestamp,
    }

    fn build(configure: impl FnOnce(&mut Config<Probe>)) -> Result<Box<dyn super::Draft>, String> {
        let mut config = Config::<Probe>::default();
        configure(&mut config);
        build_draft::<Probe>(&BuildContext::default(), config)
    }

    fn error(configure: impl FnOnce(&mut Config<Probe>)) -> String {
        match build(configure) {
            Ok(_) => panic!("the build should fail"),
            Err(error) => error,
        }
    }

    #[test]
    fn computed_fields_read_only_declared_unredacted_columns() {
        let message = error(|c| {
            c.fields.field(Probe::secret).redact();
            c.fields
                .computed("hint", (Probe::secret,), |(secret,): (Option<String>,)| secret);
        });
        assert!(message.contains("write-only or redacted"), "{message}");
        let message = error(|c| {
            c.fields.computed("name", (Probe::stock,), |(stock,): (i64,)| stock);
        });
        assert!(message.contains("clashes with a column or field"), "{message}");
        let message = error(|c| {
            c.fields
                .computed("level", (Probe::stock,), |(stock,): (i64,)| stock)
                .sort_by((Probe::name,));
        });
        assert!(message.contains("sorts by `name`, which it doesn't read"), "{message}");
        let message = error(|c| {
            c.fields
                .computed("level", (Probe::stock,), |(stock,): (i64,)| stock)
                .search_in((Probe::name,));
        });
        assert!(message.contains("searches `name`, which it doesn't read"), "{message}");
    }

    #[test]
    fn list_columns_name_fields_once() {
        let message = error(|c| c.fields.list((Probe::name, "nope")));
        assert!(
            message.contains("`f.list` names `nope`, which isn't a field"),
            "{message}"
        );
        let message = error(|c| c.fields.list((Probe::name, Probe::name)));
        assert!(message.contains("names `name` twice"), "{message}");
    }

    #[test]
    fn labels_go_on_enums_and_paths_on_json() {
        let message = error(|c| {
            c.fields.field(Probe::name).labels([("a", "A")]);
        });
        assert!(
            message.contains("`.labels` goes on enum and boolean fields"),
            "{message}"
        );
        // A boolean's labels name `true` and `false`, each once.
        let message = error(|c| {
            c.fields.field(Probe::flag).labels([(None, "Unknown")]);
        });
        assert!(
            message.contains("`flag`: `.labels` names null, which isn't `true` or `false`"),
            "{message}"
        );
        let message = error(|c| {
            c.fields.field(Probe::flag).labels([(true, "On"), (true, "Yes")]);
        });
        assert!(message.contains("`flag`: `.labels` names `true` twice"), "{message}");
        let message = error(|c| {
            c.fields.field(Probe::flag).labels([(false, " ")]);
        });
        assert!(message.contains("`flag`: the label of `false` is empty"), "{message}");
        assert!(
            build(|c| {
                c.fields.field(Probe::flag).labels([(true, "On"), (false, "Off")]);
            })
            .is_ok()
        );
        let message = error(|c| {
            c.fields.field(Probe::name).sort_by_path(Probe::name, "a");
        });
        assert!(message.contains("needs a JSON column"), "{message}");
        let message = error(|c| {
            c.fields.field(Probe::name).sort_by_path(Probe::specs, "a b");
        });
        assert!(message.contains("must be keys"), "{message}");
        let message = error(|c| {
            c.fields.field(Probe::name).sort_by((Probe::secret,));
            c.fields.field(Probe::secret).redact();
        });
        assert!(message.contains("write-only or redacted"), "{message}");
    }

    #[test]
    fn the_large_table_preset_yields_to_explicit_settings_in_either_order() {
        for preset_first in [true, false] {
            let draft = build(|c| {
                if preset_first {
                    c.options.large_table();
                }
                c.options.search((Probe::name,));
                c.options.sortable((Probe::stock,));
                c.options.totals(crate::resource::Totals::Exact);
                if !preset_first {
                    c.options.large_table();
                }
                c.fields.field(Probe::name).search_mode(SearchMode::Prefix);
            })
            .expect("builds");
            let resource = draft.finish(&|_| None);
            let field = |name: &str| resource.field(name).expect(name).clone();
            assert!(field("name").searchable, "explicit search wins");
            assert!(!field("id").searchable);
            assert!(
                field("stock").sortable && !field("id").sortable,
                "explicit sortable wins"
            );
            assert_eq!(resource.totals(), crate::resource::Totals::Exact);
            assert!(!resource.globally_searchable());
        }
        let resource = build(|c| {
            c.options.large_table();
        })
        .expect("builds")
        .finish(&|_| None);
        assert_eq!(resource.totals(), crate::resource::Totals::UpTo(10_000));
        assert_eq!(resource.default_sort().map(|sort| sort.spec()), Some("-id".to_owned()));
        assert!(resource.fields().iter().all(|field| !field.searchable));
        assert!(resource.field("id").expect("id").sortable && !resource.field("stock").expect("stock").sortable);
    }

    #[test]
    fn redacted_fields_never_sort() {
        // Inference makes integers sortable; `.redact()` takes that back unless the file says so.
        let resource = build(|c| {
            c.fields.field(Probe::stock).redact();
        })
        .expect("builds")
        .finish(&|_| None);
        assert!(!resource.field("stock").expect("stock").sortable);
        let message = error(|c| {
            c.fields.field(Probe::stock).redact().sortable(true);
        });
        assert!(
            message.contains("sorts by `stock`, which is write-only or redacted"),
            "{message}"
        );
    }

    #[test]
    fn a_computed_name_is_declared_once() {
        let message = error(|c| {
            c.fields.computed("level", (Probe::stock,), |(stock,): (i64,)| stock);
            c.fields
                .computed("level", (Probe::stock,), |(stock,): (i64,)| stock * 2);
        });
        assert!(message.contains("`level` is declared twice"), "{message}");
    }

    fn shop(_: &crate::AdminContext, probe: crate::Picked<'_, Probe>) -> Option<crate::Link> {
        Some(crate::Link::external(format!(
            "https://shop.example.com/{}",
            probe.get(Probe::name)?
        )))
    }

    #[test]
    fn field_links_read_only_columns_their_readers_can_read() {
        let resource = build(|c| {
            c.fields.field(Probe::name).link(shop, (Probe::name, Probe::stock));
        })
        .expect("builds")
        .finish(&|_| None);
        let links = resource.field_links();
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].field(), "name");
        assert_eq!(links[0].columns(), ["name", "stock"]);

        let message = error(|c| {
            c.fields.field(Probe::name).link(shop, (Probe::name, Probe::secret));
            c.fields.field(Probe::secret).read_roles(["admin"]);
        });
        assert!(
            message.contains("field `name`") && message.contains("`secret`") && message.contains("read roles"),
            "{message}"
        );
        let message = error(|c| {
            c.fields.field(Probe::name).link(shop, Probe::secret);
            c.fields.field(Probe::secret).redact();
        });
        assert!(
            message.contains("field `name`") && message.contains("`secret`"),
            "{message}"
        );
        let message = error(|c| {
            c.fields.field(Probe::stock).human_only();
            c.fields.field(Probe::name).link(shop, Probe::stock);
        });
        assert!(message.contains("`stock`") && message.contains("agent"), "{message}");
        let message = error(|c| {
            c.fields.field(Probe::id).read_roles(["admin"]);
            c.fields.field(Probe::name).link(shop, Probe::name);
        });
        assert!(message.contains("the key `id`"), "{message}");
        let message = error(|c| {
            c.fields.field(Probe::name).link(shop, Probe::stock);
            c.fields.remove(Probe::stock);
        });
        assert!(
            message.contains("`stock`") && message.contains("isn't a field"),
            "{message}"
        );
        let message = error(|c| {
            c.fields.field(Probe::name).link(shop, Probe::name);
            c.fields.remove(Probe::name);
        });
        assert!(
            message.contains("`name`") && message.contains("isn't a field"),
            "{message}"
        );
    }

    #[test]
    fn computed_fields_are_optional_and_never_written() {
        let resource = build(|c| {
            c.fields
                .computed("level", (Probe::stock,), |(stock,): (i64,)| stock * 2);
        })
        .expect("builds")
        .finish(&|_| None);
        let level = resource.field("level").expect("level");
        assert!(level.computed && level.read_only && level.hide_on_create && level.hide_on_update);
        assert!(level.list_optional && !level.show_in_list);
        assert_eq!(level.kind, crate::schema::FieldType::Integer);
        assert_eq!(level.read_gates.len(), 1);
        assert!(resource.store().validate_fields(resource.fields()).is_ok());
    }
}
