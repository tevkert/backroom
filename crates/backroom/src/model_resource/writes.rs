//! Server values and write hooks: what a resource file adds to the one write pipeline.
//!
//! * Server values (`default_with`, `set_on_create`, `set_on_save`, `slug_from`) are filled in by
//!   the kernel on every surface.
//! * Hooks (`validate`, `after_create`, `after_update`, `after_delete`, and the `after_attach` /
//!   `after_detach`) run inside the write's transaction, so their error rolls the write and its
//!   audit row back.

use std::collections::BTreeMap;
use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;

use laravel::model::Column;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::config::FieldPatch;
use crate::context::{AdminContext, BackroomError};
use crate::resource::Row;
use crate::schema::{ServerValue, WriteOp};

/// A server value's function: the value for the acting context.
pub type ValueFn = Arc<dyn Fn(&AdminContext) -> Value + Send + Sync>;

/// A resource's server-value functions, by field name.
pub type ValueFns = BTreeMap<String, ValueFn>;

/// What a server value's function may return for a column of type `T`: a `T`, an `Option<T>`
/// (`None` is `null`), or a `&str` for text columns.
///
/// On a nullable column `T` is already `Option<X>`, so write the `Option` yourself:
/// `|ctx| ctx.actor.user_key::<i64>()`, `|ctx| Some(ctx.actor.id.clone())`.
#[diagnostic::on_unimplemented(
    message = "a server value for a `{T}` column can't be a `{Self}`",
    note = "return a `{T}` or an `Option<{T}>`"
)]
pub trait ServerValueArg<T> {
    /// The JSON value.
    fn into_server_value(self) -> Value;
}

impl<T: Serialize> ServerValueArg<T> for T {
    fn into_server_value(self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

impl<T: Serialize> ServerValueArg<T> for Option<T> {
    fn into_server_value(self) -> Value {
        self.map_or(Value::Null, |value| serde_json::to_value(value).unwrap_or(Value::Null))
    }
}

impl ServerValueArg<String> for &str {
    fn into_server_value(self) -> Value {
        Value::String(self.to_owned())
    }
}

impl ServerValueArg<Option<String>> for &str {
    fn into_server_value(self) -> Value {
        Value::String(self.to_owned())
    }
}

/// The actor-key decoders of a resource, by field name.
pub type ActorKeyFns = BTreeMap<String, crate::policy::ActorKeyFn>;

/// A server value's function as a patch carries it.
#[derive(Clone)]
pub(crate) struct PatchValueFn(pub(crate) ValueFn);

impl fmt::Debug for PatchValueFn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ValueFn")
    }
}

impl<M, T> FieldPatch<'_, M, T> {
    fn server_value(self, server: ServerValue, value: Option<ValueFn>) -> Self {
        self.with(|patch| {
            if patch.server.is_some() {
                patch.server_twice = true;
            }
            patch.server = Some(server);
            patch.value_fn = value.map(PatchValueFn);
            patch.actor_key = None;
        })
    }

    fn actor_key(self, on: crate::schema::ActorKeyOn, overridable: bool) -> Self
    where
        T: DeserializeOwned + Serialize,
    {
        self.server_value(ServerValue::ActorKey { on, overridable }, None)
            .with(|patch| patch.actor_key = Some(crate::policy::actor_key::<T>))
    }

    /// On create, the actor's key (its owner's for a delegated agent) when the write
    /// leaves the field out; the caller may send another value under the usual write gate. A
    /// keyless actor gets `NULL` on an `Option` column and a `403` otherwise; a key that
    /// doesn't decode exactly as the column's type is a `403`.
    pub fn default_actor_key(self) -> Self
    where
        T: DeserializeOwned + Serialize,
    {
        self.actor_key(crate::schema::ActorKeyOn::Create, true)
    }

    /// The actor's key, set by the server on every create; nobody writes it. Keyless
    /// and undecodable keys as [`default_actor_key`](Self::default_actor_key).
    pub fn stamp_actor_on_create(self) -> Self
    where
        T: DeserializeOwned + Serialize,
    {
        self.actor_key(crate::schema::ActorKeyOn::Create, false)
    }

    /// The actor's key, set by the server on every create and update; nobody writes
    /// it.
    pub fn stamp_actor_on_save(self) -> Self
    where
        T: DeserializeOwned + Serialize,
    {
        self.actor_key(crate::schema::ActorKeyOn::Save, false)
    }

    /// Fills the field in on create when the write omits it, from the acting context, such as
    /// `|ctx| ctx.actor.user_key::<i64>()`. Actors may still send their own value.
    pub fn default_with<R, F>(self, value: F) -> Self
    where
        F: Fn(&AdminContext) -> R + Send + Sync + 'static,
        R: ServerValueArg<T>,
    {
        let value: ValueFn = Arc::new(move |ctx| value(ctx).into_server_value());
        self.server_value(ServerValue::DefaultWith, Some(value))
    }

    /// Sets the field on every create. Nobody writes it (sending it is a `403`); it stays
    /// readable under the usual rules.
    pub fn set_on_create<R, F>(self, value: F) -> Self
    where
        F: Fn(&AdminContext) -> R + Send + Sync + 'static,
        R: ServerValueArg<T>,
    {
        let value: ValueFn = Arc::new(move |ctx| value(ctx).into_server_value());
        self.server_value(ServerValue::SetOnCreate, Some(value))
    }

    /// Sets the field on every create and update. Nobody writes it.
    pub fn set_on_save<R, F>(self, value: F) -> Self
    where
        F: Fn(&AdminContext) -> R + Send + Sync + 'static,
        R: ServerValueArg<T>,
    {
        let value: ValueFn = Arc::new(move |ctx| value(ctx).into_server_value());
        self.server_value(ServerValue::SetOnSave, Some(value))
    }

    /// Generates the field on create from `source` with `Str::slug` when the write omits it or
    /// sends `null` or `""`. Never recomputed on update.
    pub fn slug_from<U>(self, source: Column<M, U>) -> Self {
        let source = source.name().to_owned();
        self.server_value(ServerValue::SlugFrom { source, ascii: false }, None)
    }

    /// [`slug_from`](Self::slug_from), transliterated to ASCII first.
    pub fn slug_from_ascii<U>(self, source: Column<M, U>) -> Self {
        let source = source.name().to_owned();
        self.server_value(ServerValue::SlugFrom { source, ascii: true }, None)
    }

    /// Hidden on the index, the detail page, and both forms. Presentation only: the field stays in
    /// the read schema and in API rows for actors who may read it.
    pub fn hidden(self) -> Self {
        self.hide_on_index().hide_on_detail().hide_on_create().hide_on_update()
    }
}

