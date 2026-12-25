//! Expand named operations only from the same authorized entries served to this viewer.
//! Row ids stay parameters. Access to an individual record is always decided at request time.
use super::*;
use crate::{
    AdminContext,
    security::{Op, enforce},
    wire::manifest::*,
};

pub(super) struct Projection<'a> {
    manifest: &'a Manifest,
    resources: BTreeMap<&'a str, Resource<'a>>,
    actions: BTreeMap<(&'a str, &'a str), Action<'a>>,
    sections: Vec<(&'a str, &'a RecordSection, Value)>,
}

struct Resource<'a> {
    entry: &'a ResourceSchema,
    export: bool,
    rows: Value,
    create: Value,
    update: Value,
}

struct Action<'a> {
    entry: &'a ActionEntry,
    options: &'static [&'static str],
    input: Value,
}

pub(crate) async fn for_actor(rt: &PanelRuntime, ctx: &AdminContext, server: &str) -> Result<Value> {
    let manifest = crate::http::api::manifest(rt, ctx).await;
    let defs: Value =
        serde_json::from_str(include_str!("../openapi-defs.json")).map_err(|_| "Invalid packaged definitions.")?;
    let mut view = Projection {
        manifest: &manifest,
        resources: BTreeMap::new(),
        actions: BTreeMap::new(),
        sections: vec![],
    };
    for entry in &manifest.resources {
        let slug = entry.slug.as_str();
        let res = enforce::resource(rt, slug).map_err(|_| "Unknown projected resource.")?;
        let export = enforce::authorize(res.as_ref(), ctx, Op::Export).await.is_ok();
        let rows = read_schema(&entry.fields)?;
        let create = write_schema(&entry.fields, true)?;
        let update = write_schema(&entry.fields, false)?;
        view.resources.insert(
            slug,
            Resource {
                entry,
                export,
                rows,
                create,
                update,
            },
        );
        for action in &entry.actions {
            view.action(rt, slug, action)?;
        }
    }
    for page in &manifest.pages {
        for header in &page.actions {
            view.action(rt, &header.resource, &header.schema)?;
        }
        for section in sections(page) {
            match section {
                PageSection::Record(entry) => view.sections.push((&page.id, entry, read_schema(&entry.fields)?)),
                PageSection::Actions(group) => {
                    for header in &group.actions {
                        view.action(rt, &header.resource, &header.schema)?;
                    }
                }
                PageSection::Board(_) => {}
            }
        }
    }
    render(server, &defs, Some(&view))
}

fn sections(page: &PageManifest) -> impl Iterator<Item = &PageSection> {
    page.sections
        .iter()
        .chain(page.tabs.iter().flatten().flat_map(|tab| &tab.sections))
}

fn bind(path: &str, name: &str, value: &str) -> String {
    let mut escaped = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            escaped.push(byte as char);
        } else {
            use std::fmt::Write;
            write!(escaped, "%{byte:02X}").unwrap();
        }
    }
    path.replace(&format!("{{{name}}}"), &escaped)
}

fn panel_route_visible(path: &str, can_read_audit: bool, has_approvals: bool) -> bool {
    match path {
        "/audit" => can_read_audit,
        p if p == "/approvals" || p.starts_with("/approvals/") => has_approvals,
        _ => true,
    }
}

impl<'a> Projection<'a> {
    fn action(&mut self, rt: &PanelRuntime, slug: &'a str, entry: &'a ActionEntry) -> Result<()> {
        let action = rt
            .resource(slug)
            .and_then(|res| res.actions().iter().find(|action| action.name() == entry.name))
            .ok_or("Unknown projected action.")?;
        self.actions.insert(
            (slug, entry.name),
            Action {
                entry,
                options: action.option_inputs(),
                input: clean(&entry.input_schema)?,
            },
        );
        Ok(())
    }

