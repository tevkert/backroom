//! Links: where an action's response sends the caller, field links (the `links` sidecar on list
//! and get responses), sidebar links, and the one URL-safety check.

use std::any::TypeId;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use laravel::model::Column;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::PanelRuntime;
use crate::context::{AdminContext, BackroomError, BackroomResult};
use crate::resource::{ErasedResource, Row};
use crate::security::enforce::ListRequest;
use crate::security::{FilterExpr, Op, can_read_field};

/// Which absolute URLs a link may use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Allowed {
    /// `http` or `https`: field and navigation links.
    Http,
    /// `https` only: action `open` links, downloads, the logo.
    Https,
}

/// Whether `url` is safe to hand a browser: a same-origin path (one leading `/`, not `//` or
/// `/\`), or an absolute URL with an allowed scheme and a host, with no `\` or `@` in the
/// authority. No control characters or whitespace anywhere; `javascript:`, `data:` and
/// protocol-relative URLs are always refused.
pub fn safe_url(url: &str, allowed: Allowed) -> bool {
    if url.is_empty() || url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    if let Some(rest) = url.strip_prefix('/') {
        return !rest.starts_with('/') && !rest.starts_with('\\');
    }
    let rest = match allowed {
        Allowed::Https => url.strip_prefix("https://"),
        Allowed::Http => url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")),
    };
    rest.and_then(|rest| rest.split(['/', '?', '#']).next())
        .is_some_and(|host| !host.is_empty() && !host.contains('\\') && !host.contains('@'))
}

/// A typed, read-only view of a row of model `M`: only the columns it was given.
pub struct Picked<'a, M> {
    row: &'a Row,
    _model: PhantomData<fn() -> M>,
}

impl<M> fmt::Debug for Picked<'_, M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.row.fmt(f)
    }
}

impl<'a, M> Picked<'a, M> {
    /// A typed view of `row`.
    pub const fn new(row: &'a Row) -> Self {
        Self {
            row,
            _model: PhantomData,
        }
    }

    /// The column's value (`None` when the view doesn't hold it or it doesn't decode). For a
    /// nullable column `T` is `Option<X>`.
    pub fn get<T: DeserializeOwned>(&self, column: Column<M, T>) -> Option<T> {
        serde_json::from_value(self.row.get(column.name())?.clone()).ok()
    }
}

impl<M> std::ops::Deref for Picked<'_, M> {
    type Target = Row;

    fn deref(&self) -> &Row {
        self.row
    }
}

/// Where a link points.
#[derive(Clone, Debug, PartialEq)]
enum Target {
    External(String),
    Path(String),
    Record {
        model: TypeId,
        model_name: &'static str,
        key: String,
    },
    List {
        model: TypeId,
        model_name: &'static str,
        filter: Result<FilterExpr, String>,
    },
}

/// A link: an external URL, a path on this host, or a record or filtered list in the panel.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    target: Target,
}

impl Link {
    /// An `http` or `https` URL, opened in a new tab.
    pub fn external(url: impl Into<String>) -> Self {
        Self {
            target: Target::External(url.into()),
        }
    }

    /// A path of the host app (such as `/horizon`), loaded in the same tab.
    pub fn path(path: impl Into<String>) -> Self {
        Self {
            target: Target::Path(path.into()),
        }
    }

    /// A record of `M`'s resource in the panel.
    pub fn record<M: 'static>(key: impl ToString) -> Self {
        Self {
            target: Target::Record {
                model: TypeId::of::<M>(),
                model_name: std::any::type_name::<M>(),
                key: key.to_string(),
            },
        }
    }

    /// `M`'s list in the panel, filtered by `clause` (a conjunction of field comparisons, which is
    /// what a list URL holds).
    pub fn list<M: 'static>(clause: crate::policy::Filter<M>) -> Self {
        Self {
            target: Target::List {
                model: TypeId::of::<M>(),
                model_name: std::any::type_name::<M>(),
                filter: clause.into_expr(),
            },
        }
    }

    /// Resolves the link for an action response: the target is registered and unambiguous, an
    /// external URL is `https`, a path is a same-origin path, and a list filter is a transparent
    /// conjunction.
    ///
    /// # Errors
    ///
    /// `Internal` naming the problem (a programming error in the action).
    pub(crate) fn resolve(&self, rt: &PanelRuntime, allowed: Allowed) -> BackroomResult<OpenTarget> {
        let problem = |message: String| BackroomError::Internal(message);
        match &self.target {
            Target::External(url) => {
                if url.starts_with('/') || !safe_url(url, allowed) {
                    return Err(problem(format!("an unsafe link `{url}`")));
                }
                Ok(OpenTarget::given(OpenKind::External, url))
            }
            Target::Path(path) => {
                if !path.starts_with('/') || !safe_url(path, allowed) {
                    return Err(problem(format!("an unsafe path `{path}`")));
                }
                Ok(OpenTarget::given(OpenKind::Path, path))
            }
            Target::Record { model, model_name, key } => {
                let slug = resource_of(rt, *model, model_name)?;
                Ok(OpenTarget::record(&slug, key))
            }
            Target::List {
                model,
                model_name,
                filter,
            } => {
                let slug = resource_of(rt, *model, model_name)?;
                let filter = filter.clone().map_err(problem)?;
                OpenTarget::list(&slug, filter)
                    .ok_or_else(|| problem("a list link needs a conjunction of field comparisons".to_owned()))
            }
        }
    }

    /// [`resolve`](Self::resolve), in the form the kernel stores.
    ///
    /// # Errors
    ///
    /// As [`resolve`](Self::resolve).
    pub(crate) fn resolve_stored(&self, rt: &PanelRuntime, allowed: Allowed) -> BackroomResult<ResolvedOpen> {
        Ok(ResolvedOpen::from_target(self.resolve(rt, allowed)?, rt))
    }

    /// Whether the link points into the panel (a record or a list): the only links a bot's
    /// notice may carry.
    pub(crate) const fn is_panel_link(&self) -> bool {
        matches!(self.target, Target::Record { .. } | Target::List { .. })
    }
}

/// The slug of the one resource over `model`.
pub(crate) fn resource_of(rt: &PanelRuntime, model: TypeId, model_name: &str) -> BackroomResult<String> {
    let slugs: Vec<&str> = rt
        .resources()
        .iter()
        .filter(|res| res.store().model_type() == Some(model))
        .map(|res| res.slug())
        .collect();
    match slugs.as_slice() {
        [slug] => Ok((*slug).to_owned()),
        [] => Err(BackroomError::Internal(format!(
            "no resource is registered for `{model_name}`"
        ))),
        several => Err(BackroomError::Internal(format!(
            "several resources are registered for `{model_name}` ({}); link one by slug",
            several.join(", ")
        ))),
    }
}

