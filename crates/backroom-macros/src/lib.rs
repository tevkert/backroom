//! Procedural macros for `backroom`. Use them through the `backroom` crate:
//! `#[derive(backroom::Admin)]`, `#[backroom::resource]`, and `#[backroom::action(..)]`.
//!
//! The macros only gather facts and emit calls into `backroom::__private`; the logic lives in
//! ordinary, tested runtime code.

mod action;
mod admin;
mod util;
mod widget;

/// The attribute keys, generated from `keywords.toml`.
mod keywords {
    include!(concat!(env!("OUT_DIR"), "/keywords.rs"));
}

use proc_macro::TokenStream;

/// Makes a `#[model]` an admin resource. Put it **below** `#[model]`.
#[proc_macro_derive(Admin)]
pub fn derive_admin(input: TokenStream) -> TokenStream {
    let input = syn::parse_macro_input!(input as syn::DeriveInput);
    admin::expand(&input)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

/// Registers a resource file: `#[backroom::resource] impl ModelResource for Article { .. }`.
#[proc_macro_attribute]
pub fn resource(args: TokenStream, input: TokenStream) -> TokenStream {
    let item = syn::parse_macro_input!(input as syn::ItemImpl);
    admin::expand_resource(&args.into(), &item)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

/// Turns an `async fn` over `Targets<M>` into a resource action.
///
/// `show(row, view("awaiting_dispatch"))` places the button in that list view.
/// The generated `Action::placement_views()` returns the listed view names.
/// A direct POST or MCP call does not require the record to match the view.
/// The view's filter, roles and agent setting never constrain execution.
/// Guard records with `can_run` or a transition's `from` for status moves.
/// Use the action's `roles(..)` and `human_only` to control who can run it.
#[proc_macro_attribute]
pub fn action(args: TokenStream, input: TokenStream) -> TokenStream {
    let item = syn::parse_macro_input!(input as syn::ItemFn);
    action::expand(args.into(), &item)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

/// Turns an `async fn (ctx: &AdminContext, q: WidgetQuery) -> BackroomResult<Card>` into a
/// dashboard widget: `#[backroom::widget(roles("admin"), reads(Order::total_cents),
/// ranges(Days(14)), poll = "60s", size(2, 2))]`.
#[proc_macro_attribute]
pub fn widget(args: TokenStream, input: TokenStream) -> TokenStream {
    let item = syn::parse_macro_input!(input as syn::ItemFn);
    widget::expand(args.into(), &item)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

#[cfg(test)]
mod tests {
    use crate::keywords::{ACTION_TABLE, INPUT_TABLE, WIDGET_TABLE};

    /// `build.rs` reads `keywords.toml` with its own small parser; it must read what TOML says.
    #[test]
    fn the_build_script_reads_the_table_as_toml_does() {
        let table: toml::Table = include_str!("../keywords.toml").parse().expect("keywords.toml is TOML");
        for (name, (lead, last, keys)) in [
            ("action", ACTION_TABLE),
            ("widget", WIDGET_TABLE),
            ("input", INPUT_TABLE),
        ] {
            let attribute = table[name].as_table().expect("an attribute table");
            assert_eq!(attribute["lead"].as_str(), Some(lead), "{name}.lead");
            assert_eq!(attribute["last"].as_str(), Some(last), "{name}.last");
            let entries = attribute["key"].as_array().expect("an array of keys");
            assert_eq!(entries.len(), keys.len(), "{name}: the number of keys");
            for (entry, (key, forms, example)) in entries.iter().zip(keys) {
                assert_eq!(entry["key"].as_str(), Some(*key), "{name}.key");
                let read: Vec<&str> = entry["forms"]
                    .as_array()
                    .expect("forms")
                    .iter()
                    .map(|form| form.as_str().expect("a string"))
                    .collect();
                assert_eq!(read, *forms, "{name}.{key}.forms");
                assert_eq!(entry["example"].as_str(), Some(*example), "{name}.{key}.example");
            }
        }
    }
}
