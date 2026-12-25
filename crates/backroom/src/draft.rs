//! Read-only, declared inputs to form callbacks.
use crate::model_resource::ComputedReads;
use crate::provider::{MAX_CHOICES, Offered};
use crate::resource::ErasedResource;
use crate::schema::{FieldDef, FieldType, WriteOp};
use crate::{AdminContext, BackroomError, PanelRuntime, Result};
use futures::future::BoxFuture;
use laravel::model::Column;
use serde_json::{Map, Value};
use std::{
    any::TypeId,
    collections::{BTreeMap, BTreeSet},
    future::Future,
    sync::Arc,
};

/// Only the values declared by one form callback. Values in an unfinished draft can be absent.
pub struct DraftValues {
    values: Map<String, Value>,
    pub(crate) lines: BTreeMap<String, Vec<Self>>,
    day: jiff::civil::Date,
}

impl DraftValues {
    /// Decode one declared column. Missing, undeclared and undecodable values yield none.
    pub fn get<M, T: serde::de::DeserializeOwned>(&self, column: Column<M, T>) -> Option<T> {
        serde_json::from_value(self.values.get(column.name())?.clone()).ok()
    }
    /// The proposed rows of a declared inline field, in form order.
    pub fn rows(&self, name: &str) -> &[Self] {
        self.lines.get(name).map_or(&[], Vec::as_slice)
    }
    /// The panel day captured for this attempt.
    pub const fn today(&self) -> jiff::civil::Date {
        self.day
    }

    pub(crate) fn project(ctx: &AdminContext, reads: &[&str], values: &Map<String, Value>) -> Self {
        Self {
            values: reads
                .iter()
                .filter_map(|&n| Some((n.into(), values.get(n)?.clone())))
                .collect(),
            lines: BTreeMap::new(),
            day: ctx.today(),
        }
    }
}

/// Read-only choices for a particular draft. Perform only scoped reads, without locks or side effects.
pub trait DependentOptionsProvider<'a, T>: Send + Sync + 'static {
    /// The label shown to the user.
    type Label: Into<String>;
    /// The read operation.
    type Future: Future<Output = Result<Vec<(T, Self::Label)>>> + Send + 'a;
    /// Provide at most 200 distinct choices.
    fn provide(&self, ctx: &'a AdminContext, draft: &'a DraftValues) -> Self::Future;
}

impl<'a, F, Fut, T, L> DependentOptionsProvider<'a, T> for F
where
    F: Fn(&'a AdminContext, &'a DraftValues) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<Vec<(T, L)>>> + Send + 'a,
    L: Into<String>,
{
    type Label = L;
    type Future = Fut;
    fn provide(&self, c: &'a AdminContext, d: &'a DraftValues) -> Fut {
        self(c, d)
    }
}