/// A path segment: everything but unreserved characters percent-encoded (a space is `%20`).
fn encode_segment(text: &str) -> String {
    use std::fmt::Write;

    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// An `in` list in the SPA's reversible encoding: `\` is `\\` and `,` is `\,` inside an element.
fn join_list(items: &[String]) -> String {
    items
        .iter()
        .map(|item| item.replace('\\', "\\\\").replace(',', "\\,"))
        .collect::<Vec<_>>()
        .join(",")
}

fn encode(text: &str) -> String {
    form_urlencoded::byte_serialize(text.as_bytes()).collect()
}

/// `filter[col][op]=value&…` for a conjunction of comparisons; `None` for anything a list URL
/// can't hold.
fn list_query(filter: &FilterExpr) -> Option<String> {
    use crate::security::FilterValue;

    fn value(value: &FilterValue) -> Option<String> {
        Some(match value {
            FilterValue::Null | FilterValue::Relative(_) => return None,
            FilterValue::Bool(flag) => flag.to_string(),
            FilterValue::Int(int) => int.to_string(),
            FilterValue::Float(float) => float.to_string(),
            FilterValue::Str(text) => text.clone(),
            FilterValue::Uuid(uuid) => uuid.to_string(),
        })
    }
    fn parts(filter: &FilterExpr, out: &mut Vec<String>) -> Option<()> {
        let (col, op, text) = match filter {
            FilterExpr::And(items) if !items.is_empty() => {
                return items.iter().try_for_each(|item| parts(item, out));
            }
            FilterExpr::Eq { col, val } => (col, "eq", value(val)?),
            FilterExpr::Ne { col, val } => (col, "ne", value(val)?),
            FilterExpr::Gt { col, val } => (col, "gt", value(val)?),
            FilterExpr::Gte { col, val } => (col, "gte", value(val)?),
            FilterExpr::Lt { col, val } => (col, "lt", value(val)?),
            FilterExpr::Lte { col, val } => (col, "lte", value(val)?),
            FilterExpr::Contains { col, val } => (col, "contains", val.clone()),
            FilterExpr::IsNull { col, is_null } => (col, "null", is_null.to_string()),
            FilterExpr::In { col, vals } => (
                col,
                "in",
                join_list(&vals.iter().map(value).collect::<Option<Vec<_>>>()?),
            ),
            _ => return None,
        };
        out.push(format!("filter[{}][{op}]={}", encode(col), encode(&text)));
        Some(())
    }
    let mut out = Vec::new();
    parts(filter, &mut out)?;
    Some(out.join("&"))
}

/// The panel path of resource `slug`'s list as `request` asks for it, in the SPA's own query
/// grammar and order (`view`, `q`, `sort`, each filter, `trashed`), so the SPA reads it back to the
/// same request; paging is left out. `None` when a part has no form the SPA reads back: a
/// programmatic filter a list URL can't hold, a filter value that isn't text, a number or a
/// boolean (or a list of them for `in`), or `trashed=with`.
pub(crate) fn panel_list_path(web_path: &str, slug: &str, request: &ListRequest) -> Option<String> {
    fn text(value: &Value) -> Option<String> {
        match value {
            Value::String(text) => Some(text.clone()),
            Value::Number(number) => Some(number.to_string()),
            Value::Bool(flag) => Some(flag.to_string()),
            _ => None,
        }
    }
    let mut parts = Vec::new();
    if let Some(view) = request.view.as_deref().filter(|view| !view.is_empty()) {
        parts.push(format!("view={}", encode(view)));
    }
    if let Some(search) = request.search.as_deref().filter(|search| !search.is_empty()) {
        parts.push(format!("q={}", encode(search)));
    }
    if let Some(sort) = request.sort.as_deref().filter(|sort| !sort.is_empty()) {
        parts.push(format!("sort={}", encode(sort)));
    }
    if let Some(filter) = &request.filter {
        parts.push(list_query(filter)?);
    }
    for condition in &request.conditions {
        // A field named without operators filters nothing.
        let Some(op) = condition.op.as_deref() else {
            continue;
        };
        let value = match &condition.value {
            Value::Array(items) if op == "in" => join_list(&items.iter().map(text).collect::<Option<Vec<_>>>()?),
            value => text(value)?,
        };
        let field = encode(&condition.field);
        parts.push(if condition.explicit_op {
            format!("filter[{field}][{}]={}", encode(op), encode(&value))
        } else {
            format!("filter[{field}]={}", encode(&value))
        });
    }
    for (name, value) in &request.inputs {
        parts.push(format!("filter[{}]={}", encode(name), encode(&text(value)?)));
    }
    match request.trashed {
        Some(crate::context::Trashed::Only) => parts.push("trashed=only".to_owned()),
        Some(crate::context::Trashed::With) => return None,
        _ => {}
    }
    let spa = if parts.is_empty() {
        format!("/resources/{slug}")
    } else {
        format!("/resources/{slug}?{}", parts.join("&"))
    };
    Some(crate::http::join_path(web_path, &spa))
}

/// The panel-relative SPA route of record `key` of resource `slug`. Records sit under their own
/// `records/` segment, so no key can shadow a collection route (`count`, `export`, ...).
fn record_spa(slug: &str, key: &str) -> String {
    format!("/resources/{slug}/records/{}", encode_segment(key))
}

/// The panel path of record `key` of resource `slug`.
pub(crate) fn panel_record_path(web_path: &str, slug: &str, key: &str) -> String {
    crate::http::join_path(web_path, &record_spa(slug, key))
}

/// The API path of record `key`'s file field `field`, under the API mount `api`.
pub(crate) fn api_record_file_path(api: &str, slug: &str, key: &str, field: &str) -> String {
    format!(
        "{api}/resources/{}/records/{}/files/{}",
        encode_segment(slug),
        encode_segment(key),
        encode_segment(field)
    )
}

/// What a resolved link points at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum OpenKind {
    /// A record in the panel.
    Record,
    /// A filtered list in the panel.
    List,
    /// A path of the host app.
    Path,
    /// An external URL.
    External,
}

/// Who may see a stored link.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Audience {
    /// Only the requester and, on an approved run, the approver whose decision ran it: path and
    /// external URLs may carry secrets.
    Requester,
    /// Every viewer who passes the target's own check.
    Everyone,
}