/// Whether column `c` read-covers field `f`: everyone who can read `f` can read `c` (`c` isn't
/// write-only or redacted, agents see it when they see `f`, and its read roles include `f`'s).
/// Since writing a readable field needs reading it, everyone who can write `f` can read `c` too.
pub(crate) fn read_covers(c: &crate::schema::FieldDef, f: &crate::schema::FieldDef) -> bool {
    !c.is_write_only()
        && !c.redact_in_audit
        && c.read_gates.is_empty()
        && (f.is_agent_hidden() || !c.is_agent_hidden())
        && (c.read_roles.is_empty()
            || (!f.read_roles.is_empty() && f.read_roles.iter().all(|role| c.read_roles.contains(role))))
}

/// Boot checks for server values and the declared field rules, naming the field and the fix.
pub(crate) fn check_config(res: &dyn crate::resource::ErasedResource, shaped: &[String]) -> Vec<String> {
    let mut problems = Vec::new();
    use crate::schema::{FieldType, Rule};

    let text = |kind: &FieldType| matches!(kind, FieldType::String | FieldType::Text);
    for action in res.actions().iter().filter(|action| {
        action.name().starts_with('@') && action.builtin().is_none() && action.import_stage().is_none()
    }) {
        problems.push(format!(
            "the action `{}`: names starting with `@` are the kernel's built-ins; rename it",
            action.name()
        ));
    }
    if res.store().soft_delete_column().is_some() {
        if let Some(Some(connection)) = res.store().db_connection() {
            let slug = res.slug();
            problems.push(format!(
                "`{slug}`: deleted records are restored and purged in the transaction that writes approvals and \
                 audit, but `{slug}` lives on the `{connection}` connection and the backroom tables on the default \
                 connection. Put the model on the default connection, or opt out with `o.hard_deletes()`."
            ));
        } else if !res.store().capabilities().delete {
            tracing::warn!(
                resource = res.slug(),
                "backroom: a soft-deleting resource whose store can't delete; its built-ins still restore and purge rows trashed elsewhere"
            );
        }
    }
    for field in res.fields() {
        // The shape's hint covers the rules of a field it refused (they're what it refused, or name
        // the shaped field); the server value and default checks are other causes.
        let refused = shaped.contains(&field.name);
        let one = || -> Result<(), String> {
            let name = &field.name;
            let fail = |message: String| Err(format!("field `{name}`: {message}"));
            if let Some(server) = &field.server {
                if field.default.is_some() {
                    return fail(format!("`default` and `{}` both fill it in; keep one", server.name()));
                }
                if server.is_stamp() && !field.write_roles.is_empty() {
                    return fail(format!(
                        "stamped fields aren't written by actors; drop `write_roles(..)` or `{}`",
                        server.name()
                    ));
                }
                match server {
                    ServerValue::SlugFrom { source, .. } => {
                        if !text(&field.kind) {
                            return fail("`slug_from` goes on a text field".to_owned());
                        }
                        let Some(from) = res.field(source) else {
                            return fail(format!(
                                "`slug_from` reads `{source}`, which isn't a field of this resource"
                            ));
                        };
                        if !text(&from.kind) || from.is_write_only() || from.redact_in_audit {
                            return fail(format!(
                                "`slug_from` needs a readable text source; `{source}` is not one (text, not write-only, not `redact()`)"
                            ));
                        }
                        if !read_covers(from, field) {
                            return fail(format!(
                                "everyone who can read it must be able to read `{source}`, which it's generated from; widen `{source}`'s read roles or drop its `.human_only()`"
                            ));
                        }
                    }
                    ServerValue::ActorKey { .. } => {
                        // A foreign key linked to a resource is a `Relation` by now; its column is a key
                        // (integer, UUID or string) like any other relation's.
                        if !matches!(
                            field.kind,
                            FieldType::Integer | FieldType::Uuid | FieldType::String | FieldType::Relation(_)
                        ) {
                            return fail(format!(
                                "`{}` goes on an integer, UUID or string key column",
                                server.name()
                            ));
                        }
                        if res.actor_key(name).is_none() {
                            return fail(format!("`{}` has no decoder", server.name()));
                        }
                    }
                    // A hand-written resource's tenant column: the kernel stamps it.
                    _ if !res.value_fns().contains_key(name) && res.kernel_stamped_tenant() != Some(name.as_str()) => {
                        return fail(format!("`{}` has no function", server.name()));
                    }
                    _ => {}
                }
            }
            if let Some(default) = &field.default
                && let Err(message) = crate::security::enforce::check_value(field, WriteOp::Create, default)
            {
                return fail(format!("its default doesn't fit: {message}"));
            }
            if res.title_field() == Some(name.as_str())
                && !field.show_in_list
                && field.hide_on_detail
                && field.hide_on_create
                && field.hide_on_update
            {
                return fail("the title field can't be `.hidden()`".to_owned());
            }
            for rule in field.rules.iter().filter(|_| !refused) {
                match &rule.rule {
                    Rule::Pattern { source, message } => {
                        if !text(&field.kind) {
                            return fail("`pattern` goes on text fields".to_owned());
                        }
                        if source.len() > 512 || crate::schema::rules::compiled(source).is_none() {
                            return fail(format!("the pattern `{source}` doesn't compile (or is over 512 bytes)"));
                        }
                        if !(1..=200).contains(&message.chars().count()) {
                            return fail("a pattern's message takes 1 to 200 characters".to_owned());
                        }
                    }
                    Rule::Url { schemes } => {
                        if !text(&field.kind) {
                            return fail("`url` goes on text fields".to_owned());
                        }
                        if schemes.is_empty()
                            || schemes
                                .iter()
                                .any(|scheme| scheme.is_empty() || scheme.chars().any(|c| !c.is_ascii_lowercase()))
                        {
                            return fail("`url_schemes` takes lowercase schemes, such as `[\"https\"]`".to_owned());
                        }
                    }
                    Rule::Unique { .. } | Rule::UniqueWithin { .. } => {
                        if !res.store().supports_filter_expr() || !res.store().capabilities().count {
                            return fail("`unique` needs a store that filters and counts".to_owned());
                        }
                        if matches!(field.kind, FieldType::Password | FieldType::RawJson | FieldType::Bool)
                            || field.kind.is_shaped()
                        {
                            return fail("`unique` doesn't go on password, JSON, or boolean fields".to_owned());
                        }
                        if let Rule::UniqueWithin { columns, .. } = &rule.rule {
                            if columns.is_empty() {
                                return fail("`unique_within` needs at least one column; use `unique`".to_owned());
                            }
                            for column in columns {
                                let Some(within) = res.field(column) else {
                                    return fail(format!("`unique_within` names `{column}`, which isn't a field"));
                                };
                                if matches!(within.kind, FieldType::Password | FieldType::RawJson | FieldType::Bool)
                                    || within.kind.is_shaped()
                                {
                                    return fail(format!(
                                        "`unique_within` can't name `{column}`: password, JSON, and boolean columns don't compare"
                                    ));
                                }
                                if within.is_write_only() || within.redact_in_audit {
                                    return fail(format!(
                                        "`unique_within` can't name `{column}` (write-only or `redact()`)"
                                    ));
                                }
                                if !read_covers(within, field) || !read_covers(field, within) {
                                    return fail(format!(
                                        "it and `{column}` must be readable by the same actors (`unique_within` checks them together)"
                                    ));
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(())
        };
        if let Err(problem) = one() {
            problems.push(problem);
        }
    }
    problems
}

impl<M> super::Options<M> {
    /// Keeps deleted records in trash, using `column` (a nullable timestamp) instead of the
    /// inferred `deleted_at`.
    pub fn soft_deletes(&mut self, column: Column<M, Option<laravel::time::Timestamp>>) -> &mut Self {
        self.soft_deletes = Some(column.name());
        self
    }

    /// Deletes records for good, even when the model has a `deleted_at` column.
    pub fn hard_deletes(&mut self) -> &mut Self {
        self.hard_deletes = true;
        self
    }

    /// Lets people start a new record from a copy of an existing one (`GET …/{id}/duplicate`).
    /// Keys, timestamps, the soft-delete column, write-only and unique fields, generated slugs,
    /// and fields the actor can't write are always left out.
    pub fn duplicate(&mut self) -> Duplicate<'_, M> {
        self.duplicate.get_or_insert_with(Vec::new);
        Duplicate { options: self }
    }
}

/// A resource's duplicate settings: `o.duplicate().except((Product::stock,))`.
pub struct Duplicate<'a, M> {
    options: &'a mut super::Options<M>,
}

impl<M> Duplicate<'_, M> {
    /// Leaves `columns` out of the copy too.
    pub fn except(self, columns: impl super::IntoColumns<M>) -> Self {
        self.options
            .duplicate
            .get_or_insert_with(Vec::new)
            .extend(columns.column_names());
        self
    }
}

/// Which write hooks a resource declares (`#[backroom::resource]` records them).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Hooks {
    /// `validate`.
    pub validate: bool,
    /// `after_create`.
    pub after_create: bool,
    /// `after_update`.
    pub after_update: bool,
    /// `after_delete`.
    pub after_delete: bool,
    /// `after_attach`.
    pub after_attach: bool,
    /// `after_detach`.
    pub after_detach: bool,
    /// `before_save`.
    pub before_save: bool,
}

impl Hooks {
    /// No hooks.
    pub const NONE: Self = Self {
        validate: false,
        after_create: false,
        after_update: false,
        after_delete: false,
        after_attach: false,
        after_detach: false,
        before_save: false,
    };

    /// The declared hooks' names, for `inspect`.
    pub fn names(self) -> Vec<&'static str> {
        [
            (self.before_save, "before_save"),
            (self.validate, "validate"),
            (self.after_create, "after_create"),
            (self.after_update, "after_update"),
            (self.after_delete, "after_delete"),
            (self.after_attach, "after_attach"),
            (self.after_detach, "after_detach"),
        ]
        .into_iter()
        .filter_map(|(declared, name)| declared.then_some(name))
        .collect()
    }
}

/// A finished write of model `M`, for the typed after-hooks.
pub(crate) enum TypedEvent<'a, M> {
    Created(&'a M),
    Updated(&'a M, &'a M),
    Deleted(&'a M),
    /// Links were attached to the parent through `relation`.
    Attached(&'a M, &'a str, &'a [Value]),
    /// Links were detached from the parent through `relation`.
    Detached(&'a M, &'a str, &'a [Value]),
}

/// The erased `validate` hook.
pub(crate) type ValidateFn = Arc<
    dyn for<'a> Fn(&'a AdminContext, &'a WriteRows<'a>) -> BoxFuture<'a, crate::context::BackroomResult<()>>
        + Send
        + Sync,
>;

/// The erased `before_save` hook.
pub(crate) type BeforeSaveFn = Arc<
    dyn for<'a> Fn(&'a AdminContext, &'a mut SaveRows) -> BoxFuture<'a, crate::context::BackroomResult<()>>
        + Send
        + Sync,
>;

/// The erased typed after-hooks of model `M`.
pub(crate) type AfterFn<M> = Arc<
    dyn for<'a> Fn(&'a AdminContext, TypedEvent<'a, M>) -> BoxFuture<'a, crate::context::BackroomResult<()>>
        + Send
        + Sync,
>;

/// A resource file's declared hooks, erased.
pub(crate) struct HookFns<M> {
    pub(crate) flags: Hooks,
    pub(crate) validate: Option<ValidateFn>,
    pub(crate) before_save: Option<BeforeSaveFn>,
    pub(crate) after: Option<AfterFn<M>>,
}

impl<M> Default for HookFns<M> {
    fn default() -> Self {
        Self {
            flags: Hooks::NONE,
            validate: None,
            before_save: None,
            after: None,
        }
    }
}

impl<M: super::AdminModel> HookFns<M> {
    /// The hooks `M`'s resource file for marker `P` declares (`#[backroom::resource]` records
    /// which); undeclared hooks cost nothing at run time.
    pub(crate) fn of_resource<P: crate::panels::PanelMarker>() -> Self
    where
        M: super::ModelResource<P>,
    {
        let flags = <M as super::ModelResource<P>>::__BACKROOM_HOOKS;
        let validate: Option<ValidateFn> = flags.validate.then(|| {
            let validate: ValidateFn = Arc::new(|ctx, rows| {
                Box::pin(async move {
                    let write = Write::<M>::new(*rows);
                    <M as super::ModelResource<P>>::validate(ctx, &write).await
                })
            });
            validate
        });
        let before_save: Option<BeforeSaveFn> = flags.before_save.then(|| {
            let before_save: BeforeSaveFn = Arc::new(|ctx, rows| {
                Box::pin(async move {
                    let mut save = Save::<M>::new(rows);
                    <M as super::ModelResource<P>>::before_save(ctx, &mut save).await
                })
            });
            before_save
        });
        let any_after =
            flags.after_create || flags.after_update || flags.after_delete || flags.after_attach || flags.after_detach;
        let after: Option<AfterFn<M>> = any_after.then(|| {
            let after: AfterFn<M> = Arc::new(|ctx, event| {
                Box::pin(async move {
                    match event {
                        TypedEvent::Created(record) => <M as super::ModelResource<P>>::after_create(ctx, record).await,
                        TypedEvent::Updated(before, after) => {
                            <M as super::ModelResource<P>>::after_update(ctx, before, after).await
                        }
                        TypedEvent::Deleted(record) => <M as super::ModelResource<P>>::after_delete(ctx, record).await,
                        TypedEvent::Attached(parent, relation, keys) => {
                            <M as super::ModelResource<P>>::after_attach(ctx, parent, relation, keys).await
                        }
                        TypedEvent::Detached(parent, relation, keys) => {
                            <M as super::ModelResource<P>>::after_detach(ctx, parent, relation, keys).await
                        }
                    }
                })
            });
            after
        });
        Self {
            flags,
            validate,
            before_save,
            after,
        }
    }
}

use futures::future::BoxFuture;

/// A write as JSON rows: what the actor sent, the values the record will have, and the row
/// before an update.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct WriteRows<'a> {
    /// Create or update.
    pub op: WriteOp,
    /// The keys the actor sent (after the kernel's checks).
    pub submitted: &'a Row,
    /// The values the record will have: submitted keys, server values, and (on update) the row
    /// before.
    pub effective: &'a Row,
    /// The row before an update.
    pub before: Option<&'a Value>,
    /// The inline child rows the write leaves, by inline field (`None`: it carries none).
    pub(crate) children: Option<&'a InlineDrafts>,
}

impl<'a> WriteRows<'a> {
    /// The rows of a write without inline child rows.
    pub(crate) const fn plain(op: WriteOp, submitted: &'a Row, effective: &'a Row, before: Option<&'a Value>) -> Self {
        Self {
            op,
            submitted,
            effective,
            before,
            children: None,
        }
    }

    /// The child rows the write leaves for the inline field `field`, in their new order, with
    /// their effective values: `None` when the write doesn't carry that field.
    pub fn children(&self, field: &str) -> Option<&'a [Row]> {
        self.children?.field(field)
    }
}

/// The checked child rows an inline write leaves, by inline field: each row's effective values
/// (stored values, the changes sent and what the child's own `before_save` set) in the set's new
/// order. Rows the write deletes aren't in it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InlineDrafts {
    sets: Vec<DraftSet>,
}

