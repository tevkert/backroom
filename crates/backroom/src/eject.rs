//! `backroom:resource`: spells a zero-config resource out as a resource file to customize.

use std::fmt::Write;

use crate::resource::ErasedResource;
use crate::schema::{FieldDef, FieldType};

/// The resource file for a `#[derive(Admin)]` resource without one.
///
/// # Errors
///
/// Fails for resources that aren't zero-config `#[derive(Admin)]` resources.
pub fn eject(res: &dyn ErasedResource) -> Result<String, String> {
    let Some(model) = res.model_info() else {
        return Err(format!(
            "`{}` isn't a `#[derive(Admin)]` resource; it already has hand-written code",
            res.slug()
        ));
    };
    if model.configured {
        return Err(format!("`{}` already has a resource file", res.slug()));
    }
    let name = model.name;
    let rust = |column: &str| {
        field_ident(
            model
                .rust_fields
                .iter()
                .find(|(name, _)| *name == column)
                .map_or(column, |(_, field)| *field),
        )
    };
    let module = match model.module_path.split_once("::") {
        Some((_, rest)) => format!("crate::{rest}"),
        None => "crate".to_owned(),
    };

    let mut out = String::new();
    let _ = writeln!(
        out,
        "//! The admin resource for `{name}`, spelled out from the zero-config inference."
    );
    let _ = writeln!(out, "\nuse backroom::prelude::*;\n\nuse {module}::{name};\n");
    let _ = writeln!(out, "#[backroom::resource]\nimpl ModelResource for {name} {{");
    let _ = writeln!(out, "    fn options(o: &mut Options<Self>) {{");
    let mut options = format!(
        "        o.slug({:?}).label({:?}).plural_label({:?})",
        res.slug(),
        res.label(),
        res.plural_label()
    );
    if let Some(title) = res.title_field() {
        let _ = write!(options, ".title({name}::{})", rust(title));
    }
    // No `.quick_filters(..)`: a zero-config resource declares none, and spelling out the
    // inferred ones would freeze them while the fields they follow change.
    let _ = writeln!(out, "{options};\n    }}\n");
    let _ = writeln!(out, "    fn fields(f: &mut Fields<Self>) {{");
    for field in res.fields() {
        let _ = writeln!(
            out,
            "        f.field({name}::{}){};",
            rust(&field.name),
            settings(field)
        );
    }
    let _ = writeln!(out, "    }}\n");
    let _ = writeln!(
        out,
        "    fn policy() -> Policy<Self> {{\n        Policy::admins()\n    }}\n}}"
    );
    Ok(out)
}

/// Rust keywords (strict and reserved, edition 2024) a field name is written raw for (`r#type`).
const KEYWORDS: [&str; 48] = [
    "abstract", "as", "async", "await", "become", "box", "break", "const", "continue", "do", "dyn", "else", "enum",
    "extern", "false", "final", "fn", "for", "gen", "if", "impl", "in", "let", "loop", "macro", "match", "mod", "move",
    "mut", "override", "priv", "pub", "ref", "return", "static", "struct", "trait", "true", "try", "type", "typeof",
    "unsafe", "unsized", "use", "virtual", "where", "while", "yield",
];

/// `field` as a Rust identifier: keywords are written raw (`r#type`).
fn field_ident(field: &str) -> String {
    if KEYWORDS.contains(&field) {
        format!("r#{field}")
    } else {
        field.to_owned()
    }
}

/// The builder calls that spell out the settings zero-config inference gives `field`.
fn settings(field: &FieldDef) -> String {
    let mut out = format!(".label({:?})", field.label);
    let mut push = |call: String| {
        out.push_str("\n            .");
        out.push_str(&call);
    };
    if let Some(help) = &field.help {
        push(format!("help({help:?})"));
    }
    if field.kind == FieldType::Text {
        push("text()".to_owned());
    }
    if field.read_only {
        push("read_only()".to_owned());
    } else {
        push(format!("required({})", field.required));
    }
    push(format!("sortable({})", field.sortable));
    push(format!("filterable({})", field.filterable));
    push(format!("searchable({})", field.searchable));
    // The list state, as the final resource has it (inferred slots included).
    if field.show_in_list {
        push("show_on_index()".to_owned());
    } else if field.list_optional {
        push("optional_on_index()".to_owned());
    } else {
        push("hide_on_index()".to_owned());
    }
    if field.hide_on_update {
        push("hide_on_update()".to_owned());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keywords_become_raw_identifiers() {
        for keyword in ["type", "yield", "override", "final", "try", "macro"] {
            assert_eq!(field_ident(keyword), format!("r#{keyword}"));
        }
        assert_eq!(field_ident("name"), "name");
    }
}