/// An action response's `open` link, checked and stored (approvals keep it in `result.open`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ResolvedOpen {
    /// What it points at.
    pub kind: OpenKind,
    /// The target resource (record and list links).
    pub resource: Option<String>,
    /// The target record (record links).
    pub id: Option<String>,
    /// The list filter (list links).
    pub filter: Option<FilterExpr>,
    /// The URL or path the browser opens.
    pub href: String,
    /// The panel-relative SPA route (record and list links).
    pub spa: Option<String>,
    /// Who may see it.
    pub audience: Audience,
}

/// What a link points at, without where the panel serves it: a record, list or page of the
/// panel by its SPA route, or an app path or external URL as given. A panel without a web path
/// has targets but no destinations, so its replies leave panel links out instead of pointing at
/// another panel or at `/`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct OpenTarget {
    pub(crate) kind: OpenKind,
    pub(crate) resource: Option<String>,
    pub(crate) id: Option<String>,
    pub(crate) filter: Option<FilterExpr>,
    /// The panel-relative SPA route (records, lists and pages of the panel).
    pub(crate) spa: Option<String>,
    /// The external URL or app path (external and app path links).
    pub(crate) url: Option<String>,
    pub(crate) audience: Audience,
}

impl OpenTarget {
    /// Record `key` of resource `slug` (the caller checked the slug).
    pub(crate) fn record(slug: &str, key: &str) -> Self {
        Self {
            kind: OpenKind::Record,
            resource: Some(slug.to_owned()),
            id: Some(key.to_owned()),
            filter: None,
            spa: Some(record_spa(slug, key)),
            url: None,
            audience: Audience::Everyone,
        }
    }

    /// A page of the panel itself (such as `/approvals`), for every recipient.
    pub(crate) fn panel_page(spa: &str) -> Self {
        Self {
            kind: OpenKind::Path,
            resource: None,
            id: None,
            filter: None,
            spa: Some(spa.to_owned()),
            url: None,
            audience: Audience::Everyone,
        }
    }

    /// Resource `slug`'s list filtered by `filter`; `None` unless `filter` is a conjunction of
    /// field comparisons (what a list URL holds).
    pub(crate) fn list(slug: &str, filter: FilterExpr) -> Option<Self> {
        let query = list_query(&filter)?;
        Some(Self {
            kind: OpenKind::List,
            resource: Some(slug.to_owned()),
            id: None,
            filter: Some(filter),
            spa: Some(format!("/resources/{slug}?{query}")),
            url: None,
            audience: Audience::Everyone,
        })
    }

    /// An external URL or an app path, as given (already checked).
    fn given(kind: OpenKind, url: &str) -> Self {
        Self {
            kind,
            resource: None,
            id: None,
            filter: None,
            spa: None,
            url: Some(url.to_owned()),
            audience: Audience::Requester,
        }
    }

    /// Where the browser opens it under the web path `web`: an external URL or app path as given,
    /// a panel route under `web`, and `None` for a panel route on a panel without a web path.
    fn href_under(&self, web: Option<&str>) -> Option<String> {
        match (&self.url, &self.spa) {
            (Some(url), _) => Some(url.clone()),
            (None, Some(spa)) => Some(crate::http::join_path(web?, spa)),
            (None, None) => None,
        }
    }

    /// The wire form on `rt`, when it has a destination there.
    pub(crate) fn wire(&self, rt: &PanelRuntime) -> Option<WireLink> {
        self.wire_under(rt.web_path())
    }

    /// [`wire`](Self::wire) under the web path `web`.
    fn wire_under(&self, web: Option<&str>) -> Option<WireLink> {
        Some(WireLink {
            href: self.href_under(web)?,
            external: self.kind == OpenKind::External,
            spa: self.spa.clone(),
        })
    }

    /// A record target's key as the record spells it (the stored one keeps the sender's spelling,
    /// which a lenient key lookup may have matched), when `ctx`'s actor may see the record, as
    /// [`visible`](Self::visible) decides it; `None` otherwise, and for any other kind.
    pub(crate) async fn visible_key(&self, rt: &PanelRuntime, ctx: &AdminContext) -> Option<String> {
        if self.kind != OpenKind::Record {
            return None;
        }
        let res = rt.resource(self.resource.as_deref()?)?;
        let id_field = res.field(res.id_field())?;
        if !crate::security::can_read_field(&ctx.actor, id_field) {
            return None;
        }
        let scope = crate::security::enforce::authorize(res.as_ref(), ctx, crate::security::Op::Get)
            .await
            .ok()?;
        let row = res.store().get(ctx, self.id.clone()?, scope).await.ok().flatten()?;
        crate::security::enforce::key_text(row.get(res.id_field())?)
    }

    /// Whether `ctx`'s actor may see it: a record when the actor's scoped `Op::Get` finds it, a
    /// list when the actor passes the target's filter check, and app paths and external URLs
    /// only for the `requester` or `approver` of the run (unless meant for everyone).
    pub(crate) async fn visible(&self, rt: &PanelRuntime, ctx: &AdminContext, requester_or_approver: bool) -> bool {
        match self.kind {
            OpenKind::Path | OpenKind::External => match self.audience {
                Audience::Requester => requester_or_approver,
                Audience::Everyone => true,
            },
            OpenKind::Record => {
                let (Some(resource), Some(id)) = (self.resource.clone(), self.id.clone()) else {
                    return false;
                };
                let visit = crate::action::Visit { resource, id };
                crate::approvals::visible_visit(rt, ctx, Some(visit)).await.is_some()
            }
            OpenKind::List => {
                let Some(res) = self.resource.as_deref().and_then(|slug| rt.resource(slug)) else {
                    return false;
                };
                crate::security::enforce::authorize(res.as_ref(), ctx, crate::security::Op::List)
                    .await
                    .is_ok()
                    && self.filter.as_ref().is_none_or(|filter| {
                        crate::security::enforce::check_filter(res.as_ref(), &ctx.actor, filter).is_ok()
                    })
            }
        }
    }
}

impl ResolvedOpen {
    /// The stored form of `target` on `rt`. A panel route on a panel without a web path is stored
    /// with an empty `href`: every read rebuilds it from what it names, so nothing reads that
    /// `href` back, and the link shows again once the panel has a web path.
    pub(crate) fn from_target(target: OpenTarget, rt: &PanelRuntime) -> Self {
        Self::from_target_under(target, rt.web_path())
    }

    /// [`from_target`](Self::from_target) under the web path `web`.
    fn from_target_under(target: OpenTarget, web: Option<&str>) -> Self {
        let href = target.href_under(web).unwrap_or_default();
        Self {
            kind: target.kind,
            resource: target.resource,
            id: target.id,
            filter: target.filter,
            href,
            spa: target.spa,
            audience: target.audience,
        }
    }

    /// The wire form, as stored; `href` is empty for a panel link stored without a web path.
    pub fn wire(&self) -> WireLink {
        WireLink {
            href: self.href.clone(),
            external: self.kind == OpenKind::External,
            spa: self.spa.clone(),
        }
    }

