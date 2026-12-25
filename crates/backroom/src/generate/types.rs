//! `backroom:extension --types`: a resource's TypeScript declarations for extensions, from one
//! panel's declarations alone: the values a row or record can carry, the actions a row or record
//! offers, and each screen's and form element's type arguments, props and spec.
//!
//! Every type comes from the JSON schema every surface publishes for the field
//! ([`field_schema_for`](crate::schema::field_schema_for)), so the file and the wire never
//! disagree. It names what some role can get: at runtime a viewer gets these names or fewer, and
//! only the live form says what is writable now. Nothing here reads a record, asks a provider or
//! runs a closure.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::PanelRuntime;
use crate::action::Placement;
use crate::resource::ErasedResource;
use crate::schema::{FieldDef, WriteOp};
use crate::screens::{ScreenMode, off_the_form};

/// Why there are no types to write.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum TypesError {
    /// The panel serves no resource of that slug.
    NoResource,
}

/// The file, and the spec alias an element of the resource would most likely start from.
#[derive(Debug)]
pub(crate) struct Emitted {
    pub(crate) text: String,
    /// `DetailSpec`, `BindingSpecs["Pricing"]`, …: the first screen's or binding's; `None` when the
    /// resource declares neither.
    pub(crate) alias: Option<String>,
}

/// The one numeric representation of an integer: a safe one is a number, a larger one arrives as
/// `{ digits }`.
const INTEGER: &str = "number | { readonly digits: string }";

/// The largest integer a JS number holds exactly.
const SAFE: u64 = (1 << 53) - 1;

/// The resource `slug`'s declarations on `runtime`, as `<dir>/_types/<panel>/<slug>.d.ts`. Only
/// a resource: a page's action owner answers the same slugs on the wire, but no element draws it.
pub(crate) fn emit(runtime: &PanelRuntime, slug: &str) -> Result<Emitted, TypesError> {
    let res = runtime
        .resources()
        .iter()
        .find(|res| res.slug() == slug)
        .ok_or(TypesError::NoResource)?;
    Ok(resource(runtime.id(), res.as_ref()))
}