/// One inline field's rows in [`InlineDrafts`].
#[derive(Clone, Debug, PartialEq)]
struct DraftSet {
    field: String,
    model: Option<std::any::TypeId>,
    rows: Vec<Row>,
    before: Vec<Option<Row>>,
    removed: usize,
}

impl InlineDrafts {
    /// Adds the rows of the inline field `field` over child model `model`: each row's effective
    /// values and its stored row (`None` for a new row), and how many rows the write deletes.
    pub(crate) fn push(
        &mut self,
        field: &str,
        model: Option<std::any::TypeId>,
        rows: Vec<(Row, Option<Row>)>,
        removed: usize,
    ) {
        let (rows, before) = rows.into_iter().unzip();
        self.sets.push(DraftSet {
            field: field.to_owned(),
            model,
            rows,
            before,
            removed,
        });
    }

    /// The rows of the inline field `field`.
    pub fn field(&self, field: &str) -> Option<&[Row]> {
        self.sets
            .iter()
            .find(|set| set.field == field)
            .map(|set| set.rows.as_slice())
    }

    fn of<C: 'static>(&self) -> Option<&DraftSet> {
        let model = std::any::TypeId::of::<C>();
        self.sets.iter().find(|set| set.model == Some(model))
    }
}

/// The child rows of model `C` that a write leaves, as its parent's hooks see them
/// ([`Save::children`], [`Write::children`]): in their new order, each checked up to and
/// including the child's own `before_save`. The child's record rules and `validate` run when the
/// rows are written, and a failure there rolls the whole write back.
pub struct Children<'a, C> {
    set: &'a DraftSet,
    _model: PhantomData<fn() -> C>,
}