    /// What the stored link points at: a record, list or panel page rebuilt from what it names,
    /// an app path or external URL as stored. `None` for a record or list whose stored parts
    /// don't name a target (data no release writes).
    pub(crate) fn target(&self) -> Option<OpenTarget> {
        let target = match self.kind {
            OpenKind::Record => OpenTarget::record(self.resource.as_deref()?, self.id.as_deref()?),
            OpenKind::List => OpenTarget::list(self.resource.as_deref()?, self.filter.clone()?)?,
            // A page of the panel itself (`/approvals`): its route, under the panel's path now.
            OpenKind::Path => match &self.spa {
                Some(spa) => OpenTarget::panel_page(spa),
                None => OpenTarget::given(OpenKind::Path, &self.href),
            },
            OpenKind::External => OpenTarget::given(OpenKind::External, &self.href),
        };
        Some(OpenTarget {
            audience: self.audience,
            ..target
        })
    }

    /// The link as `ctx`'s actor may see it ([`OpenTarget::visible`]), where `rt` serves it now.
    ///
    /// A record, list or panel page link is rebuilt from what it names, so one stored before the
    /// panel's routes or path changed opens the current page, and none is given while the panel
    /// has no web path; an app path or external URL is answered as stored.
    pub(crate) async fn for_viewer(
        &self,
        rt: &PanelRuntime,
        ctx: &AdminContext,
        requester_or_approver: bool,
    ) -> Option<WireLink> {
        let target = self.target()?;
        if !target.visible(rt, ctx, requester_or_approver).await {
            return None;
        }
        target.wire(rt)
    }
}

/// A link on the wire: `{ "href", "external", "spa" }`. The SPA navigates to `spa` (panel-relative)
/// when set, opens external links in a new tab, and loads paths as plain links.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "A link on the wire (`backroom::link::WireLink`).")
)]
#[non_exhaustive]
pub struct WireLink {
    /// An absolute path or URL.
    pub href: String,
    /// Whether it leaves the app.
    pub external: bool,
    /// The panel-relative SPA route, for record and list links.
    pub spa: Option<String>,
}

/// A field link's builder, erased: the row of its declared columns to a link (or none).
pub(crate) type LinkFn = Arc<dyn Fn(&AdminContext, &Row) -> Option<Link> + Send + Sync>;

/// A field's link (`f.field(..).link(builder, columns)`): built per record from the declared
/// columns of the state row, for viewers who can read the key, the field and every column.
pub struct FieldLink {
    field: String,
    columns: Vec<String>,
    build: LinkFn,
    /// Whether a dropped link (a panic, an unsafe or unresolvable target) was logged already.
    logged: AtomicBool,
}

impl fmt::Debug for FieldLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FieldLink")
            .field("field", &self.field)
            .field("columns", &self.columns)
            .finish_non_exhaustive()
    }
}

impl FieldLink {
    pub(crate) fn new(field: impl Into<String>, columns: Vec<String>, build: LinkFn) -> Self {
        Self {
            field: field.into(),
            columns,
            build,
            logged: AtomicBool::new(false),
        }
    }

    /// The linked field.
    pub fn field(&self) -> &str {
        &self.field
    }

    /// The columns the builder reads.
    pub fn columns(&self) -> &[String] {
        &self.columns
    }
}

// --- Record links.

/// Where a record link shows: the list's row menu, the record page, or both.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "Where a record link shows (`backroom::link::LinkPlacement`).")
)]
#[non_exhaustive]
pub enum LinkPlacement {
    /// The row "⋯" menu of list replies.
    #[cfg_attr(feature = "wire-contract", schemars(description = "The row menu of a list."))]
    Row,
    /// The record page (get and write replies).
    #[cfg_attr(feature = "wire-contract", schemars(description = "The record page."))]
    Detail,
}

/// A record link (`o.link(label, builder, columns)`): a named, labelled link built per
/// record from declared columns of the state row, for viewers who can read the key and every
/// column. It is not an action: no run, no approval, no audit.
pub struct RecordLink {
    pub(crate) name: String,
    pub(crate) label: String,
    pub(crate) columns: Vec<String>,
    pub(crate) build: LinkFn,
    pub(crate) row: bool,
    pub(crate) detail: bool,
    pub(crate) primary: bool,
    /// Whether a dropped link (a panic, an unsafe or unresolvable target) was logged already.
    logged: AtomicBool,
}

impl fmt::Debug for RecordLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecordLink")
            .field("name", &self.name)
            .field("label", &self.label)
            .field("columns", &self.columns)
            .field("placement", &self.placement())
            .field("primary", &self.primary)
            .finish_non_exhaustive()
    }
}

impl RecordLink {
    /// A link shown in rows and on the record page, named after its label.
    pub(crate) fn new(label: impl Into<String>, columns: Vec<String>, build: LinkFn) -> Self {
        let label = label.into();
        Self {
            name: slug_name(&label),
            label,
            columns,
            build,
            row: true,
            detail: true,
            primary: false,
            logged: AtomicBool::new(false),
        }
    }

    /// The name, the `@name` key of the `links` sidecar.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The label people see.
    pub fn label(&self) -> &str {
        &self.label
    }

    /// The columns the builder reads.
    pub fn columns(&self) -> &[String] {
        &self.columns
    }

    /// Where it shows, rows first.
    pub fn placement(&self) -> Vec<LinkPlacement> {
        let mut placement = Vec::new();
        if self.row {
            placement.push(LinkPlacement::Row);
        }
        if self.detail {
            placement.push(LinkPlacement::Detail);
        }
        placement
    }

    /// Whether it is the record header's button.
    pub const fn is_primary(&self) -> bool {
        self.primary
    }

    /// Whether it shows at `spot`.
    pub(crate) const fn shows_at(&self, spot: LinkPlacement) -> bool {
        match spot {
            LinkPlacement::Row => self.row,
            LinkPlacement::Detail => self.detail,
        }
    }
}

/// A label slugified into a record link's name: lowercase, every run of characters other than
/// `a-z` and `0-9` one `_`, trimmed of `_`, at most 40 characters.
pub(crate) fn slug_name(label: &str) -> String {
    let mut name = String::new();
    for ch in label.chars().flat_map(char::to_lowercase) {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() {
            name.push(ch);
        } else if !name.is_empty() && !name.ends_with('_') {
            name.push('_');
        }
    }
    name.truncate(40);
    name.trim_end_matches('_').to_owned()
}

/// The `links` sidecar: by record key, then by field, the links the viewer may follow.
pub type Links = BTreeMap<String, BTreeMap<String, WireLink>>;