    pub(super) fn expand(&self, route: &Route, op: &Value) -> Result<Vec<(String, Value)>> {
        let template = route.path;
        let mut out = vec![];
        if !panel_route_visible(
            template,
            self.manifest.actor.can_read_audit,
            self.manifest.panel.has_approvals,
        ) {
            return Ok(out);
        }
        if template.contains("{action}") {
            for ((slug, name), action) in &self.actions {
                let path = bind(&bind(template, "slug", slug), "action", name);
                if path.contains("{input}") {
                    for input in action.options {
                        out.push((bind(&path, "input", input), op.clone()));
                    }
                } else if path.contains("/prefill/") {
                    if action.entry.prefill {
                        out.push((path, op.clone()));
                    }
                } else {
                    let mut op = op.clone();
                    let schema = body(&mut op);
                    schema["properties"]["input"] = action.input.clone();
                    if action.input["required"].as_array().is_some_and(|r| !r.is_empty()) {
                        schema["required"] = json!(["input"]);
                    }
                    out.push((path, op));
                }
            }
        } else if template.contains("{slug}") {
            for (slug, resource) in &self.resources {
                resource.expand(route, op, &bind(template, "slug", slug), &mut out)?;
            }
        } else if template.contains("{section}") {
            for (page, section, row) in &self.sections {
                let path = bind(&bind(template, "page", page), "section", &section.section);
                if path.contains("{field}") {
                    for name in file_names(&section.fields) {
                        out.push((bind(&path, "field", name), op.clone()));
                    }
                    continue;
                }
                let mut op = op.clone();
                if route.method == "PATCH" {
                    if !section.abilities.update {
                        continue;
                    }
                    let update = section.update_schema.as_ref().ok_or("Missing section schema.")?;
                    *body(&mut op) = clean(&Value::Object(update.clone()))?;
                }
                specialize(&mut op, row, false);
                out.push((path, op));
            }
        } else if template.contains("{page}") {
            for page in &self.manifest.pages {
                let path = bind(template, "page", &page.id);
                if path.contains("{name}") {
                    filter_paths(&path, &page.filters, op, &mut out);
                } else if path.contains("{item}") {
                    for section in sections(page) {
                        if let PageSection::Board(board) = section {
                            for item in &board.items {
                                out.push((bind(&path, "item", item.id()), op.clone()));
                            }
                        }
                    }
                } else {
                    out.push((path, op.clone()));
                }
            }
        } else if template == "/widgets/{id}" {
            for item in &self.manifest.dashboard.items {
                out.push((bind(template, "id", item.id()), op.clone()));
            }
        } else if template == "/filters/{name}/options" {
            filter_paths(template, &self.manifest.dashboard.filters, op, &mut out);
        } else {
            out.push((template.to_owned(), op.clone()));
        }
        Ok(out)
    }
}

fn file_names(fields: &[FieldSchema]) -> impl Iterator<Item = &str> {
    fields
        .iter()
        .filter(|f| f.admin.file.is_some() && f.admin.write_only != Some(true))
        .map(|f| f.admin.name.as_str())
}

fn filter_paths(path: &str, filters: &[BoardFilterEntry], op: &Value, out: &mut Vec<(String, Value)>) {
    for filter in filters {
        if matches!(filter.options, BoardFilterOptions::Fetched(_)) {
            out.push((bind(path, "name", &filter.name), op.clone()));
        }
    }
}