impl<C> fmt::Debug for Children<'_, C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Children")
            .field("rows", &self.set.rows)
            .field("removed", &self.set.removed)
            .finish()
    }
}

impl<'a, C> Children<'a, C> {
    /// The rows, in their new order.
    pub fn iter(&self) -> impl Iterator<Item = ChildDraft<'a, C>> + 'a {
        let set = self.set;
        set.rows.iter().zip(&set.before).map(|(row, before)| ChildDraft {
            row,
            before: before.as_ref(),
            _model: PhantomData,
        })
    }

    /// How many rows the write leaves.
    pub fn len(&self) -> usize {
        self.set.rows.len()
    }

    /// Whether the write leaves no rows.
    pub fn is_empty(&self) -> bool {
        self.set.rows.is_empty()
    }

    /// How many stored rows the write deletes.
    pub const fn removed(&self) -> usize {
        self.set.removed
    }

    /// The rows as JSON objects.
    pub fn rows(&self) -> &'a [Row] {
        &self.set.rows
    }
}

/// One child row a write leaves ([`Children`]), typed by the child's columns.
pub struct ChildDraft<'a, C> {
    row: &'a Row,
    before: Option<&'a Row>,
    _model: PhantomData<fn() -> C>,
}

impl<C> fmt::Debug for ChildDraft<'_, C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.row.fmt(f)
    }
}

