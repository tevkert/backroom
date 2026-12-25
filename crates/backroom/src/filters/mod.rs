//! Named filters and preset views: `Filter::toggle("low_stock", ..)`, `View::new("unpaid", ..)`.
//!
//! Both build on [`Clause`]: a named filter turns one typed input into a clause, a view is a
//! clause (static, or built per viewer with `filter_with`). Every clause is ANDed with the
//! operation's scope and the base clause, so it can only narrow. Availability is one rule for both:
//! the grant (`.agent()` for agents and services, `.roles`, admins for
//! opaque clauses) and readability of every column the clause reads.

use std::marker::PhantomData;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use laravel::model::Column;

use crate::context::{Actor, AdminContext, BackroomError, BackroomResult};
use crate::model_resource::IntoColumns;
use crate::policy::Clause;
use crate::relations::Availability;
use crate::resource::{ErasedResource, Sort};
use crate::security::enforce::{self, ListRequest};
use crate::security::{FilterExpr, can_read_field};
use crate::widget::Tone;
use crate::wire::manifest::{Dynamic, NamedFilter, ResourceBadge, ViewEntry};

mod filter;
pub(crate) mod quick;
mod view;

pub use filter::*;
pub use view::*;

/// Builds a resource file's named filters: `filters![Filter::toggle(..), Filter::new(..)]`.
#[macro_export]
macro_rules! filters {
    ($($filter:expr),* $(,)?) => {
        $crate::filters::Filters::new()$(.with($filter))*
    };
}
/// Builds a resource file's views: `views![View::new(..), ..]`.
#[macro_export]
macro_rules! views {
    ($($view:expr),* $(,)?) => {
        $crate::filters::Views::new()$(.with($view))*
    };
}

// --- Availability ------------------------------------------------------------------------------

/// The grant: non-human actors need `.agent()`, and `.roles` needs one of its roles.
fn granted(actor: &Actor, agent: bool, roles: Option<&[String]>) -> bool {
    (actor.is_human() || agent) && roles.is_none_or(|roles| actor.has_any_role(roles))
}

fn readable(res: &dyn ErasedResource, actor: &Actor, columns: &[String]) -> bool {
    columns
        .iter()
        .all(|column| res.field(column).is_some_and(|field| can_read_field(actor, field)))
}

/// Whether `actor` may use the named filter `def`. `S`-local: a filter
/// with a relation predicate is unavailable here; the kernel checks it with the actor's
/// relation availability.
pub fn filter_available(res: &dyn ErasedResource, actor: &Actor, def: &FilterDef) -> bool {
    filter_available_with(res, actor, def, &Availability::none())
}

/// [`filter_available`] over `availability`: a filter with relation predicates is
/// available when the actor has a plan for each of them.
pub(crate) fn filter_available_with(
    res: &dyn ErasedResource,
    actor: &Actor,
    def: &FilterDef,
    availability: &Availability,
) -> bool {
    def.error.is_none()
        && granted(actor, def.agent, def.roles.as_deref())
        && if def.is_select() {
            // A select is available while one of its options is.
            def.options
                .iter()
                .any(|option| option_usable(res, actor, def, option, availability))
        } else {
            readable(res, actor, &def.columns) && (def.related.is_empty() || availability.filter(&def.name))
        }
}

/// The availability key of the select option `key` of the filter `name`.
pub(crate) fn option_key(name: &str, key: &str) -> String {
    format!("{name}/{key}")
}

/// Whether `actor` may use the select option `option` of `def` (its own columns and relation
/// predicates; the filter's grant is checked apart).
fn option_usable(
    res: &dyn ErasedResource,
    actor: &Actor,
    def: &FilterDef,
    option: &SelectOption,
    availability: &Availability,
) -> bool {
    readable(res, actor, &option.columns)
        && (option.related.is_empty() || availability.filter(&option_key(&def.name, &option.key)))
}

/// The select option keys of `def` that `actor` may use (every key for another filter).
fn usable_keys<'a>(
    res: &dyn ErasedResource,
    actor: &Actor,
    def: &'a FilterDef,
    availability: &Availability,
) -> Option<Vec<&'a str>> {
    def.is_select().then(|| {
        def.options
            .iter()
            .filter(|option| option_usable(res, actor, def, option, availability))
            .map(|option| option.key.as_str())
            .collect()
    })
}

/// `def`'s input schema as `actor` sees it: a select offers only the options they may use.
pub(crate) fn input_schema_for(
    res: &dyn ErasedResource,
    actor: &Actor,
    def: &FilterDef,
    availability: &Availability,
) -> Value {
    let mut schema = def.input_schema();
    if let Some(keys) = usable_keys(res, actor, def, availability) {
        let keep = |value: &Value| value.as_str().is_some_and(|key| keys.contains(&key));
        if let Some(Value::Array(values)) = schema.get_mut("enum") {
            values.retain(keep);
        }
        if let Some(Value::Array(branches)) = schema.get_mut("oneOf") {
            branches.retain(|branch| branch.get("const").is_some_and(keep));
        }
    }
    schema
}

/// What a view gives one viewer.
pub(crate) enum ViewFor {
    /// Available, with its clause.
    Clause(Option<FilterExpr>),
    /// Not available to this viewer.
    Hidden,
    /// A `filter_with` clause that broke its contract (logged).
    Invalid(String),
}

/// The view `def` for `ctx`'s actor: the grant, readability of its columns, and (for `filter_with`)
/// the closure's result, which must be transparent and read only declared columns. A
/// static clause with relation predicates needs the actor's plans for them (`availability`); a
/// `filter_with` clause that returns one hides the view (relation predicates are static only).
pub(crate) fn view_for(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    def: &ViewDef,
    availability: &Availability,
) -> ViewFor {
    let actor = &ctx.actor;
    if !granted(actor, def.agent, def.roles.as_deref()) || !readable(res, actor, &def.columns()) {
        return ViewFor::Hidden;
    }
    match &def.clause {
        ViewClause::Static(None) => ViewFor::Clause(None),
        ViewClause::Static(Some(Ok(expr))) if expr.has_related() && !availability.view(&def.name) => ViewFor::Hidden,
        ViewClause::Static(Some(Ok(expr))) => ViewFor::Clause(Some(expr.clone())),
        ViewClause::Static(Some(Err(error))) => ViewFor::Invalid(error.clone()),
        ViewClause::Dynamic { reads, build } => match build(ctx) {
            None => ViewFor::Hidden,
            Some(Err(error)) => ViewFor::Invalid(error),
            Some(Ok(expr)) if expr.has_related() => {
                tracing::error!(
                    resource = res.slug(),
                    view = %def.name,
                    "backroom: `filter_with` built a relation predicate; the view is unavailable"
                );
                ViewFor::Hidden
            }
            Some(Ok(expr)) if expr.is_opaque() => {
                ViewFor::Invalid(format!("view `{}`: `filter_with` built an opaque clause", def.name))
            }
            Some(Ok(expr)) => match expr
                .columns()
                .into_iter()
                .find(|column| !reads.iter().any(|read| read == column))
            {
                Some(column) => ViewFor::Invalid(format!(
                    "view `{}`: `filter_with` read `{column}`, which it doesn't declare",
                    def.name
                )),
                None => ViewFor::Clause(Some(expr)),
            },
        },
    }
}