impl Resource<'_> {
    fn expand(&self, route: &Route, op: &Value, path: &str, out: &mut Vec<(String, Value)>) -> Result<()> {
        let res = self.entry;
        let a = &res.abilities.actions;
        let template = route.path;
        if template.contains("/records/") && route.method == "GET" && !a.get && !template.ends_with("/duplicate") {
            return Ok(());
        }
        if template.ends_with("/duplicate") && !a.duplicate
            || template.ends_with("/reorder") && res.reorder.is_none()
            || template.ends_with("/aggregate") && res.abilities.explore.is_none()
            || template.ends_with("/export") && !self.export
            || route.method == "DELETE" && !a.delete
            || template == "/metrics/{slug}" && res.metrics.is_empty()
            || template.ends_with("/list-widgets") && res.list_widgets.is_empty()
            || template.ends_with("/records/{id}/widgets") && res.record_widgets.is_empty()
        {
            return Ok(());
        }
        if template.ends_with("/import-template") {
            if let Some(options) = res.actions.iter().find_map(|a| a.import_options.as_ref())
                && !options.csv_template_modes.is_empty()
            {
                let mut op = op.clone();
                if let Some(params) = op["parameters"].as_array_mut() {
                    for param in params.iter_mut().filter(|p| p["name"] == "mode") {
                        param["schema"]["enum"] = json!(options.csv_template_modes);
                    }
                }
                out.push((path.to_owned(), op));
            }
            return Ok(());
        }
        let mut named = |name: &str, value: &str| out.push((bind(path, name, value), op.clone()));
        if template.contains("{metric}") {
            for metric in &res.metrics {
                named("metric", &metric.name);
            }
        } else if template.contains("{tab}") {
            for tab in &res.related {
                if let Some(id) = &tab.tab {
                    named("tab", id);
                }
            }
        } else if template.contains("{relation}") {
            for field in &res.fields {
                if field.admin.many.is_some() {
                    named("relation", &field.admin.name);
                }
            }
        } else if template.contains("{field}") {
            for name in file_names(&res.fields) {
                named("field", name);
            }
        } else if template.contains("{widget}") {
            for widget in &res.record_widgets {
                named("widget", &widget.id);
            }
        } else if template.ends_with("/list-widgets/{id}") {
            for widget in &res.list_widgets {
                named("id", &widget.id);
            }
        } else if template.contains("{name}") {
            for filter in &res.filters {
                if filter.options.is_some() {
                    named("name", &filter.name);
                }
            }
        } else {
            let mut op = op.clone();
            match route.signature.unwrap().body {
                Some(Body::Evaluate) => {
                    let edit = template.contains("{id}");
                    let Some(plan) = res
                        .evaluation
                        .as_ref()
                        .and_then(|e| if edit { e.update.as_ref() } else { e.create.as_ref() })
                    else {
                        return Ok(());
                    };
                    let mut data = if edit { self.update.clone() } else { self.create.clone() };
                    if let Some(map) = data.as_object_mut() {
                        map.remove("required");
                    }
                    if let Some(properties) = data["properties"].as_object_mut() {
                        properties.retain(|name, _| plan.evaluates_on.contains(name));
                    }
                    *body(&mut op) = json!({"type":"object","properties":{"data":data},"required":["data"],"additionalProperties":false});
                }
                Some(Body::Create) if a.create => *body(&mut op) = self.create.clone(),
                Some(Body::Update) if a.update => *body(&mut op) = self.update.clone(),
                Some(Body::Create | Body::Update) => return Ok(()),
                _ => {}
            }
            if template == "/resources/{slug}" || template.ends_with("/records/{id}") {
                specialize(
                    &mut op,
                    &self.rows,
                    route.method == "GET" && template == "/resources/{slug}",
                );
            }
            out.push((path.into(), op));
        }
        Ok(())
    }
}

fn body(op: &mut Value) -> &mut Value {
    &mut op["requestBody"]["content"][JSON]["schema"]
}

fn specialize(op: &mut Value, row: &Value, list: bool) {
    for status in ["200", "201"] {
        if !op["responses"][status]["content"][JSON]["schema"].is_object() {
            continue;
        }
        let schema = &mut op["responses"][status]["content"][JSON]["schema"];
        let data = if list {
            json!({"items":row})
        } else if schema.get("anyOf").is_some() {
            json!({"anyOf":[row,{"type":"null"}]})
        } else {
            row.clone()
        };
        *schema = json!({"allOf":[schema.take(),{"properties":{"data":data}}]});
    }
}

// Visibility has already intersected the field gate with relation plans and
// inline-child admission. Its only extra entries are writable secrets.
fn read_schema(fields: &[FieldSchema]) -> Result<Value> {
    let mut properties = Object::new();
    for field in fields {
        let hints = &field.admin;
        if hints.write_only == Some(true) {
            continue;
        }
        let mut base = clean(&Value::Object(field.schema.clone()))?;
        let digits = r"^-?[0-9]+(?:\.[0-9]+)?(?:[eE][+-]?[0-9]+)?$";
        if matches!(hints.kind, FieldKind::Decimal) {
            // The custom decimal format alone is an annotation for standard validators.
            base["pattern"] = json!(digits);
        }
        let mut choices = vec![base, json!({"type":"null"})];
        match hints.kind {
            FieldKind::Integer => choices.push(json!({"type":"string","pattern":"^-?[0-9]+$"})),
            FieldKind::Float | FieldKind::Decimal => {
                choices.push(json!({"type":"number"}));
                choices.push(json!({"type":"string","pattern":digits}));
            }
            _ => {}
        }
        properties.insert(hints.name.clone(), json!({"anyOf":choices}));
    }
    Ok(json!({"type":"object","properties":properties,"additionalProperties":true}))
}

fn write_schema(fields: &[FieldSchema], create: bool) -> Result<Value> {
    let mut properties = Object::new();
    let mut required = vec![];
    for field in fields {
        let h = &field.admin;
        let (writable, schema) = if create {
            (h.writable_on_create, &h.create_schema)
        } else {
            (h.writable_on_update, &h.update_schema)
        };
        if !writable {
            continue;
        }
        properties.insert(
            h.name.clone(),
            clean(&Value::Object(schema.as_ref().unwrap_or(&field.schema).clone()))?,
        );
        if create && h.required {
            required.push(&h.name);
        }
    }
    let mut schema = json!({"type":"object","properties":properties,"additionalProperties":false});
    if !required.is_empty() {
        schema["required"] = json!(required);
    }
    Ok(schema)
}