impl<C> ChildDraft<'_, C> {
    /// The column's effective value. A new row of a new parent has no foreign key yet (`None`).
    /// For a nullable column `T` is `Option<X>`, so `.flatten()` it.
    pub fn get<T: DeserializeOwned>(&self, column: Column<C, T>) -> Option<T> {
        decode(self.row.get(column.name()))
    }

    /// The column's stored value (`None` for a new row).
    pub fn old<T: DeserializeOwned>(&self, column: Column<C, T>) -> Option<T> {
        decode(self.before?.get(column.name()))
    }

    /// Whether the row is new.
    pub const fn is_new(&self) -> bool {
        self.before.is_none()
    }

    /// Whether the write changes the column: a new row's has a value, a stored row's differs.
    pub fn changed<T>(&self, column: Column<C, T>) -> bool {
        let after = self.row.get(column.name()).unwrap_or(&Value::Null);
        match self.before {
            Some(before) => before.get(column.name()).unwrap_or(&Value::Null) != after,
            None => !after.is_null(),
        }
    }

    /// The row as a JSON object.
    pub const fn row(&self) -> &Row {
        self.row
    }
}

/// A finished write, for a hand-written resource's `after_write`.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub enum WriteEvent<'a> {
    /// A record was created.
    Created {
        /// The new row.
        after: &'a Value,
    },
    /// A record was updated.
    Updated {
        /// The row before.
        before: &'a Value,
        /// The row after.
        after: &'a Value,
    },
    /// A record was deleted (moved to trash, on a soft-deleting resource).
    Deleted {
        /// The row before.
        before: &'a Value,
    },
    /// Links were attached through a many relation of the record, inside the write's
    /// transaction. A retried root runs it again, so external effects belong in
    /// `laravel::db::after_commit`.
    Attached {
        /// The parent's state row.
        parent: &'a Value,
        /// The parent's key.
        id: &'a str,
        /// The many field.
        relation: &'a str,
        /// The target keys actually attached.
        keys: &'a [Value],
    },
    /// Links were detached through a many relation of the record (as
    /// [`Attached`](Self::Attached)).
    Detached {
        /// The parent's state row.
        parent: &'a Value,
        /// The parent's key.
        id: &'a str,
        /// The many field.
        relation: &'a str,
        /// The target keys actually detached.
        keys: &'a [Value],
    },
}

