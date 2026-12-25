//! Shared syntax helpers.

use syn::{Attribute, Expr, ExprLit, GenericArgument, Lit, Meta, PathArguments, Type};

/// The doc comment, lines trimmed and joined with spaces (`None` when absent).
pub fn doc(attrs: &[Attribute]) -> Option<String> {
    let lines: Vec<String> = attrs
        .iter()
        .filter(|attr| attr.path().is_ident("doc"))
        .filter_map(|attr| match &attr.meta {
            Meta::NameValue(pair) => match &pair.value {
                Expr::Lit(ExprLit {
                    lit: Lit::Str(text), ..
                }) => Some(text.value().trim().to_owned()),
                _ => None,
            },
            _ => None,
        })
        .collect();
    let text = lines.join(" ").trim().to_owned();
    (!text.is_empty()).then_some(text)
}

/// The last path segment's name and its single generic type argument: `Option<T>` → `("Option", T)`.
pub fn generic(ty: &Type) -> Option<(String, &Type)> {
    let Type::Path(path) = ty else {
        return None;
    };
    let segment = path.path.segments.last()?;
    let PathArguments::AngleBracketed(arguments) = &segment.arguments else {
        return None;
    };
    let mut types = arguments.args.iter().filter_map(|argument| match argument {
        GenericArgument::Type(ty) => Some(ty),
        _ => None,
    });
    let first = types.next()?;
    Some((segment.ident.to_string(), first))
}

/// The last path segment's name.
pub fn last_ident(ty: &Type) -> Option<String> {
    match ty {
        Type::Path(path) => path.path.segments.last().map(|segment| segment.ident.to_string()),
        _ => None,
    }
}

/// `Option<T>` → `(T, true)`; anything else → `(ty, false)`.
pub fn strip_option(ty: &Type) -> (&Type, bool) {
    match generic(ty) {
        Some((name, inner)) if name == "Option" => (inner, true),
        _ => (ty, false),
    }
}

/// `publish_all` → `Publish all`.
pub fn humanize(name: &str) -> String {
    let spaced = name.trim_start_matches("r#").replace('_', " ");
    let mut chars = spaced.trim().chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// Why `tag` isn't a valid custom-element name, if it isn't, checked at compile time
/// (`backroom::extension::tag_problem`, repeated here because the macros can't depend on backroom).
pub fn tag_problem(tag: &str) -> Option<&'static str> {
    const RESERVED: [&str; 8] = [
        "annotation-xml",
        "color-profile",
        "font-face",
        "font-face-src",
        "font-face-uri",
        "font-face-format",
        "font-face-name",
        "missing-glyph",
    ];
    if tag.len() > 64 {
        return Some("is longer than 64 bytes");
    }
    if !tag.chars().next().is_some_and(|first| first.is_ascii_lowercase()) {
        return Some("must start with a lowercase letter");
    }
    if !tag
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Some("may use only lowercase letters, digits and `-`");
    }
    if !tag.contains('-') {
        return Some("needs a `-`, as every custom element name does");
    }
    if RESERVED.contains(&tag) {
        return Some("is a name HTML reserves");
    }
    None
}

/// An element tag literal, checked.
pub fn element_tag(value: &syn::Expr) -> syn::Result<syn::LitStr> {
    let syn::Expr::Lit(syn::ExprLit {
        lit: syn::Lit::Str(tag),
        ..
    }) = value
    else {
        return Err(syn::Error::new_spanned(
            value,
            "an element is a tag string: `element = \"geo-picker\"`",
        ));
    };
    if let Some(problem) = tag_problem(&tag.value()) {
        return Err(syn::Error::new_spanned(
            tag,
            format!("element `{}` {problem}", tag.value()),
        ));
    }
    Ok(tag.clone())
}