/// `emit` for one resource of panel `panel`.
fn resource(panel: &str, res: &dyn ErasedResource) -> Emitted {
    let fields = res.fields();
    let key = res.id_field();
    let field = |name: &str| fields.iter().find(|field| field.name == name);
    let readable: Vec<&FieldDef> = fields.iter().filter(|field| !field.is_write_only()).collect();

    let mut used = BTreeSet::new();
    let mut alias = None;
    let mut blocks = Vec::new();

    // Every value a row or record can carry.
    let mut values = format!(
        "/** Every value a list row or record of `{}` can carry, by field (a viewer may get fewer). */\nexport type Values = {{\n",
        doc_text(res.slug())
    );
    for field in sorted(readable.iter().copied()) {
        let schema = crate::schema::field_schema_for(fields, field, None);
        let doc = docs(fields, field, &[]);
        values.push_str(&member_line(&field.name, &read_type(&schema), &doc));
    }
    values.push('}');
    blocks.push(values);

    let actions = res.actions();
    let names_at = |place: Placement| {
        let names: BTreeSet<String> = actions
            .iter()
            .filter(|action| action.builtin().is_none() && action.placement().contains(place))
            .map(|action| action.name().to_owned())
            .collect();
        union(names.iter().map(|name| literal(name)))
    };
    blocks.push(format!(
        "/** Actions a list row can offer (moves), by name. */\nexport type RowAction = {}\n/** Actions a record can offer, by name. */\nexport type DetailAction = {}",
        names_at(Placement::ROW),
        names_at(Placement::DETAIL)
    ));

    let decl = res.screens();
    if let Some(index) = decl.index.first() {
        let deps = sorted_names(index.required.iter().chain(&index.optional).copied());
        used.extend(["IndexScreenProps", "ScreenSpec"]);
        alias.get_or_insert_with(|| "IndexSpec".to_owned());
        blocks.push(format!(
            "/** The index screen `{tag}`: the fields it draws. */\nexport type IndexValues = {pick}\nexport type Index = IndexScreenProps<IndexValues, RowAction>\nexport type IndexSpec<P extends object = Record<never, never>> = ScreenSpec<\"index\", P, IndexValues, RowAction>",
            tag = doc_text(&index.tag),
            pick = pick(&deps),
        ));
    }
    if let Some(detail) = decl.detail.first() {
        let shown = sorted_names(readable.iter().map(|field| field.name.as_str()));
        used.extend(["DetailScreenProps", "ScreenSpec"]);
        alias.get_or_insert_with(|| "DetailSpec".to_owned());
        blocks.push(format!(
            "/** The detail screen `{tag}`: every readable field (a viewer sees these or fewer). */\nexport type DetailValues = {pick}\nexport type Detail = DetailScreenProps<DetailValues, DetailAction>\nexport type DetailSpec<P extends object = Record<never, never>> = ScreenSpec<\"detail\", P, DetailValues, DetailAction>",
            tag = doc_text(&detail.tag),
            pick = pick(&shown),
        ));
    }
    // Each form screen's tag and claimed members, typed as that form's write takes them.
    let form_members = |mode: ScreenMode| {
        let form = decl.form(mode)?;
        let op = if mode == ScreenMode::Create {
            WriteOp::Create
        } else {
            WriteOp::Update
        };
        let members = form
            .fields
            .iter()
            .filter_map(|name| field(name))
            .filter(|member| off_the_form(member, mode, key).is_none());
        let typed: BTreeMap<&str, (&FieldDef, String)> = sorted(members)
            .into_iter()
            .filter_map(|member| {
                let ty = write_type(&crate::schema::field_schema_for(fields, member, Some(op)))?;
                Some((member.name.as_str(), (member, ty)))
            })
            .collect();
        Some((form.tag.clone(), typed))
    };
    let (create, edit) = (form_members(ScreenMode::Create), form_members(ScreenMode::Edit));
    let read_only_on_edit =
        |member: &FieldDef| (member.read_only || member.read_only_on_update).then_some("Read-only on edit.");
    for (mode, form, name, props, spec) in [
        (ScreenMode::Create, &create, "CreateFields", "Create", "CreateSpec"),
        (ScreenMode::Edit, &edit, "EditFields", "Edit", "EditSpec"),
    ] {
        let Some((tag, members)) = form else { continue };
        let mut map = format!(
            "/** The {} screen `{}`: each claimed field's value as `form.set` takes it. */\nexport type {name} = {{\n",
            mode.name(),
            doc_text(tag)
        );
        for (member, ty) in members.values() {
            let read_only = (mode == ScreenMode::Edit).then(|| read_only_on_edit(member)).flatten();
            map.push_str(&member_line(&member.name, ty, &docs(fields, member, &[read_only])));
        }
        map.push('}');
        used.extend(["FormElementProps", "FormElementSpec"]);
        alias.get_or_insert_with(|| spec.to_owned());
        blocks.push(format!(
            "{map}\nexport type {props} = FormElementProps<{name}>\nexport type {spec}<P extends object = Record<never, never>> = FormElementSpec<P, {name}>"
        ));
    }
    // One element on both form screens: each member it claims takes either form's values.
    if let (Some((tag, on_create)), Some((edit_tag, on_edit))) = (&create, &edit)
        && tag == edit_tag
    {
        let mut map = format!(
            "/** The create and edit screen `{}`: each claimed field's value as `form.set` takes it on either form. */\nexport type FormFields = {{\n",
            doc_text(tag)
        );
        let names: BTreeSet<&str> = on_create.keys().chain(on_edit.keys()).copied().collect();
        for name in names {
            let (create, edit) = (on_create.get(name), on_edit.get(name));
            let Some(&(member, _)) = create.or(edit) else { continue };
            let Some((ty, differ)) = either_form(create.map(|(_, ty)| ty.clone()), edit.map(|(_, ty)| ty.clone()))
            else {
                continue;
            };
            let read_only = edit.and_then(|_| read_only_on_edit(member));
            map.push_str(&member_line(
                name,
                &ty,
                &docs(fields, member, &[read_only, differ.as_deref()]),
            ));
        }
        map.push('}');
        if alias.as_deref() == Some("CreateSpec") {
            alias = Some("FormSpec".to_owned());
        }
        blocks.push(format!(
            "{map}\nexport type Form = FormElementProps<FormFields>\nexport type FormSpec<P extends object = Record<never, never>> = FormElementSpec<P, FormFields>"
        ));
    }

    let bindings: BTreeMap<String, (String, String)> = crate::extension::form_elements(&res.layout())
        .into_iter()
        .map(|(panel, tag)| {
            let what = if panel.group {
                format!("Group `{}`", doc_text(&panel.name))
            } else {
                format!("Panel \"{}\"", doc_text(&panel.name))
            };
            let mut map = format!(
                "  /** {what}, element `{}`. */\n  readonly {}: {{\n",
                doc_text(&tag),
                quoted(&panel.name)
            );
            let members = fields
                .iter()
                .filter(|member| member.panel.as_deref() == Some(panel.name.as_str()));
            for member in sorted(members) {
                let on_create = off_the_form(member, ScreenMode::Create, key).is_none();
                let on_edit = off_the_form(member, ScreenMode::Edit, key).is_none();
                let typed = |op| write_type(&crate::schema::field_schema_for(fields, member, Some(op)));
                let (create, edit) = (
                    on_create.then(|| typed(WriteOp::Create)).flatten(),
                    on_edit.then(|| typed(WriteOp::Update)).flatten(),
                );
                // The element serves both forms: a member on both takes either form's values.
                let Some((ty, differ)) = either_form(create, edit) else {
                    continue;
                };
                let read_only =
                    (on_edit && (member.read_only || member.read_only_on_update)).then_some("Read-only on edit.");
                let doc = docs(fields, member, &[read_only, differ.as_deref()]);
                map.push_str(&indent(&member_line(&member.name, &ty, &doc)));
            }
            map.push_str("  }\n");
            (panel.name.clone(), (map, tag))
        })
        .collect();
    if let Some(first) = bindings.keys().next() {
        used.extend(["FormElementProps", "FormElementSpec"]);
        // Printed inside `/** @type {..} */`: a `*/` in the title would end the comment it's pasted into.
        alias.get_or_insert_with(|| format!("BindingSpecs[{}]", quoted(first).replace("*/", "*\\/")));
        let maps: String = bindings.values().map(|(map, _)| map.as_str()).collect();
        // One line per key: a mapped type over `keyof BindingFields` can't show that each map
        // meets the kit's constraint, and a checker that reads declaration files refuses it.
        let each = |value: &dyn Fn(&str) -> String| -> String {
            bindings
                .keys()
                .map(|name| {
                    let name = quoted(name);
                    format!("  readonly {name}: {}\n", value(&format!("BindingFields[{name}]")))
                })
                .collect()
        };
        blocks.push(format!(
            "/** Form elements, by panel or group: each member's value as `form.set` takes it. */\nexport type BindingFields = {{\n{maps}}}\nexport type Bindings = {{\n{props}}}\nexport type BindingSpecs<P extends object = Record<never, never>> = {{\n{specs}}}",
            props = each(&|map| format!("FormElementProps<{map}>")),
            specs = each(&|map| format!("FormElementSpec<P, {map}>")),
        ));
    }

    let mut text = format!(
        "// backroom:extension --types {} --panel {} (ABI 1). Managed: each run rewrites it;\n// `--check` compares. From the panel's declarations for every role: at runtime a viewer gets\n// these names or fewer, and only the live form says what is writable now.\n",
        crate::commands::shell_word(res.slug()),
        crate::commands::shell_word(panel),
    );
    if !used.is_empty() {
        let names: Vec<&str> = used.into_iter().collect();
        text.push_str(&format!(
            "import type {{ {} }} from \"/vendor/backroom/kit/v1/kit.js\"\n",
            names.join(", ")
        ));
    }
    for block in blocks {
        text.push('\n');
        text.push_str(&block);
        text.push('\n');
    }
    Emitted { text, alias }
}