/// A write a resource file's `validate` hook checks, typed by the model's columns.
pub struct Write<'a, M> {
    rows: WriteRows<'a>,
    _model: PhantomData<fn() -> M>,
}

impl<M> fmt::Debug for Write<'_, M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.rows.fmt(f)
    }
}

impl<'a, M> Write<'a, M> {
    /// A typed view of `rows`.
    pub const fn new(rows: WriteRows<'a>) -> Self {
        Self {
            rows,
            _model: PhantomData,
        }
    }

    /// Create or update.
    pub const fn op(&self) -> WriteOp {
        self.rows.op
    }

    /// The column's effective value: sent, else set by the server, else (update) unchanged. For a
    /// nullable column `T` is `Option<X>`, so `.flatten()` it.
    pub fn get<T: DeserializeOwned>(&self, column: Column<M, T>) -> Option<T> {
        decode(self.rows.effective.get(column.name()))
    }

    /// The column's value before the write: `None` on create, the stored row's value on
    /// update. [`get`](Self::get) is the value after it. For a nullable column `T` is `Option<X>`.
    pub fn old<T: DeserializeOwned>(&self, column: Column<M, T>) -> Option<T> {
        decode(self.rows.before?.get(column.name()))
    }

    /// The value the actor sent for the column, if any.
    pub fn submitted<T: DeserializeOwned>(&self, column: Column<M, T>) -> Option<T> {
        decode(self.rows.submitted.get(column.name()))
    }

