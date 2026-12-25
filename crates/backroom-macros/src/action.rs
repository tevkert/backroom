//! `#[backroom::action(..)]`.

use proc_macro2::TokenStream;
use quote::quote;
use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::{Expr, ExprLit, FnArg, ItemFn, Lit, LitStr, Meta, Pat, Token, Type};

use crate::keywords::{ACTION_EXPECTED, ActionKey, INPUT_EXPECTED, InputKey};
use crate::util::{doc, generic, humanize, last_ident};

#[derive(Default)]
struct Args {
    side_effect: Option<syn::Ident>,
    roles: Option<Vec<LitStr>>,
    approvers: Option<Vec<LitStr>>,
    ttl: Option<u64>,
    label: Option<LitStr>,
    confirm: Option<LitStr>,
    button: Option<LitStr>,
    show: Option<(syn::MetaList, Vec<syn::Ident>)>,
    placement_views: Vec<syn::LitStr>,
    primary: Option<syn::Path>,
    can_run: Option<(syn::MetaList, Expr, Vec<Expr>)>,
    /// Whether the check came as `can_run_if(pred, ..)`, a predicate that answers `bool`.
    can_run_if: bool,
    /// `instant`: one click on a record runs it, with no modal.
    instant: Option<syn::Path>,
    /// `sheet`: the action's form slides in from the side, as a sheet.
    sheet: Option<syn::Path>,
    /// `icon = "check"`: the action's icon.
    icon: Option<LitStr>,
    /// `hide_when_refused`: a refused record leaves the action out instead of showing it disabled.
    hide_when_refused: Option<syn::Path>,
    preview: Option<(syn::MetaList, Expr, Vec<Expr>)>,
    standalone: Option<Type>,
    /// Bare `standalone`, a model-free action (a page owns it).
    model_free: Option<syn::Path>,
    /// `human_only`.
    human_only: bool,
    queued: Option<Queued>,
    /// `max_targets = N` and its literal.
    max_targets: Option<(syn::LitInt, u64)>,
    /// `revision = N`: what the body means, bumped when outstanding work shouldn't inherit it.
    revision: Option<u32>,
    /// `options(input = provider, ..)`: the list, then each input and its provider.
    options: Option<(syn::MetaList, Vec<(syn::Ident, Expr)>)>,
    /// `reveals`: the action hands a secret to a person.
    reveals: Option<syn::Path>,
    /// `visible_when(input, condition)`, once per conditional input.
    visible_when: Vec<(syn::Ident, Expr)>,
    /// `default_all(input, ..)`.
    default_all: Vec<syn::Ident>,
    /// `uploads(input = expr, ..)`: the list, then each input and its `ActionUpload`.
    uploads: Option<(syn::MetaList, Vec<(syn::Ident, Expr)>)>,
    /// `elements(input = "tag", ..)`: the list, then each input and its element tag.
    elements: Option<(syn::MetaList, Vec<(syn::Ident, LitStr)>)>,
    /// `prefill = path`: the function suggesting input values for one record.
    prefill: Option<(syn::MetaNameValue, Expr)>,
    /// `on_refusal = fail_all | skip_and_report`, with whether it skips.
    on_refusal: Option<(syn::MetaNameValue, bool)>,
    /// `freshness = optional | required`, with whether it is required.
    freshness: Option<(syn::MetaNameValue, bool)>,
    /// `budget = "10/hour"`: the pair, the limit and the window in seconds.
    budget: Option<(syn::MetaNameValue, u32, u32)>,
    /// `trips` / `trips = true|false`: a spent budget also trips the token.
    trips: Option<(proc_macro2::TokenStream, bool)>,
}

/// `queued` / `queued(queue = "..", connection = "..", timeout = "15m", start_within = "1h")`.
struct Queued {
    queue: Option<LitStr>,
    connection: Option<LitStr>,
    timeout: Option<u64>,
    start_within: Option<u64>,
}

/// A `budget` value, `<n>/hour` or `<n>/day` with `n` from 1: its limit and window in seconds.
fn parse_budget(text: &str) -> Result<(u32, u32), String> {
    let shape = || format!("`{text}` isn't a budget: write `<n>/hour` or `<n>/day`, like `10/hour`");
    let (count, unit) = text.split_once('/').ok_or_else(shape)?;
    if count.is_empty() || !count.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(shape());
    }
    let limit: u32 = count.parse().map_err(|_| shape())?;
    if limit == 0 {
        return Err("a budget allows at least 1 call".to_owned());
    }
    match unit {
        "hour" => Ok((limit, 3600)),
        "day" => Ok((limit, 86_400)),
        _ => Err(shape()),
    }
}

/// The bare word of `name = word`, if it is one.
fn word_value(pair: &syn::MetaNameValue) -> Option<String> {
    match &pair.value {
        Expr::Path(path) => path.path.get_ident().map(ToString::to_string),
        _ => None,
    }
}

/// A `queued(..)` duration in seconds, inside `min..=max`.
fn queued_seconds(pair: &syn::MetaNameValue, name: &str, min: u64, max: u64, range: &str) -> syn::Result<u64> {
    let text = string_value(pair, name)?;
    let seconds = ttl_seconds(&text)?;
    if !(min..=max).contains(&seconds) {
        return Err(syn::Error::new_spanned(&text, format!("`{name}` is {range}")));
    }
    Ok(seconds)
}

fn parse_queued(list: Option<&syn::MetaList>) -> syn::Result<Queued> {
    let mut queued = Queued {
        queue: None,
        connection: None,
        timeout: None,
        start_within: None,
    };
    let Some(list) = list else {
        return Ok(queued);
    };
    for meta in Punctuated::<Meta, Token![,]>::parse_terminated.parse2(list.tokens.clone())? {
        match &meta {
            Meta::NameValue(pair) if pair.path.is_ident("queue") => queued.queue = Some(string_value(pair, "queue")?),
            Meta::NameValue(pair) if pair.path.is_ident("connection") => {
                queued.connection = Some(string_value(pair, "connection")?);
            }
            Meta::NameValue(pair) if pair.path.is_ident("timeout") => {
                queued.timeout = Some(queued_seconds(
                    pair,
                    "timeout",
                    1,
                    86_400,
                    "1 second to 24 hours (\"24h\")",
                )?);
            }
            Meta::NameValue(pair) if pair.path.is_ident("start_within") => {
                queued.start_within = Some(queued_seconds(
                    pair,
                    "start_within",
                    300,
                    86_400,
                    "5 minutes to 24 hours (it must outlast the first re-dispatch)",
                )?);
            }
            other => {
                return Err(syn::Error::new_spanned(
                    other,
                    "`queued` takes `queue = \"..\"`, `connection = \"..\"`, `timeout = \"15m\"`, and \
                     `start_within = \"1h\"`",
                ));
            }
        }
    }
    Ok(queued)
}

fn string_value(pair: &syn::MetaNameValue, name: &str) -> syn::Result<LitStr> {
    match &pair.value {
        Expr::Lit(ExprLit {
            lit: Lit::Str(text), ..
        }) => Ok(text.clone()),
        other => Err(syn::Error::new_spanned(other, format!("`{name}` is a string"))),
    }
}

fn strings(meta: &syn::MetaList) -> syn::Result<Vec<LitStr>> {
    Punctuated::<LitStr, Token![,]>::parse_terminated
        .parse2(meta.tokens.clone())
        .map(|list| list.into_iter().collect())
}

fn ttl_seconds(text: &LitStr) -> syn::Result<u64> {
    let value = text.value();
    let invalid = || syn::Error::new_spanned(text, "a ttl is like \"90s\", \"30m\", \"1h\", or \"2d\"");
    let digits: String = value.chars().take_while(char::is_ascii_digit).collect();
    let number: u64 = digits.parse().map_err(|_| invalid())?;
    let factor = match &value[digits.len()..] {
        "" | "s" => 1,
        "m" => 60,
        "h" => 3600,
        "d" => 86_400,
        _ => return Err(invalid()),
    };
    Ok(number * factor)
}