/// A member an element takes on the create form, the edit form or both: on both, either form's
/// values, with a line saying how they differ.
fn either_form(create: Option<String>, edit: Option<String>) -> Option<(String, Option<String>)> {
    match (create, edit) {
        (Some(create), Some(edit)) if create != edit => Some((
            union_of([create.as_str(), edit.as_str()]),
            Some(format!("Create: `{create}`; edit: `{edit}`.")),
        )),
        (Some(ty), _) | (None, Some(ty)) => Some((ty, None)),
        (None, None) => None,
    }
}

/// `fields` by name, in code point order.
fn sorted<'a>(fields: impl Iterator<Item = &'a FieldDef>) -> Vec<&'a FieldDef> {
    let mut fields: Vec<&FieldDef> = fields.collect();
    fields.sort_by(|a, b| a.name.cmp(&b.name));
    fields.dedup_by(|a, b| a.name == b.name);
    fields
}

fn sorted_names<'a>(names: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    let names: BTreeSet<&str> = names.collect();
    names.into_iter().collect()
}

/// `Pick<Values, …>` of `names` (`never` for none).
fn pick(names: &[&str]) -> String {
    format!("Pick<Values, {}>", union(names.iter().map(|name| quoted(name))))
}

/// A key or literal as a double-quoted JSON string: a TS string literal whatever it holds.
fn quoted(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_default()
}

