//! `#[derive(Admin)]` and `#[backroom::resource]`.

use proc_macro2::TokenStream;
use quote::{format_ident, quote, quote_spanned};
use syn::spanned::Spanned;
use syn::{Data, DataStruct, DeriveInput, Fields, ItemImpl, Type};

use crate::util::{doc, generic, last_ident, strip_option};

/// Relations the derive records (`BelongsToMany` is a field only when a resource file declares it
/// with `f.many`).
const RELATIONS: [&str; 4] = ["BelongsTo", "HasOne", "HasMany", "BelongsToMany"];
/// Relations the derive skips.
const OTHER_RELATIONS: [&str; 7] = [
    "HasOneThrough",
    "HasManyThrough",
    "MorphTo",
    "MorphOne",
    "MorphMany",
    "MorphToMany",
    "MorphedByMany",
];

pub fn expand(input: &DeriveInput) -> syn::Result<TokenStream> {
    let name = &input.ident;
    let placement = || syn::Error::new_spanned(name, "put `#[derive(Admin)]` below `#[model]`");
    if input.attrs.iter().any(|attr| attr.path().is_ident("model")) {
        return Err(placement());
    }
    if !input.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(
            &input.generics,
            "`#[derive(Admin)]` models can't be generic",
        ));
    }
    let Data::Struct(DataStruct {
        fields: Fields::Named(fields),
        ..
    }) = &input.data
    else {
        return Err(syn::Error::new_spanned(
            name,
            "`#[derive(Admin)]` goes on a `#[model]` struct",
        ));
    };
    if !fields
        .named
        .iter()
        .any(|field| field.ident.as_ref().is_some_and(|ident| ident == "__connection"))
    {
        return Err(placement());
    }

    let mut described = Vec::new();
    let mut single_precision = Vec::new();
    let mut relations = Vec::new();
    let mut writes = Vec::new();
    for field in &fields.named {
        let ident = field.ident.as_ref().expect("named fields have names");
        if ident == "__connection" {
            continue;
        }
        let field_name = ident.to_string().trim_start_matches("r#").to_owned();
        let ty = &field.ty;
        if let Some(relation) = last_ident(ty).filter(|kind| RELATIONS.contains(&kind.as_str())) {
            let (_, target) = generic(ty).ok_or_else(|| syn::Error::new_spanned(ty, "a relation names its model"))?;
            let (target, _) = strip_option(target);
            let kind = format_ident!("{relation}");
            relations.push(quote! {
                ::backroom::__private::DescribedRelation {
                    field: #field_name,
                    kind: ::backroom::__private::RelationKind::#kind,
                    target: ::core::any::TypeId::of::<#target>(),
                    target_name: ::core::stringify!(#target),
                }
            });
            continue;
        }
        if last_ident(ty).is_some_and(|kind| OTHER_RELATIONS.contains(&kind.as_str())) {
            continue;
        }

        let excluded = serde_skips(field)?;
        let (inner, nullable) = strip_option(ty);
        single_precision.push(quote! {
            #field_name => ::core::any::TypeId::of::<#inner>() == ::core::any::TypeId::of::<::core::primitive::f32>(),
        });
        let password = excluded && last_ident(inner).as_deref() == Some("PasswordHash");
        let doc = match doc(&field.attrs) {
            Some(text) => quote!(::core::option::Option::Some(#text)),
            None => quote!(::core::option::Option::None),
        };
        // The stored column's kind, also for a serde-skipped field: a policy on it still binds by
        // it.
        let column_kind = quote_spanned! {inner.span()=> {
            #[allow(unused_imports)]
            use ::backroom::__private::{
                KindViaAdminType as _, KindViaJsonColumn as _, KindViaJsonShape as _, KindViaSchema as _,
            };
            (&&&&::backroom::__private::Probe::<#inner>::new()).__admin_kind()
        }};
        let (kind, column_kind) = if excluded {
            // Only a kind the type declares: a skipped field's type needn't have a schema.
            let column_kind = quote_spanned! {inner.span()=> {
                #[allow(unused_imports)]
                use ::backroom::__private::{ColumnKindUnknown as _, ColumnKindViaAdminType as _};
                (&&::backroom::__private::Probe::<#inner>::new()).__column_kind()
            }};
            (quote!(::backroom::__private::AdminKind::Excluded), column_kind)
        } else {
            (column_kind.clone(), column_kind)
        };
        let decodable = if excluded {
            quote!(false)
        } else {
            quote! {{
                #[allow(unused_imports)]
                use ::backroom::__private::{DecodeNever as _, DecodeViaSerde as _};
                (&&::backroom::__private::Probe::<#ty>::new()).__decodable()
            }}
        };
        described.push(quote! {
            ::backroom::__private::DescribedField {
                name: #field_name,
                kind: #kind,
                column_kind: #column_kind,
                nullable: #nullable,
                excluded: #excluded,
                password: #password,
                decodable: #decodable,
                doc: #doc,
            }
        });
        if password {
            let clear = nullable.then(|| {
                quote! {
                    ::backroom::__private::serde_json::Value::Null => ::core::result::Result::Ok(
                        ::backroom::__private::Sink::set(sink, #name::#ident, ::core::option::Option::None::<#inner>),
                    ),
                }
            });
            writes.push(quote! {
                #field_name => match value {
                    ::backroom::__private::serde_json::Value::String(plain) => ::core::result::Result::Ok(
                        ::backroom::__private::Sink::set(sink, #name::#ident, plain),
                    ),
                    #clear
                    _ => ::core::result::Result::Err(::backroom::__private::WriteError::Decode(
                        "a password is a string".to_owned(),
                    )),
                },
            });
        }
        if !excluded {
            writes.push(quote! {
                #field_name => ::backroom::__private::write(
                    sink,
                    {
                        #[allow(unused_imports)]
                        use ::backroom::__private::{DecodeNever as _, DecodeViaSerde as _};
                        (&&::backroom::__private::Probe::<#ty>::new()).__decode(value)
                    },
                    |sink, value: #ty| ::backroom::__private::Sink::set(sink, #name::#ident, value),
                ),
            });
        }
    }

    Ok(quote! {
        const _: () = {
            impl ::backroom::__private::AdminModel for #name {
                fn descriptor() -> ::backroom::__private::ModelDescriptor {
                    ::backroom::__private::ModelDescriptor {
                        name: ::core::stringify!(#name),
                        module_path: ::core::module_path!(),
                        fields: ::std::vec![#(#described),*],
                        relations: ::std::vec![#(#relations),*],
                    }
                }

                fn __is_f32(field: &str) -> bool {
                    match field {
                        #(#single_precision)*
                        _ => false,
                    }
                }

                fn write<S: ::backroom::__private::Sink<Self>>(
                    sink: S,
                    field: &str,
                    value: ::backroom::__private::serde_json::Value,
                ) -> ::core::result::Result<S, ::backroom::__private::WriteError> {
                    let _ = &value;
                    match field {
                        #(#writes)*
                        _ => ::core::result::Result::Err(::backroom::__private::WriteError::Unknown),
                    }
                }
            }

            ::backroom::__private::inventory::submit! {
                ::backroom::__private::Registration::derived::<#name>(::core::module_path!())
            }
        };
    })
}

/// Whether the field has `#[serde(skip)]` or `#[serde(skip_serializing)]`.
fn serde_skips(field: &syn::Field) -> syn::Result<bool> {
    let mut skipped = false;
    for attr in field.attrs.iter().filter(|attr| attr.path().is_ident("serde")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("skip") || meta.path.is_ident("skip_serializing") {
                skipped = true;
            }
            if meta.input.peek(syn::Token![=]) {
                let _: syn::Expr = meta.value()?.parse()?;
            } else if meta.input.peek(syn::token::Paren) {
                let content;
                syn::parenthesized!(content in meta.input);
                let _: TokenStream = content.parse()?;
            }
            Ok(())
        })?;
    }
    Ok(skipped)
}

pub fn expand_resource(args: &TokenStream, item: &ItemImpl) -> syn::Result<TokenStream> {
    if !args.is_empty() {
        return Err(syn::Error::new_spanned(
            args,
            "`#[backroom::resource]` takes no arguments",
        ));
    }
    let Some((_, path, _)) = &item.trait_ else {
        return Err(syn::Error::new_spanned(
            &item.self_ty,
            "`#[backroom::resource]` goes on `impl ModelResource for YourModel`",
        ));
    };
    if path
        .segments
        .last()
        .is_none_or(|segment| segment.ident != "ModelResource")
    {
        return Err(syn::Error::new_spanned(
            path,
            "`#[backroom::resource]` goes on `impl ModelResource for YourModel`",
        ));
    }
    let model: &Type = &item.self_ty;
    // The panel marker is the trait's type argument (`ModelResource<Portal>`); none is
    // the unmarked `()`.
    let marker: Type = match path.segments.last().map(|segment| &segment.arguments) {
        Some(syn::PathArguments::AngleBracketed(arguments)) => {
            let mut types = arguments.args.iter().filter_map(|argument| match argument {
                syn::GenericArgument::Type(marker) => Some(marker.clone()),
                _ => None,
            });
            match (types.next(), types.next()) {
                (Some(marker), None) if arguments.args.len() == 1 => marker,
                _ => {
                    return Err(syn::Error::new_spanned(
                        arguments,
                        "`#[backroom::resource]` takes one panel marker: `impl ModelResource<Portal> for YourModel`",
                    ));
                }
            }
        }
        Some(syn::PathArguments::Parenthesized(arguments)) => {
            return Err(syn::Error::new_spanned(
                arguments,
                "`#[backroom::resource]` goes on `impl ModelResource for YourModel`",
            ));
        }
        _ => syn::parse_quote!(()),
    };
    // A resource whose `access` hook decides per request: the SPA revalidates its cached counts.
    let mut item = item.clone();
    let has_access = item
        .items
        .iter()
        .any(|member| matches!(member, syn::ImplItem::Fn(function) if function.sig.ident == "access"));
    if has_access {
        item.items.push(syn::parse_quote! {
            #[doc(hidden)]
            const __HAS_ACCESS_HOOK: bool = true;
        });
    }
    let declares = |name: &str| {
        item.items
            .iter()
            .any(|member| matches!(member, syn::ImplItem::Fn(function) if function.sig.ident == name))
    };
    let (validate, after_create, after_update, after_delete) = (
        declares("validate"),
        declares("after_create"),
        declares("after_update"),
        declares("after_delete"),
    );
    // The relation hooks.
    let (after_attach, after_detach) = (declares("after_attach"), declares("after_detach"));
    let before_save = declares("before_save");
    item.items.push(syn::parse_quote! {
        #[doc(hidden)]
        const __BACKROOM_HOOKS: ::backroom::__private::Hooks = ::backroom::__private::Hooks {
            validate: #validate,
            after_create: #after_create,
            after_update: #after_update,
            after_delete: #after_delete,
            after_attach: #after_attach,
            after_detach: #after_detach,
            before_save: #before_save,
        };
    });
    Ok(quote! {
        #item

        ::backroom::__private::inventory::submit! {
            ::backroom::__private::Registration::configured::<#model, #marker>(::core::module_path!())
        }
    })
}