/// The views `ctx`'s actor may use, with their clauses (invalid ones are logged and left out).
pub(crate) fn available_views<'a>(
    res: &'a dyn ErasedResource,
    ctx: &AdminContext,
    availability: &Availability,
) -> Vec<(&'a ViewDef, Option<FilterExpr>)> {
    res.views()
        .iter()
        .filter_map(|def| match view_for(res, ctx, def, availability) {
            ViewFor::Clause(clause) => Some((def, clause)),
            ViewFor::Hidden => None,
            ViewFor::Invalid(error) => {
                tracing::error!(resource = res.slug(), view = %def.name, %error, "backroom: view left out");
                None
            }
        })
        .collect()
}

// --- Resolution (one place for every name) -----------------------------------------------------

/// What a list request's named filters and view resolved to.
#[derive(Debug, Default)]
pub(crate) struct Resolved {
    /// The condition names that were named filters (the field path skips them).
    pub(crate) handled: Vec<String>,
    /// The named filters' and the view's clauses, ANDed.
    pub(crate) clause: Option<FilterExpr>,
    /// The view's sort.
    pub(crate) sort: Option<Sort>,
    /// Each named filter's input as its closure received it, by filter name, in request order. An
    /// opaque clause serializes without its values, so a list cursor binds these instead.
    pub(crate) inputs: Vec<(String, Value)>,
}