fn literal(text: &str) -> String {
    quoted(text)
}

/// `members` as one union, each once, in code point order; `never` when empty.
fn union(members: impl IntoIterator<Item = String>) -> String {
    let members: BTreeSet<String> = members.into_iter().collect();
    if members.is_empty() {
        return "never".to_owned();
    }
    members.into_iter().collect::<Vec<_>>().join(" | ")
}

/// Two unions joined: `unknown` absorbs, and each member stays once.
fn union_of<'a>(types: impl IntoIterator<Item = &'a str>) -> String {
    let mut members = BTreeSet::new();
    for ty in types {
        if ty == "unknown" {
            return "unknown".to_owned();
        }
        members.extend(split(ty));
    }
    union(members)
}

/// A union's top-level members (the object type `{ readonly digits: string }` holds no `|`).
fn split(ty: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    let bytes = ty.as_bytes();
    let mut in_string = false;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if in_string => i += 1,
            b'"' => in_string = !in_string,
            b'(' | b'{' | b'[' | b'<' if !in_string => depth += 1,
            b')' | b'}' | b']' | b'>' if !in_string => depth -= 1,
            b'|' if !in_string && depth == 0 => {
                out.push(ty[start..i].trim().to_owned());
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    out.push(ty[start..].trim().to_owned());
    out
}

/// What a read schema's value is in TypeScript.
fn read_type(schema: &Value) -> String {
    match members(schema) {
        Some(members) => union(members),
        None => "unknown".to_owned(),
    }
}

/// What a write schema's value is as `form.set` takes it; `None` for a value no form element sets
/// (a list, an object, anything uncertain).
fn write_type(schema: &Value) -> Option<String> {
    let members = members(schema)?;
    if members.iter().any(|member| member.starts_with("readonly ")) {
        return None;
    }
    Some(union(members))
}

/// A schema's union members, or `None` for `unknown` (which absorbs every other member).
fn members(schema: &Value) -> Option<BTreeSet<String>> {
    let mut out = BTreeSet::new();
    let types: Vec<&str> = match schema.get("type") {
        Some(Value::String(one)) => vec![one.as_str()],
        Some(Value::Array(many)) => many.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    if types.contains(&"null") {
        out.insert("null".to_owned());
    }
    if let Some(values) = schema.get("enum") {
        let Value::Array(values) = values else { return None };
        for value in values {
            out.insert(match value {
                Value::Null => "null".to_owned(),
                Value::String(text) => literal(text),
                Value::Number(number) => integer_literal(number)?,
                _ => return None,
            });
        }
        if out.is_empty() {
            out.insert("never".to_owned());
        }
        return Some(out);
    }
    if types.iter().all(|ty| *ty == "null") {
        // No type at all (or only `null`): nothing a type can promise.
        return if types.is_empty() { None } else { Some(out) };
    }
    for ty in types {
        match ty {
            "null" => {}
            "integer" => out.extend(split(INTEGER)),
            "number" => {
                out.insert("number".to_owned());
            }
            "string" => {
                out.insert("string".to_owned());
            }
            "boolean" => {
                out.insert("boolean".to_owned());
            }
            "array" => {
                let item = schema.get("items").and_then(members);
                out.insert(match item {
                    Some(item) if !item.iter().any(|member| member.starts_with("readonly ")) => {
                        let item = union(item);
                        if split(&item).len() > 1 {
                            format!("readonly ({item})[]")
                        } else {
                            format!("readonly {item}[]")
                        }
                    }
                    _ => "readonly unknown[]".to_owned(),
                });
            }
            _ => return None,
        }
    }
    Some(out)
}

/// An enum's integer as a literal type: a safe one as a number, a larger one as `{ digits }`;
/// `None` for a number that isn't an integer.
fn integer_literal(number: &serde_json::Number) -> Option<String> {
    let safe = |magnitude: u64| magnitude <= SAFE;
    if let Some(value) = number.as_i64() {
        return Some(if safe(value.unsigned_abs()) {
            value.to_string()
        } else {
            format!("{{ readonly digits: {} }}", quoted(&value.to_string()))
        });
    }
    if let Some(value) = number.as_u64() {
        return Some(if safe(value) {
            value.to_string()
        } else {
            format!("{{ readonly digits: {} }}", quoted(&value.to_string()))
        });
    }
    None
}

/// One key of a map: its doc comment, then `readonly "name": type`.
fn member_line(name: &str, ty: &str, doc: &str) -> String {
    let mut out = String::new();
    if !doc.is_empty() {
        out.push_str(&format!("  /** {doc} */\n"));
    }
    out.push_str(&format!("  readonly {}: {ty}\n", quoted(name)));
    out
}

fn indent(lines: &str) -> String {
    lines.lines().map(|line| format!("  {line}\n")).collect()
}

/// A field's doc text: its label, who may read and write it, its conditions, and `extra`.
fn docs(fields: &[FieldDef], field: &FieldDef, extra: &[Option<&str>]) -> String {
    let mut parts = vec![format!("\"{}\".", doc_text(&field.label))];
    let roles = |roles: &[String]| {
        let mut roles: Vec<&str> = roles.iter().map(String::as_str).collect();
        roles.sort_unstable();
        roles.dedup();
        roles.join(", ")
    };
    if !field.read_roles.is_empty() {
        parts.push(format!("Read: {}.", doc_text(&roles(&field.read_roles))));
    }
    if !field.write_roles.is_empty() {
        parts.push(format!("Write: {}.", doc_text(&roles(&field.write_roles))));
    }
    let lookup = |name: &str| fields.iter().find(|candidate| candidate.name == name);
    if let Some(sentence) = crate::fields::when::sentence(field, &lookup) {
        parts.push(doc_text(&sentence));
    }
    parts.extend(extra.iter().flatten().map(|text| doc_text(text)));
    parts.join(" ")
}

/// `text` safe inside a `/** */` comment on one line: `*/` can't end it, and no line break (nor
/// U+2028 or U+2029) can split it.
fn doc_text(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_control() || c == '\u{2028}' || c == '\u{2029}' {
                ' '
            } else {
                c
            }
        })
        .collect::<String>()
        .replace("*/", "*\\/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn schemas_map_to_the_kits_numbers_with_nullability_kept() {
        let ty = |schema: Value| read_type(&schema);
        assert_eq!(ty(json!({ "type": "integer" })), "number | { readonly digits: string }");
        assert_eq!(
            ty(json!({ "type": ["integer", "null"] })),
            "null | number | { readonly digits: string }"
        );
        assert_eq!(ty(json!({ "type": "number" })), "number");
        assert_eq!(
            ty(json!({ "type": ["string", "null"], "format": "decimal" })),
            "null | string"
        );
        assert_eq!(ty(json!({ "type": "boolean" })), "boolean");
        assert_eq!(
            ty(json!({ "type": ["integer", "string"] })),
            "number | string | { readonly digits: string }"
        );
        assert_eq!(ty(json!({ "type": ["object", "null"] })), "unknown");
        assert_eq!(ty(json!({})), "unknown");
        assert_eq!(
            ty(json!({ "type": ["object", "array", "string", "number", "boolean"] })),
            "unknown"
        );
    }

    #[test]
    fn enums_are_literals_and_unsafe_integers_are_digits() {
        let ty = |schema: Value| read_type(&schema);
        assert_eq!(ty(json!({ "type": "string", "enum": ["b", "a"] })), "\"a\" | \"b\"");
        assert_eq!(
            ty(json!({ "type": ["string", "null"], "enum": ["a", null] })),
            "\"a\" | null"
        );
        assert_eq!(ty(json!({ "type": "string", "enum": [] })), "never");
        assert_eq!(ty(json!({ "type": ["string", "null"], "enum": [null] })), "null");
        assert_eq!(ty(json!({ "type": "string", "enum": ["a", true] })), "unknown");
        assert_eq!(ty(json!({ "type": "number", "enum": [1.5] })), "unknown");
        assert_eq!(
            ty(
                json!({ "type": "integer", "enum": [9007199254740991_i64, 9007199254740992_i64, -9007199254740992_i64] })
            ),
            "9007199254740991 | { readonly digits: \"-9007199254740992\" } | { readonly digits: \"9007199254740992\" }"
        );
    }

    #[test]
    fn lists_parenthesize_unions_and_objects_are_unknown() {
        let ty = |schema: Value| read_type(&schema);
        assert_eq!(
            ty(json!({ "type": "array", "items": { "type": ["integer", "string"] } })),
            "readonly (number | string | { readonly digits: string })[]"
        );
        assert_eq!(
            ty(json!({ "type": "array", "items": { "type": "string" } })),
            "readonly string[]"
        );
        assert_eq!(
            ty(json!({ "type": "array", "items": { "type": "object" } })),
            "readonly unknown[]"
        );
        assert_eq!(ty(json!({ "type": ["array", "null"] })), "null | readonly unknown[]");
        assert_eq!(
            write_type(&json!({ "type": "array", "items": { "type": "string" } })),
            None
        );
        assert_eq!(write_type(&json!({ "type": "object" })), None);
    }

    #[test]
    fn unions_join_once_and_unknown_absorbs() {
        assert_eq!(union_of(["null | string", "string"]), "null | string");
        assert_eq!(
            union_of(["\"a\" | null", "\"a\" | \"b\" | null"]),
            "\"a\" | \"b\" | null"
        );
        assert_eq!(union_of(["unknown", "string"]), "unknown");
        assert_eq!(
            split("\"a|b\" | { readonly digits: string }"),
            ["\"a|b\"", "{ readonly digits: string }"]
        );
    }

    #[test]
    fn doc_text_stays_on_one_line_inside_its_comment() {
        assert_eq!(doc_text("a */ b\nc\u{2028}d\u{2029}e\tf"), "a *\\/ b c d e f");
        assert_eq!(quoted("a\u{2028}\"\\"), "\"a\u{2028}\\\"\\\\\"");
    }
}
