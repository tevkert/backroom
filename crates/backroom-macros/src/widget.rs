//! `#[backroom::widget(..)]`: an `async fn (ctx: &AdminContext, q: WidgetQuery) -> Result<Card>`
//! becomes a unit struct implementing `backroom::widget::Widget`.

use proc_macro2::TokenStream;
use quote::quote;
use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::{Expr, ExprLit, FnArg, ItemFn, Lit, LitStr, Meta, Pat, ReturnType, Token};

use crate::keywords::{WIDGET_EXPECTED, WidgetKey};
use crate::util::{doc, generic, humanize};

#[derive(Default)]
struct Args {
    roles: Option<(syn::MetaList, Vec<LitStr>)>,
    human_only: bool,
    unscoped: bool,
    reads: Vec<Expr>,
    ranges: Option<Vec<(TokenStream, String)>>,
    default_range: Option<(Expr, TokenStream, String)>,
    poll: Option<u64>,
    size: Option<TokenStream>,
    title: Option<LitStr>,
    id: Option<LitStr>,
    /// `record(cols..)` makes a record widget of the columns' model.
    record: Option<(syn::MetaList, Vec<Expr>)>,
    /// `filters("period", ..)`, the board filters it reads.
    filters: Option<(syn::MetaList, Vec<String>)>,
    /// `cache_for = "2m"`, in seconds.
    cache_for: Option<(syn::MetaNameValue, u64)>,
    /// `stats = 5`, a stats card's capacity.
    stats: Option<(syn::MetaNameValue, u8)>,
    /// `max_rows = 250`, a table's row cap (1 to 500).
    max_rows: Option<u16>,
    /// `can_view = path`, an `async fn(&AdminContext) -> backroom::Result<bool>`.
    can_view: Option<(syn::MetaNameValue, Expr)>,
    /// `localized`, the data is written in the viewer's language.
    localized: bool,
    /// `element = "tag"`, the extension element that renders the card's body.
    element: Option<LitStr>,
}

/// `"30s"`, `"5m"` or `"1h"` in seconds, 5 seconds to 24 hours.
fn cache_seconds(text: &LitStr) -> syn::Result<u64> {
    let value = text.value();
    let invalid = || {
        syn::Error::new_spanned(
            text,
            "`cache_for` is like \"30s\", \"5m\" or \"1h\", 5 seconds to 24 hours",
        )
    };
    let digits: String = value.chars().take_while(char::is_ascii_digit).collect();
    let number: u64 = digits.parse().map_err(|_| invalid())?;
    let seconds = match &value[digits.len()..] {
        "s" => number,
        "m" => number.checked_mul(60).ok_or_else(invalid)?,
        "h" => number.checked_mul(3600).ok_or_else(invalid)?,
        _ => return Err(invalid()),
    };
    if !(5..=86_400).contains(&seconds) {
        return Err(invalid());
    }
    Ok(seconds)
}

fn string_value(pair: &syn::MetaNameValue, name: &str) -> syn::Result<LitStr> {
    match &pair.value {
        Expr::Lit(ExprLit {
            lit: Lit::Str(text), ..
        }) => Ok(text.clone()),
        other => Err(syn::Error::new_spanned(other, format!("`{name}` is a string"))),
    }
}