/// A named-filter operand: query text (coerced by the input's schema type) or typed JSON (MCP).
#[non_exhaustive]
pub enum Operand<'a> {
    /// `filter[x]=v`.
    Text(&'a str),
    /// MCP's `{x: v}`.
    Json(&'a Value),
}

/// Normalizes one operand for `def`: toggles take exactly `true`; other inputs are coerced (text)
/// or taken as they are (JSON), then validated by the input profile.
///
/// # Errors
///
/// `422` on `filter.<name>`.
pub fn filter_input(def: &FilterDef, operand: &Operand<'_>) -> BackroomResult<Value> {
    let key = format!("filter.{}", def.name);
    let invalid = |message: &str| BackroomError::invalid_field(key.clone(), message.to_owned());
    match &def.input {
        FilterInput::Toggle => match operand {
            Operand::Text("true" | "1") | Operand::Json(Value::Bool(true)) => Ok(Value::Bool(true)),
            Operand::Text("false" | "0") | Operand::Json(Value::Bool(false)) => {
                Err(invalid("This filter is on or absent."))
            }
            _ => Err(invalid("This filter takes `true`.")),
        },
        FilterInput::Value { schema, wrapper } => {
            let value = match operand {
                Operand::Json(value) => (*value).clone(),
                // A relation filter's empty list text is an empty list (refused), not
                // one empty value.
                Operand::Text("") if def.reference.is_some() && schema.get("type") == Some(&json!("array")) => {
                    Value::Array(Vec::new())
                }
                Operand::Text(text) => coerce_text(schema, text),
            };
            crate::schema::profile::validate(wrapper, &json!({ "value": value })).map_err(|error| match error {
                BackroomError::Validation { mut fields, message } => {
                    let messages = fields.remove("value").unwrap_or_else(|| vec![message]);
                    let mut remapped = std::collections::BTreeMap::new();
                    remapped.insert(key.clone(), messages);
                    BackroomError::Validation {
                        message: crate::i18n::msg!("error.validation_failed"),
                        fields: remapped,
                    }
                }
                other => other,
            })?;
            Ok(value)
        }
    }
}

/// Query text as the schema's type: booleans (`true`/`false`/`1`/`0`), integers, numbers, and lists
/// in the reversible comma encoding. Text that doesn't parse stays text, so the profile rejects it.
fn coerce_text(schema: &Value, text: &str) -> Value {
    match schema.get("type").and_then(Value::as_str) {
        Some("boolean") => match text {
            "true" | "1" => Value::Bool(true),
            "false" | "0" => Value::Bool(false),
            other => Value::String(other.to_owned()),
        },
        Some("integer") => text
            .parse::<i64>()
            .map_or_else(|_| Value::String(text.to_owned()), Value::from),
        Some("number") => text
            .parse::<f64>()
            .ok()
            .and_then(serde_json::Number::from_f64)
            .map_or_else(|| Value::String(text.to_owned()), Value::Number),
        // A list past the schema's `maxItems` (or past any request's size) stays text, before its
        // items exist.
        Some("array") => {
            let max = schema
                .get("maxItems")
                .and_then(Value::as_u64)
                .and_then(|max| usize::try_from(max).ok())
                .unwrap_or(enforce::MAX_LIST_ITEMS)
                .min(enforce::MAX_LIST_ITEMS);
            enforce::split_list_at_most(text, max).map_or_else(
                || Value::String(text.to_owned()),
                |items| Value::Array(items.iter().map(|item| coerce_text(&schema["items"], item)).collect()),
            )
        }
        _ => Value::String(text.to_owned()),
    }
}

/// Builds `def`'s clause for `value` and re-checks it against the columns recorded at boot: a
/// clause outside them, or one that turned opaque, is a logged configuration error (500).
fn build_checked(res: &dyn ErasedResource, def: &FilterDef, value: &Value) -> BackroomResult<FilterExpr> {
    let config = |message: String| {
        tracing::error!(resource = res.slug(), filter = %def.name, %message, "backroom: named filter misbuilt");
        BackroomError::Internal(message)
    };
    let expr = (def.build)(value).map_err(|error| config(format!("filter `{}`: {error}", def.name)))?;
    // A relation predicate only as a toggle's or a select option's sample build
    // recorded it (and availability planned it). A value filter's build has its
    // reference's whole shape; a kernel-built one's nodes each have a reference node's shape.
    let recorded = || expr.related_nodes().into_iter().all(|node| def.related.contains(node));
    let shaped = match &def.reference {
        _ if def.is_toggle() || def.is_select() => !expr.has_related() || recorded(),
        Some(reference) if def.fixed => expr.related_nodes().into_iter().all(|node| {
            reference
                .related_nodes()
                .into_iter()
                .any(|reference| crate::relations::shape::same_shape(reference, node))
        }),
        Some(reference) => crate::relations::shape::same_shape(reference, &expr),
        None => !expr.has_related(),
    };
    if !shaped {
        tracing::error!(resource = res.slug(), filter = %def.name, "backroom: a named filter built a relation predicate its sample builds didn't, or a different shape");
        return Err(BackroomError::Forbidden(crate::i18n::msg!(
            "refusal.filter_by",
            name = def.name.as_str()
        )));
    }
    if expr.is_opaque() && !def.opaque {
        return Err(config(format!("filter `{}` turned opaque at runtime", def.name)));
    }
    if let Some(column) = expr
        .columns()
        .into_iter()
        .find(|column| !def.columns.iter().any(|known| known == column))
    {
        return Err(config(format!(
            "filter `{}` read `{column}`, outside the columns its sample builds read",
            def.name
        )));
    }
    Ok(expr)
}

/// `def`'s clause for the checked input `value`, as `actor` may use it: a select option
/// they can't use is a `403`; a relation predicate's inner clauses must compile on their targets
/// (`422` on `filter.<name>`), checked when the request has the panel (`rt`).
fn build_for(
    rt: Option<&crate::PanelRuntime>,
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    def: &FilterDef,
    value: &Value,
    availability: &Availability,
) -> BackroomResult<FilterExpr> {
    let actor = &ctx.actor;
    if let Some(keys) = usable_keys(res, actor, def, availability)
        && let Some(key) = value.as_str()
        && def.options.iter().any(|option| option.key == key)
        && !keys.contains(&key)
    {
        return Err(BackroomError::Forbidden(crate::i18n::msg!(
            "refusal.filter_option",
            name = def.name.as_str(),
            key = key
        )));
    }
    if let Some(provider) = &def.options_with {
        // Resolved by `prefetch_options` before this synchronous check; never resolved here.
        let key = filter_options_key(res, def);
        let choices = provider.resolved(ctx, &key).ok_or_else(|| {
            BackroomError::Forbidden(crate::i18n::msg!("refusal.filter_by", name = def.name.as_str()))
        })?;
        let operands: Vec<&Value> = match value {
            Value::Array(items) => items.iter().collect(),
            other => vec![other],
        };
        if operands
            .iter()
            .any(|operand| !crate::provider::offered(&choices, operand))
        {
            return Err(BackroomError::invalid_field(
                format!("filter.{}", def.name),
                crate::i18n::msg!("rule.not_offered"),
            ));
        }
    }
    let expr = build_checked(res, def, value)?;
    if let Some(rt) = rt
        && expr.has_related()
        && !def.is_toggle()
        && !def.is_select()
    {
        let fits = crate::relations::read::bind(rt, &expr, res.slug())
            .map_err(|error| error.to_string())
            .and_then(|bound| crate::relations::plan::check_nested(rt, &bound));
        if let Err(error) = fits {
            tracing::debug!(resource = res.slug(), filter = %def.name, %error, "backroom: a relation filter's value doesn't fit");
            return Err(BackroomError::invalid_field(
                format!("filter.{}", def.name),
                crate::i18n::msg!("filter.value_doesnt_fit"),
            ));
        }
    }
    Ok(expr)
}

/// The values the named filter `name` of `slug` offers `ctx`'s actor, searched by `q`
/// (labels), at most `limit` (1–200). The actor holds `List` and may use the filter; otherwise
/// (and for an unknown filter or one without a provider) `404`, before the provider runs.
///
/// # Errors
///
/// `404` as above, or the provider's error.
pub async fn filter_options(
    rt: &crate::PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    name: &str,
    q: Option<&str>,
    limit: u64,
) -> BackroomResult<Vec<crate::provider::Offered>> {
    let res = enforce::resource(rt, slug)
        .map_err(|_| BackroomError::NotFound)?
        .as_ref();
    let def = res
        .named_filters()
        .iter()
        .find(|def| def.name == name && def.options_with.is_some())
        .ok_or(BackroomError::NotFound)?;
    match enforce::authorize(res, ctx, crate::security::Op::List).await {
        Ok(_) => {}
        Err(error) if error.is_forbidden() => return Err(BackroomError::NotFound),
        Err(error) => return Err(error),
    }
    let availability = crate::relations::availability(rt, ctx, res).await?;
    if !filter_available_with(res, &ctx.actor, def, &availability) {
        return Err(BackroomError::NotFound);
    }
    let provider = def.options_with.as_ref().ok_or(BackroomError::NotFound)?;
    let choices = provider.choices(ctx, &filter_options_key(res, def)).await?;
    let limit = usize::try_from(limit.clamp(1, crate::provider::MAX_CHOICES as u64)).unwrap_or(20);
    Ok(crate::provider::searched(&choices, q, limit))
}

/// The request memo key of `def`'s option provider.
pub(crate) fn filter_options_key(res: &dyn ErasedResource, def: &FilterDef) -> String {
    format!("filter:{}.{}", res.slug(), def.name)
}

/// Runs the option providers of the named filters `request` uses that `ctx`'s actor
/// may use (once each per request), so the synchronous resolution can check operands. A hidden
/// filter's provider never runs.
///
/// # Errors
///
/// A provider's error.
pub(crate) async fn prefetch_options(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    request: &ListRequest,
    availability: &Availability,
) -> BackroomResult<()> {
    let names = request
        .conditions
        .iter()
        .map(|condition| condition.field.as_str())
        .chain(request.inputs.iter().map(|(name, _)| name.as_str()));
    for name in names {
        let Some(def) = res.named_filters().iter().find(|def| def.name == name) else {
            continue;
        };
        if let Some(provider) = &def.options_with
            && filter_available_with(res, &ctx.actor, def, availability)
        {
            provider.choices(ctx, &filter_options_key(res, def)).await?;
        }
    }
    Ok(())
}

/// Resolves a list request's view and named filters for `ctx`'s actor: one place for every name
/// (the operand table). Availability is checked before the operand, so a malformed input on a
/// hidden filter or view is the same `403` as an unknown name.
pub(crate) fn resolve(
    rt: Option<&crate::PanelRuntime>,
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    request: &ListRequest,
    availability: &Availability,
    today: jiff::civil::Date,
) -> BackroomResult<Resolved> {
    let actor = &ctx.actor;
    let resolved_on = |expr: FilterExpr| crate::security::relative::resolve(res, expr, today, ctx.timezone());
    let mut resolved = Resolved::default();
    let mut clauses: Vec<FilterExpr> = Vec::new();
    if let Some(name) = &request.view {
        let unknown = || BackroomError::Forbidden(format!("You can't use view `{name}`.").into());
        let def = res.views().iter().find(|def| &def.name == name).ok_or_else(unknown)?;
        match view_for(res, ctx, def, availability) {
            ViewFor::Clause(clause) => clauses.extend(clause.map(resolved_on)),
            ViewFor::Hidden => return Err(unknown()),
            ViewFor::Invalid(error) => {
                tracing::error!(resource = res.slug(), view = %def.name, %error, "backroom: view misbuilt");
                return Err(BackroomError::Internal(error));
            }
        }
        resolved.sort.clone_from(&def.sort);
    }
    let named = |name: &str| res.named_filters().iter().find(|def| def.name == name);
    let refuse = |name: &str| BackroomError::Forbidden(crate::i18n::msg!("refusal.filter_by", name = name));
    for condition in &request.conditions {
        let Some(def) = named(&condition.field) else {
            continue;
        };
        if !filter_available_with(res, actor, def, availability) {
            return Err(refuse(&def.name));
        }
        if condition.explicit_op {
            return Err(BackroomError::invalid_field(
                format!("filter.{}", def.name),
                format!("Named filters take one value: `filter[{}]=…`.", def.name),
            ));
        }
        let text = match &condition.value {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        let value = filter_input(def, &Operand::Text(&text))?;
        clauses.push(resolved_on(build_for(rt, res, ctx, def, &value, availability)?));
        resolved.handled.push(def.name.clone());
        resolved.inputs.push((def.name.clone(), value));
    }
    for (name, value) in &request.inputs {
        match named(name) {
            Some(def) => {
                if !filter_available_with(res, actor, def, availability) {
                    return Err(refuse(name));
                }
                let value = filter_input(def, &Operand::Json(value))?;
                clauses.push(resolved_on(build_for(rt, res, ctx, def, &value, availability)?));
                resolved.handled.push(def.name.clone());
                resolved.inputs.push((def.name.clone(), value));
            }
            None => {
                let usable = res
                    .field(name)
                    .is_some_and(|field| field.filterable && can_read_field(actor, field));
                let unfilterable = res
                    .field(name)
                    .is_some_and(|field| crate::security::enforce::plainly_unfilterable(actor, field));
                return Err(if usable {
                    BackroomError::invalid_field(format!("filters.{name}"), "Give each field an object of operators.")
                } else if unfilterable {
                    crate::security::enforce::unfilterable(name)
                } else {
                    refuse(name)
                });
            }
        }
    }
    resolved.clause = match clauses.len() {
        0 => None,
        1 => clauses.pop(),
        _ => Some(FilterExpr::And(clauses)),
    };
    Ok(resolved)
}

// --- Counts, badges, and the manifest ----------------------------------------------------------

/// One view's count.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "One view's count (`backroom::filters::ViewCount`).")
)]
#[non_exhaustive]
pub struct ViewCount {
    /// The view.
    pub name: String,
    /// Its count (`null` with `.count(false)` or `Totals::Off`).
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "Its count, or `null` when the view or the resource doesn't count.")
    )]
    pub count: Option<u64>,
    /// Whether `count` is exact.
    pub exact: bool,
}