/// Record links waiting for their visibility check: (record key, target key, the link).
type PendingRecords = Vec<(String, String, WireLink)>;

/// One declared link, field or record (built and checked by the same code).
struct Builder<'a> {
    /// Its key in a record's links: the field's name, or `@` and the record link's name.
    slot: String,
    columns: &'a [String],
    build: &'a LinkFn,
    logged: &'a AtomicBool,
    /// A record link: built for live records only.
    live_only: bool,
}

impl Builder<'_> {
    /// Logs a dropped link once per (resource, link).
    fn drop_logged(&self, slug: &str, why: &str) {
        if !self.logged.swap(true, Ordering::Relaxed) {
            tracing::warn!(resource = slug, link = %self.slot, "backroom: a link was dropped: {why}");
        }
    }

    /// Runs the builder over `row`'s declared columns; a panic gives no link.
    fn build(&self, slug: &str, ctx: &AdminContext, row: &Row) -> Option<Link> {
        let picked: Row = self
            .columns
            .iter()
            .filter_map(|column| Some((column.clone(), row.get(column)?.clone())))
            .collect();
        if let Ok(link) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (self.build)(ctx, &picked))) {
            link
        } else {
            self.drop_logged(slug, "its builder panicked");
            None
        }
    }
}

/// The `links` sidecar for `rows` (state rows of `res`): `None` when the
/// resource declares no field link and no record link. Field links are built only for fields that
/// survive the `fields` trim and whose key, field and declared columns `ctx`'s actor can read;
/// record links (`@name`) only for live rows, at `spot`, whatever the trim, when the actor reads
/// the key and every declared column. Record targets only when the viewer's scoped `Op::Get` finds
/// them (one batched lookup per link and target), list targets only when the viewer passes the
/// target's filter validator. Panicking builders and unsafe or unresolvable links give none
/// (logged once per link).
pub(crate) async fn links(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    rows: &[Value],
    fields: Option<&[String]>,
    spot: LinkPlacement,
) -> Option<Links> {
    let declared = res.field_links();
    let records = res.record_links();
    if declared.is_empty() && records.is_empty() {
        return None;
    }
    let mut links = Links::new();
    let readable = |name: &str| res.field(name).is_some_and(|field| can_read_field(&ctx.actor, field));
    if !readable(res.id_field()) {
        return Some(links);
    }
    let kept = |name: &str| {
        fields.is_none_or(|fields| fields.iter().any(|field| field == name))
            || name == res.id_field()
            || res.title_field() == Some(name)
    };
    // A via or aggregate field's link also needs the relation to be available.
    let mut unavailable = Vec::new();
    for link in declared {
        if res.field(&link.field).is_some_and(crate::FieldDef::is_relation_derived)
            && !crate::relations::eligible::available(rt, ctx, res, &link.field)
                .await
                .unwrap_or(false)
        {
            unavailable.push(link.field.as_str());
        }
    }
    let mut active: Vec<Builder<'_>> = declared
        .iter()
        .filter(|link| !unavailable.contains(&link.field.as_str()))
        .filter(|link| kept(&link.field) && readable(&link.field) && link.columns.iter().all(|column| readable(column)))
        .map(|link| Builder {
            slot: link.field.clone(),
            columns: &link.columns,
            build: &link.build,
            logged: &link.logged,
            live_only: false,
        })
        .collect();
    // Record links, from the state row whatever the trim.
    active.extend(
        records
            .iter()
            .filter(|link| link.shows_at(spot) && link.columns.iter().all(|column| readable(column)))
            .map(|link| Builder {
                slot: format!("@{}", link.name),
                columns: &link.columns,
                build: &link.build,
                logged: &link.logged,
                live_only: true,
            }),
    );
    let slug = res.slug();
    // Record targets wait for one batched visibility check per (link, target).
    let mut pending: BTreeMap<(String, String), PendingRecords> = BTreeMap::new();
    let mut listable: HashMap<String, bool> = HashMap::new();
    for value in rows {
        let (Value::Object(row), Some(key)) = (
            value,
            value.get(res.id_field()).and_then(crate::security::enforce::key_text),
        ) else {
            continue;
        };
        let live = !crate::lifecycle::is_trashed(res, value);
        for link in &active {
            if link.live_only && !live {
                continue;
            }
            let Some(built) = link.build(slug, ctx, row) else {
                continue;
            };
            let resolved = match built.resolve(rt, Allowed::Http) {
                Ok(resolved) => resolved,
                Err(error) => {
                    link.drop_logged(slug, &error.to_string());
                    continue;
                }
            };
            // A panel route on a panel without a web path has nowhere to open.
            let Some(wire) = resolved.wire(rt) else {
                continue;
            };
            match resolved.kind {
                OpenKind::External | OpenKind::Path => {}
                OpenKind::Record => {
                    if let (Some(target), Some(id)) = (resolved.resource, resolved.id) {
                        pending
                            .entry((link.slot.clone(), target))
                            .or_default()
                            .push((key.clone(), id, wire));
                    }
                    continue;
                }
                OpenKind::List => {
                    let (Some(target), Some(filter)) = (resolved.resource, resolved.filter) else {
                        continue;
                    };
                    let Some(target_res) = rt.resource(&target) else {
                        continue;
                    };
                    let may_list = if let Some(may) = listable.get(&target) {
                        *may
                    } else {
                        let may = crate::security::enforce::authorize(target_res.as_ref(), ctx, Op::List)
                            .await
                            .is_ok();
                        listable.insert(target, may);
                        may
                    };
                    if !may_list
                        || crate::security::enforce::check_filter(target_res.as_ref(), &ctx.actor, &filter).is_err()
                    {
                        continue;
                    }
                }
            }
            links.entry(key.clone()).or_default().insert(link.slot.clone(), wire);
        }
    }
    for ((slot, target), pending) in pending {
        let visible = visible_keys(ctx, rt.resource(&target).map(AsRef::as_ref), &pending).await;
        for (key, id, wire) in pending {
            if visible.contains(&id) {
                links.entry(key).or_default().insert(slot.clone(), wire);
            }
        }
    }
    Some(links)
}

/// The manifest's `resources[].record_links`, the record links whose key and declared
/// columns `ctx`'s actor reads: `[{ name, label, placement, primary }]`.
pub(crate) fn record_links_manifest(
    ctx: &AdminContext,
    res: &dyn ErasedResource,
) -> Vec<crate::wire::manifest::RecordLinkEntry> {
    let readable = |name: &str| res.field(name).is_some_and(|field| can_read_field(&ctx.actor, field));
    if !readable(res.id_field()) {
        return Vec::new();
    }
    res.record_links()
        .iter()
        .filter(|link| link.columns.iter().all(|column| readable(column)))
        .map(|link| crate::wire::manifest::RecordLinkEntry {
            name: link.name.clone(),
            label: link.label.clone(),
            placement: link.placement(),
            primary: link.primary,
        })
        .collect()
}