    /// Whether the write changes the column: on update, its effective value differs from the
    /// row before; on create, it has a value.
    pub fn changed<T>(&self, column: Column<M, T>) -> bool {
        let after = self.rows.effective.get(column.name()).unwrap_or(&Value::Null);
        match self.rows.before {
            Some(before) => before.get(column.name()).unwrap_or(&Value::Null) != after,
            None => !after.is_null(),
        }
    }

    /// The row before an update (`None` on create).
    pub fn before(&self) -> Option<crate::link::Picked<'a, M>> {
        self.rows
            .before
            .and_then(Value::as_object)
            .map(crate::link::Picked::new)
    }

    /// The child rows of model `C` the write leaves, through the parent's inline field over `C`:
    /// `None` when the write doesn't carry them (see [`Children`]).
    pub fn children<C: 'static>(&self) -> Option<Children<'a, C>> {
        self.rows.children?.of::<C>().map(|set| Children {
            set,
            _model: PhantomData,
        })
    }

    /// The JSON rows.
    pub const fn rows(&self) -> WriteRows<'a> {
        self.rows
    }
}

/// A create or update as its `before_save` hook sees it: the rows of [`WriteRows`], and the values
/// the hook sets. Each value set goes into the write and into the effective row, before the
/// kernel's checks of server values, rules and the `validate` hook.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct SaveRows {
    op: WriteOp,
    submitted: Row,
    effective: Row,
    before: Option<Value>,
    set: Row,
    dry_run: bool,
    children: Option<Arc<InlineDrafts>>,
}

impl SaveRows {
    /// The rows of a write about to run its hook, with the inline child rows it carries.
    pub(crate) fn new(
        op: WriteOp,
        submitted: &Row,
        effective: &Row,
        before: Option<&Value>,
        dry_run: bool,
        children: Option<Arc<InlineDrafts>>,
    ) -> Self {
        Self {
            op,
            submitted: submitted.clone(),
            effective: effective.clone(),
            before: before.cloned(),
            set: Row::new(),
            dry_run,
            children,
        }
    }

    /// The child rows the write leaves for the inline field `field` (see [`WriteRows::children`]).
    pub fn children(&self, field: &str) -> Option<&[Row]> {
        self.children.as_deref()?.field(field)
    }

    /// Create or update.
    pub const fn op(&self) -> WriteOp {
        self.op
    }

    /// The keys the actor sent (after the kernel's checks).
    pub const fn submitted(&self) -> &Row {
        &self.submitted
    }

    /// The values the record will have: submitted keys, server values, what the hook set so far,
    /// and (on update) the row before.
    pub const fn effective(&self) -> &Row {
        &self.effective
    }

    /// The row before an update.
    pub const fn before(&self) -> Option<&Value> {
        self.before.as_ref()
    }

    /// The effective value of `name`.
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.effective.get(name)
    }

    /// Sets the column `name` to `value`, in the write and in the effective row.
    pub fn set(&mut self, name: impl Into<String>, value: Value) {
        let name = name.into();
        self.effective.insert(name.clone(), value.clone());
        self.set.insert(name, value);
    }

    /// Whether this is a dry run (it rolls back; skip work only a real write needs).
    pub const fn dry_run(&self) -> bool {
        self.dry_run
    }

    /// The values the hook set, by column, in the order it first set them.
    pub(crate) fn into_set(self) -> Row {
        self.set
    }

    /// The rows as [`WriteRows`].
    pub fn rows(&self) -> WriteRows<'_> {
        WriteRows {
            op: self.op,
            submitted: &self.submitted,
            effective: &self.effective,
            before: self.before.as_ref(),
            children: self.children.as_deref(),
        }
    }
}