/// `GET /resources/{slug}/views`: each available view's count over the `Op::List` scope, the base
/// clause, and the view's clause (no chips or search), capped by the resource's totals.
///
/// # Errors
///
/// `404` for an unknown resource, `403` when the actor can't list it, or a store's error.
pub async fn view_counts(rt: &crate::PanelRuntime, ctx: &AdminContext, slug: &str) -> BackroomResult<Vec<ViewCount>> {
    view_counts_trashed(rt, ctx, slug, crate::context::Trashed::Without).await
}

/// [`view_counts`] in a trash mode (the Deleted list's tabs count trashed rows).
///
/// # Errors
///
/// As [`view_counts`] and [`enforce::trash_scope`].
pub async fn view_counts_trashed(
    rt: &crate::PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    trashed: crate::context::Trashed,
) -> BackroomResult<Vec<ViewCount>> {
    let request = ListRequest {
        trashed: Some(trashed),
        ..ListRequest::default()
    };
    view_counts_matching(rt, ctx, slug, request).await
}

/// [`view_counts`] narrowed by a list request's search, filter conditions, named-filter inputs and
/// trash mode, so each tab counts the rows the list would show on that tab with the current chips
/// and search. The request's view, sort, paging and fields are ignored: every tab names its own
/// view, and none of the rest changes a count.
///
/// The chips and search are checked once, before any count, exactly as the list checks them: an
/// unknown, hidden or unfilterable field refuses the whole reply rather than leaving every tab
/// blank.
///
/// # Errors
///
/// As [`view_counts_trashed`], and the list's own refusal of the request's search or conditions.
pub async fn view_counts_matching(
    rt: &crate::PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    request: ListRequest,
) -> BackroomResult<Vec<ViewCount>> {
    let res = enforce::resource(rt, slug)?.as_ref();
    let trashed = request.trashed.unwrap_or_default();
    let (mode, scope) = enforce::trash_scope(res, ctx, crate::security::Op::List, trashed).await?;
    let ctx = &ctx.with_trashed(mode);
    // Each count goes through the list's own preparation, so it selects the list's rows.
    let availability = crate::relations::availability(rt, ctx, res).await?;
    // One read of the panel's clock for every view's relative days.
    let today = crate::metric::today_in(ctx.timezone());
    let base = ListRequest {
        search: request.search,
        filter: request.filter,
        conditions: request.conditions,
        inputs: request.inputs,
        // The trash mode is already in `ctx` and `scope`.
        today: Some(today),
        ..ListRequest::default()
    };
    let narrowed =
        base.search.is_some() || base.filter.is_some() || !base.conditions.is_empty() || !base.inputs.is_empty();
    if narrowed {
        // A refused chip refuses the reply: one failing view below only blanks its own tab.
        enforce::checked_list_query(rt, res, ctx.clone(), scope.clone(), base.clone(), Some(&availability)).await?;
    }
    let mut counts = Vec::new();
    for (def, _) in available_views(res, ctx, &availability) {
        let total = if def.count && res.totals() != crate::resource::Totals::Off {
            match view_count(rt, ctx, res, def, scope.clone(), &availability, &base).await {
                Ok(total) => total,
                Err(error) => {
                    // One failing view count leaves its slot empty, not the whole tab bar.
                    tracing::error!(resource = res.slug(), view = %def.name, %error, "backroom: view count failed");
                    crate::resource::Total::Unavailable
                }
            }
        } else {
            crate::resource::Total::Unavailable
        };
        counts.push(ViewCount {
            name: def.name.clone(),
            count: total.value(),
            exact: total.is_exact(),
        });
    }
    Ok(counts)
}

/// The count of the view `def` under `scope`: the list request `base` with `view=<name>`,
/// validated and counted as `/count` counts it.
async fn view_count(
    rt: &crate::PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    def: &ViewDef,
    scope: Option<FilterExpr>,
    availability: &Availability,
    base: &ListRequest,
) -> BackroomResult<crate::resource::Total> {
    let request = ListRequest {
        view: Some(def.name.clone()),
        ..base.clone()
    };
    let listed = enforce::checked_list_query(rt, res, ctx.clone(), scope, request, Some(availability)).await?;
    enforce::count_checked(res, &listed).await
}

/// A request with no chips or search, its relative days resolved on `today`.
fn on_day(today: jiff::civil::Date) -> ListRequest {
    ListRequest {
        today: Some(today),
        ..ListRequest::default()
    }
}

/// One `count_matching` over `scope` ∧ `clause`, after `check_store`.
async fn count_clause(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    scope: Option<FilterExpr>,
    clause: Option<FilterExpr>,
) -> BackroomResult<crate::resource::Total> {
    let query = crate::resource::ListQuery {
        filter: clause.clone(),
        ..crate::resource::ListQuery::default()
    };
    enforce::check_store(res, &query)?;
    res.store()
        .count_matching(
            ctx,
            crate::resource::CountQuery {
                filter: FilterExpr::and_opt(clause, scope),
                search: None,
                cap: res.totals().cap(),
            },
        )
        .await
}

/// One sidebar badge.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "One sidebar badge (`backroom::filters::Badge`).")
)]
#[non_exhaustive]
pub struct Badge {
    /// The count.
    pub count: u64,
    /// Whether it is exact.
    pub exact: bool,
    /// The tone.
    pub tone: Tone,
    /// The view it counts (`null` for a whole-resource badge).
    pub view: Option<String>,
    /// The view's label.
    pub label: Option<String>,
}

/// A view with its clause for one viewer.
type ViewWithClause<'a> = (&'a ViewDef, Option<FilterExpr>);

/// The badge a resource gives `ctx`'s actor, before counting: its tone and view.
fn badge_source<'a>(
    res: &'a dyn ErasedResource,
    ctx: &AdminContext,
    availability: &Availability,
) -> Option<(Tone, Option<ViewWithClause<'a>>)> {
    if let Some(tone) = res.badge() {
        return Some((tone, None));
    }
    let def = res.views().iter().find(|def| def.badge.is_some())?;
    match view_for(res, ctx, def, availability) {
        ViewFor::Clause(clause) => Some((def.badge?, Some((def, clause)))),
        ViewFor::Hidden => None,
        ViewFor::Invalid(error) => {
            tracing::error!(resource = res.slug(), view = %def.name, %error, "backroom: badge view left out");
            None
        }
    }
}

/// `GET /badges`: every resource badge `ctx`'s actor gets, each one `count_matching` over the
/// `Op::List` scope, the base clause, and the badge view's clause, on live rows. `0` gives no badge.
///
/// # Errors
///
/// A store's error.
pub async fn badges(
    rt: &crate::PanelRuntime,
    ctx: &AdminContext,
) -> BackroomResult<std::collections::BTreeMap<String, Badge>> {
    badges_on(rt, ctx, crate::metric::today_in(ctx.timezone())).await
}