/// Each of `res`'s record links' first problem (names, columns and placement), then the primary
/// slot's. File columns are refused by `files::dest`.
pub(crate) fn record_links_problems(res: &dyn ErasedResource) -> Vec<String> {
    let mut problems = Vec::new();
    let mut names = BTreeSet::new();
    let mut primary: Option<&str> = None;
    let mut primaries = 0;
    for link in res.record_links() {
        let mut one = || -> Option<String> {
            let name = link.name.as_str();
            let pattern = !name.is_empty()
                && name.len() <= 40
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_');
            if !pattern {
                return Some(format!(
                    "record link `{name}` ({:?}): a name is 1 to 40 of `a-z`, `0-9` and `_`; give it `.name(..)`",
                    link.label
                ));
            }
            if !names.insert(name) {
                return Some(format!("record link `{name}` is declared twice"));
            }
            if !link.row && !link.detail {
                return Some(format!(
                    "record link `{name}` shows nowhere: `.row_only()` and `.detail_only()` exclude each other"
                ));
            }
            if link.primary && !link.detail {
                return Some(format!(
                    "record link `{name}`: a primary link needs the detail placement (drop `.row_only()`)"
                ));
            }
            for column in &link.columns {
                match res.field(column) {
                    None => {
                        return Some(format!(
                            "record link `{name}` reads `{column}`, which isn't a field of the resource"
                        ));
                    }
                    Some(field) if field.is_write_only() || field.redact_in_audit => {
                        return Some(format!(
                            "record link `{name}` reads `{column}`, which is write-only or redacted"
                        ));
                    }
                    Some(_) => {}
                }
            }
            if link.primary {
                primaries += 1;
                primary.get_or_insert(name);
            }
            None
        };
        if let Some(problem) = one() {
            problems.push(problem);
        }
    }
    if primaries > 1 {
        problems.push("only one record link can be primary".to_owned());
    } else if let (Some(name), Some(action)) = (primary, res.actions().iter().find(|action| action.primary())) {
        problems.push(format!(
            "record link `{name}` is primary, and so is the action `{}`: the record page has one primary slot",
            action.name()
        ));
    }
    problems
}