/// `Today`, `Days(n)` (1–730), `Mtd`, `Qtd`, `Ytd` as a `Range` and its wire name.
fn range(expr: &Expr) -> syn::Result<(TokenStream, String)> {
    let invalid = |message: &str| syn::Error::new_spanned(expr, message);
    match expr {
        Expr::Path(path) => match path.path.get_ident().map(ToString::to_string).as_deref() {
            Some("Today") => Ok((quote!(::backroom::Range::Today), "today".to_owned())),
            Some("Mtd") => Ok((quote!(::backroom::Range::Mtd), "mtd".to_owned())),
            Some("Qtd") => Ok((quote!(::backroom::Range::Qtd), "qtd".to_owned())),
            Some("Ytd") => Ok((quote!(::backroom::Range::Ytd), "ytd".to_owned())),
            Some("All") => Err(invalid("a widget computes a period, so `All` isn't a range for it")),
            _ => Err(invalid("a range is `Today`, `Days(n)`, `Mtd`, `Qtd`, or `Ytd`")),
        },
        Expr::Call(call) => {
            let is_days = matches!(&*call.func, Expr::Path(path) if path.path.is_ident("Days"));
            let days = match call.args.first() {
                Some(Expr::Lit(ExprLit {
                    lit: Lit::Int(days), ..
                })) if is_days && call.args.len() == 1 => days.base10_parse::<u16>().ok(),
                _ => None,
            };
            match days {
                Some(days) if (1..=730).contains(&days) => {
                    Ok((quote!(::backroom::Range::Days(#days)), format!("{days}d")))
                }
                Some(_) => Err(invalid("`Days(n)` takes 1 to 730")),
                None => Err(invalid("a range is `Today`, `Days(n)`, `Mtd`, `Qtd`, or `Ytd`")),
            }
        }
        _ => Err(invalid("a range is `Today`, `Days(n)`, `Mtd`, `Qtd`, or `Ytd`")),
    }
}

/// `"30s"` or `"2m"` in seconds, at least 5.
fn poll_seconds(text: &LitStr) -> syn::Result<u64> {
    let value = text.value();
    let invalid = || syn::Error::new_spanned(text, "a poll is like \"30s\" or \"2m\", at least 5 seconds");
    let digits: String = value.chars().take_while(char::is_ascii_digit).collect();
    let number: u64 = digits.parse().map_err(|_| invalid())?;
    let seconds = match &value[digits.len()..] {
        "s" => number,
        "m" => number * 60,
        _ => return Err(invalid()),
    };
    if seconds < 5 {
        return Err(invalid());
    }
    Ok(seconds)
}

fn size(list: &syn::MetaList) -> syn::Result<TokenStream> {
    let parts: Vec<Expr> = Punctuated::<Expr, Token![,]>::parse_terminated
        .parse2(list.tokens.clone())?
        .into_iter()
        .collect();
    let invalid = || {
        syn::Error::new_spanned(
            list,
            "`size` is `size(cols, rows)` or `size(full, rows)`, with rows 1 to 12",
        )
    };
    let [span, rows] = parts.as_slice() else {
        return Err(invalid());
    };
    let number = |expr: &Expr| match expr {
        Expr::Lit(ExprLit {
            lit: Lit::Int(value), ..
        }) => value.base10_parse::<u8>().ok(),
        _ => None,
    };
    let rows = number(rows)
        .filter(|rows| (1..=12).contains(rows))
        .ok_or_else(invalid)?;
    if matches!(span, Expr::Path(path) if path.path.is_ident("full")) {
        return Ok(quote!(::backroom::layout::Size::full(#rows)));
    }
    let columns = number(span)
        .filter(|columns| *columns >= 1)
        .ok_or_else(|| syn::Error::new_spanned(span, "the span is at least 1 column, or `full`"))?;
    Ok(quote!(::backroom::layout::Size::new(#columns, #rows)))
}

fn parse_args(tokens: TokenStream) -> syn::Result<Args> {
    let mut args = Args::default();
    for meta in Punctuated::<Meta, Token![,]>::parse_terminated.parse2(tokens)? {
        let Some(key) = meta
            .path()
            .get_ident()
            .and_then(|ident| WidgetKey::from_ident(&ident.to_string()))
        else {
            return Err(syn::Error::new_spanned(&meta, WIDGET_EXPECTED));
        };
        match (key, &meta) {
            (WidgetKey::Roles, Meta::List(list)) => {
                let roles: Vec<LitStr> = Punctuated::<LitStr, Token![,]>::parse_terminated
                    .parse2(list.tokens.clone())?
                    .into_iter()
                    .collect();
                args.roles = Some((list.clone(), roles));
            }
            (WidgetKey::HumanOnly, Meta::Path(_)) => args.human_only = true,
            (WidgetKey::Unscoped, Meta::Path(_)) => args.unscoped = true,
            (WidgetKey::Localized, Meta::Path(_)) => args.localized = true,
            (WidgetKey::Reads, Meta::List(list)) => {
                args.reads = Punctuated::<Expr, Token![,]>::parse_terminated
                    .parse2(list.tokens.clone())?
                    .into_iter()
                    .collect();
                if args.reads.is_empty() {
                    return Err(syn::Error::new_spanned(
                        list,
                        "list the columns: `reads(Order::total_cents)`",
                    ));
                }
            }
            (WidgetKey::Ranges, Meta::List(list)) => {
                let ranges = Punctuated::<Expr, Token![,]>::parse_terminated
                    .parse2(list.tokens.clone())?
                    .iter()
                    .map(range)
                    .collect::<syn::Result<Vec<_>>>()?;
                let mut seen: Vec<&str> = Vec::new();
                for (_, wire) in &ranges {
                    if seen.contains(&wire.as_str()) {
                        return Err(syn::Error::new_spanned(
                            list,
                            format!("the range `{wire}` is listed twice"),
                        ));
                    }
                    seen.push(wire);
                }
                if ranges.is_empty() {
                    return Err(syn::Error::new_spanned(list, "list at least one range"));
                }
                args.ranges = Some(ranges);
            }
            (WidgetKey::DefaultRange, Meta::List(list)) => {
                let expr: Expr = syn::parse2(list.tokens.clone())?;
                let (tokens, wire) = range(&expr)?;
                args.default_range = Some((expr, tokens, wire));
            }
            (WidgetKey::Poll, Meta::NameValue(pair)) => {
                args.poll = Some(poll_seconds(&string_value(pair, "poll")?)?);
            }
            (WidgetKey::Size, Meta::List(list)) => args.size = Some(size(list)?),
            (WidgetKey::Title, Meta::NameValue(pair)) => args.title = Some(string_value(pair, "title")?),
            (WidgetKey::Id, Meta::NameValue(pair)) => args.id = Some(string_value(pair, "id")?),
            (WidgetKey::Record, Meta::List(list)) => {
                let columns: Vec<Expr> = Punctuated::<Expr, Token![,]>::parse_terminated
                    .parse2(list.tokens.clone())?
                    .into_iter()
                    .collect();
                if columns.is_empty() {
                    return Err(syn::Error::new_spanned(
                        list,
                        "list the record's columns: `record(Product::id)`",
                    ));
                }
                args.record = Some((list.clone(), columns));
            }
            (WidgetKey::Filters, Meta::List(list)) => {
                let names: Vec<LitStr> = Punctuated::<LitStr, Token![,]>::parse_terminated
                    .parse2(list.tokens.clone())?
                    .into_iter()
                    .collect();
                if names.is_empty() {
                    return Err(syn::Error::new_spanned(
                        list,
                        "list the board filters: `filters(\"period\")`",
                    ));
                }
                let mut seen: Vec<String> = Vec::new();
                for name in &names {
                    let value = name.value();
                    let valid = (1..=32).contains(&value.len())
                        && value
                            .bytes()
                            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_');
                    if !valid {
                        return Err(syn::Error::new_spanned(
                            name,
                            "a filter name is 1 to 32 of `a-z`, `0-9` and `_`",
                        ));
                    }
                    if seen.contains(&value) {
                        return Err(syn::Error::new_spanned(
                            name,
                            format!("the filter `{value}` is listed twice"),
                        ));
                    }
                    seen.push(value);
                }
                args.filters = Some((list.clone(), seen));
            }
            (WidgetKey::CacheFor, Meta::NameValue(pair)) => {
                args.cache_for = Some((pair.clone(), cache_seconds(&string_value(pair, "cache_for")?)?));
            }
            (WidgetKey::Stats, Meta::NameValue(pair)) => {
                let invalid = || syn::Error::new_spanned(pair, "`stats` is the card's capacity, 1 to 8: `stats = 4`");
                let Expr::Lit(ExprLit {
                    lit: syn::Lit::Int(int),
                    ..
                }) = &pair.value
                else {
                    return Err(invalid());
                };
                let capacity: u8 = int.base10_parse().map_err(|_| invalid())?;
                if !(1..=8).contains(&capacity) {
                    return Err(invalid());
                }
                args.stats = Some((pair.clone(), capacity));
            }
            (WidgetKey::MaxRows, Meta::NameValue(pair)) => {
                let invalid =
                    || syn::Error::new_spanned(pair, "`max_rows` is a table's row cap, 1 to 500: `max_rows = 250`");
                let Expr::Lit(ExprLit {
                    lit: syn::Lit::Int(int),
                    ..
                }) = &pair.value
                else {
                    return Err(invalid());
                };
                let cap: u16 = int.base10_parse().map_err(|_| invalid())?;
                if !(1..=500).contains(&cap) {
                    return Err(invalid());
                }
                args.max_rows = Some(cap);
            }
            (WidgetKey::CanView, Meta::NameValue(pair)) => {
                args.can_view = Some((pair.clone(), pair.value.clone()));
            }
            (WidgetKey::Element, Meta::NameValue(pair)) => {
                args.element = Some(crate::util::element_tag(&pair.value)?);
            }
            // A known key in a form it doesn't take. Every key is named, so a key the table gains
            // without a handler above leaves this match incomplete.
            (
                WidgetKey::Roles
                | WidgetKey::HumanOnly
                | WidgetKey::Unscoped
                | WidgetKey::Reads
                | WidgetKey::Ranges
                | WidgetKey::DefaultRange
                | WidgetKey::Poll
                | WidgetKey::Size
                | WidgetKey::Title
                | WidgetKey::Id
                | WidgetKey::Record
                | WidgetKey::Filters
                | WidgetKey::CacheFor
                | WidgetKey::Stats
                | WidgetKey::MaxRows
                | WidgetKey::CanView
                | WidgetKey::Element
                | WidgetKey::Localized,
                other,
            ) => return Err(syn::Error::new_spanned(other, WIDGET_EXPECTED)),
        }
    }
    Ok(args)
}

pub fn expand(args: TokenStream, item: &ItemFn) -> syn::Result<TokenStream> {
    let args = parse_args(args)?;
    let sig = &item.sig;
    let ident = &sig.ident;
    if sig.asyncness.is_none() {
        return Err(syn::Error::new_spanned(
            sig.fn_token,
            "`#[backroom::widget]` goes on an `async fn`",
        ));
    }
    if !sig.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(&sig.generics, "widgets can't be generic"));
    }
    let roles = match &args.roles {
        None => {
            return Err(syn::Error::new_spanned(
                ident,
                "name the roles that may see the widget: `roles(\"admin\")`",
            ));
        }
        Some((list, roles)) if roles.is_empty() => {
            return Err(syn::Error::new_spanned(
                list,
                "a widget nobody may see is a mistake; name at least one role",
            ));
        }
        Some((_, roles)) => roles,
    };
    // A record widget takes its record between the context and the query.
    let record_model = match &args.record {
        Some(_) => {
            let model = match sig.inputs.iter().nth(1) {
                Some(FnArg::Typed(typed)) if sig.inputs.len() == 3 => generic(&typed.ty)
                    .filter(|(outer, _)| outer == "Picked")
                    .map(|(_, model)| model.clone()),
                _ => None,
            };
            Some(model.ok_or_else(|| {
                syn::Error::new_spanned(
                    &sig.inputs,
                    "a record widget takes `(ctx: &AdminContext, record: Picked<'_, Model>, q: WidgetQuery)` \
                     (any may be `_`)",
                )
            })?)
        }
        None => None,
    };
    if record_model.is_some() && args.unscoped {
        return Err(syn::Error::new_spanned(
            ident,
            "a record widget's record counts as its reads, so agents may see it already; drop `unscoped`",
        ));
    }
    if record_model.is_none() && sig.inputs.len() != 2 {
        return Err(syn::Error::new_spanned(
            &sig.inputs,
            "a widget takes `(ctx: &AdminContext, q: WidgetQuery)` (either may be `_`)",
        ));
    }
    for input in &sig.inputs {
        let FnArg::Typed(typed) = input else {
            return Err(syn::Error::new_spanned(input, "widgets are free functions"));
        };
        if !matches!(&*typed.pat, Pat::Ident(_) | Pat::Wild(_)) {
            return Err(syn::Error::new_spanned(&typed.pat, "name the parameter or write `_`"));
        }
    }
    let data = match &sig.output {
        ReturnType::Type(_, ty) => generic(ty).map(|(_, data)| data.clone()),
        ReturnType::Default => None,
    }
    .ok_or_else(|| {
        syn::Error::new_spanned(
            &sig.output,
            "return `BackroomResult<ValueCard>` (or `ChartData`, `ProgressCard`, `TableData`, `KeyValueData`, `StatsData`)",
        )
    })?;
    let ranges = args.ranges.unwrap_or_default();
    if let Some((expr, _, wire)) = &args.default_range
        && !ranges.iter().any(|(_, offered)| offered == wire)
    {
        return Err(syn::Error::new_spanned(
            expr,
            "the default range must be one of `ranges(..)`",
        ));
    }
    let range_tokens = ranges.iter().map(|(tokens, _)| tokens);
    let default_range = args.default_range.as_ref().map(|(_, tokens, _)| {
        quote! {
            fn default_range(&self) -> ::core::option::Option<::backroom::Range> {
                ::core::option::Option::Some(#tokens)
            }
        }
    });
    let poll = args.poll.map(|seconds| {
        quote! {
            fn poll(&self) -> ::core::option::Option<::std::time::Duration> {
                ::core::option::Option::Some(::std::time::Duration::from_secs(#seconds))
            }
        }
    });
    let size = args.size.as_ref().map(|size| {
        quote! {
            fn size(&self) -> ::backroom::layout::Size {
                #size
            }
        }
    });
    let reads = &args.reads;
    let reads = (!reads.is_empty()).then(|| {
        quote! {
            fn reads(&self) -> ::std::vec::Vec<::backroom::widget::Read> {
                ::backroom::widget::Read::group([#(::backroom::widget::ReadColumn::of(#reads)),*])
            }
        }
    });
    // Board-only arguments.
    if args.record.is_some() {
        if let Some((list, _)) = &args.filters {
            return Err(syn::Error::new_spanned(
                list,
                "a record widget isn't on a board, so it reads no board filters",
            ));
        }
        if let Some((pair, _)) = &args.cache_for {
            return Err(syn::Error::new_spanned(
                pair,
                "a record widget computes live; `cache_for` is for board widgets",
            ));
        }
        if let Some((pair, _)) = &args.stats {
            return Err(syn::Error::new_spanned(
                pair,
                "a stats card is a board widget, not a record widget",
            ));
        }
        if let Some((pair, _)) = &args.can_view {
            return Err(syn::Error::new_spanned(
                pair,
                "`can_view` is for board widgets; a record widget follows its record's access",
            ));
        }
    }
    if let (Some((pair, _)), Some(_)) = (&args.stats, &args.size) {
        return Err(syn::Error::new_spanned(
            pair,
            "a stats card's size follows its capacity; drop `size(..)`",
        ));
    }
    if let (Some((pair, cache)), Some(poll)) = (&args.cache_for, args.poll)
        && poll < *cache
    {
        return Err(syn::Error::new_spanned(
            pair,
            "`poll` can't be shorter than `cache_for`",
        ));
    }
    let filters = args.filters.as_ref().map(|(_, names)| {
        quote! {
            fn filters(&self) -> &'static [&'static str] {
                &[#(#names),*]
            }
        }
    });
    let element = args.element.as_ref().map(|tag| {
        quote! {
            fn element(&self) -> ::core::option::Option<&'static str> {
                ::core::option::Option::Some(#tag)
            }
        }
    });
    let localized = args.localized.then(|| {
        quote! {
            fn localized(&self) -> bool {
                true
            }
        }
    });
    let cache_for = args.cache_for.as_ref().map(|(_, seconds)| {
        quote! {
            fn cache_for(&self) -> ::core::option::Option<::std::time::Duration> {
                ::core::option::Option::Some(::std::time::Duration::from_secs(#seconds))
            }
        }
    });
    let stats = args.stats.as_ref().map(|(_, capacity)| {
        quote! {
            fn stats_capacity(&self) -> ::core::option::Option<u8> {
                ::core::option::Option::Some(#capacity)
            }
        }
    });
    let max_rows = args.max_rows.map(|cap| {
        quote! {
            fn max_rows(&self) -> u16 {
                #cap
            }
        }
    });
    let can_view = args.can_view.as_ref().map(|(_, path)| {
        quote! {
            fn can_view<'a>(
                &'a self,
                ctx: &'a ::backroom::AdminContext,
            ) -> ::backroom::__private::BoxFuture<'a, ::backroom::BackroomResult<bool>> {
                ::std::boxed::Box::pin(#path(ctx))
            }
        }
    });
    let human_only = args.human_only;
    let unscoped = args.unscoped;
    let name = ident.to_string();
    let id = args
        .id
        .map_or_else(|| name.trim_start_matches("r#").replace('_', "-"), |id| id.value());
    let title = args.title.map_or_else(|| humanize(&name), |title| title.value());
    let description = doc(&item.attrs).unwrap_or_default();
    let vis = &item.vis;
    let attrs: Vec<_> = item.attrs.iter().filter(|attr| attr.path().is_ident("doc")).collect();
    let inputs = &sig.inputs;
    let output = &sig.output;
    let body = &item.block;

    // A record widget of the model its `Picked` names; each `record(..)` column is
    // type-checked against that model.
    if let (Some(model), Some((_, columns))) = (&record_model, &args.record) {
        return Ok(quote! {
            #(#attrs)*
            #[allow(non_camel_case_types)]
            #[derive(::core::clone::Clone, ::core::marker::Copy, ::core::fmt::Debug, ::core::default::Default)]
            #vis struct #ident;

            const _: () = {
                impl ::backroom::record_widget::RecordWidget for #ident {
                    type Model = #model;

                    fn id(&self) -> &'static str {
                        #id
                    }

                    fn title(&self) -> &'static str {
                        #title
                    }

                    fn description(&self) -> &'static str {
                        #description
                    }

                    fn allowed_roles(&self) -> &'static [&'static str] {
                        &[#(#roles),*]
                    }

                    fn human_only(&self) -> bool {
                        #human_only
                    }

                    fn record(&self) -> ::std::vec::Vec<&'static str> {
                        ::std::vec![#(::backroom::record_widget::column::<#model, _>(#columns)),*]
                    }

                    #reads

                    fn shape(&self) -> ::backroom::widget::Shape {
                        <#data as ::backroom::widget::IntoWidgetData>::SHAPE
                    }

                    #size

                    fn ranges(&self) -> &'static [::backroom::Range] {
                        &[#(#range_tokens),*]
                    }

                    #default_range
                    #poll
                    #max_rows
                    #localized
                    #element

                    fn resolve<'a>(
                        &'a self,
                        ctx: &'a ::backroom::AdminContext,
                        record: ::backroom::Picked<'a, #model>,
                        q: &'a ::backroom::widget::WidgetQuery,
                    ) -> ::backroom::__private::BoxFuture<
                        'a,
                        ::core::result::Result<::backroom::widget::WidgetData, ::backroom::BackroomError>,
                    > {
                        async fn __widget(#inputs) #output #body

                        ::std::boxed::Box::pin(async move {
                            __widget(ctx, record, ::core::clone::Clone::clone(q))
                                .await
                                .map(::backroom::widget::IntoWidgetData::into_widget_data)
                        })
                    }
                }
            };
        });
    }

    Ok(quote! {
        #(#attrs)*
        #[allow(non_camel_case_types)]
        #[derive(::core::clone::Clone, ::core::marker::Copy, ::core::fmt::Debug, ::core::default::Default)]
        #vis struct #ident;

        const _: () = {
            impl ::backroom::widget::Widget for #ident {
                fn id(&self) -> &'static str {
                    #id
                }

                fn title(&self) -> &'static str {
                    #title
                }

                fn description(&self) -> &'static str {
                    #description
                }

                fn allowed_roles(&self) -> &'static [&'static str] {
                    &[#(#roles),*]
                }

                fn human_only(&self) -> bool {
                    #human_only
                }

                fn unscoped(&self) -> bool {
                    #unscoped
                }

                #reads

                fn shape(&self) -> ::backroom::widget::Shape {
                    <#data as ::backroom::widget::IntoWidgetData>::SHAPE
                }

                #size

                fn ranges(&self) -> &'static [::backroom::Range] {
                    &[#(#range_tokens),*]
                }

                #default_range
                #poll
                #max_rows
                #can_view
                #filters
                #cache_for
                #stats
                #localized
                #element

                fn resolve<'a>(
                    &'a self,
                    ctx: &'a ::backroom::AdminContext,
                    q: &'a ::backroom::widget::WidgetQuery,
                ) -> ::backroom::__private::BoxFuture<
                    'a,
                    ::core::result::Result<::backroom::widget::WidgetData, ::backroom::BackroomError>,
                > {
                    async fn __widget(#inputs) #output #body

                    ::std::boxed::Box::pin(async move {
                        __widget(ctx, ::core::clone::Clone::clone(q))
                            .await
                            .map(::backroom::widget::IntoWidgetData::into_widget_data)
                    })
                }
            }
        };
    })
}

#[cfg(test)]
mod tests {
    use crate::keywords::WIDGET_TABLE;

    #[test]
    fn every_widget_key_example_parses() {
        for (key, _, example) in WIDGET_TABLE.2 {
            let tokens: proc_macro2::TokenStream = example.parse().expect("the example tokenizes");
            if let Err(error) = super::parse_args(tokens) {
                panic!("`{key}`'s example `{example}`: {error}");
            }
        }
    }
}