/// [`badges`] with every badge view's relative days resolved on `today` (one read of the clock
/// for the whole `/badges` reply).
pub(crate) async fn badges_on(
    rt: &crate::PanelRuntime,
    ctx: &AdminContext,
    today: jiff::civil::Date,
) -> BackroomResult<std::collections::BTreeMap<String, Badge>> {
    let mut badges = std::collections::BTreeMap::new();
    for res in rt.resources() {
        let res = res.as_ref();
        // Relation availability only where a badge view needs it.
        let availability = if res.badge().is_none() && res.views().iter().any(|def| def.badge.is_some()) {
            crate::relations::availability_or_none(rt, ctx, res).await
        } else {
            Availability::none()
        };
        let Some((tone, view)) = badge_source(res, ctx, &availability) else {
            continue;
        };
        let Ok(scope) = enforce::authorize(res, ctx, crate::security::Op::List).await else {
            continue;
        };
        let counted = match &view {
            Some((def, _)) => view_count(rt, ctx, res, def, scope, &availability, &on_day(today)).await,
            None => count_clause(res, ctx, scope, None).await,
        };
        let total = match counted {
            Ok(total) => total,
            Err(error) => {
                // One resource's failing count drops only its own badge.
                tracing::error!(resource = res.slug(), %error, "backroom: badge count failed");
                continue;
            }
        };
        let Some(count) = total.value().filter(|count| *count > 0) else {
            continue;
        };
        badges.insert(
            res.slug().to_owned(),
            Badge {
                count,
                exact: total.is_exact(),
                tone,
                view: view.as_ref().map(|(def, _)| def.name.clone()),
                label: view.as_ref().map(|(def, _)| def.label.clone()),
            },
        );
    }
    Ok(badges)
}

/// `GET /badges`' `pages`: each badge of a page that admits `ctx`'s actor, counted as
/// a resource badge is (the `List` scope, the view's clause, the count cap; none at zero, on a
/// hidden view or on a store error), without resolving the page's boards.
///
/// # Errors
///
/// None today; a failing count drops only its own badge.
pub async fn page_badges(
    rt: &crate::PanelRuntime,
    ctx: &AdminContext,
) -> BackroomResult<std::collections::BTreeMap<String, Badge>> {
    page_badges_on(rt, ctx, crate::metric::today_in(ctx.timezone())).await
}

/// [`page_badges`] with the views' relative days resolved on `today`.
pub(crate) async fn page_badges_on(
    rt: &crate::PanelRuntime,
    ctx: &AdminContext,
    today: jiff::civil::Date,
) -> BackroomResult<std::collections::BTreeMap<String, Badge>> {
    let mut badges = std::collections::BTreeMap::new();
    for page in rt.pages() {
        let Some((slug, view, tone)) = &page.badge else {
            continue;
        };
        if !crate::pages::admits(page, ctx) {
            continue;
        }
        let Some(res) = rt.resource(slug) else { continue };
        let res = res.as_ref();
        let def = match view {
            Some(name) => match res.views().iter().find(|def| &def.name == name) {
                Some(def) => Some(def),
                None => continue,
            },
            None => None,
        };
        let availability = if def.is_some() {
            crate::relations::availability_or_none(rt, ctx, res).await
        } else {
            Availability::none()
        };
        if let Some(def) = def {
            match view_for(res, ctx, def, &availability) {
                ViewFor::Clause(_) => {}
                ViewFor::Hidden => continue,
                ViewFor::Invalid(error) => {
                    tracing::error!(page = %page.id, view = %def.name, %error, "backroom: page badge view left out");
                    continue;
                }
            }
        }
        let Ok(scope) = enforce::authorize(res, ctx, crate::security::Op::List).await else {
            continue;
        };
        let counted = match def {
            Some(def) => view_count(rt, ctx, res, def, scope, &availability, &on_day(today)).await,
            None => count_clause(res, ctx, scope, None).await,
        };
        let total = match counted {
            Ok(total) => total,
            Err(error) => {
                tracing::error!(page = %page.id, %error, "backroom: page badge count failed");
                continue;
            }
        };
        let Some(count) = total.value().filter(|count| *count > 0) else {
            continue;
        };
        badges.insert(
            page.id.clone(),
            Badge {
                count,
                exact: total.is_exact(),
                tone: *tone,
                view: def.map(|def| def.name.clone()),
                label: def.map(|def| def.label.clone()),
            },
        );
    }
    Ok(badges)
}

/// The query string the panel opens the resource with for `ctx`'s actor: the default view, the
/// named filters' defaults, and the default filters, each only when the actor may use it
/// (`""` when nothing applies).
/// `S`-local: views and filters with relation predicates are left out.
pub fn home(res: &dyn ErasedResource, ctx: &AdminContext) -> String {
    home_with(res, ctx, &Availability::none())
}

/// [`home`] over the actor's relation `availability`.
pub(crate) fn home_with(res: &dyn ErasedResource, ctx: &AdminContext, availability: &Availability) -> String {
    let actor = &ctx.actor;
    let mut parts: Vec<String> = Vec::new();
    let encode = |text: &str| form_urlencoded::byte_serialize(text.as_bytes()).collect::<String>();
    if let Some((def, _)) = available_views(res, ctx, availability)
        .into_iter()
        .find(|(def, _)| def.default)
    {
        parts.push(format!("view={}", encode(&def.name)));
    }
    for def in res.named_filters() {
        let Some(default) = &def.default else {
            continue;
        };
        if !filter_available_with(res, actor, def, availability) {
            continue;
        }
        // A default option this viewer can't use is dropped (their list starts unfiltered).
        if let Some(keys) = usable_keys(res, actor, def, availability)
            && !default.as_str().is_some_and(|key| keys.contains(&key))
        {
            continue;
        }
        parts.push(format!("filter[{}]={}", def.name, encode(&input_text(default))));
    }
    if let Some(defaults) = res.default_filters() {
        for (field, op, value) in chips(defaults).unwrap_or_default() {
            let usable = res
                .field(&field)
                .is_some_and(|candidate| candidate.filterable && can_read_field(actor, candidate));
            if usable {
                parts.push(format!("filter[{field}][{op}]={}", encode(&value)));
            }
        }
    }
    // The panel's grouping, when this viewer may group by its field.
    if let Some(choice) = &res.list_shape().default_group_by
        && let Ok(Some(asked)) = crate::list_shape::groups::parse(choice)
        && crate::list_shape::groups::options(res, actor)
            .iter()
            .any(|option| option.field == asked.field)
    {
        parts.push(format!("group_by={}", encode(choice)));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("?{}", parts.join("&"))
    }
}

/// A named-filter value as query text (lists in the reversible comma encoding).
fn input_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(items) => enforce::join_list(&items.iter().map(input_text).collect::<Vec<_>>()),
        other => other.to_string(),
    }
}

/// Default filters as chips `(field, op, value)`: an AND of single-field comparisons, or `None`.
pub(crate) fn chips(expr: &FilterExpr) -> Option<Vec<(String, &'static str, String)>> {
    use crate::security::FilterValue;

    let text = |value: &FilterValue| match value {
        FilterValue::Str(text) => Some(text.clone()),
        FilterValue::Int(int) => Some(int.to_string()),
        FilterValue::Float(float) => Some(float.to_string()),
        FilterValue::Bool(flag) => Some(flag.to_string()),
        FilterValue::Uuid(uuid) => Some(uuid.to_string()),
        FilterValue::Null | FilterValue::Relative(_) => None,
    };
    let one = |expr: &FilterExpr| -> Option<(String, &'static str, String)> {
        Some(match expr {
            FilterExpr::Eq { col, val } => (col.clone(), "eq", text(val)?),
            FilterExpr::Ne { col, val } => (col.clone(), "ne", text(val)?),
            FilterExpr::Gt { col, val } => (col.clone(), "gt", text(val)?),
            FilterExpr::Gte { col, val } => (col.clone(), "gte", text(val)?),
            FilterExpr::Lt { col, val } => (col.clone(), "lt", text(val)?),
            FilterExpr::Lte { col, val } => (col.clone(), "lte", text(val)?),
            FilterExpr::Contains { col, val } => (col.clone(), "contains", val.clone()),
            FilterExpr::IsNull { col, is_null } => (col.clone(), "null", is_null.to_string()),
            FilterExpr::In { col, vals } => {
                let items: Vec<String> = vals.iter().map(text).collect::<Option<_>>()?;
                (col.clone(), "in", enforce::join_list(&items))
            }
            FilterExpr::And(_)
            | FilterExpr::Or(_)
            | FilterExpr::Sql(_)
            | FilterExpr::Related { .. }
            | FilterExpr::Columns { .. } => return None,
        })
    };
    match expr {
        FilterExpr::And(items) => items.iter().map(one).collect(),
        other => one(other).map(|chip| vec![chip]),
    }
}