/// The keys among `pending`'s targets that `ctx`'s actor may open: the target's key is readable
/// and its scoped `Op::Get` (live records only) finds them, in one batched read. A failed read
/// hides them all.
async fn visible_keys(
    ctx: &AdminContext,
    target: Option<&dyn ErasedResource>,
    pending: &[(String, String, WireLink)],
) -> BTreeSet<String> {
    let mut visible = BTreeSet::new();
    let Some(target) = target else {
        return visible;
    };
    if !target
        .field(target.id_field())
        .is_some_and(|field| can_read_field(&ctx.actor, field))
    {
        return visible;
    }
    let Ok(scope) = crate::security::enforce::authorize(target, ctx, Op::Get).await else {
        return visible;
    };
    let ids: Vec<String> = pending
        .iter()
        .map(|(_, id, _)| id.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let live = ctx.with_trashed(crate::context::Trashed::Without);
    match target.store().get_many(&live, &ids, scope, false).await {
        Ok(rows) => {
            for (id, row) in ids.into_iter().zip(rows) {
                if row.is_some() {
                    visible.insert(id);
                }
            }
        }
        Err(error) => {
            tracing::warn!(resource = target.slug(), error = %error, "backroom: record links couldn't be checked");
        }
    }
    visible
}

/// The icons a nav link may use: the SPA's resource icons and the link icons.
pub const NAV_ICONS: &[&str] = &[
    "activity",
    "bell",
    "book-open",
    "boxes",
    "clock",
    "credit-card",
    "database",
    "external-link",
    "file-text",
    "folder",
    "globe",
    "image",
    "link",
    "mail",
    "message-square",
    "package",
    "settings",
    "shield",
    "shopping-cart",
    "tag",
    "user",
    "users",
];

/// A sidebar link for people: an external URL, a host-app path, or a filtered list of
/// a resource, optionally in a group, with an icon, and for some roles only.
///
/// ```no_run
/// # use backroom::{BackroomPanel, NavLink};
/// BackroomPanel::new("admin")
///     .nav(NavLink::external("backroom docs", "https://docs.rs/backroom").group("Help").icon("book-open"))
///     .nav(NavLink::path("Horizon", "/horizon").roles(["admin"]));
/// ```
#[derive(Clone, Debug)]
pub struct NavLink {
    label: String,
    link: Link,
    group: Option<String>,
    nav_order: i32,
    icon: Option<String>,
    roles: Option<Vec<String>>,
    /// `.new_tab()` / `.same_tab()`; unset, external links open in a new tab.
    new_tab: Option<bool>,
}

impl NavLink {
    /// The label people see (a declared text).
    pub(crate) fn label(&self) -> &str {
        &self.label
    }

    /// The sidebar group's name, if it has one.
    pub(crate) fn group_name(&self) -> Option<&str> {
        self.group.as_deref()
    }

    fn new(label: impl Into<String>, link: Link) -> Self {
        Self {
            label: label.into(),
            link,
            group: None,
            nav_order: 0,
            icon: None,
            roles: None,
            new_tab: None,
        }
    }

    /// An `http` or `https` URL, opened in a new tab (unless [`same_tab`](Self::same_tab)).
    pub fn external(label: impl Into<String>, url: impl Into<String>) -> Self {
        Self::new(label, Link::external(url))
    }

    /// A path of the host app (such as `/horizon`), loaded in the same tab (unless
    /// [`new_tab`](Self::new_tab)).
    pub fn path(label: impl Into<String>, path: impl Into<String>) -> Self {
        Self::new(label, Link::path(path))
    }

    /// `M`'s list in the panel, filtered by `clause` (a conjunction of field comparisons). Shown
    /// only to people who may list `M` with that filter.
    pub fn list<M: 'static>(label: impl Into<String>, clause: crate::policy::Clause<M>) -> Self {
        Self::new(label, Link::list::<M>(clause))
    }

    /// The sidebar group it goes in: after that group's resources and before its pages, unless
    /// [`nav_order`](Self::nav_order) weights move it.
    #[must_use]
    pub fn group(mut self, name: impl Into<String>) -> Self {
        self.group = Some(name.into());
        self
    }

    /// The link's place inside its navigation group: items sort by ascending weight (default
    /// `0`), and equal weights keep their usual order (resources, then nav links, then pages).
    #[must_use]
    pub fn nav_order(mut self, order: i32) -> Self {
        self.nav_order = order;
        self
    }

    /// Its icon, one of [`NAV_ICONS`].
    #[must_use]
    pub fn icon(mut self, name: impl Into<String>) -> Self {
        self.icon = Some(name.into());
        self
    }

    /// Opens in a new tab (`rel="noopener noreferrer"`). Boot refuses it on a
    /// [`list`](Self::list) link, which always opens in the panel.
    #[must_use]
    pub fn new_tab(mut self) -> Self {
        self.new_tab = Some(true);
        self
    }

    /// Opens in the same tab, such as an external link to a sibling app.
    #[must_use]
    pub fn same_tab(mut self) -> Self {
        self.new_tab = Some(false);
        self
    }

    /// Whether it opens in a new tab: as set, else only an external link.
    fn opens_new_tab(&self) -> bool {
        self.new_tab.unwrap_or(matches!(self.link.target, Target::External(_)))
    }

    /// Shown only to people holding one of `roles`.
    #[must_use]
    pub fn roles<S: Into<String>>(mut self, roles: impl IntoIterator<Item = S>) -> Self {
        self.roles = Some(roles.into_iter().map(Into::into).collect());
        self
    }

    /// Why the link can't boot, if it can't.
    pub(crate) fn problem(&self, rt: &PanelRuntime) -> Option<String> {
        let label = &self.label;
        let why = if !(1..=40).contains(&label.trim().chars().count()) {
            "the label takes 1 to 40 characters".to_owned()
        } else if let Some(icon) = self.icon.as_deref().filter(|icon| !NAV_ICONS.contains(icon)) {
            format!("unknown icon `{icon}`; use one of {}", NAV_ICONS.join(", "))
        } else if self.roles.as_ref().is_some_and(Vec::is_empty) {
            "`.roles(..)` needs at least one role".to_owned()
        } else if self.new_tab == Some(true) && matches!(self.link.target, Target::List { .. }) {
            "a list link opens in the panel; drop `.new_tab()`".to_owned()
        } else {
            match (&self.link.target, self.link.resolve(rt, Allowed::Http)) {
                (_, Ok(_)) => return None,
                (Target::External(url), Err(_)) => format!("`{url}` must be an http or https URL with a host"),
                (Target::Path(path), Err(_)) => {
                    format!("`{path}` must be a path on this host, starting with one `/`")
                }
                (_, Err(error)) => error.to_string(),
            }
        };
        Some(format!("nav link `{label}`: {why}"))
    }

    /// The manifest entry for `ctx`'s actor: people only, holding one of its roles, and for a
    /// list link, allowed to list the target with its filter.
    pub(crate) async fn for_viewer(
        &self,
        rt: &PanelRuntime,
        ctx: &AdminContext,
        index: usize,
    ) -> Option<crate::wire::manifest::NavItem> {
        if !ctx.actor.is_human() || self.roles.as_ref().is_some_and(|roles| !ctx.actor.has_any_role(roles)) {
            return None;
        }
        let resolved = self.link.resolve(rt, Allowed::Http).ok()?;
        if resolved.kind == OpenKind::List && !resolved.visible(rt, ctx, false).await {
            return None;
        }
        let wire = resolved.wire(rt)?;
        Some(crate::wire::manifest::NavItem {
            label: self.label.clone(),
            group: self.group.clone(),
            icon: self.icon.clone(),
            href: wire.href,
            external: wire.external,
            spa: wire.spa,
            new_tab: self.opens_new_tab(),
            nav_order: (self.nav_order != 0).then_some(self.nav_order),
            key: index.to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A list request as a shared vector describes it (`ui/test/fixtures/panel-urls.json`).
    fn vector_request(request: &Value) -> ListRequest {
        let text = |key: &str| request.get(key).and_then(Value::as_str).map(str::to_owned);
        ListRequest {
            view: text("view"),
            search: text("search"),
            sort: text("sort"),
            conditions: request["conditions"]
                .as_array()
                .map(|conditions| {
                    conditions
                        .iter()
                        .map(|condition| crate::security::enforce::Condition {
                            field: condition["field"].as_str().unwrap().to_owned(),
                            op: condition["op"].as_str().map(str::to_owned),
                            value: condition["value"].clone(),
                            explicit_op: condition["explicit_op"].as_bool().unwrap(),
                        })
                        .collect()
                })
                .unwrap_or_default(),
            inputs: request["inputs"]
                .as_array()
                .map(|inputs| {
                    inputs
                        .iter()
                        .map(|input| (input[0].as_str().unwrap().to_owned(), input[1].clone()))
                        .collect()
                })
                .unwrap_or_default(),
            trashed: match request["trashed"].as_str() {
                Some("only") => Some(crate::context::Trashed::Only),
                Some("with") => Some(crate::context::Trashed::With),
                _ => None,
            },
            ..ListRequest::default()
        }
    }

    /// The panel's list links and the SPA's reading of them share these vectors; the jsdom suite
    /// checks that the SPA asks for the same list.
    #[test]
    fn list_links_match_the_shared_vectors() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ui/test/fixtures/panel-urls.json");
        let vectors: Value = serde_json::from_str(&std::fs::read_to_string(path).expect("vectors")).expect("json");
        for vector in vectors["lists"].as_array().expect("a list") {
            let built = panel_list_path("/admin", "articles", &vector_request(&vector["request"]));
            assert_eq!(built.as_deref(), vector["path"].as_str(), "{}", vector["name"]);
        }
    }

    /// The panel's record paths, the SPA's and the CLI's are built from the same vectors.
    #[test]
    fn record_paths_match_the_shared_vectors() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ui/test/fixtures/panel-urls.json");
        let vectors: Value = serde_json::from_str(&std::fs::read_to_string(path).expect("vectors")).expect("json");
        let records = vectors["records"].as_array().expect("record vectors");
        assert!(records.len() >= 6);
        for vector in records {
            let (slug, id) = (vector["slug"].as_str().unwrap(), vector["id"].as_str().unwrap());
            assert_eq!(
                panel_record_path("/", slug, id),
                vector["spa"].as_str().unwrap(),
                "{vector}"
            );
            assert_eq!(
                panel_record_path("/admin", slug, id),
                format!("/admin{}", vector["spa"].as_str().unwrap()),
                "{vector}"
            );
            assert_eq!(
                api_record_file_path("/api", slug, id, "cover"),
                format!("/api{}/files/cover", vector["api"].as_str().unwrap()),
                "{vector}"
            );
        }
    }

    /// A record link's name is its label slugified.
    #[test]
    fn record_link_names_are_slugified_labels() {
        assert_eq!(slug_name("View in shop"), "view_in_shop");
        assert_eq!(slug_name("Supplier's products"), "supplier_s_products");
        assert_eq!(slug_name("  --Open (v2)!  "), "open_v2");
        assert_eq!(slug_name("Открыть"), "");
        let long = slug_name(&"Abc ".repeat(20));
        assert_eq!(long.len(), 39, "{long}");
        assert!(!long.ends_with('_'), "{long}");
    }

    #[test]
    fn one_url_safety_check() {
        for safe in ["/files/a.csv", "https://example.com/x", "https://example.com"] {
            assert!(safe_url(safe, Allowed::Https), "{safe}");
        }
        assert!(safe_url("http://example.com", Allowed::Http));
        for unsafe_url in [
            "http://example.com",
            "javascript:alert(1)",
            "data:text/html,x",
            "//evil.com",
            "/\\evil.com",
            "https://user@evil.com",
            "https://evil.com\\@good.com",
            "https:// example.com",
            "https://",
            "",
            "/a b",
            "ftp://example.com",
        ] {
            assert!(!safe_url(unsafe_url, Allowed::Https), "{unsafe_url}");
        }
        assert!(!safe_url("javascript:alert(1)", Allowed::Http));
    }

    #[test]
    fn list_links_hold_only_conjunctions() {
        let filter = FilterExpr::eq("status", "pending").and(FilterExpr::is_in("id", [1_i64, 2]));
        assert_eq!(
            list_query(&filter).as_deref(),
            Some("filter[status][eq]=pending&filter[id][in]=1%2C2")
        );
        assert!(list_query(&FilterExpr::Or(vec![FilterExpr::eq("a", 1)])).is_none());
        // A list link holds a list URL's filter, so anything else is no list link.
        assert!(OpenTarget::list("parcels", FilterExpr::Or(vec![FilterExpr::eq("a", 1)])).is_none());
        assert!(OpenTarget::list("parcels", filter.clone()).is_some());
        let commas = FilterExpr::is_in("number", ["A,1", "B\\2"]);
        assert_eq!(
            list_query(&commas).as_deref(),
            Some("filter[number][in]=A%5C%2C1%2CB%5C%5C2"),
            "commas and backslashes inside an element are escaped"
        );
        assert_eq!(encode_segment("foo bar/1"), "foo%20bar%2F1");
    }

    fn stored(kind: OpenKind, resource: Option<&str>, id: Option<&str>, spa: Option<&str>, href: &str) -> ResolvedOpen {
        ResolvedOpen {
            kind,
            resource: resource.map(str::to_owned),
            id: id.map(str::to_owned),
            filter: None,
            href: href.to_owned(),
            spa: spa.map(str::to_owned),
            audience: Audience::Everyone,
        }
    }

    /// Where a stored link opens under `web`.
    fn reopened(link: &ResolvedOpen, web: Option<&str>) -> Option<String> {
        link.target()?.href_under(web)
    }

    /// A stored record or list link that names no target opens nothing, on any panel: its cached
    /// `href` is never sent.
    #[test]
    fn a_malformed_stored_panel_link_opens_nothing() {
        let no_id = stored(OpenKind::Record, Some("parcels"), None, None, "/admin/cached");
        assert_eq!(reopened(&no_id, Some("/admin")), None);
        let no_filter = stored(OpenKind::List, Some("parcels"), None, None, "/admin/cached");
        assert_eq!(reopened(&no_filter, Some("/admin")), None);
        let mut odd_filter = stored(OpenKind::List, Some("parcels"), None, None, "/admin/cached");
        odd_filter.filter = Some(FilterExpr::Or(vec![FilterExpr::eq("a", "1"), FilterExpr::eq("b", "2")]));
        assert_eq!(reopened(&odd_filter, Some("/admin")), None);
    }

    /// An app path is answered as stored on every panel; a page of the panel is rebuilt under the
    /// web path, and opens nothing without one.
    #[test]
    fn app_paths_stay_and_panel_pages_follow_the_web_path() {
        let path = stored(OpenKind::Path, None, None, None, "/horizon");
        assert_eq!(reopened(&path, Some("/admin")).as_deref(), Some("/horizon"));
        assert_eq!(reopened(&path, None).as_deref(), Some("/horizon"));
        let page = stored(OpenKind::Path, None, None, Some("/approvals"), "/old/approvals");
        assert_eq!(reopened(&page, Some("/ops")).as_deref(), Some("/ops/approvals"));
        assert_eq!(reopened(&page, None), None);
        let record = stored(OpenKind::Record, Some("parcels"), Some("7"), None, "/old/x");
        assert_eq!(
            reopened(&record, Some("/ops")).as_deref(),
            Some("/ops/resources/parcels/records/7")
        );
        assert_eq!(reopened(&record, None), None);
        let external = stored(OpenKind::External, None, None, None, "https://example.com/x");
        assert_eq!(reopened(&external, None).as_deref(), Some("https://example.com/x"));
        assert!(external.target().unwrap().wire_under(None).unwrap().external);
    }

    /// Stored without a web path, a panel link keeps its target and an empty `href`, and opens
    /// under the web path the panel has later; an external URL or an app path keeps its `href`.
    #[test]
    fn a_target_stored_without_a_web_path_opens_later() {
        let record = ResolvedOpen::from_target_under(OpenTarget::record("parcels", "7"), None);
        assert_eq!(record.href, "");
        assert_eq!(record.resource.as_deref(), Some("parcels"));
        assert_eq!(
            reopened(&record, Some("/ops2")).as_deref(),
            Some("/ops2/resources/parcels/records/7")
        );
        let list = OpenTarget::list("parcels", FilterExpr::eq("team", "ops")).expect("a conjunction");
        let list = ResolvedOpen::from_target_under(list, None);
        assert_eq!(list.href, "");
        assert_eq!(
            reopened(&list, Some("/ops2")).as_deref(),
            Some("/ops2/resources/parcels?filter[team][eq]=ops")
        );
        let external = ResolvedOpen::from_target_under(OpenTarget::given(OpenKind::External, "https://e.com/x"), None);
        assert_eq!(external.href, "https://e.com/x");
        let path = ResolvedOpen::from_target_under(OpenTarget::given(OpenKind::Path, "/wiki/x"), None);
        assert_eq!(path.href, "/wiki/x");
        assert_eq!(reopened(&path, None).as_deref(), Some("/wiki/x"));
        // A list a URL can't hold is no target, on any panel.
        assert!(OpenTarget::list("parcels", FilterExpr::Or(vec![FilterExpr::eq("a", "1")])).is_none());
    }
}