fn parse_args(tokens: TokenStream) -> syn::Result<Args> {
    let mut args = Args::default();
    for meta in Punctuated::<Meta, Token![,]>::parse_terminated.parse2(tokens)? {
        let Some(key) = meta
            .path()
            .get_ident()
            .and_then(|ident| ActionKey::from_ident(&ident.to_string()))
        else {
            return Err(syn::Error::new_spanned(&meta, ACTION_EXPECTED));
        };
        match (key, &meta) {
            (ActionKey::ReadOnly | ActionKey::Mutating | ActionKey::Destructive, Meta::Path(path)) => {
                if args.side_effect.is_some() {
                    return Err(syn::Error::new_spanned(path, "give one side effect"));
                }
                args.side_effect = path.get_ident().cloned();
            }
            (ActionKey::Roles, Meta::List(list)) => args.roles = Some(strings(list)?),
            (ActionKey::Approval, Meta::List(list)) => {
                for inner in Punctuated::<Meta, Token![,]>::parse_terminated.parse2(list.tokens.clone())? {
                    match &inner {
                        Meta::List(by) if by.path.is_ident("by") => args.approvers = Some(strings(by)?),
                        Meta::NameValue(pair) if pair.path.is_ident("ttl") => match &pair.value {
                            Expr::Lit(ExprLit {
                                lit: Lit::Str(text), ..
                            }) => args.ttl = Some(ttl_seconds(text)?),
                            other => {
                                return Err(syn::Error::new_spanned(other, "write the ttl as a string, like \"1h\""));
                            }
                        },
                        other => {
                            return Err(syn::Error::new_spanned(
                                other,
                                "`approval` takes `by(\"role\", ..)` and `ttl = \"1h\"`",
                            ));
                        }
                    }
                }
                if args.approvers.is_none() {
                    return Err(syn::Error::new_spanned(
                        list,
                        "name the approvers: `approval(by(\"admin\"))`",
                    ));
                }
            }
            (ActionKey::Label, Meta::NameValue(pair)) => args.label = Some(string_value(pair, "label")?),
            (ActionKey::Prefill, Meta::NameValue(pair)) => {
                args.prefill = Some((pair.clone(), pair.value.clone()));
            }
            (ActionKey::OnRefusal, Meta::NameValue(pair)) => {
                let skips = match word_value(pair).as_deref() {
                    Some("fail_all") => false,
                    Some("skip_and_report") => true,
                    _ => {
                        return Err(syn::Error::new_spanned(
                            &pair.value,
                            "`on_refusal` is `fail_all` or `skip_and_report`",
                        ));
                    }
                };
                args.on_refusal = Some((pair.clone(), skips));
            }
            (ActionKey::Freshness, Meta::NameValue(pair)) => {
                let required = match word_value(pair).as_deref() {
                    Some("optional") => false,
                    Some("required") => true,
                    _ => {
                        return Err(syn::Error::new_spanned(
                            &pair.value,
                            "`freshness` is `optional` or `required`",
                        ));
                    }
                };
                args.freshness = Some((pair.clone(), required));
            }
            (ActionKey::Confirm, Meta::NameValue(pair)) => {
                args.confirm = Some(string_value(pair, "confirm")?);
            }
            (ActionKey::Button, Meta::NameValue(pair)) => args.button = Some(string_value(pair, "button")?),
            (ActionKey::Primary, Meta::Path(path)) => args.primary = Some(path.clone()),
            (ActionKey::Reveals, Meta::Path(path)) => args.reveals = Some(path.clone()),
            (ActionKey::Instant, Meta::Path(path)) => args.instant = Some(path.clone()),
            (ActionKey::Sheet, Meta::Path(path)) => args.sheet = Some(path.clone()),
            (ActionKey::Icon, Meta::NameValue(pair)) => args.icon = Some(string_value(pair, "icon")?),
            (ActionKey::HideWhenRefused, Meta::Path(path)) => args.hide_when_refused = Some(path.clone()),
            (ActionKey::MaxTargets, Meta::NameValue(pair)) => {
                let Expr::Lit(ExprLit {
                    lit: Lit::Int(number), ..
                }) = &pair.value
                else {
                    return Err(syn::Error::new_spanned(
                        &pair.value,
                        "`max_targets` is a number, like `max_targets = 1_000`",
                    ));
                };
                let max = number.base10_parse::<u64>()?;
                if !(1..=1_000).contains(&max) {
                    return Err(syn::Error::new_spanned(number, "`max_targets` is 1 to 1,000"));
                }
                args.max_targets = Some((number.clone(), max));
            }
            (ActionKey::Revision, Meta::NameValue(pair)) => {
                let Expr::Lit(ExprLit {
                    lit: Lit::Int(number), ..
                }) = &pair.value
                else {
                    return Err(syn::Error::new_spanned(
                        &pair.value,
                        "`revision` is a whole number from 1, like `revision = 2`",
                    ));
                };
                if args.revision.is_some() {
                    return Err(syn::Error::new_spanned(pair, "`revision` is given twice"));
                }
                match number.base10_parse::<u32>() {
                    Ok(0) => return Err(syn::Error::new_spanned(number, "`revision` starts at 1")),
                    Ok(revision) => args.revision = Some(revision),
                    Err(_) => {
                        return Err(syn::Error::new_spanned(
                            number,
                            "`revision` is a whole number from 1, like `revision = 2`",
                        ));
                    }
                }
            }
            (ActionKey::Queued, Meta::Path(_)) => args.queued = Some(parse_queued(None)?),
            (ActionKey::Queued, Meta::List(list)) => args.queued = Some(parse_queued(Some(list))?),
            (ActionKey::Show, Meta::List(list)) => {
                let mut places = Vec::new();
                for item in Punctuated::<Meta, Token![,]>::parse_terminated.parse2(list.tokens.clone())? {
                    match item {
                        Meta::Path(path)
                            if path.is_ident("bulk") || path.is_ident("row") || path.is_ident("detail") =>
                        {
                            places.push(path.require_ident()?.clone());
                        }
                        Meta::List(views) if views.path.is_ident("view") => {
                            let names =
                                views.parse_args_with(Punctuated::<syn::LitStr, Token![,]>::parse_terminated)?;
                            if names.is_empty() {
                                return Err(syn::Error::new_spanned(views, "name at least one view"));
                            }
                            args.placement_views.extend(names);
                        }
                        other => {
                            return Err(syn::Error::new_spanned(
                                other,
                                "`show` takes `bulk`, `row`, `detail` and `view(...)`",
                            ));
                        }
                    }
                }
                if places.is_empty() {
                    return Err(syn::Error::new_spanned(
                        list,
                        "name a placement in `show`, such as `row`",
                    ));
                }
                args.show = Some((list.clone(), places));
            }
            (ActionKey::CanRun | ActionKey::CanRunIf, Meta::List(list)) => {
                let word = if list.path.is_ident("can_run") {
                    "can_run"
                } else {
                    "can_run_if"
                };
                if args.can_run.is_some() {
                    return Err(syn::Error::new_spanned(list, "give one of `can_run` and `can_run_if`"));
                }
                let mut parts = Punctuated::<Expr, Token![,]>::parse_terminated
                    .parse2(list.tokens.clone())?
                    .into_iter();
                let check = parts.next().ok_or_else(|| {
                    syn::Error::new_spanned(
                        list,
                        format!("`{word}(check, Model::column, ..)` names its function first"),
                    )
                })?;
                let columns: Vec<Expr> = parts.collect();
                if columns.is_empty() {
                    return Err(syn::Error::new_spanned(
                        list,
                        format!("list the columns `{word}` reads: `{word}(check, Article::status)`"),
                    ));
                }
                args.can_run = Some((list.clone(), check, columns));
                args.can_run_if = word == "can_run_if";
            }
            (ActionKey::Preview, Meta::List(list)) => {
                let mut parts = Punctuated::<Expr, Token![,]>::parse_terminated
                    .parse2(list.tokens.clone())?
                    .into_iter();
                let plan = parts.next().ok_or_else(|| {
                    syn::Error::new_spanned(list, "`preview(plan, Model::column, ..)` names its function first")
                })?;
                let columns: Vec<Expr> = parts.collect();
                if columns.is_empty() {
                    return Err(syn::Error::new_spanned(
                        list,
                        "list the columns the preview sets: `preview(plan, Article::status)`",
                    ));
                }
                args.preview = Some((list.clone(), plan, columns));
            }
            (ActionKey::Options, Meta::List(list)) => {
                let mut inputs: Vec<(syn::Ident, Expr)> = Vec::new();
                for pair in Punctuated::<syn::MetaNameValue, Token![,]>::parse_terminated.parse2(list.tokens.clone())? {
                    let Some(input) = pair.path.get_ident().cloned() else {
                        return Err(syn::Error::new_spanned(
                            &pair.path,
                            "name an input property: `options(parser = active_parsers)`",
                        ));
                    };
                    if inputs.iter().any(|(seen, _)| *seen == input) {
                        return Err(syn::Error::new_spanned(
                            &input,
                            format!("`{input}` is named twice in `options`"),
                        ));
                    }
                    inputs.push((input, pair.value));
                }
                if inputs.is_empty() {
                    return Err(syn::Error::new_spanned(
                        list,
                        "name each input and its provider: `options(parser = active_parsers)`",
                    ));
                }
                args.options = Some((list.clone(), inputs));
            }
            (ActionKey::Uploads, Meta::List(list)) => {
                let mut inputs: Vec<(syn::Ident, Expr)> = Vec::new();
                for pair in Punctuated::<syn::MetaNameValue, Token![,]>::parse_terminated.parse2(list.tokens.clone())? {
                    let Some(input) = pair.path.get_ident().cloned() else {
                        return Err(syn::Error::new_spanned(
                            &pair.path,
                            "name an input property: `uploads(archive = ActionUpload::new(Accept::ZIP))`",
                        ));
                    };
                    if inputs.iter().any(|(seen, _)| *seen == input) {
                        return Err(syn::Error::new_spanned(
                            &input,
                            format!("`{input}` is named twice in `uploads`"),
                        ));
                    }
                    inputs.push((input, pair.value));
                }
                if inputs.is_empty() {
                    return Err(syn::Error::new_spanned(
                        list,
                        "name each input and its upload: `uploads(archive = ActionUpload::new(Accept::ZIP))`",
                    ));
                }
                args.uploads = Some((list.clone(), inputs));
            }
            (ActionKey::Elements, Meta::List(list)) => {
                let mut inputs: Vec<(syn::Ident, LitStr)> = Vec::new();
                for pair in Punctuated::<syn::MetaNameValue, Token![,]>::parse_terminated.parse2(list.tokens.clone())? {
                    let Some(input) = pair.path.get_ident().cloned() else {
                        return Err(syn::Error::new_spanned(
                            &pair.path,
                            "name an input property: `elements(location = \"geo-picker\")`",
                        ));
                    };
                    if inputs.iter().any(|(seen, _)| *seen == input) {
                        return Err(syn::Error::new_spanned(
                            &input,
                            format!("`{input}` is named twice in `elements`"),
                        ));
                    }
                    inputs.push((input, crate::util::element_tag(&pair.value)?));
                }
                if inputs.is_empty() {
                    return Err(syn::Error::new_spanned(
                        list,
                        "name each input and its element: `elements(location = \"geo-picker\")`",
                    ));
                }
                args.elements = Some((list.clone(), inputs));
            }
            (ActionKey::Standalone, Meta::List(list)) => {
                args.standalone = Some(syn::parse2(list.tokens.clone())?);
            }
            (ActionKey::VisibleWhen, Meta::List(list)) => {
                let parser = |input: syn::parse::ParseStream<'_>| -> syn::Result<(syn::Ident, Expr)> {
                    let name: syn::Ident = input.parse()?;
                    input.parse::<Token![,]>()?;
                    let condition: Expr = input.parse()?;
                    Ok((name, condition))
                };
                let (name, condition) = parser.parse2(list.tokens.clone()).map_err(|_| {
                    syn::Error::new_spanned(
                        list,
                        "name the input, then its condition: `visible_when(detail, When::input(\"mode\").eq(\"full\"))`",
                    )
                })?;
                if args.visible_when.iter().any(|(seen, _)| *seen == name) {
                    return Err(syn::Error::new_spanned(
                        &name,
                        format!("`{name}` has two `visible_when`s; combine them with `.and(..)` / `.or(..)`"),
                    ));
                }
                args.visible_when.push((name, condition));
            }
            (ActionKey::DefaultAll, Meta::List(list)) => {
                for name in Punctuated::<syn::Ident, Token![,]>::parse_terminated.parse2(list.tokens.clone())? {
                    if args.default_all.contains(&name) {
                        return Err(syn::Error::new_spanned(
                            &name,
                            format!("`{name}` is named twice in `default_all`"),
                        ));
                    }
                    args.default_all.push(name);
                }
            }
            (ActionKey::Standalone, Meta::Path(path)) => args.model_free = Some(path.clone()),
            (ActionKey::Budget, Meta::NameValue(pair)) => {
                if args.budget.is_some() {
                    return Err(syn::Error::new_spanned(pair, "`budget` is given twice"));
                }
                let text = string_value(pair, "budget")?;
                let (limit, window) =
                    parse_budget(&text.value()).map_err(|problem| syn::Error::new_spanned(&text, problem))?;
                args.budget = Some((pair.clone(), limit, window));
            }
            (ActionKey::Trips, Meta::Path(path)) => args.trips = Some((quote!(#path), true)),
            (ActionKey::Trips, Meta::NameValue(pair)) => {
                let Expr::Lit(ExprLit {
                    lit: Lit::Bool(flag), ..
                }) = &pair.value
                else {
                    return Err(syn::Error::new_spanned(&pair.value, "`trips` is `true` or `false`"));
                };
                args.trips = Some((quote!(#pair), flag.value));
            }
            (ActionKey::HumanOnly, Meta::Path(_)) => args.human_only = true,
            // A known key in a form it doesn't take. Every key is named, so a key the table gains
            // without a handler above leaves this match incomplete.
            (
                ActionKey::ReadOnly
                | ActionKey::Mutating
                | ActionKey::Destructive
                | ActionKey::Roles
                | ActionKey::Approval
                | ActionKey::Label
                | ActionKey::Confirm
                | ActionKey::Button
                | ActionKey::Show
                | ActionKey::Primary
                | ActionKey::CanRun
                | ActionKey::CanRunIf
                | ActionKey::Preview
                | ActionKey::Queued
                | ActionKey::MaxTargets
                | ActionKey::Revision
                | ActionKey::Instant
                | ActionKey::Sheet
                | ActionKey::Icon
                | ActionKey::HideWhenRefused
                | ActionKey::Options
                | ActionKey::Uploads
                | ActionKey::Elements
                | ActionKey::VisibleWhen
                | ActionKey::DefaultAll
                | ActionKey::Reveals
                | ActionKey::HumanOnly
                | ActionKey::Prefill
                | ActionKey::OnRefusal
                | ActionKey::Freshness
                | ActionKey::Budget
                | ActionKey::Trips
                | ActionKey::Standalone,
                other,
            ) => return Err(syn::Error::new_spanned(other, ACTION_EXPECTED)),
        }
    }
    Ok(args)
}

enum Param {
    Context,
    Targets,
    Input,
    /// One `#[input]` parameter, a field of the synthesized input struct.
    Field(syn::Ident),
    Progress,
    CallKey,
}

/// An `#[input]` parameter: its name, type, and `#[input(label = .., help = ..)]`.
struct InputField {
    ident: syn::Ident,
    ty: Type,
    label: Option<LitStr>,
    help: Option<LitStr>,
    long_text: bool,
}

/// Whether `ty` is `String` or `Option<String>` (by its last path segment).
fn is_string(ty: &Type) -> bool {
    let (inner, _) = crate::util::strip_option(ty);
    last_ident(inner).as_deref() == Some("String")
}

/// What `#[input(..)]` says: `label`, `help`, `upload = expr` and
/// `element = "tag"`.
#[derive(Default)]
struct InputAttr {
    label: Option<LitStr>,
    help: Option<LitStr>,
    upload: Option<Expr>,
    element: Option<LitStr>,
    long_text: Option<syn::Path>,
}

/// The `#[input]` attribute on a parameter, if any, with its `label` / `help` / `upload`.
fn input_attr(attrs: &[syn::Attribute]) -> syn::Result<Option<InputAttr>> {
    let mut found = None;
    for attr in attrs {
        if !attr.path().is_ident("input") {
            return Err(syn::Error::new_spanned(
                attr,
                "an action's parameter takes only `#[input]`",
            ));
        }
        if found.is_some() {
            return Err(syn::Error::new_spanned(attr, "say `#[input]` once"));
        }
        let mut parsed = InputAttr::default();
        if let Meta::List(list) = &attr.meta {
            list.parse_nested_meta(|meta| {
                let Some(key) = meta
                    .path
                    .get_ident()
                    .and_then(|ident| InputKey::from_ident(&ident.to_string()))
                else {
                    // The value first, as for a known key, so the error covers the whole pair.
                    let _: LitStr = meta.value()?.parse()?;
                    return Err(meta.error(INPUT_EXPECTED));
                };
                match key {
                    InputKey::Upload => parsed.upload = Some(meta.value()?.parse()?),
                    InputKey::LongText => parsed.long_text = Some(meta.path.clone()),
                    InputKey::Element => {
                        let value: Expr = meta.value()?.parse()?;
                        parsed.element = Some(crate::util::element_tag(&value)?);
                    }
                    InputKey::Label => parsed.label = Some(meta.value()?.parse()?),
                    InputKey::Help => parsed.help = Some(meta.value()?.parse()?),
                }
                Ok(())
            })?;
        }
        found = Some(parsed);
    }
    Ok(found)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Records,
    Single,
    Standalone,
}

pub fn expand(args: TokenStream, item: &ItemFn) -> syn::Result<TokenStream> {
    let args = parse_args(args)?;
    let sig = &item.sig;
    let ident = &sig.ident;
    if sig.asyncness.is_none() {
        return Err(syn::Error::new_spanned(
            sig.fn_token,
            "`#[backroom::action]` goes on an `async fn`",
        ));
    }
    // Type parameters only.
    let mut params: Vec<syn::Ident> = Vec::new();
    for param in &sig.generics.params {
        match param {
            syn::GenericParam::Type(param) => params.push(param.ident.clone()),
            syn::GenericParam::Lifetime(_) | syn::GenericParam::Const(_) => {
                return Err(syn::Error::new_spanned(
                    param,
                    "an action takes type parameters only (no lifetime or const parameters)",
                ));
            }
        }
    }
    let side_effect = args.side_effect.ok_or_else(|| {
        syn::Error::new_spanned(
            ident,
            "say what the action does: `read_only`, `mutating`, or `destructive`",
        )
    })?;
    if let Some(path) = &args.instant {
        let clash = if side_effect == "destructive" {
            Some("`destructive`")
        } else if args.confirm.is_some() {
            Some("`confirm`")
        } else if args.preview.is_some() {
            Some("`preview(..)`")
        } else if args.reveals.is_some() {
            Some("`reveals`")
        } else if args.prefill.is_some() {
            Some("`prefill`")
        } else {
            None
        };
        if let Some(clash) = clash {
            return Err(syn::Error::new_spanned(
                path,
                format!(
                    "an `instant` action runs on one click with nothing to read or fill in first, so it can't be \
                     {clash}: remove one of them"
                ),
            ));
        }
    }
    let reads_only = side_effect == "read_only";
    let side_effect = match side_effect.to_string().as_str() {
        "read_only" => quote!(ReadOnly),
        "mutating" => quote!(Mutating),
        _ => quote!(Destructive),
    };
    let roles = args
        .roles
        .ok_or_else(|| syn::Error::new_spanned(ident, "name the roles that may run the action: `roles(\"admin\")`"))?;
    if let Some(path) = &args.reveals
        && args.queued.is_some()
    {
        return Err(syn::Error::new_spanned(
            path,
            "an action that `reveals` a secret hands it to a person at once, so it can't be `queued`: remove one of \
             them",
        ));
    }

    let mut order = Vec::new();
    let mut model = None;
    let mut targets_ty = None;
    let mut input_ty = None;
    let mut fields: Vec<InputField> = Vec::new();
    let mut sugar: Vec<(syn::Ident, Expr)> = Vec::new();
    let mut element_sugar: Vec<(syn::Ident, LitStr)> = Vec::new();
    for input in &sig.inputs {
        let FnArg::Typed(typed) = input else {
            return Err(syn::Error::new_spanned(input, "actions are free functions"));
        };
        if !matches!(&*typed.pat, Pat::Ident(_) | Pat::Wild(_)) {
            return Err(syn::Error::new_spanned(&typed.pat, "name the parameter"));
        }
        let ty: &Type = &typed.ty;
        // `#[input] name: T` is a field of one synthesized input struct.
        if let Some(InputAttr {
            label,
            help,
            upload,
            element,
            long_text,
        }) = input_attr(&typed.attrs)?
        {
            let Pat::Ident(pat) = &*typed.pat else {
                return Err(syn::Error::new_spanned(
                    &typed.pat,
                    "name an `#[input]` parameter: it is the input's name",
                ));
            };
            let reserved = matches!(ty, Type::Reference(_))
                || matches!(
                    last_ident(ty).as_deref(),
                    Some("Progress" | "CallKey" | "Targets" | "One")
                );
            if reserved {
                return Err(syn::Error::new_spanned(
                    &typed.attrs[0],
                    "`#[input]` goes on the action's inputs, not on the context, the targets, `Progress` or `CallKey`",
                ));
            }
            if input_ty.is_some() {
                return Err(syn::Error::new_spanned(
                    &typed.attrs[0],
                    "take either an input struct or `#[input]` parameters, not both",
                ));
            }
            if fields.iter().any(|field| field.ident == pat.ident) {
                return Err(syn::Error::new_spanned(
                    &pat.ident,
                    "two `#[input]` parameters share this name",
                ));
            }
            if targets_ty.is_none() && args.standalone.is_none() && args.model_free.is_none() {
                return Err(syn::Error::new_spanned(ty, "the inputs come after `Targets<M>`"));
            }
            // `#[input(upload = ..)]` is `uploads(name =..)` for this parameter.
            if let Some(upload) = upload {
                if args
                    .uploads
                    .iter()
                    .flat_map(|(_, inputs)| inputs)
                    .any(|(seen, _)| *seen == pat.ident)
                {
                    return Err(syn::Error::new_spanned(
                        &pat.ident,
                        format!(
                            "`{}` declares its upload twice: in `uploads(..)` and in `#[input(upload = ..)]`",
                            pat.ident
                        ),
                    ));
                }
                sugar.push((pat.ident.clone(), upload));
            }
            // `#[input(element = ..)]` is `elements(name =..)` for this parameter.
            if let Some(element) = element {
                if args
                    .elements
                    .iter()
                    .flat_map(|(_, inputs)| inputs)
                    .any(|(seen, _)| *seen == pat.ident)
                {
                    return Err(syn::Error::new_spanned(
                        &pat.ident,
                        format!(
                            "`{}` names its element twice: in `elements(..)` and in `#[input(element = ..)]`",
                            pat.ident
                        ),
                    ));
                }
                element_sugar.push((pat.ident.clone(), element));
            }
            // `#[input(long_text)]`: the multi-line text area `LongText` gets, on a plain string.
            if let Some(path) = &long_text
                && !is_string(ty)
            {
                return Err(syn::Error::new_spanned(
                    path,
                    "`long_text` goes on a `String` or `Option<String>` input; use `LongText` for anything else",
                ));
            }
            fields.push(InputField {
                ident: pat.ident.clone(),
                ty: ty.clone(),
                label,
                help,
                long_text: long_text.is_some(),
            });
            order.push(Param::Field(pat.ident.clone()));
            continue;
        }
        if matches!(ty, Type::Reference(_)) {
            if !order.is_empty() {
                return Err(syn::Error::new_spanned(ty, "`ctx: &AdminContext` comes first"));
            }
            order.push(Param::Context);
        } else if last_ident(ty).as_deref() == Some("Progress") {
            if args.queued.is_none() {
                return Err(syn::Error::new_spanned(
                    ty,
                    "`Progress` reports a queued run's progress: add `queued` to `#[backroom::action(..)]`",
                ));
            }
            if order.iter().any(|param| matches!(param, Param::Progress)) {
                return Err(syn::Error::new_spanned(ty, "take `Progress` once"));
            }
            order.push(Param::Progress);
        } else if last_ident(ty).as_deref() == Some("CallKey") {
            if order.iter().any(|param| matches!(param, Param::CallKey)) {
                return Err(syn::Error::new_spanned(ty, "take `CallKey` once"));
            }
            order.push(Param::CallKey);
        } else if matches!(last_ident(ty).as_deref(), Some("Targets" | "One")) {
            if targets_ty.is_some() {
                return Err(syn::Error::new_spanned(ty, "take `Targets<M>` or `One<M>` once"));
            }
            if args.standalone.is_some() || args.model_free.is_some() {
                return Err(syn::Error::new_spanned(
                    ty,
                    "a `standalone` action runs without records; drop this parameter",
                ));
            }
            let (_, target) =
                generic(ty).ok_or_else(|| syn::Error::new_spanned(ty, "name the model: `Targets<Article>`"))?;
            model = Some(target.clone());
            targets_ty = Some(ty.clone());
            order.push(Param::Targets);
        } else {
            if input_ty.is_some() {
                return Err(syn::Error::new_spanned(
                    ty,
                    "an action takes one input struct (deriving `Deserialize` and `JsonSchema`)",
                ));
            }
            if !fields.is_empty() {
                return Err(syn::Error::new_spanned(
                    ty,
                    "take either an input struct or `#[input]` parameters, not both",
                ));
            }
            if targets_ty.is_none() && args.standalone.is_none() && args.model_free.is_none() {
                return Err(syn::Error::new_spanned(ty, "the input comes after `Targets<M>`"));
            }
            input_ty = Some(ty.clone());
            order.push(Param::Input);
        }
    }
    if let (Some(path), Some(_)) = (&args.model_free, &args.standalone) {
        return Err(syn::Error::new_spanned(
            path,
            "say `standalone(Model)` for a resource's action or bare `standalone` for a page's, not both",
        ));
    }
    let (model, kind) = match (model, &targets_ty, &args.standalone) {
        (Some(model), Some(ty), _) => {
            let kind = if last_ident(ty).as_deref() == Some("One") {
                Kind::Single
            } else {
                Kind::Records
            };
            (Some(model), kind)
        }
        (None, None, Some(standalone)) => (Some(standalone.clone()), Kind::Standalone),
        (None, None, None) if args.model_free.is_some() => (None, Kind::Standalone),
        _ => {
            return Err(syn::Error::new_spanned(
                &sig.inputs,
                "an action takes the records it runs on (`targets: Targets<YourModel>` or `target: One<YourModel>`), \
                 or is `standalone(YourModel)` (or bare `standalone`, for a page's own action)",
            ));
        }
    };
    if !params.is_empty() {
        if kind == Kind::Standalone {
            return Err(syn::Error::new_spanned(
                &sig.generics,
                if args.model_free.is_some() {
                    "a `standalone` action can't be generic: it acts on no records, so there is no model to vary"
                } else {
                    "a `standalone` action can't be generic: it names its model in `standalone(..)`"
                },
            ));
        }
        if let Some(field) = fields.iter().find(|field| mentions(&field.ty, &params)) {
            return Err(syn::Error::new_spanned(
                &field.ty,
                "an action's input can't be generic: its schema is published once per action",
            ));
        }
        if let Some(ty) = &input_ty
            && mentions(ty, &params)
        {
            return Err(syn::Error::new_spanned(
                ty,
                "an action's input can't be generic: its schema is published once per action",
            ));
        }
    }
    if kind == Kind::Standalone {
        if let Some((list, _)) = &args.show {
            return Err(syn::Error::new_spanned(
                list,
                "a standalone action shows in the index header only",
            ));
        }
        if let Some(path) = &args.primary {
            return Err(syn::Error::new_spanned(
                path,
                "a standalone action can't be `primary` (it needs a record page)",
            ));
        }
        if let Some((list, ..)) = &args.can_run {
            let word = if args.can_run_if { "can_run_if" } else { "can_run" };
            return Err(syn::Error::new_spanned(
                list,
                format!("a standalone action has no records for `{word}`"),
            ));
        }
        if let Some((list, ..)) = &args.preview {
            return Err(syn::Error::new_spanned(
                list,
                "a standalone action has no records to preview",
            ));
        }
    }
    if let Some((list, places)) = &args.show {
        if kind == Kind::Single && places.iter().any(|place| place == "bulk") {
            return Err(syn::Error::new_spanned(
                list,
                "a single-record action can't show in the bulk bar",
            ));
        }
        if let Some(path) = &args.primary
            && !places.iter().any(|place| place == "detail")
        {
            return Err(syn::Error::new_spanned(
                path,
                "a `primary` action needs `detail` in `show(..)`",
            ));
        }
    }
    if let Some((number, max)) = &args.max_targets {
        if kind != Kind::Records {
            return Err(syn::Error::new_spanned(
                number,
                "`max_targets` is for actions on records (`Targets<M>`)",
            ));
        }
        if *max > 100 && args.queued.is_none() {
            return Err(syn::Error::new_spanned(
                number,
                "above 100 targets an action runs on all matching records in the background: add `queued`",
            ));
        }
    }
    let max_targets = args.max_targets.as_ref().map(|(_, max)| {
        let max = usize::try_from(*max).unwrap_or(usize::MAX);
        quote! {
            fn max_targets(&self) -> usize {
                #max
            }
        }
    });
    let revision = args.revision.map(|revision| {
        quote! {
            fn revision(&self) -> u32 {
                #revision
            }
        }
    });
    let target = match kind {
        Kind::Records => quote!(Records),
        Kind::Single => quote!(Single),
        Kind::Standalone => quote!(Standalone),
    };
    let placement = args.show.as_ref().map(|(_, places)| {
        let views = &args.placement_views;
        let flags = places.iter().map(|place| {
            let flag = syn::Ident::new(&place.to_string().to_uppercase(), place.span());
            quote!(::backroom::Placement::#flag)
        });
        quote! {
            fn placement_views(&self) -> &'static [&'static str] { &[#(#views),*] }
            fn placement(&self) -> ::backroom::Placement {
                ::backroom::Placement::default()#(.with(#flags))*
            }
        }
    });
    let confirm = args.confirm.as_ref().map(|text| {
        quote! {
            fn confirm_text(&self) -> ::core::option::Option<&'static str> {
                ::core::option::Option::Some(#text)
            }
        }
    });
    let button = args.button.as_ref().map(|text| {
        quote! {
            fn confirm_button(&self) -> ::core::option::Option<&'static str> {
                ::core::option::Option::Some(#text)
            }
        }
    });
    let primary = args.primary.as_ref().map(|_| {
        quote! {
            fn primary(&self) -> bool {
                true
            }
        }
    });
    // The columns are associated consts, so they can name a generic model.
    let can_run_const = args.can_run.as_ref().map(|(_, _, columns)| {
        quote! {
            const __CAN_RUN_COLUMNS: &'static [&'static str] =
                &[#(::backroom::__private::column_name::<#model, _>(#columns)),*];
        }
    });
    let can_run = args.can_run.as_ref().map(|(_, check, _)| {
        // A predicate refuses with the kernel's own reason; a check's reason may be any text.
        let refusal = if args.can_run_if {
            quote!(::backroom::Refusal::unless((#check)(ctx, row)))
        } else {
            quote!((#check)(ctx, row).map(|reason| ::core::convert::Into::<::backroom::Refusal>::into(reason)))
        };
        quote! {
            fn can_run_columns(&self) -> &'static [&'static str] {
                Self::__CAN_RUN_COLUMNS
            }

            fn can_run(
                &self,
                ctx: &::backroom::AdminContext,
                row: &::backroom::Row,
            ) -> ::core::option::Option<::backroom::Refusal> {
                #refusal
            }
        }
    });
    let preview_const = args.preview.as_ref().map(|(_, _, columns)| {
        quote! {
            const __PREVIEW_COLUMNS: &'static [&'static str] =
                &[#(::backroom::__private::column_name::<#model, _>(#columns)),*];
        }
    });
    let preview = args.preview.as_ref().map(|(_, plan, _)| {
        quote! {
            fn preview_columns(&self) -> &'static [&'static str] {
                Self::__PREVIEW_COLUMNS
            }

            fn preview(
                &self,
                ctx: &::backroom::AdminContext,
                row: &::backroom::Row,
                input: &::backroom::__private::serde_json::Value,
            ) -> ::core::option::Option<::backroom::__private::serde_json::Value> {
                ::core::option::Option::Some((#plan)(ctx, row, input))
            }
        }
    });
    // The typed targets carry the predicate the kernel checked inside the action's transaction.
    let parse_targets = match &targets_ty {
        Some(ty) if last_ident(ty).as_deref() == Some("One") => {
            quote!(let targets: #ty = ::backroom::__private::one_from(ctx, target_ids)?;)
        }
        Some(ty) => quote!(let targets: #ty = ::backroom::__private::targets_from(ctx, target_ids)?;),
        None => quote!(let _ = target_ids;),
    };

    // The upload inputs of both forms.
    let mut uploads: Vec<(syn::Ident, Expr)> = args
        .uploads
        .as_ref()
        .map(|(_, inputs)| inputs.clone())
        .unwrap_or_default();
    uploads.extend(sugar);
    if let Some((list, _)) = &args.uploads {
        if input_ty.is_none() && fields.is_empty() {
            return Err(syn::Error::new_spanned(
                list,
                "`uploads` names properties of the action's input, and this action takes no input (`NoInput`): add an \
                 input struct or `#[input]` parameters",
            ));
        }
        if let Some(path) = &args.reveals {
            return Err(syn::Error::new_spanned(
                path,
                "an action that `reveals` a secret can't take uploads: remove `reveals` or `uploads(..)`",
            ));
        }
        // An `#[input]` parameter named in `uploads(..)` must exist.
        if !fields.is_empty()
            && let Some(input) =
                list_inputs(&args.uploads).find(|input| !fields.iter().any(|field| field.ident == **input))
        {
            return Err(syn::Error::new_spanned(
                input,
                format!("there's no `#[input]` parameter `{input}`"),
            ));
        }
    }
    if let (Some(path), false) = (&args.reveals, uploads.is_empty()) {
        return Err(syn::Error::new_spanned(
            path,
            "an action that `reveals` a secret can't take uploads: remove `reveals` or the upload",
        ));
    }
    let upload_inputs = (!uploads.is_empty()).then(|| {
        let names = uploads.iter().map(|(input, _)| input.to_string());
        let specs = uploads.iter().map(|(_, spec)| spec);
        quote! {
            fn upload_inputs(&self) -> ::std::vec::Vec<(&'static str, ::backroom::ActionUpload)> {
                ::std::vec![#((#names, #specs)),*]
            }
        }
    });

    // The input elements of both forms.
    let mut elements: Vec<(syn::Ident, LitStr)> = args
        .elements
        .as_ref()
        .map(|(_, inputs)| inputs.clone())
        .unwrap_or_default();
    elements.extend(element_sugar);
    if let Some((list, inputs)) = &args.elements {
        if input_ty.is_none() && fields.is_empty() {
            return Err(syn::Error::new_spanned(
                list,
                "`elements` names properties of the action's input, and this action takes no input (`NoInput`): add \
                 an input struct or `#[input]` parameters",
            ));
        }
        if !fields.is_empty()
            && let Some((input, _)) = inputs
                .iter()
                .find(|(input, _)| !fields.iter().any(|field| field.ident == *input))
        {
            return Err(syn::Error::new_spanned(
                input,
                format!("there's no `#[input]` parameter `{input}`"),
            ));
        }
    }
    let input_elements = (!elements.is_empty()).then(|| {
        let names = elements.iter().map(|(input, _)| input.to_string());
        let tags = elements.iter().map(|(_, tag)| tag);
        quote! {
            fn input_elements(&self) -> &'static [(&'static str, &'static str)] {
                &[#((#names, #tags)),*]
            }
        }
    });

    if let Some((list, inputs)) = &args.options {
        if input_ty.is_none() && fields.is_empty() {
            return Err(syn::Error::new_spanned(
                list,
                "`options` names properties of the action's input, and this action takes no input (`NoInput`): add \
                 an input struct or `#[input]` parameters",
            ));
        }
        if !fields.is_empty()
            && let Some((input, _)) = inputs
                .iter()
                .find(|(input, _)| !fields.iter().any(|field| field.ident == *input))
        {
            return Err(syn::Error::new_spanned(
                input,
                format!("there's no `#[input]` parameter `{input}`"),
            ));
        }
    }
    let options = args.options.as_ref().map(|(_, inputs)| {
        let names: Vec<String> = inputs.iter().map(|(input, _)| input.to_string()).collect();
        let providers = inputs.iter().map(|(_, provider)| provider);
        quote! {
            fn option_inputs(&self) -> &'static [&'static str] {
                &[#(#names),*]
            }

            fn options<'a>(
                &'a self,
                input: &'a str,
                ctx: &'a ::backroom::AdminContext,
            ) -> ::backroom::__private::BoxFuture<
                'a,
                ::core::result::Result<::std::vec::Vec<::backroom::Choice>, ::backroom::BackroomError>,
            > {
                match input {
                    #(#names => ::std::boxed::Box::pin(async move { (#providers)(ctx).await }),)*
                    _ => ::std::boxed::Box::pin(async {
                        ::core::result::Result::Err(::backroom::BackroomError::NotFound)
                    }),
                }
            }
        }
    });
    let vis = &item.vis;
    let attrs: Vec<_> = item.attrs.iter().filter(|attr| attr.path().is_ident("doc")).collect();
    let name = ident.to_string();
    let label = args.label.map_or_else(|| humanize(&name), |label| label.value());
    let description = doc(&item.attrs).unwrap_or_default();
    // `#[input]` parameters become one hidden input struct beside the action.
    let synthesized = (!fields.is_empty()).then(|| syn::Ident::new(&format!("__{name}_input"), ident.span()));
    let input_struct = synthesized.as_ref().map(|input_ident| {
        let members = fields.iter().map(|field| {
            let InputField {
                ident,
                ty,
                label,
                help,
                long_text,
            } = field;
            let title = label.as_ref().map(|label| quote!(#[schemars(title = #label)]));
            let description = help.as_ref().map(|help| quote!(#[schemars(description = #help)]));
            let text = long_text.then(|| quote!(#[schemars(extend("x-admin" = { "kind": "text" }))]));
            quote!(#title #description #text #ident: #ty)
        });
        // Each type is checked where it is written, so the error names the parameter and says what
        // to take instead, before the derive's own.
        let checks = fields.iter().map(|field| {
            let ty = &field.ty;
            quote::quote_spanned!(ty.span()=> const _: () = ::backroom::__private::input_value::<#ty>();)
        });
        quote! {
            #(#checks)*
            #[doc(hidden)]
            #[allow(non_camel_case_types)]
            #[derive(::backroom::__private::serde::Deserialize, ::backroom::__private::schemars::JsonSchema)]
            #[serde(crate = "::backroom::__private::serde")]
            #[schemars(crate = "::backroom::__private::schemars")]
            #vis struct #input_ident {
                #(#members,)*
            }
        }
    });
    let input = match (&synthesized, input_ty) {
        (Some(input_ident), _) => quote!(#input_ident),
        (None, Some(ty)) => quote!(#ty),
        (None, None) => quote!(::backroom::NoInput),
    };
    let approval = args.approvers.map(|approvers| {
        let ttl = args.ttl.unwrap_or(3600);
        quote! {
            fn approval(&self, _: &::backroom::AdminContext) -> ::backroom::ApprovalPolicy {
                ::backroom::ApprovalPolicy::Required {
                    approver_roles: ::std::vec![#(::std::string::String::from(#approvers)),*],
                    ttl_seconds: #ttl,
                }
            }

            fn may_require_approval(&self) -> bool {
                true
            }
        }
    });
    let call: Vec<TokenStream> = order
        .iter()
        .map(|param| match param {
            Param::Context => quote!(ctx),
            Param::Targets => quote!(targets),
            Param::Input => quote!(input),
            Param::Field(field) => quote!(input.#field),
            Param::Progress => quote!(progress),
            Param::CallKey => quote!(call_key),
        })
        .collect();
    let parse_progress = order
        .iter()
        .any(|param| matches!(param, Param::Progress))
        .then(|| quote!(let progress: ::backroom::Progress = ::backroom::__private::progress_from(ctx)?;));
    let parse_call_key = order
        .iter()
        .any(|param| matches!(param, Param::CallKey))
        .then(|| quote!(let call_key: ::backroom::CallKey = ::backroom::__private::call_key_from(ctx)?;));
    let conditions = (!args.visible_when.is_empty()).then(|| {
        let names = args.visible_when.iter().map(|(name, _)| name.to_string());
        let conditions = args.visible_when.iter().map(|(_, condition)| condition);
        quote! {
            fn input_conditions(&self) -> ::std::vec::Vec<(&'static str, ::backroom::When)> {
                ::std::vec![#((#names, #conditions)),*]
            }
        }
    });
    let default_all = (!args.default_all.is_empty()).then(|| {
        let names = args.default_all.iter().map(ToString::to_string);
        quote! {
            fn default_all(&self) -> &'static [&'static str] {
                &[#(#names),*]
            }
        }
    });
    if let Some((pair, true)) = &args.on_refusal {
        let problem = match kind {
            Kind::Standalone => Some("a standalone action has no targets to skip"),
            Kind::Single => Some("an action on one record has nothing to skip: drop `on_refusal`"),
            Kind::Records if args.reveals.is_some() => {
                Some("an action that `reveals` a secret runs on all its targets or none: drop `on_refusal`")
            }
            Kind::Records => None,
        };
        if let Some(problem) = problem {
            return Err(syn::Error::new_spanned(pair, problem));
        }
    }
    if let Some((pair, _)) = &args.freshness
        && kind == Kind::Standalone
    {
        return Err(syn::Error::new_spanned(
            pair,
            "a standalone action has no targets whose versions a caller could send",
        ));
    }
    let on_refusal = args.on_refusal.as_ref().map(|(_, skips)| {
        let variant = if *skips { quote!(SkipAndReport) } else { quote!(FailAll) };
        quote! {
            fn on_refusal(&self) -> ::backroom::OnRefusal {
                ::backroom::OnRefusal::#variant
            }
        }
    });
    if let Some((tokens, _)) = &args.trips
        && args.budget.is_none()
    {
        return Err(syn::Error::new_spanned(
            tokens,
            "`trips` trips the breaker when `budget` runs out: add `budget = \"10/hour\"`",
        ));
    }
    if let Some((pair, ..)) = &args.budget
        && reads_only
    {
        return Err(syn::Error::new_spanned(
            pair,
            "a read-only action changes nothing a budget would limit; drop `budget`",
        ));
    }
    let budget = args.budget.as_ref().map(|(_, limit, window)| {
        let base = if *window == 3600 {
            quote!(::backroom::ActionBudget::per_hour(#limit))
        } else {
            quote!(::backroom::ActionBudget::per_day(#limit))
        };
        let budget = if args.trips.as_ref().is_some_and(|(_, on)| *on) {
            quote!(#base.trips())
        } else {
            base
        };
        quote! {
            fn budget(&self) -> ::core::option::Option<::backroom::ActionBudget> {
                ::core::option::Option::Some(#budget)
            }
        }
    });
    let freshness = args.freshness.as_ref().map(|(_, required)| {
        let variant = if *required { quote!(Required) } else { quote!(Optional) };
        quote! {
            fn freshness(&self) -> ::backroom::Freshness {
                ::backroom::Freshness::#variant
            }
        }
    });
    if let Some((pair, _)) = &args.prefill
        && kind == Kind::Standalone
    {
        return Err(syn::Error::new_spanned(
            pair,
            "a standalone action has no record to prefill its input from",
        ));
    }
    let prefill = args.prefill.as_ref().map(|(_, path)| {
        quote! {
            fn has_prefill(&self) -> bool {
                true
            }

            fn prefill<'a>(
                &'a self,
                ctx: &'a ::backroom::AdminContext,
                row: &'a ::backroom::Row,
            ) -> ::backroom::__private::BoxFuture<
                'a,
                ::core::result::Result<::backroom::Prefill, ::backroom::BackroomError>,
            > {
                ::std::boxed::Box::pin(async move { (#path)(ctx, ::backroom::Picked::<#model>::new(row)).await })
            }
        }
    });
    let instant = args.instant.as_ref().map(|_| {
        quote!(
            fn instant(&self) -> bool {
                true
            }
        )
    });
    let sheet = args.sheet.as_ref().map(|_| {
        quote!(
            fn sheet(&self) -> bool {
                true
            }
        )
    });
    let icon = args.icon.as_ref().map(|name| {
        quote!(
            fn icon(&self) -> ::core::option::Option<&'static str> {
                ::core::option::Option::Some(#name)
            }
        )
    });
    let hide_when_refused = args.hide_when_refused.as_ref().map(|_| {
        quote!(
            fn hide_when_refused(&self) -> bool {
                true
            }
        )
    });
    let reveals = args.reveals.as_ref().map(|_| {
        quote! {
            fn reveals(&self) -> bool {
                true
            }
        }
    });
    let queue = args.queued.as_ref().map(|queued| {
        let connection = queued.connection.as_ref().map(|name| quote!(.connection(#name)));
        let queue = queued.queue.as_ref().map(|name| quote!(.queue(#name)));
        let timeout = queued.timeout.map(|seconds| quote!(.timeout(#seconds)));
        let start_within = queued.start_within.map(|seconds| quote!(.start_within(#seconds)));
        quote! {
            fn queue(&self) -> ::core::option::Option<::backroom::QueueSpec> {
                ::core::option::Option::Some(
                    ::backroom::QueueSpec::new()#connection #queue #timeout #start_within,
                )
            }
        }
    });
    let human_only = args.human_only.then(|| {
        quote! {
            fn human_only(&self) -> bool {
                true
            }
        }
    });
    // A generic action's impls carry the function's bounds, plus `'static`.
    let mut bounded = sig.generics.clone();
    for param in &params {
        bounded
            .make_where_clause()
            .predicates
            .push(syn::parse_quote!(#param: 'static));
    }
    let (impl_generics, ty_generics, where_clause) = bounded.split_for_impl();
    let model_action = model.as_ref().map(
        |model| quote!(impl #impl_generics ::backroom::ModelAction<#model> for #ident #ty_generics #where_clause {}),
    );
    let declaration = if params.is_empty() {
        quote! {
            #(#attrs)*
            #[allow(non_camel_case_types)]
            #[derive(::core::clone::Clone, ::core::marker::Copy, ::core::fmt::Debug, ::core::default::Default)]
            #vis struct #ident;
        }
    } else {
        let label = ident.to_string();
        quote! {
            #(#attrs)*
            #[allow(non_camel_case_types)]
            #vis struct #ident<#(#params),*> {
                _m: ::core::marker::PhantomData<fn() -> (#(#params,)*)>,
            }

            #(#attrs)*
            #vis fn #ident<#(#params),*>() -> #ident<#(#params),*> {
                #ident { _m: ::core::marker::PhantomData }
            }

            const _: () = {
                impl<#(#params),*> ::core::clone::Clone for #ident<#(#params),*> {
                    fn clone(&self) -> Self {
                        *self
                    }
                }

                impl<#(#params),*> ::core::marker::Copy for #ident<#(#params),*> {}

                impl<#(#params),*> ::core::fmt::Debug for #ident<#(#params),*> {
                    fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                        f.write_str(#label)
                    }
                }

                impl<#(#params),*> ::core::default::Default for #ident<#(#params),*> {
                    fn default() -> Self {
                        #ident { _m: ::core::marker::PhantomData }
                    }
                }
            };
        }
    };
    let fn_generics = &sig.generics;
    let fn_where = &sig.generics.where_clause;
    let turbofish = (!params.is_empty()).then(|| quote!(::<#(#params),*>));
    let consts = (can_run_const.is_some() || preview_const.is_some()).then(|| {
        quote! {
            impl #impl_generics #ident #ty_generics #where_clause {
                #can_run_const
                #preview_const
            }
        }
    });
    let uses_input = order
        .iter()
        .any(|param| matches!(param, Param::Input | Param::Field(_)));
    let unused_input = (!uses_input).then(|| quote!(let _ = input;));
    // The inner function takes the parameters as written, without their `#[input]` markers.
    let mut inputs = sig.inputs.clone();
    for input in &mut inputs {
        if let FnArg::Typed(typed) = input {
            typed.attrs.clear();
        }
    }
    let output = &sig.output;
    let body = &item.block;

    Ok(quote! {
        #declaration
        #input_struct

        const _: () = {
            #consts

            impl #impl_generics ::backroom::Action for #ident #ty_generics #where_clause {
                type Input = #input;

                fn name(&self) -> &'static str {
                    #name
                }

                fn label(&self) -> &'static str {
                    #label
                }

                fn description(&self) -> &'static str {
                    #description
                }

                fn side_effect(&self) -> ::backroom::SideEffect {
                    ::backroom::SideEffect::#side_effect
                }

                #approval
                #queue
                #max_targets
                #revision
                #options
                #upload_inputs
                #input_elements
                #conditions
                #default_all
                #reveals
                #instant
                #sheet
                #icon
                #hide_when_refused
                #prefill
                #on_refusal
                #freshness
                #budget
                #human_only

                fn allowed_roles(&self) -> &'static [&'static str] {
                    &[#(#roles),*]
                }

                fn target(&self) -> ::backroom::ActionTarget {
                    ::backroom::ActionTarget::#target
                }

                #placement
                #confirm
                #button
                #primary
                #can_run
                #preview

                fn run<'a>(
                    &'a self,
                    ctx: &'a ::backroom::AdminContext,
                    target_ids: ::std::vec::Vec<::std::string::String>,
                    input: Self::Input,
                ) -> ::backroom::__private::BoxFuture<
                    'a,
                    ::core::result::Result<::backroom::ActionResponse, ::backroom::BackroomError>,
                > {
                    async fn __action #fn_generics (#inputs) #output #fn_where #body

                    let _ = &ctx;
                    #unused_input
                    ::std::boxed::Box::pin(async move {
                        #parse_targets
                        #parse_progress
                        #parse_call_key
                        __action #turbofish (#(#call),*)
                            .await
                            .map(<_ as ::core::convert::Into<::backroom::ActionResponse>>::into)
                    })
                }
            }

            #model_action
        };
    })
}

/// Whether type `ty` names any of `params` (a generic input). A path names a parameter
/// by its first segment (`M`, `M::Assoc`) or in its generic arguments (`Vec<M>`); a longer path
/// that only ends in the same name (`inputs::M`) is another type.
fn mentions(ty: &syn::Type, params: &[syn::Ident]) -> bool {
    use syn::Type;

    match ty {
        Type::Path(path) => {
            let head = match &path.qself {
                Some(qself) => mentions(&qself.ty, params),
                None => {
                    path.path.leading_colon.is_none()
                        && path
                            .path
                            .segments
                            .first()
                            .is_some_and(|segment| params.contains(&segment.ident))
                }
            };
            head || path
                .path
                .segments
                .iter()
                .any(|segment| arguments_mention(&segment.arguments, params))
        }
        Type::Reference(inner) => mentions(&inner.elem, params),
        Type::Slice(inner) => mentions(&inner.elem, params),
        Type::Array(inner) => mentions(&inner.elem, params),
        Type::Ptr(inner) => mentions(&inner.elem, params),
        Type::Paren(inner) => mentions(&inner.elem, params),
        Type::Group(inner) => mentions(&inner.elem, params),
        Type::Tuple(tuple) => tuple.elems.iter().any(|elem| mentions(elem, params)),
        // `impl Trait`, function pointers, macros: any mention of the name counts.
        other => tokens_mention(&quote!(#other), params),
    }
}

/// [`mentions`] for a path segment's arguments.
fn arguments_mention(arguments: &syn::PathArguments, params: &[syn::Ident]) -> bool {
    match arguments {
        syn::PathArguments::None => false,
        syn::PathArguments::AngleBracketed(angle) => angle.args.iter().any(|argument| match argument {
            syn::GenericArgument::Type(ty) => mentions(ty, params),
            syn::GenericArgument::AssocType(assoc) => mentions(&assoc.ty, params),
            syn::GenericArgument::Lifetime(_) => false,
            other => tokens_mention(&quote!(#other), params),
        }),
        syn::PathArguments::Parenthesized(parens) => {
            parens.inputs.iter().any(|ty| mentions(ty, params))
                || matches!(&parens.output, syn::ReturnType::Type(_, ty) if mentions(ty, params))
        }
    }
}

/// Whether `tokens` contain any of `params` as an identifier.
fn tokens_mention(tokens: &TokenStream, params: &[syn::Ident]) -> bool {
    tokens.clone().into_iter().any(|tree| match tree {
        proc_macro2::TokenTree::Ident(ident) => params.contains(&ident),
        proc_macro2::TokenTree::Group(group) => tokens_mention(&group.stream(), params),
        _ => false,
    })
}

/// The inputs a `uploads(..)` list names.
fn list_inputs(uploads: &Option<(syn::MetaList, Vec<(syn::Ident, Expr)>)>) -> impl Iterator<Item = &syn::Ident> {
    uploads
        .iter()
        .flat_map(|(_, inputs)| inputs.iter().map(|(input, _)| input))
}

#[cfg(test)]
mod tests {
    use crate::keywords::{ACTION_TABLE, INPUT_TABLE};

    #[test]
    fn every_action_key_example_parses() {
        for (key, _, example) in ACTION_TABLE.2 {
            let tokens: proc_macro2::TokenStream = example.parse().expect("the example tokenizes");
            if let Err(error) = super::parse_args(tokens) {
                panic!("`{key}`'s example `{example}`: {error}");
            }
        }
    }

    #[test]
    fn every_input_key_example_parses() {
        for (key, _, example) in INPUT_TABLE.2 {
            let source = format!("fn f(#[input({example})] value: String) {{}}");
            let item: syn::ItemFn = syn::parse_str(&source).expect("the example's function parses");
            let syn::FnArg::Typed(param) = &item.sig.inputs[0] else {
                unreachable!("a typed parameter");
            };
            match super::input_attr(&param.attrs) {
                Ok(Some(_)) => {}
                Ok(None) => panic!("`{key}`'s example `{example}` wasn't read as `#[input]`"),
                Err(error) => panic!("`{key}`'s example `{example}`: {error}"),
            }
        }
    }

    #[test]
    fn an_unknown_key_lists_the_table() {
        let tokens: proc_macro2::TokenStream = "sparkle".parse().expect("tokenizes");
        let Err(error) = super::parse_args(tokens) else {
            panic!("`sparkle` was accepted");
        };
        assert_eq!(error.to_string(), crate::keywords::ACTION_EXPECTED);
    }
}