/// A read-only calculation on the declared columns. Return none if the draft is incomplete.
pub trait DraftEvaluator<'a>: Send + Sync + 'static {
    /// The read operation.
    type Future: Future<Output = Result<Option<String>>> + Send + 'a;
    /// Compute plain text without side effects or locking reads.
    fn evaluate(&self, ctx: &'a AdminContext, draft: &'a DraftValues) -> Self::Future;
}
impl<'a, F, Fut> DraftEvaluator<'a> for F
where
    F: Fn(&'a AdminContext, &'a DraftValues) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<Option<String>>> + Send + 'a,
{
    type Future = Fut;
    fn evaluate(&self, c: &'a AdminContext, d: &'a DraftValues) -> Fut {
        self(c, d)
    }
}
type Callback<T> = dyn for<'a> Fn(&'a AdminContext, &'a DraftValues) -> BoxFuture<'a, Result<T>> + Send + Sync;
#[derive(Clone)]
pub(crate) struct Dependent {
    pub reads: Vec<&'static str>,
    call: Arc<Callback<Vec<Offered>>>,
}
impl std::fmt::Debug for Dependent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Dependent").field(&self.reads).finish()
    }
}
impl PartialEq for Dependent {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.call, &other.call)
    }
}
pub(crate) fn broken(name: &str) -> BackroomError {
    tracing::error!(field = name, "form callback failed or returned invalid data");
    BackroomError::Internal("form callback failed".into())
}
impl Dependent {
    pub fn new<T: serde::Serialize + 'static, P: for<'a> DependentOptionsProvider<'a, T>>(
        reads: Vec<&'static str>,
        provider: P,
    ) -> Self {
        let provider = Arc::new(provider);
        Self {
            reads,
            call: Arc::new(move |ctx, draft| {
                let p = provider.clone();
                Box::pin(async move {
                    let pairs = p.provide(ctx, draft).await?;
                    if pairs.len() > MAX_CHOICES {
                        return Err(broken(std::any::type_name::<P>()));
                    }
                    let mut out = Vec::new();
                    for (value, label) in pairs {
                        let value = serde_json::to_value(value).map_err(|_| broken(std::any::type_name::<P>()))?;
                        if value.is_null() || crate::provider::offered(&out, &value) {
                            return Err(broken(std::any::type_name::<P>()));
                        }
                        out.push(Offered {
                            value,
                            label: label.into(),
                        });
                    }
                    Ok(out)
                })
            }),
        }
    }
    pub async fn choices(
        &self,
        ctx: &AdminContext,
        slug: &str,
        name: &str,
        row: &Map<String, Value>,
    ) -> Result<Arc<Vec<Offered>>> {
        let tuple: Vec<_> = self.reads.iter().map(|&n| row.get(n)).collect();
        if tuple.iter().any(|v| crate::fields::when::is_empty(*v)) {
            return Ok(Arc::default());
        }
        let key = serde_json::to_string(&(slug, name, tuple)).map_err(|_| broken(name))?;
        let draft = DraftValues::project(ctx, &self.reads, row);
        ctx.draft_choices(&key, || async {
            (self.call)(ctx, &draft).await.map(Arc::new).map_err(|_| broken(name))
        })
        .await
    }
}

pub(crate) struct Lines {
    pub name: &'static str,
    pub model: TypeId,
    pub reads: Vec<&'static str>,
}

/// A form-only display. It never participates in record serialization.
#[doc(hidden)]
pub struct Display {
    pub(crate) field: FieldDef,
    pub(crate) reads: Vec<&'static str>,
    pub(crate) lines: Vec<Lines>,
    pub(crate) call: Arc<Callback<Option<String>>>,
}
impl Display {
    pub(crate) fn new<E: for<'a> DraftEvaluator<'a>>(name: &str, reads: Vec<&'static str>, callback: E) -> Self {
        let callback = Arc::new(callback);
        Self {
            field: FieldDef::new(name, FieldType::String),
            reads,
            lines: Vec::new(),
            call: Arc::new(move |ctx, d| {
                let c = callback.clone();
                Box::pin(async move { c.evaluate(ctx, d).await })
            }),
        }
    }
}

/// Presentation and read access for a calculated form value.
pub struct DerivedPatch<'a>(pub(crate) &'a mut Display);
impl DerivedPatch<'_> {
    /// Set the form label.
    pub fn label(self, label: impl Into<String>) -> Self {
        self.0.field.label = label.into();
        self
    }
    /// Require one of these roles in addition to access to the inputs.
    pub fn read_roles<S: Into<String>>(self, roles: impl IntoIterator<Item = S>) -> Self {
        self.0.field.read_roles = roles.into_iter().map(Into::into).collect();
        self
    }
    /// Keep the value to people. Without it, agents who can read every input see it.
    pub fn human_only(self) -> Self {
        self.0.field.human_only = true;
        self
    }
    /// Include the ordered rows of an inline field, with only these child columns.
    pub fn inline<M: 'static>(self, name: &'static str, columns: impl ComputedReads<M>) -> Self {
        self.0.lines.push(Lines {
            name,
            model: TypeId::of::<M>(),
            reads: columns.read_names(),
        });
        self
    }
}