/// The manifest's `filters`, `views`, `badge`, and `home` for an actor, and whether a view is built
/// per viewer (which turns `scope_dynamic` on).
pub(crate) struct ListKeys {
    pub(crate) filters: Vec<NamedFilter>,
    pub(crate) views: Vec<ViewEntry>,
    pub(crate) badge: Option<ResourceBadge>,
    pub(crate) home: String,
    pub(crate) dynamic_views: bool,
}

impl ListKeys {
    /// The keys written into a JSON report, `scope_dynamic` turned on for a `filter_with` view.
    pub(crate) fn write_into(self, keys: &mut Value) {
        keys["filters"] = serde_json::to_value(self.filters).unwrap_or_default();
        keys["views"] = serde_json::to_value(self.views).unwrap_or_default();
        keys["badge"] = serde_json::to_value(self.badge).unwrap_or_default();
        keys["home"] = self.home.into();
        if self.dynamic_views {
            keys["scope_dynamic"] = true.into();
        }
    }
}

/// The manifest's `filters`, `views`, `badge`, and `home` for `ctx`'s actor.
pub(crate) async fn manifest_keys(
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    availability: &Availability,
) -> ListKeys {
    let actor = &ctx.actor;
    let filters = res
        .named_filters()
        .iter()
        .filter(|def| filter_available_with(res, actor, def, availability))
        .map(|def| NamedFilter {
            name: def.name.clone(),
            label: def.label.clone(),
            help: def.help.clone(),
            input_schema: input_schema_for(res, actor, def, availability),
            options: def.options_with.as_ref().map(|_| Dynamic::Dynamic),
        })
        .collect();
    let views = available_views(res, ctx, availability)
        .into_iter()
        .map(|(def, _)| ViewEntry {
            name: def.name.clone(),
            label: def.label.clone(),
            help: def.help.clone(),
            badge: def.badge,
            count: def.count && res.totals() != crate::resource::Totals::Off,
            // Built per viewer (`filter_with`, `View::owned`).
            per_viewer: def.is_dynamic(),
            list_columns: def
                .list_columns
                .as_ref()
                .map(|columns| {
                    columns
                        .iter()
                        .filter(|name| {
                            enforce::readable_fields_with(res, actor, availability).any(|field| &field.name == *name)
                        })
                        .cloned()
                        .collect::<Vec<_>>()
                })
                .filter(|columns| !columns.is_empty()),
        })
        .collect();
    let listable = enforce::authorize(res, ctx, crate::security::Op::List).await.is_ok();
    let badge = badge_source(res, ctx, availability)
        .filter(|_| listable)
        .map(|(tone, view)| ResourceBadge {
            tone,
            view: view.map(|(def, _)| def.name.clone()),
        });
    ListKeys {
        filters,
        views,
        badge,
        home: home_with(res, ctx, availability),
        dynamic_views: res.views().iter().any(ViewDef::is_dynamic),
    }
}

/// The boot checks of a resource's named filters, views, badges, and default filters: the first
/// problem (see [`validate_all`]).
#[cfg(test)]
pub(crate) fn validate(res: &dyn ErasedResource) -> Result<(), String> {
    validate_all(res, true).into_iter().next().map_or(Ok(()), Err)
}

/// The boot checks of a resource's named filters, views, badges, and default filters: each named
/// filter's and each view's first problem, then the resource-wide ones. Without `views` (a clause
/// of the resource that doesn't compile, already reported) the views and default filters are
/// skipped, since their clauses fail for the same reason. Default filters holding a relation
/// predicate are the relation registry's to refuse, so they're skipped too. A store that can't
/// filter is reported once, at the first filter or view.
pub(crate) fn validate_all(res: &dyn ErasedResource, views: bool) -> Vec<String> {
    let mut problems = Vec::new();
    let mut unfilterable_reported = false;
    let store = res.store();
    let filterable = store.capabilities().filterable && store.supports_filter_expr();
    let valid_name = |name: &str| {
        name.starts_with(|c: char| c.is_ascii_lowercase())
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    };
    let mut names: Vec<&str> = Vec::new();
    for def in res.named_filters() {
        let mut one = || -> Result<(), String> {
            let name = def.name.as_str();
            if !valid_name(name) {
                return Err(format!("filter `{name}`: names are lowercase letters, digits, and `_`"));
            }
            if res.field(name).is_some() || names.contains(&name) {
                return Err(format!("filter `{name}` clashes with a field or another filter"));
            }
            names.push(name);
            if let Some(error) = &def.error {
                return Err(format!("filter `{name}`: {}", error.trim_start_matches("sample: ")));
            }
            // A provider gives a scalar or list input its values, alone.
            if def.options_with.is_some() {
                let enumerated = |schema: &Value| schema.get("enum").is_some() || schema["items"].get("enum").is_some();
                match &def.input {
                    FilterInput::Toggle => {
                        return Err(format!(
                            "filter `{name}`: `.options_with` needs an input; a toggle takes none"
                        ));
                    }
                    _ if def.is_select() || !def.labels.is_empty() => {
                        return Err(format!(
                            "filter `{name}`: `.options_with` can't go with a select or `.labels`; the provider gives the labels"
                        ));
                    }
                    FilterInput::Value { schema, .. } if enumerated(schema) => {
                        return Err(format!(
                            "filter `{name}`: `.options_with` can't go on an enum input; the enum has its values"
                        ));
                    }
                    FilterInput::Value { .. } => {}
                }
            }
            check_dependencies(res, &format!("filter `{name}`"), &def.columns)?;
            if !filterable {
                if std::mem::replace(&mut unfilterable_reported, true) {
                    return Ok(());
                }
                return Err(format!("filter `{name}`: the store can't filter"));
            }
            if def.opaque && !store.supports_sql_conditions() {
                return Err(format!(
                    "filter `{name}` is opaque, and the store can't apply opaque conditions"
                ));
            }
            if !def.labels.is_empty() {
                let members: Vec<Value> = match &def.input {
                    FilterInput::Value { schema, .. } if schema.get("type") == Some(&json!("boolean")) => {
                        vec![json!(true), json!(false)]
                    }
                    FilterInput::Value { schema, .. } => schema
                        .get("enum")
                        .and_then(Value::as_array)
                        .cloned()
                        .ok_or_else(|| format!("filter `{name}`: `.labels` goes on bool and enum inputs"))?,
                    FilterInput::Toggle => {
                        return Err(format!("filter `{name}`: `.labels` goes on bool and enum inputs"));
                    }
                };
                if let Some((value, _)) = def.labels.iter().find(|(value, _)| !members.contains(value)) {
                    return Err(format!(
                        "filter `{name}`: `.labels` names {value}, which isn't an input value"
                    ));
                }
            }
            if let Some(default) = &def.default
                && !def.accepts(default)
            {
                return Err(format!("filter `{name}`: the default {default} isn't a valid input"));
            }
            Ok(())
        };
        if let Err(problem) = one() {
            problems.push(problem);
        }
    }
    let mut seen: Vec<&str> = Vec::new();
    for def in res.views().iter().filter(|_| views) {
        let mut one = || -> Result<(), String> {
            let name = def.name.as_str();
            if !valid_name(name) || name == "all" {
                return Err(format!(
                    "view `{name}`: names are lowercase letters, digits, and `_`, and `all` is the implicit tab"
                ));
            }
            if seen.contains(&name) {
                return Err(format!("view `{name}` is declared twice"));
            }
            seen.push(name);
            if let Some(columns) = &def.list_columns {
                crate::resource_list::check_columns(res, columns).map_err(|why| format!("view `{name}`: {why}"))?;
            }
            if let ViewClause::Static(Some(Err(error))) = &def.clause {
                return Err(format!("view `{name}`: {error}"));
            }
            check_dependencies(res, &format!("view `{name}`"), &def.columns())?;
            if !filterable {
                if std::mem::replace(&mut unfilterable_reported, true) {
                    return Ok(());
                }
                return Err(format!("view `{name}`: the store can't filter"));
            }
            if def.opaque() && !store.supports_sql_conditions() {
                return Err(format!(
                    "view `{name}` is opaque, and the store can't apply opaque conditions"
                ));
            }
            if let Some(sort) = &def.sort
                && !res.field(&sort.field).is_some_and(|field| field.sortable)
            {
                return Err(format!("view `{name}` sorts by `{}`, which isn't sortable", sort.field));
            }
            if def.badge.is_some() && !def.count {
                return Err(format!("view `{name}` is a badge, so it needs its count"));
            }
            Ok(())
        };
        if let Err(problem) = one() {
            problems.push(problem);
        }
    }
    if res.views().iter().filter(|def| def.default).count() > 1 {
        problems.push("only one view can be the default".to_owned());
    }
    let badges = res.views().iter().filter(|def| def.badge.is_some()).count() + usize::from(res.badge().is_some());
    if badges > 1 {
        problems.push("a resource has at most one badge (`o.badge` or one view's `.badge`)".to_owned());
    } else if badges == 1 && res.totals() == crate::resource::Totals::Off {
        problems.push("a badge counts, so it can't go on a `Totals::Off` resource".to_owned());
    }
    let defaults = || -> Result<(), String> {
        if res.default_filters().is_some_and(FilterExpr::has_relative) {
            return Err(
                "default_filters: a day relative to today can't be written in the list's URL; use a view".to_owned(),
            );
        }
        if let Some(defaults) = res
            .default_filters()
            .filter(|defaults| views && !defaults.has_related())
        {
            let Some(chips) = chips(defaults) else {
                return Err(
                    "default_filters: use a view for OR or complex defaults (only single-field comparisons, ANDed)"
                        .to_owned(),
                );
            };
            for (field, ..) in chips {
                if res.field(&field).is_none_or(|candidate| !candidate.filterable) {
                    return Err(format!("default_filters: `{field}` isn't a filterable field"));
                }
            }
        }
        Ok(())
    };
    if let Err(problem) = defaults() {
        problems.push(problem);
    }
    problems
}