/// A write a resource file's `before_save` hook completes, typed by the model's columns: read as
/// [`Write`] reads, and [`set`](Self::set) derived columns.
pub struct Save<'a, M> {
    rows: &'a mut SaveRows,
    _model: PhantomData<fn() -> M>,
}

impl<M> fmt::Debug for Save<'_, M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.rows.fmt(f)
    }
}

impl<'a, M> Save<'a, M> {
    /// A typed view of `rows`.
    pub fn new(rows: &'a mut SaveRows) -> Self {
        Self {
            rows,
            _model: PhantomData,
        }
    }

    /// Create or update.
    pub const fn op(&self) -> WriteOp {
        self.rows.op
    }

    /// The column's effective value, including what this hook already set (as [`Write::get`]).
    pub fn get<T: DeserializeOwned>(&self, column: Column<M, T>) -> Option<T> {
        decode(self.rows.effective.get(column.name()))
    }

    /// The column's value before the write (`None` on create).
    pub fn old<T: DeserializeOwned>(&self, column: Column<M, T>) -> Option<T> {
        decode(self.rows.before.as_ref()?.get(column.name()))
    }

    /// The value the actor sent for the column, if any.
    pub fn submitted<T: DeserializeOwned>(&self, column: Column<M, T>) -> Option<T> {
        decode(self.rows.submitted.get(column.name()))
    }

    /// Whether the write changes the column (as [`Write::changed`]), counting what this hook set.
    pub fn changed<T>(&self, column: Column<M, T>) -> bool {
        let after = self.rows.effective.get(column.name()).unwrap_or(&Value::Null);
        match &self.rows.before {
            Some(before) => before.get(column.name()).unwrap_or(&Value::Null) != after,
            None => !after.is_null(),
        }
    }

    /// The row before an update (`None` on create).
    pub fn before(&self) -> Option<crate::link::Picked<'_, M>> {
        self.rows
            .before
            .as_ref()
            .and_then(Value::as_object)
            .map(crate::link::Picked::new)
    }

    /// Sets the column: the write stores it, and every later check (server values' types and
    /// rules, record rules, `validate`) sees it. For a nullable column, pass the value or `None`.
    pub fn set<T>(&mut self, column: Column<M, T>, value: impl crate::policy::ColumnArg<T>) {
        self.rows.set(column.name(), value.into_json());
    }

    /// Whether this is a dry run: it rolls back, so skip only work a real write needs (a costly
    /// lookup the preview can do without).
    pub const fn dry_run(&self) -> bool {
        self.rows.dry_run
    }

    /// The child rows of model `C` the write leaves, through this resource's inline field over
    /// `C`: `None` when the write doesn't carry them (an edit of other fields, an inline list
    /// edit). Derive parent totals from them, and keep the old value on `None`. See [`Children`].
    pub fn children<C: 'static>(&self) -> Option<Children<'_, C>> {
        self.rows.children.as_deref()?.of::<C>().map(|set| Children {
            set,
            _model: PhantomData,
        })
    }

    /// The JSON rows.
    pub const fn rows(&self) -> &SaveRows {
        self.rows
    }
}

fn decode<T: DeserializeOwned>(value: Option<&Value>) -> Option<T> {
    serde_json::from_value(value?.clone()).ok()
}

/// A validation refusal from a `validate` hook: field messages, or one for the whole record.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Invalid {
    message: Option<String>,
    fields: BTreeMap<String, Vec<crate::i18n::Text>>,
}

impl Invalid {
    /// A message on `column`.
    pub fn field<M, T>(column: Column<M, T>, message: impl Into<String>) -> Self {
        Self::default().and(column, message)
    }

    /// Adds a message on `column`.
    #[must_use]
    pub fn and<M, T>(mut self, column: Column<M, T>, message: impl Into<String>) -> Self {
        self.fields
            .entry(column.name().to_owned())
            .or_default()
            .push(message.into().into());
        self
    }

    /// A message about the whole record.
    pub fn record(message: impl Into<String>) -> Self {
        Self {
            message: Some(message.into()),
            fields: BTreeMap::new(),
        }
    }
}

impl From<Invalid> for BackroomError {
    fn from(invalid: Invalid) -> Self {
        Self::Validation {
            message: invalid
                .message
                .unwrap_or_else(|| "The given data was invalid.".to_owned())
                .into(),
            fields: invalid.fields,
        }
    }
}
