//! QUARANTINE: every `#[doc(hidden)]` `laravel::model` hook `backroom` relies on lives here.
//!
//! `laravel-rust` is pinned to `=0.5.0`; if these internals change, only this file needs to
//! follow.

use laravel::db::Builder;
use laravel::model::{
    __delete, __method_id, __query, AnyRelation, ColumnsOf, CreateBuilder, Fill, FillValue, Model, UpdateBuilder,
};

/// A fresh query of `M` on the model's connection.
pub(crate) fn query<M: Model>() -> Builder<M> {
    __query()
}

/// Creates `M` from a typed fill input, running model hooks, `PasswordHash`, and `Encrypted`.
pub(crate) async fn create_fill<M: Model>(input: impl Fill<M>) -> laravel::Result<M> {
    CreateBuilder::<M>::new().fill(input).await
}

/// Updates `model` from a typed fill input, running model hooks.
pub(crate) async fn update_fill<M: Model>(model: &mut M, input: impl Fill<M>) -> laravel::Result<()> {
    UpdateBuilder::new(model).fill(input).await
}

/// A create or update a derived model's typed write function sets columns on.
pub trait Sink<M>: Sized {
    /// Sets `column` to `value`.
    #[must_use]
    fn set<C: ColumnsOf<M>, V: FillValue<C::Value>>(self, column: C, value: V) -> Self;
}

impl<M: Model> Sink<M> for CreateBuilder<M> {
    fn set<C: ColumnsOf<M>, V: FillValue<C::Value>>(self, column: C, value: V) -> Self {
        Self::set(self, column, value)
    }
}

impl<M: Model> Sink<M> for UpdateBuilder<'_, M> {
    fn set<C: ColumnsOf<M>, V: FillValue<C::Value>>(self, column: C, value: V) -> Self {
        Self::set(self, column, value)
    }
}

/// A create of `M`, set column by column.
#[track_caller]
pub(crate) fn create_builder<M: Model>() -> CreateBuilder<M> {
    CreateBuilder::new()
}

/// An update of `model`, set column by column.
pub(crate) fn update_builder<M: Model>(model: &mut M) -> UpdateBuilder<'_, M> {
    UpdateBuilder::new(model)
}

/// Deletes `model`, running its `deleting` hook and dispatching `Deleted`.
pub(crate) async fn delete<M: Model>(model: M) -> laravel::Result<()> {
    __delete(model).await
}

/// The framework's response for a guest: a redirect to the login page, or `401`.
pub(crate) fn unauthenticated() -> laravel::Error {
    laravel_http::auth::unauthenticated()
}

/// The ID of the request's user (session guard, remember-me cookie, or a request guard), as JSON.
///
/// `laravel::auth::user_id` is crate-private in `laravel-rust` 0.1.4 through 0.5.0; the same public function
/// lives in `laravel-rust-http` (exact-pinned), which owns the `Request` type `laravel`
/// re-exports.
pub(crate) async fn session_user_id(request: &laravel::http::Request) -> laravel::Result<Option<serde_json::Value>> {
    Ok(laravel_http::auth::user_id(request).await?.map(|(id, _column)| id))
}

/// The request user's key, `"{type}:{id}"` (`Identify::user_key`): a request-guard user's or the
/// session guard's, so users of two models with the same id differ.
pub(crate) async fn user_key(request: &laravel::http::Request) -> laravel::Result<Option<String>> {
    use laravel_http::http::identity::Identify;
    let registry = laravel::container::resolve::<laravel_http::auth::Registry>().await?;
    registry.user_key(request).await
}

/// A `#[belongs_to_many]` (or morph many-to-many) relation's static definition, as backroom reads
/// it at boot: the facts of laravel's hidden `AnyRelation` and `JoinTable`, copied out so nothing
/// else touches them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ManyFacts {
    /// The relation's name, such as `Article::tags`.
    pub(crate) name: &'static str,
    /// The join table.
    pub(crate) table: &'static str,
    /// The join table's column that holds the parent's key.
    pub(crate) parent_column: &'static str,
    /// The join table's column that holds the related model's key.
    pub(crate) related_column: &'static str,
    /// The join row's columns (none without a join row), with whether an insert must set each.
    pub(crate) columns: Vec<(&'static str, bool)>,
    /// The join row's insert and update timestamp columns.
    pub(crate) created_at: Option<&'static str>,
    pub(crate) updated_at: Option<&'static str>,
    /// Whether the join table is polymorphic (`#[morph_to_many]` / `#[morphed_by_many]`).
    pub(crate) morph: bool,
    /// Whether the relation has a `filter` option (an opaque `Condition`).
    pub(crate) filtered: bool,
}

/// The facts of the many-to-many relation whose generated method is `method`, or `None` when
/// `method` isn't a relation method `#[model]` generated on `M` (a closure, say), or isn't a
/// many-to-many one.
///
/// Verified against `laravel-rust` 0.1.5 through 0.5.0: `__method_id(&f)` is `TypeId::of::<F>()`; `#[model]`'s
/// `M::__relation(id)` returns `&&'static dyn AnyRelation<M, N>` as `&dyn Any` for each relation
/// method; `join_table()` is `Some` exactly for `#[belongs_to_many]`, `#[morph_to_many]` and
/// `#[morphed_by_many]`, whose `JoinTable.morph` is `Some` for the two morph kinds; `condition()` is
/// the `filter` option.
pub(crate) fn many_facts<M: Model, N: Model, F: 'static>(method: &F) -> Option<ManyFacts> {
    let relation = M::__relation(__method_id(method))?.downcast_ref::<&'static dyn AnyRelation<M, N>>()?;
    let join = relation.join_table()?;
    Some(ManyFacts {
        name: relation.name(),
        table: join.table,
        parent_column: join.parent_column,
        related_column: join.related_column,
        columns: join
            .columns
            .iter()
            .map(|column| (column.name, column.required))
            .collect(),
        created_at: join.created_at,
        updated_at: join.updated_at,
        morph: join.morph.is_some(),
        filtered: relation.condition().is_some(),
    })
}

/// Runs `work` with `language` as Laravel's, leaving the language of everything around it alone,
/// as Laravel does for one recipient's mail. It stays in the caller's database transaction, and
/// tasks and after-commit callbacks started inside keep `language`.
///
/// `laravel` keeps this private; `laravel-rust-http` re-exports it.
pub(crate) fn in_language<F: Future>(language: &str, work: F) -> impl Future<Output = F::Output> {
    use laravel_http::context::{Context, Internals};
    Context::expect("backroom")
        .with_locale(Some(language.to_owned()))
        .scope(work)
}

/// The files at the top of an embedded directory by name, as Laravel reads them: from the source
/// directory while `debug` is on and it exists.
pub(crate) fn embedded_files(
    directory: &laravel::embed::Embedded,
    debug: bool,
) -> Vec<(&'static str, std::borrow::Cow<'static, [u8]>)> {
    use laravel_http::embed::EmbeddedInternals;
    directory
        .files()
        .filter(|(name, _)| !name.contains('/'))
        .filter_map(|(name, _)| Some((name, directory.read(name, debug)?)))
        .collect()
}