/// One validator for filters and views: every column a clause reads (transparent operands, opaque
/// reads, `filter_with` reads, `.reads`) must be a declared field, neither write-only nor
/// `redact()`, so a redacted column never drives membership, a count, or a badge.
pub(crate) fn check_dependencies(res: &dyn ErasedResource, what: &str, columns: &[String]) -> Result<(), String> {
    for column in columns {
        match res.field(column) {
            Some(field) if !field.is_write_only() && !field.redact_in_audit && !field.computed => {}
            _ => {
                return Err(format!(
                    "{what} reads `{column}`, which isn't a declared, readable, unredacted column"
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discovery::BuildContext;
    use crate::model_resource::{Config, build_draft};
    use crate::policy::field;
    use laravel::model::model;
    use laravel::time::Timestamp;

    #[model]
    #[derive(crate::Admin)]
    pub struct Lot {
        pub id: i64,
        pub name: String,
        pub secret: Option<String>,
        pub qty: i64,
        pub flag: bool,
        pub meta: Option<serde_json::Value>,
        pub created_at: Timestamp,
        pub updated_at: Timestamp,
    }

    fn boot(configure: impl FnOnce(&mut Config<Lot>)) -> Result<(), String> {
        let mut config = Config::<Lot>::default();
        configure(&mut config);
        let resource = build_draft::<Lot>(&BuildContext::default(), config)?.finish(&|_| None);
        validate(resource.as_ref())
    }

    fn refused(configure: impl FnOnce(&mut Config<Lot>), expected: &str) {
        let error = boot(configure).expect_err("boot should fail");
        assert!(error.contains(expected), "{error}");
    }

    #[test]
    fn dependencies_are_declared_readable_and_unredacted() {
        refused(
            |c| {
                c.fields.field(Lot::secret).redact();
                c.views = vec![
                    View::<Lot>::new("s", "S")
                        .filter(field(Lot::secret).is_null())
                        .into_def(),
                ];
            },
            "view `s` reads `secret`",
        );
        refused(
            |c| {
                c.fields.field(Lot::secret).redact();
                c.views = vec![
                    View::<Lot>::new("mine", "Mine")
                        .filter_with((Lot::secret,), |_| Some(field(Lot::secret).is_null()))
                        .into_def(),
                ];
            },
            "view `mine` reads `secret`",
        );
        refused(
            |c| {
                c.fields.field(Lot::secret).redact();
                c.filters = vec![Filter::<Lot>::new("s", |value: String| field(Lot::secret).eq(value)).into_def()];
            },
            "filter `s` reads `secret`",
        );
        refused(
            |c| {
                c.fields.field(Lot::secret).redact();
                c.filters = vec![
                    Filter::<Lot>::toggle("t", || field(Lot::qty).gt(1_i64))
                        .reads((Lot::secret,))
                        .into_def(),
                ];
            },
            "filter `t` reads `secret`",
        );
    }

    #[test]
    fn named_filters_are_well_formed() {
        refused(
            |c| c.filters = vec![Filter::<Lot>::toggle("Bad-Name", || field(Lot::flag).eq(true)).into_def()],
            "names are lowercase",
        );
        refused(
            |c| c.filters = vec![Filter::<Lot>::toggle("name", || field(Lot::flag).eq(true)).into_def()],
            "clashes with a field",
        );
        refused(
            |c| {
                c.filters = vec![
                    Filter::<Lot>::new("broken", |_: bool| field(Lot::meta).eq(serde_json::json!([1]))).into_def(),
                ];
            },
            "fails to build",
        );
        refused(
            |c| {
                c.filters = vec![
                    Filter::<Lot>::new("qty_at_least", |n: i64| field(Lot::qty).ge(n))
                        .labels([(true, "Yes")])
                        .into_def(),
                ];
            },
            "`.labels` goes on bool and enum inputs",
        );
        refused(
            |c| {
                c.filters = vec![
                    Filter::<Lot>::new("flagged", |on: bool| field(Lot::flag).eq(on))
                        .default("maybe")
                        .into_def(),
                ];
            },
            "isn't a valid input",
        );
        let samples = Filter::<Lot>::new("flagged", |on: bool| {
            if on {
                field(Lot::flag).eq(true)
            } else {
                field(Lot::qty).eq(0_i64)
            }
        })
        .into_def();
        assert_eq!(samples.columns, ["flag", "qty"], "both boolean branches are sampled");
    }

    /// A built resource over a store that can't filter.
    struct Unfiltered(Arc<dyn ErasedResource>, crate::page_actions::PageActions);

    impl ErasedResource for Unfiltered {
        fn slug(&self) -> &str {
            self.0.slug()
        }
        fn label(&self) -> &str {
            self.0.label()
        }
        fn plural_label(&self) -> &str {
            self.0.plural_label()
        }
        fn id_field(&self) -> &str {
            self.0.id_field()
        }
        fn icon(&self) -> Option<&str> {
            None
        }
        fn title_field(&self) -> Option<&str> {
            None
        }
        fn fields(&self) -> &[crate::schema::FieldDef] {
            self.0.fields()
        }
        fn access<'a>(
            &'a self,
            ctx: &'a AdminContext,
            op: crate::security::Op,
        ) -> futures::future::BoxFuture<'a, Result<crate::security::Access, BackroomError>> {
            self.0.access(ctx, op)
        }
        fn store(&self) -> &dyn crate::resource::ResourceStore {
            self.1.store()
        }
        fn actions(&self) -> &[Arc<dyn crate::action::ErasedAction>] {
            &[]
        }
        fn named_filters(&self) -> &[FilterDef] {
            self.0.named_filters()
        }
        fn nav_order(&self) -> i32 {
            self.0.nav_order()
        }
        fn export_columns(&self) -> Option<&[String]> {
            self.0.export_columns()
        }
        fn views(&self) -> &[ViewDef] {
            self.0.views()
        }
    }

    #[test]
    fn a_store_that_cant_filter_is_one_problem() {
        let config = Config::<Lot> {
            filters: vec![
                Filter::<Lot>::toggle("flagged", || field(Lot::flag).eq(true)).into_def(),
                Filter::<Lot>::toggle("plenty", || field(Lot::qty).gt(1_i64)).into_def(),
            ],
            views: vec![
                View::<Lot>::new("named", "Named")
                    .filter(field(Lot::name).eq("x"))
                    .into_def(),
            ],
            ..Config::default()
        };
        let built = build_draft::<Lot>(&BuildContext::default(), config)
            .expect("builds")
            .finish(&|_| None);
        let admission = crate::page_actions::Admission {
            roles: None,
            human_only: true,
        };
        let unfiltered = Unfiltered(
            built,
            crate::page_actions::PageActions::new("lots", "Lots", admission, Vec::new()),
        );
        assert_eq!(
            validate_all(&unfiltered, true),
            ["filter `flagged`: the store can't filter"]
        );
    }

    #[test]
    fn views_and_badges_are_well_formed() {
        refused(
            |c| c.views = vec![View::<Lot>::new("all", "All").into_def()],
            "`all` is the implicit tab",
        );
        refused(
            |c| {
                c.views = vec![
                    View::<Lot>::new("a", "A").badge(Tone::Info).into_def(),
                    View::<Lot>::new("b", "B").badge(Tone::Info).into_def(),
                ];
            },
            "at most one badge",
        );
        refused(
            |c| c.views = vec![View::<Lot>::new("a", "A").badge(Tone::Info).count(false).into_def()],
            "needs its count",
        );
        refused(
            |c| {
                c.options.totals(crate::resource::Totals::Off);
                c.options.badge(Tone::Neutral);
            },
            "can't go on a `Totals::Off` resource",
        );
        refused(
            |c| {
                c.views = vec![
                    View::<Lot>::new("a", "A").default().into_def(),
                    View::<Lot>::new("b", "B").default().into_def(),
                ];
            },
            "only one view can be the default",
        );
        refused(
            |c| {
                c.options
                    .default_filters(field(Lot::flag).eq(true) | field(Lot::qty).gt(1_i64));
            },
            "use a view for OR or complex defaults",
        );
        assert!(
            boot(|c| {
                c.options.default_filters(field(Lot::name).eq("x"));
            })
            .is_err(),
            "name isn't filterable"
        );
        assert!(
            boot(|c| {
                c.fields.field(Lot::qty).filterable(true);
                c.options.default_filters(field(Lot::qty).ge(2_i64));
            })
            .is_ok()
        );
    }

    #[test]
    fn toggle_defaults_are_on() {
        refused(
            |c| {
                c.filters = vec![
                    Filter::<Lot>::toggle("flagged", || field(Lot::flag).eq(true))
                        .default(false)
                        .into_def(),
                ];
            },
            "isn't a valid input",
        );
    }

    #[test]
    fn filter_labels_cover_every_value() {
        let def = Filter::<Lot>::new("flagged", |on: bool| field(Lot::flag).eq(on))
            .labels([(true, "Flagged")])
            .into_def();
        assert_eq!(
            def.input_schema()["oneOf"],
            serde_json::json!([{ "const": true, "title": "Flagged" }, { "const": false }])
        );
        let def = Filter::<Lot>::new("tag", |tag: Tag| field(Lot::name).eq(tag.as_str()))
            .labels([(Tag::Blue, "Navy")])
            .into_def();
        let schema = def.input_schema();
        let consts: Vec<&Value> = schema["oneOf"]
            .as_array()
            .expect("oneOf")
            .iter()
            .map(|branch| &branch["const"])
            .collect();
        assert_eq!(schema["enum"].as_array().map(Vec::len), Some(consts.len()), "{schema}");
        let blue = schema["oneOf"]
            .as_array()
            .expect("oneOf")
            .iter()
            .find(|branch| branch["const"] == "blue")
            .expect("blue")
            .clone();
        assert_eq!(blue["title"], "Navy");
        let red = schema["oneOf"]
            .as_array()
            .expect("oneOf")
            .iter()
            .find(|branch| branch["const"] == "red")
            .expect("red")
            .clone();
        assert_eq!(red["title"], "Crimson", "the type's own title is kept: {schema}");
    }

    /// A tag.
    #[derive(Clone, Copy, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
    #[serde(rename_all = "snake_case")]
    enum Tag {
        #[schemars(title = "Crimson")]
        Red,
        Blue,
    }

    impl Tag {
        const fn as_str(self) -> &'static str {
            match self {
                Self::Red => "red",
                Self::Blue => "blue",
            }
        }
    }

    /// A list in query text becomes an array only within the schema's `maxItems` (or a request's
    /// size); past it the text stays text, before any item exists, and the input's check refuses it.
    #[test]
    fn a_list_past_its_max_items_stays_text() {
        let limited = serde_json::json!({ "type": "array", "items": { "type": "integer" }, "maxItems": 3 });
        assert_eq!(coerce_text(&limited, "1,2,3"), serde_json::json!([1, 2, 3]));
        assert_eq!(coerce_text(&limited, "1,2,3,4"), serde_json::json!("1,2,3,4"));
        let open = serde_json::json!({ "type": "array", "items": { "type": "string" } });
        let commas = ",".repeat(enforce::MAX_LIST_ITEMS);
        assert_eq!(coerce_text(&open, &commas), Value::String(commas.clone()));
        let within = ",".repeat(enforce::MAX_LIST_ITEMS - 1);
        assert_eq!(
            coerce_text(&open, &within).as_array().map(Vec::len),
            Some(enforce::MAX_LIST_ITEMS)
        );
    }

    #[test]
    fn chips_and_lists_round_trip() {
        let items = ["ACME, Inc.", "a\\b", "plain"];
        let joined = enforce::join_list(&items);
        assert_eq!(joined, "ACME\\, Inc.,a\\\\b,plain");
        assert_eq!(enforce::split_list(&joined), items);
        let chips = chips(&FilterExpr::And(vec![
            FilterExpr::eq("flag", true),
            FilterExpr::is_in("name", ["ACME, Inc.", "x"]),
        ]))
        .expect("chips");
        assert_eq!(
            chips,
            [
                ("flag".to_owned(), "eq", "true".to_owned()),
                ("name".to_owned(), "in", "ACME\\, Inc.,x".to_owned())
            ]
        );
    }
}