// Resolve pointers against the originating field or action only. Drop annotations,
// defaults and extension hints at every depth, including schemas nested in arrays.
fn clean(root: &Value) -> Result<Value> {
    fn visit(node: &Value, root: &Value, active: &mut BTreeSet<String>) -> Result<Value> {
        if node.is_boolean() {
            return Ok(node.clone());
        }
        let mut out = Object::new();
        for (key, value) in node.as_object().ok_or("Invalid projected schema.")? {
            let child = match key.as_str() {
                "$ref" => {
                    let pointer = value
                        .as_str()
                        .and_then(|s| s.strip_prefix('#'))
                        .filter(|p| p.starts_with('/'))
                        .ok_or("External schema reference.")?;
                    if !active.insert(pointer.to_owned()) {
                        return Err("Recursive input schema.");
                    }
                    let target = visit(
                        root.pointer(pointer).ok_or("Unresolved schema reference.")?,
                        root,
                        active,
                    )?;
                    active.remove(pointer);
                    out.entry("allOf")
                        .or_insert_with(|| json!([]))
                        .as_array_mut()
                        .unwrap()
                        .push(target);
                    continue;
                }
                "properties" | "patternProperties" => Value::Object(
                    value
                        .as_object()
                        .ok_or("Invalid properties.")?
                        .iter()
                        .map(|(name, s)| Ok((name.clone(), visit(s, root, active)?)))
                        .collect::<Result<Object>>()?,
                ),
                "items" | "additionalProperties" | "contains" | "not" | "if" | "then" | "else" | "propertyNames" => {
                    visit(value, root, active)?
                }
                "anyOf" | "oneOf" | "allOf" | "prefixItems" => {
                    let parts = value
                        .as_array()
                        .ok_or("Invalid composition.")?
                        .iter()
                        .map(|s| visit(s, root, active))
                        .collect::<Result<Vec<_>>>()?;
                    if key == "allOf" {
                        out.entry("allOf")
                            .or_insert_with(|| json!([]))
                            .as_array_mut()
                            .unwrap()
                            .extend(parts);
                        continue;
                    }
                    Value::Array(parts)
                }
                "type" | "format" | "enum" | "const" | "pattern" | "minLength" | "maxLength" | "minimum"
                | "maximum" | "exclusiveMinimum" | "exclusiveMaximum" | "multipleOf" | "minItems" | "maxItems"
                | "uniqueItems" | "minProperties" | "maxProperties" | "minContains" | "maxContains" => value.clone(),
                "required" => Value::Array(
                    value
                        .as_array()
                        .ok_or("Invalid required list.")?
                        .iter()
                        .filter(|k| k.as_str().is_some_and(|name| node["properties"].get(name).is_some()))
                        .cloned()
                        .collect(),
                ),
                _ => continue,
            };
            out.insert(key.clone(), child);
        }
        Ok(Value::Object(out))
    }
    visit(root, root, &mut BTreeSet::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projection_keeps_properties_and_strips_nested_controller_hints() {
        let schema = json!({
            "$defs":{"entry":{"type":"object","properties":{
                "title":{"type":"string","description":"private-controller","examples":["private-controller"]},
                "default":{"type":"integer","x-admin":{"name":"private-controller"}}
            },"required":["title","private-controller"]}},
            "type":"array","items":{"$ref":"#/$defs/entry","x-admin-extra":"private-controller"}
        });
        let result = clean(&schema).unwrap();
        assert!(!result.to_string().contains("private-controller"));
        let item = &result["items"]["allOf"][0];
        assert_eq!(item["required"], json!(["title"]));
        assert_eq!(item["properties"]["default"]["type"], "integer");
        for bad in ["#/missing", "https://example.invalid/definition", "#/items"] {
            assert!(clean(&json!({"items":{"$ref":bad}})).is_err());
        }
    }

    #[test]
    fn approvals_follow_the_panel_hint_for_every_route() {
        // Mounting the Bearer API currently enables approvals, so exercise the other hint here.
        for route in ROUTES.iter().filter(|r| r.path.starts_with("/approvals")) {
            assert!(!panel_route_visible(route.path, true, false), "{}", route.path);
            assert!(panel_route_visible(route.path, false, true), "{}", route.path);
        }
    }
}