fn inputs<'a>(
    res: &'a dyn ErasedResource,
    reads: &[&str],
    display: bool,
) -> std::result::Result<Vec<&'a FieldDef>, String> {
    let mut seen = BTreeSet::new();
    if reads.is_empty() {
        return Err("declare at least one draft input".into());
    }
    reads
        .iter()
        .map(|&name| {
            if !seen.insert(name) {
                return Err(format!("duplicate draft input `{name}`"));
            }
            let f = res.field(name).ok_or_else(|| format!("unknown draft input `{name}`"))?;
            if name == res.id_field()
                || f.is_write_only()
                || f.redact_in_audit
                || f.computed
                || f.is_relation_derived()
                || f.kind.is_json()
                || matches!(
                    f.kind,
                    FieldType::Password | FieldType::File(_) | FieldType::Many(_) | FieldType::Inline(_)
                )
                || (!display && f.server.is_some())
            {
                return Err(format!("draft input `{name}` must be a readable stored scalar"));
            }
            Ok(f)
        })
        .collect()
}

fn writers(f: &FieldDef, op: WriteOp) -> bool {
    !f.read_only && !f.is_stamped() && !f.hidden_on(op) && !(op == WriteOp::Update && f.read_only_on_update)
}
fn covers(target: &FieldDef, source: &FieldDef, op: WriteOp) -> bool {
    !writers(source, op)
        || (writers(target, op)
            && (source.is_agent_hidden() || !target.is_agent_hidden())
            && (target.write_roles.is_empty()
                || [&source.read_roles, &source.write_roles]
                    .iter()
                    .any(|roles| !roles.is_empty() && roles.iter().all(|role| target.write_roles.contains(role)))))
}

// Follow the existing condition and picker edges too. Only cycles containing a
// new edge belong to this check.
fn cycle<'a>(res: &'a dyn ErasedResource, path: &mut Vec<&'a str>, seen: &mut BTreeSet<&'a str>) -> bool {
    let last = *path.last().unwrap();
    if path.len() > 1 && last == path[0] {
        return true;
    }
    if !seen.insert(last) {
        return false;
    }
    let Some(f) = res.field(last) else { return false };
    for input in f
        .conditions()
        .flat_map(|(_, e)| crate::fields::when::controllers(e))
        .chain(crate::relations::writable::parent(f))
        .chain(f.dependent.iter().flat_map(|d| d.reads.iter().copied()))
    {
        path.push(input);
        if cycle(res, path, seen) {
            return true;
        }
        path.pop();
    }
    false
}

pub(crate) fn check(rt: &PanelRuntime, res: &dyn ErasedResource) -> std::result::Result<(), String> {
    use crate::fields::when::write_covers_read;
    let mut names = BTreeSet::new();
    for x in res.fields() {
        names.insert(x.name.as_str());
        let Some(p) = &x.dependent else { continue };
        if res.atomic_store().is_none() {
            return Err(format!("field `{}`: dependent choices require an atomic store", x.name));
        }
        if !matches!(x.kind, FieldType::String | FieldType::Integer)
            || x.is_write_only()
            || x.redact_in_audit
            || x.server.is_some()
            || x.read_only
            || x.name == res.id_field()
        {
            return Err(format!(
                "field `{}`: options_depends_on requires a writable text or integer column without a relation",
                x.name
            ));
        }
        if let Some((gate, _)) = x.conditions().find(|(k, _)| *k != "required_when") {
            return Err(format!("field `{}`: options_depends_on cannot use {gate}", x.name));
        }
        let mut path = vec![x.name.as_str()];
        if cycle(res, &mut path, &mut BTreeSet::new()) {
            return Err(format!("dependent choices cycle: {}", path.join(" -> ")));
        }
        for c in inputs(res, &p.reads, false)? {
            if !crate::model_resource::read_covers(c, x) || !write_covers_read(c, x) || !write_covers_read(x, c) {
                return Err(format!(
                    "fields `{}` and `{}` must cover each other's reads for dependent choices",
                    x.name, c.name
                ));
            }
            for op in [WriteOp::Create, WriteOp::Update] {
                if !covers(x, c, op) {
                    return Err(format!(
                        "writers of `{}` must be able to write `{}` on {op:?}",
                        c.name, x.name
                    ));
                }
            }
        }
    }
    for d in res.draft_displays() {
        let name = d.field.name.as_str();
        if name.is_empty() || name.contains('.') || !names.insert(name) {
            return Err(format!("duplicate or invalid derived field `{name}`"));
        }
        inputs(res, &d.reads, true)?;
        let mut lines = BTreeSet::new();
        for l in &d.lines {
            let Some(FieldType::Inline(def)) = res.field(l.name).map(|f| &f.kind) else {
                return Err(format!("unknown inline field `{}`", l.name));
            };
            let child = rt
                .resource(&def.child)
                .ok_or_else(|| format!("unknown child of `{}`", l.name))?;
            if !lines.insert(l.name)
                || child.store().model_type() != Some(l.model)
                || l.reads.iter().any(|&n| !def.fields.iter().any(|f| f == n))
            {
                return Err(format!(
                    "derived field `{name}` must name selected columns of the inline model `{}` once",
                    l.name
                ));
            }
            inputs(child.as_ref(), &l.reads, false)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static CALLS: AtomicUsize = AtomicUsize::new(0);

    async fn options(_: &AdminContext, draft: &DraftValues) -> Result<Vec<(Value, &'static str)>> {
        CALLS.fetch_add(1, Ordering::SeqCst);
        tokio::task::yield_now().await;
        Ok(match draft.values["key"].as_str() {
            Some("duplicate") => vec![(json!(7), "a"), (json!(7.0), "b")],
            Some("null") => vec![(Value::Null, "a")],
            _ => vec![(json!(7), "a"), (json!("7"), "b")],
        })
    }

    #[laravel::test]
    async fn bounded_choices_share_exactly_one_tuple_actor_and_attempt() {
        let app = laravel::Application::configure()
            .for_testing(env!("CARGO_MANIFEST_DIR"))
            .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
            .with_providers(|providers| {
                providers.add(crate::BackroomPanel::new("main").admin_roles(["admin"]));
            })
            .create();
        let registry = app.resolve::<crate::PanelRegistry>().await;
        let ctx = AdminContext::new(
            crate::Actor::new("user:1", crate::ActorKind::Human),
            crate::Surface::Api,
            registry.default_panel().container().clone(),
            "test",
        );
        app.scope(async move || {
            let p = Dependent::new(vec!["key"], options);
            let row = |key| Map::from_iter([("key".to_owned(), key)]);
            let first = row(json!(9007199254740992_i64));
            let other = row(json!(9007199254740993_i64));
            let a = p.choices(&ctx, "items", "hub", &first);
            let b = p.choices(&ctx, "items", "hub", &first);
            let (a, b) = futures::join!(a, b);
            let a = a.unwrap();
            assert_eq!(a.len(), 2);
            assert!(Arc::ptr_eq(&a, &b.unwrap()));
            assert_eq!(CALLS.load(Ordering::SeqCst), 1);
            p.choices(&ctx, "items", "hub", &other).await.unwrap();
            let mut actor = ctx.clone();
            actor.actor.id = "user:2".into();
            p.choices(&actor, "items", "hub", &first).await.unwrap();
            p.choices(&ctx.fresh_form(), "items", "hub", &first).await.unwrap();
            assert_eq!(CALLS.load(Ordering::SeqCst), 4);
            for bad in ["duplicate", "null"] {
                assert!(p.choices(&ctx, "items", "hub", &row(json!(bad))).await.is_err());
            }
        })
        .await;
    }
}
