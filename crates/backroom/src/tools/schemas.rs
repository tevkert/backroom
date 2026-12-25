//! The tools' shared schemas: arguments, filters, records, outputs, and how a tool is declared.

use super::*;

pub(crate) fn tool(
    name: String,
    description: String,
    schema: &Value,
    annotations: ToolHints,
) -> BackroomResult<ToolSpec> {
    let schema = sanitize_for_mcp(schema).map_err(|error| BackroomError::Config(error.to_string()))?;
    Ok(ToolSpec::new(name, description, Value::Object(schema), annotations))
}

pub(crate) fn read_only() -> ToolHints {
    ToolHints::new().read_only(true).destructive(false).idempotent(true)
}

pub(crate) fn annotations_for(effect: SideEffect) -> ToolHints {
    match effect {
        SideEffect::ReadOnly => read_only(),
        SideEffect::Mutating => ToolHints::new().read_only(false).destructive(false).idempotent(false),
        SideEffect::Destructive => ToolHints::new().read_only(false).destructive(true).idempotent(false),
    }
}

/// The key `{slug}_get` takes, with how to find one: every resource says it once, for a client that
/// doesn't show its model the server's instructions.
pub(crate) fn id_schema() -> Value {
    json!({ "type": ["string", "integer"], "description": "The record's key (`id`), not a title, SKU or number; find it with the `_list` tool." })
}

/// The key of a resource's other tools, which stand beside its `{slug}_get`.
pub(crate) fn key_schema() -> Value {
    json!({ "type": ["string", "integer"], "description": "Record key (`id`)." })
}

/// The `{slug}_list` arguments for `actor`: `filters` lists exactly the fields the actor may
/// filter by, each with the operators its type takes and typed values.
pub(crate) fn list_schema(
    res: &dyn ErasedResource,
    admin: &AdminContext,
    availability: &crate::relations::Availability,
) -> Value {
    let actor = &admin.actor;
    let mut filters = serde_json::Map::new();
    // A many field the actor may filter by takes `has` / `has_none`, with the
    // shared operand schema.
    let filtered = enforce::readable_fields_with(res, actor, availability).filter(|field| {
        if matches!(field.kind, crate::schema::FieldType::Many(_)) {
            availability.filters(&field.name)
        } else if field.is_relation_derived() {
            // A filterable via field.
            availability.via_filter(&field.name).is_some()
        } else {
            field.filterable
        }
    });
    for field in filtered {
        let value = plain_choices(filter_value_schema(field));
        let mut operators = serde_json::Map::new();
        let via = field.is_relation_derived() && !matches!(field.kind, crate::schema::FieldType::Many(_));
        let text = matches!(
            field.kind,
            crate::schema::FieldType::String | crate::schema::FieldType::Text
        );
        for op in enforce::field_filter_operators(field) {
            if (via || text) && *op == "in" {
                let max = if via { 100 } else { enforce::MAX_TEXT_IN_VALUES };
                operators.insert(
                    "in".to_owned(),
                    json!({ "type": "array", "items": value, "minItems": 1, "maxItems": max }),
                );
                continue;
            }
            if let Some(schema) = crate::schema::operand_schema(field, op) {
                operators.insert((*op).to_owned(), schema);
                continue;
            }
            let schema = match *op {
                "contains" => json!({ "type": "string" }),
                "in" => json!({ "type": "array", "items": value, "minItems": 1 }),
                "null" => json!({ "type": "boolean" }),
                _ => value.clone(),
            };
            operators.insert((*op).to_owned(), schema);
        }
        filters.insert(
            field.name.clone(),
            json!({ "type": "object", "properties": operators, "additionalProperties": false }),
        );
    }
    let mut schema = json!({
        "type": "object",
        "properties": {
            "page": { "type": "integer", "minimum": 1 },
            "per_page": { "type": "integer", "minimum": 1, "maximum": 100 },
            "filters": {
                "type": "object",
                "description": "All must hold, such as {\"status\": {\"in\": [\"draft\"]}}. `{\"null\": true}` is an empty value, `false` a filled one.",
                "properties": filters,
                "additionalProperties": false
            }
        },
        "additionalProperties": false
    });
    list_schema_m12(res, actor, availability, &mut schema);
    list_schema_named(res, admin, availability, &mut schema);
    let (groupings, summaries) = list_shape_arguments(res, actor);
    if !groupings.is_empty() {
        schema["properties"]["group_by"] = json!({
            "enum": groupings,
            "description": "Orders the rows by this field and returns `groups`: the page's runs of one value, each counted over the whole list when the total is exact."
        });
    }
    if summaries {
        schema["properties"]["summaries"] = json!({
            "type": "boolean",
            "description": "Adds `summaries`: totals over every row of the list, when the total is exact."
        });
    }
    schema
}

/// The `group_by` choices (`status`, `placed_on:month`) and whether `summaries` applies, for
/// `actor` on `res`'s list.
fn list_shape_arguments(res: &dyn ErasedResource, actor: &crate::context::Actor) -> (Vec<String>, bool) {
    let groupings = crate::list_shape::groups::options(res, actor)
        .into_iter()
        .flat_map(|option| {
            if option.units.is_empty() {
                vec![option.field]
            } else {
                option
                    .units
                    .iter()
                    .map(|unit| format!("{}:{}", option.field, unit.as_str()))
                    .collect()
            }
        })
        .collect();
    let summaries = !crate::list_shape::summaries::cells(res, actor, None).is_empty();
    (groupings, summaries)
}

/// The available named filters (in `filters`, beside the fields) and views (`view`, omitted when
/// there are none) of `{slug}_list`. No JSON Schema `default` is published: some clients fill it in.
pub(crate) fn list_schema_named(
    res: &dyn ErasedResource,
    admin: &AdminContext,
    availability: &crate::relations::Availability,
    schema: &mut Value,
) {
    for def in res
        .named_filters()
        .iter()
        .filter(|def| crate::filters::filter_available_with(res, &admin.actor, def, availability))
    {
        let published = crate::filters::input_schema_for(res, &admin.actor, def, availability);
        let mut input = sanitize_for_mcp(&published).map_or_else(|_| json!({}), Value::Object);
        if def.options_with.is_some() {
            let description = input["description"].as_str().unwrap_or_default().to_owned();
            input["description"] = format!(
                "{description} One of the values `{}_options` lists with `filter: {}`.",
                res.slug(),
                def.name
            )
            .trim()
            .to_owned()
            .into();
        }
        // A select's default the actor can't use isn't theirs to see (the panel drops it for them).
        let hidden = |default: &Value| {
            input["enum"]
                .as_array()
                .is_some_and(|offered| !offered.contains(default))
        };
        if let Some(default) = def.default.as_ref().filter(|default| !hidden(default)) {
            let description = input["description"].as_str().unwrap_or_default().to_owned();
            input["description"] = format!("{description} The panel applies {default} by default.")
                .trim()
                .to_owned()
                .into();
        }
        schema["properties"]["filters"]["properties"][def.name.as_str()] = input;
    }
    let views = crate::filters::available_views(res, admin, availability);
    if !views.is_empty() {
        let names: Vec<&str> = views.iter().map(|(def, _)| def.name.as_str()).collect();
        let branches: Vec<Value> = views
            .iter()
            .map(|(def, _)| {
                let mut branch = json!({ "const": def.name, "title": def.label });
                if let Some(help) = &def.help {
                    branch["description"] = help.clone().into();
                }
                branch
            })
            .collect();
        schema["properties"]["view"] = json!({
            "type": "string",
            "enum": names,
            "oneOf": branches,
            "description": "A preset view: its rows (and its sort, when you give none)."
        });
    }
}

/// `{slug}_list`'s description: the label, and the view the panel opens on (MCP never applies it).
pub(crate) fn list_description(
    res: &dyn ErasedResource,
    admin: &AdminContext,
    availability: &crate::relations::Availability,
) -> String {
    let mut description = format!("List {}.", res.plural_label());
    if let Some((def, _)) = crate::filters::available_views(res, admin, availability)
        .into_iter()
        .find(|(def, _)| def.default)
    {
        description.push_str(&format!(
            " The panel opens on view {}. This tool applies no view unless you pass `view`.",
            def.label
        ));
    }
    description.push_str(links_note(res, admin));
    let (groupings, summaries) = list_shape_arguments(res, &admin.actor);
    if !groupings.is_empty() {
        description.push_str(
            " `group_by` orders the rows by that field and counts each group over the whole list when the total is exact.",
        );
    }
    if summaries {
        description.push_str(" `summaries: true` adds the column totals when the total is exact.");
    }
    if !res.list_shape().tones.is_empty() {
        description.push_str(" Results carry `tones`: by record key, the row's highlight and its label.");
    }
    description
}

/// A note for `{slug}_list` and `{slug}_get` when the caller can read a linked field.
pub(crate) fn links_note(res: &dyn ErasedResource, admin: &AdminContext) -> &'static str {
    let readable = res.field_links().iter().any(|link| {
        res.field(link.field())
            .is_some_and(|field| crate::security::can_read_field(&admin.actor, field))
    });
    // Record links you may see.
    if !crate::link::record_links_manifest(admin, res).is_empty() {
        return " Results carry `links`: by record key, `{ href, external, spa }` for the linked fields you can read, and record links under `@name` keys.";
    }
    if readable {
        " Results carry `links`: by record key and field, `{ href, external, spa }` for the linked fields you can read."
    } else {
        ""
    }
}

/// The arguments of `{slug}_list`: `sort` as the actor's `can_sort` enum, `q` naming what it
/// searches, `count`, and `fields` (each omitted when empty). Relation-derived fields join under
/// `availability`.
pub(crate) fn list_schema_m12(
    res: &dyn ErasedResource,
    actor: &crate::context::Actor,
    availability: &crate::relations::Availability,
    schema: &mut Value,
) {
    let properties = &mut schema["properties"];
    let sorts: Vec<String> = res
        .fields()
        .iter()
        .filter(|field| availability.can_sort(res, actor, &field.name))
        .flat_map(|field| [field.name.clone(), format!("-{}", field.name)])
        .collect();
    if !sorts.is_empty() && res.store().capabilities().sortable {
        properties["sort"] = json!({
            "type": "string",
            "enum": sorts,
            "description": "A field, or `-field` for descending."
        });
    }
    // A belongs-to searched by its target's title is searched only through the actor's plan
    // (none: not at all, so `q` isn't offered for it), and as that title is.
    let searched: Vec<String> = enforce::readable_fields_with(res, actor, availability)
        .filter(|field| {
            if field.is_relation_derived() || field.by_title.title_search() {
                availability.searches(&field.name)
            } else {
                field.searchable
            }
        })
        .flat_map(|field| {
            if field.computed {
                field
                    .search_in
                    .iter()
                    .filter_map(|column| res.field(column))
                    .collect::<Vec<_>>()
            } else {
                vec![field]
            }
        })
        .map(|field| {
            let mode = match availability.title_mode(&field.name) {
                Some(mode) if field.by_title.title_search() => mode,
                _ => field.search_mode_name(),
            };
            format!("{} ({mode})", field.label.to_lowercase())
        })
        .collect();
    if !searched.is_empty() && res.store().capabilities().searchable {
        let mut unique: Vec<String> = Vec::new();
        for item in searched {
            if !unique.contains(&item) {
                unique.push(item);
            }
        }
        properties["q"] = json!({ "type": "string", "description": format!("Searches {}.", unique.join(", ")) });
    }
    let cap = res.totals().cap();
    let count_text = match (res.totals(), cap) {
        (crate::resource::Totals::Off, _) => "Include total (this resource doesn't count; totals are null).".to_owned(),
        (_, Some(cap)) => format!(
            "Include total (default true). Capped at {}; above it total_exact is false.",
            thousands(cap)
        ),
        (_, None) => "Include total (default true).".to_owned(),
    };
    properties["count"] = json!({ "type": "boolean", "description": count_text });
    let readable: Vec<String> = enforce::readable_fields_with(res, actor, availability)
        .map(|field| field.name.clone())
        .collect();
    if !readable.is_empty() {
        properties["fields"] = fields_schema(&readable);
    }
}

/// The `fields` argument's schema over `names`.
pub(crate) fn fields_schema(names: &[String]) -> Value {
    json!({
        "type": "array",
        "items": { "enum": names },
        "uniqueItems": true,
        "minItems": 1,
        "description": "Only these fields (key and title always come back)."
    })
}

/// `schema` with titled choices (`oneOf` of `const`s) as the plain `enum` they stand beside.
fn plain_choices(mut schema: Value) -> Value {
    let titled = |choices: &Value| {
        let choices = choices.as_array();
        choices.is_some_and(|choices| choices.iter().all(|choice| choice.get("const").is_some()))
    };
    if let Some(object) = schema.as_object_mut()
        && object.contains_key("enum")
        && object.get("oneOf").is_some_and(titled)
    {
        object.remove("oneOf");
    }
    schema
}

/// A filter operand's schema: the field's value type without `null` or presentation keywords.
pub(crate) fn filter_value_schema(field: &crate::schema::FieldDef) -> Value {
    let mut schema = sanitize_for_mcp(&field.json_schema()).map_or_else(|_| json!({}), Value::Object);
    if let Some(object) = schema.as_object_mut() {
        for key in [
            "title",
            "description",
            "default",
            "minLength",
            "maxLength",
            "minimum",
            "maximum",
        ] {
            object.remove(key);
        }
        if let Some(Value::Array(types)) = object.get_mut("type") {
            types.retain(|kind| kind != "null");
            if types.len() == 1 {
                let only = types.remove(0);
                object.insert("type".into(), only);
            }
        }
        if let Some(Value::Array(values)) = object.get_mut("enum") {
            values.retain(|value| !value.is_null());
        }
        if let Some(Value::Array(branches)) = object.get_mut("oneOf") {
            branches.retain(|branch| branch.get("type").and_then(Value::as_str) != Some("null"));
        }
    }
    schema
}

/// `target_query`'s schema: `{slug}_list`'s own `q` and `view` for this actor, with the relation
/// views `availability` lets it use (as the list tool publishes them). `filters` points at the
/// list tool's, which is always listed beside it, instead of repeating every field's operators in
/// each action tool.
pub(crate) fn target_query_schema(
    res: &dyn ErasedResource,
    admin: &AdminContext,
    availability: &crate::relations::Availability,
    max_targets: usize,
) -> Value {
    let list = list_schema(res, admin, availability);
    let mut properties = serde_json::Map::new();
    for key in ["q", "filters", "view"] {
        if let Some(schema) = list["properties"].get(key) {
            let schema = if key == "filters" {
                list_filters_pointer(res.slug())
            } else {
                schema.clone()
            };
            properties.insert(key.to_owned(), schema);
        }
    }
    json!({
        "type": "object",
        "description": format!(
            "Instead of `target_ids`: every record matching this list query (as `{}_list` takes it), up to {}.",
            res.slug(),
            thousands(max_targets as u64)
        ),
        "properties": properties,
        "additionalProperties": false
    })
}

/// `filters` for a tool listed beside `{slug}_list` that takes the same conditions: a pointer to
/// the list tool's schema, which names every field's operators and value types. The kernel checks
/// the conditions as the list does.
pub(crate) fn list_filters_pointer(slug: &str) -> Value {
    json!({
        "type": "object",
        "description": format!("The conditions `{slug}_list` takes in its `filters` (same fields, operators and values).")
    })
}

/// Each `options_with` field of a write schema says which tool lists its values.
pub(crate) fn with_provider_notes(res: &dyn ErasedResource, schema: &mut Value) {
    for field in res.fields().iter().filter(|field| field.options_with.is_some()) {
        let Some(property) = schema
            .get_mut("properties")
            .and_then(|properties| properties.get_mut(&field.name))
            .and_then(Value::as_object_mut)
        else {
            continue;
        };
        let note = format!(
            "One of the values `{}_options` lists with `field: {}`.",
            res.slug(),
            field.name
        );
        let description = property
            .get("description")
            .and_then(Value::as_str)
            .map_or_else(|| note.clone(), |text| format!("{} {note}", text.trim_end()));
        property.insert("description".into(), description.into());
    }
}

/// `input` with each computed option input's description naming the tool that lists its values
/// (the sanitizer strips the `x-admin` mark itself).
pub(crate) fn with_option_notes(input: &Value, options_tool: &str, action: &dyn crate::action::ErasedAction) -> Value {
    let mut input = input.clone();
    for name in action.option_inputs() {
        let Some(property) = input
            .get_mut("properties")
            .and_then(|properties| properties.get_mut(*name))
            .and_then(Value::as_object_mut)
        else {
            continue;
        };
        let note = format!(
            "One of the values `{options_tool}` lists for action `{}`, input `{name}`.",
            action.name()
        );
        let description = property
            .get("description")
            .and_then(Value::as_str)
            .map_or_else(|| note.clone(), |text| format!("{} {note}", text.trim_end()));
        property.insert("description".into(), description.into());
    }
    input
}

/// The arguments of an action tool, by what it targets: no `target_ids` for a standalone action,
/// exactly one for a single-record action. `input` is required when the action's input has
/// required fields, so a schema-following client never omits them.
///
/// Every action tool takes `dry_run`. With `target_query` (all matching) `target_ids`
/// isn't required: the kernel takes exactly one of the two.
pub(crate) fn action_tool_schema(input: &Value, target: ActionTarget, target_query: Option<Value>) -> Value {
    let input_required = input
        .get("required")
        .and_then(Value::as_array)
        .is_some_and(|required| !required.is_empty());
    let mut properties = serde_json::Map::new();
    let mut required = Vec::new();
    match target {
        ActionTarget::Records => {
            properties.insert(
                "target_ids".into(),
                json!({ "type": "array", "items": { "type": ["string", "integer"] }, "minItems": 1 }),
            );
            match target_query {
                Some(query) => {
                    properties.insert("target_query".into(), query);
                }
                None => required.push("target_ids"),
            }
        }
        ActionTarget::Single => {
            properties.insert(
                "target_ids".into(),
                json!({ "type": "array", "items": { "type": ["string", "integer"] }, "minItems": 1, "maxItems": 1 }),
            );
            required.push("target_ids");
        }
        ActionTarget::Standalone => {}
    }
    let mut input = input.clone();
    // An action without an input of its own: the schema says already that there is nothing to fill in.
    if input["description"] == crate::schema::profile::NO_INPUT
        && input["properties"].as_object().is_none_or(serde_json::Map::is_empty)
        && let Some(input) = input.as_object_mut()
    {
        input.remove("description");
    }
    properties.insert("input".into(), input);
    properties.insert("idempotency_key".into(), json!({ "type": "string" }));
    properties.insert("dry_run".into(), dry_run_schema());
    if input_required {
        required.push("input");
    }
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false
    })
}

/// `schema` (an action tool's) with `expected_versions`: each target's `version` as read, by key.
/// Described as required when the action needs one for every target.
pub(crate) fn with_versions(mut schema: Value, slug: &str, required: bool) -> Value {
    let description = if required {
        format!(
            "Required: the `version` of every target, by key, from `{slug}_get` or `{slug}_list`. The action runs \
             only if none changed since."
        )
    } else {
        format!(
            "Targets' `version`s by key, from `{slug}_get` or `_list`; one changed since refuses (`stale_context`)."
        )
    };
    schema["properties"]["expected_versions"] = json!({
        "type": "object",
        "additionalProperties": { "type": "string", "minLength": 1, "maxLength": 64 },
        "description": description,
    });
    schema
}

/// A run as `runs_get`, `runs_list` and `runs_cancel` return it (`RunView`).
pub(crate) fn run_view_schema() -> Value {
    let nullable = |kind: &str| json!({ "type": [kind, "null"] });
    json!({
        "type": "object",
        "properties": {
            "id": { "type": "string" },
            "resource": { "type": "string" },
            "action": { "type": "string" },
            "action_label": { "type": "string" },
            "status": { "enum": ["queued", "running", "succeeded", "failed", "cancelled", "denied", "stale"] },
            "progress": {
                "type": "object",
                "properties": {
                    "total": nullable("integer"),
                    "done": { "type": "integer" },
                    "failed": { "type": "integer" },
                    "skipped": { "type": "integer" }
                },
                "required": ["total", "done", "failed", "skipped"]
            },
            "waiting_for_worker": { "type": "boolean" },
            "requested_by": { "type": "string" },
            "requested_by_kind": { "enum": ["human", "agent", "service"] },
            "approval_id": nullable("string"),
            "approved_by": nullable("string"),
            "target_count": { "type": "integer" },
            "matched_count": nullable("integer"),
            "target_ids": { "type": ["array", "null"], "items": { "type": "string" } },
            "target_ids_truncated": { "type": "boolean" },
            "target_query": nullable("object"),
            "target_query_hidden": { "type": "boolean" },
            "outcomes": nullable("object"),
            "outcomes_truncated": { "type": "boolean" },
            "skips": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": { "reason": nullable("string"), "count": { "type": "integer" } },
                    "required": ["reason", "count"]
                }
            },
            "error": {
                "type": ["object", "null"],
                "properties": { "code": { "type": "string" }, "message": nullable("string") },
                "required": ["code"]
            },
            "note": nullable("string"),
            "result": nullable("object"),
            "result_withheld": { "type": "boolean" },
            "notification_id": nullable("string"),
            "queued_at": { "type": "string" },
            "started_at": nullable("string"),
            "finished_at": nullable("string"),
            "cancel_requested_at": nullable("string"),
            "can_cancel": { "type": "boolean" }
        },
        "required": [
            "id", "resource", "action", "action_label", "status", "progress", "waiting_for_worker",
            "requested_by", "requested_by_kind", "target_count", "target_ids_truncated",
            "target_query_hidden", "outcomes_truncated", "skips", "result_withheld", "queued_at",
            "can_cancel"
        ]
    })
}

/// A run in `runs_list` and `runs_cancel`: its key and status, the rest as `runs_get` describes it.
pub(crate) fn run_pointer_schema(description: &str) -> Value {
    json!({
        "type": "object",
        "description": description,
        "properties": {
            "id": { "type": "string" },
            "status": { "enum": ["queued", "running", "succeeded", "failed", "cancelled", "denied", "stale"] }
        },
        "required": ["id", "status"]
    })
}

/// The `dry_run` argument every action tool takes.
pub(crate) fn dry_run_schema() -> Value {
    json!({
        "type": "boolean",
        "description": "true: only say what it would do."
    })
}

/// The arguments of `{slug}_restore` / `{slug}_force_delete`: the action tools' `target_ids`
/// (strings or integers, normalized like CRUD ids) and `idempotency_key`.
pub(crate) fn builtin_tool_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "target_ids": {
                "type": "array",
                "items": { "type": ["string", "integer"] },
                "minItems": 1,
                "maxItems": crate::approvals::MAX_TARGETS,
                "uniqueItems": true,
                "description": "The keys of records in trash."
            },
            "idempotency_key": { "type": "string", "minLength": 1, "maxLength": 128 },
            "dry_run": dry_run_schema()
        },
        "required": ["target_ids"],
        "additionalProperties": false
    })
}

/// `schema` with the `reason` argument, for a tool whose call may wait for a person.
pub(crate) fn with_reason(mut schema: Value) -> Value {
    schema["properties"]["reason"] = json!({
        "type": ["string", "null"],
        "maxLength": crate::approvals::MAX_REASON_CHARS,
        "description": "Why you ask, for whoever approves."
    });
    schema
}

pub(crate) fn expected_version_schema(slug: &str) -> Value {
    json!({
        "type": "string",
        "description": format!("`version` from `{slug}_get`; a record changed since refuses (`record_changed`).")
    })
}

/// The actor's readable-field object: no `required`, other properties allowed (computed fields).
/// Each field publishes only what returned data is guaranteed to hold (see [`stored_shape`]). A
/// relation-derived field the actor can use is `readOnly`.
pub(crate) fn data_schema(
    res: &dyn ErasedResource,
    actor: &crate::context::Actor,
    availability: &crate::relations::Availability,
) -> Value {
    let properties: serde_json::Map<String, Value> = enforce::readable_fields_with(res, actor, availability)
        .map(|field| {
            // The read schema with the condition's sentence.
            let read = crate::schema::field_schema_for(res.fields(), field, None);
            let schema = sanitize_for_mcp(&read).map_or_else(|_| json!({}), Value::Object);
            let mut shape = stored_shape(&schema);
            if field.is_relation_derived() {
                shape["readOnly"] = true.into();
            }
            (field.name.clone(), shape)
        })
        .collect();
    json!({ "type": "object", "properties": properties, "additionalProperties": true })
}

/// A field schema reduced to what a stored value is guaranteed to have: its type, the type's own
/// format, and its title. Write-time rules (`pattern`, lengths, bounds, `enum`, a rule's `format`)
/// are dropped: a row written before a rule, or outside backroom, can be returned without meeting
/// them.
pub(crate) fn stored_shape(schema: &Value) -> Value {
    const TYPE_FORMATS: &[&str] = &["date-time", "date", "uuid", "decimal", "time", "date-time-local"];
    let Value::Object(object) = schema else {
        return json!({});
    };
    let mut kept = serde_json::Map::new();
    for (key, value) in object {
        let keep = match key.as_str() {
            "type" | "title" | "description" => true,
            "format" => value.as_str().is_some_and(|format| TYPE_FORMATS.contains(&format)),
            _ => false,
        };
        if keep {
            kept.insert(key.clone(), value.clone());
        }
    }
    for key in ["anyOf", "oneOf"] {
        if let Some(Value::Array(options)) = object.get(key) {
            // Enum options (`const` per option) are rules too; other alternatives keep their shapes.
            if options.iter().all(|option| option.get("const").is_some()) {
                continue;
            }
            kept.insert(key.to_owned(), Value::Array(options.iter().map(stored_shape).collect()));
        }
    }
    if let Some(items) = object.get("items") {
        kept.insert("items".to_owned(), stored_shape(items));
    }
    Value::Object(kept)
}

/// `{slug}_get`'s result: a `RecordResponse`.
pub(crate) fn record_output_schema(data: &Value) -> Value {
    json!({
        "type": "object",
        "properties": {
            "data": data,
            "labels": { "type": "object" },
            "version": { "type": "string" },
            "actions": { "type": "object" },
            "links": { "type": "object" },
            "trashed": { "type": "boolean" },
            "relations": { "type": "object" },
            "truncated": { "type": "array", "items": { "type": "string" } },
            "panel_url": { "type": "string" }
        },
        "required": ["data", "labels", "version", "actions"]
    })
}

/// `{slug}_create` / `{slug}_update`'s result: `Written`, the record (`data` an object, with its
/// `version`). On a resource with an atomic store (`atomic`), one of two shapes
/// under an object root (MCP requires `type: object`): the record, or the "saved, no data" receipt
/// of a committed write whose record the actor may no longer read, exactly
/// `{"saved": true, "id": null, "data": null}`. They exclude one another by `data`. Other stores
/// never answer the receipt. With `preflight`, either may answer a
/// dry run, a third branch that excludes the others by its required `status`; a resource whose own
/// `dry_run` field takes the argument has none.
pub(crate) fn written_output_schema(data: &Value, atomic: bool, preflight: bool) -> Value {
    let record = json!({
        "type": "object",
        "properties": {
            "data": data,
            "version": { "type": "string" },
            "labels": { "type": "object" },
            "relations": { "type": "object" },
            "truncated": { "type": "array", "items": { "type": "string" } },
            // The full link map (always sent; left out of `required` so a plain store's
            // schema keeps the `required` list it always had).
            "links": { "type": "object" }
        },
        "required": ["data", "version"]
    });
    // --- The receipt branch.
    if !atomic {
        return if preflight {
            json!({ "type": "object", "oneOf": [record, dry_run_output_schema()] })
        } else {
            record
        };
    }
    let receipt = json!({
        "type": "object",
        "properties": {
            "saved": { "const": true },
            "id": { "type": "null" },
            "data": { "type": "null" }
        },
        "required": ["saved", "id", "data"],
        "additionalProperties": false
    });
    if preflight {
        json!({ "type": "object", "oneOf": [record, receipt, dry_run_output_schema()] })
    } else {
        json!({ "type": "object", "oneOf": [record, receipt] })
    }
}

/// A dry run's answer: its `status` and the keys it always carries (it adds `trashes` or
/// `refused` when they apply). Every write tool repeats it, so the keys' shapes are left to the
/// answer itself.
pub(crate) fn dry_run_output_schema() -> Value {
    json!({
        "type": "object",
        "properties": { "status": { "const": "dry_run" } },
        "required": ["status", "op", "changes", "changes_hidden", "confirmation"]
    })
}

/// An action's result, one of four shapes under an object root (MCP requires `type: object`): a
/// completed outcome, an approval receipt, a run receipt (`queued`, or a replay's status), or a
/// dry run. The branches exclude one another by `status` and by `approval_id`.
///
/// Every action tool repeats this schema in `tools/list`, so each branch keeps only what tells it
/// apart: its `status` and the keys it always carries. The optional keys (`visit`, `download`,
/// `artifact`, `run`, …) are left to the result itself.
pub(crate) fn outcome_output_schema() -> Value {
    let receipt = json!({ "not": { "enum": ["completed", "dry_run"] } });
    json!({
        "type": "object",
        "properties": {
            "status": { "type": "string" },
            "panel_url": { "type": "string" }
        },
        "required": ["status"],
        "oneOf": [
            { "properties": { "status": { "const": "completed" } }, "required": ["result", "message", "tone", "view"] },
            { "properties": { "status": receipt }, "required": ["approval_id", "expires_at"] },
            {
                "properties": { "status": receipt },
                "required": ["run_id", "queued_at"],
                "not": { "required": ["approval_id"] }
            },
            {
                "properties": { "status": { "const": "dry_run" } },
                "required": ["targets", "approval", "queued", "changes", "changes_hidden"]
            }
        ]
    })
}

/// The `widgets` and `metrics` result (`ItemsOutput`, or `BoardItemsOutput` with the board's
/// `filters`): each item's envelope, with its `data` named by `kind` or an `error`.
///
/// Hand-written rather than derived: the derived schema spells out every widget shape (about
/// 20 KB) and these tools are listed for every caller, while each item's `data` describes itself.
pub(crate) fn items_output_schema(filters: bool) -> Value {
    let item = json!({
        "type": "object",
        "properties": {
            "id": { "type": "string" },
            "kind": { "enum": ["widget", "metric"] },
            "title": { "type": "string" },
            "resource": { "type": ["string", "null"] },
            "metric": { "type": ["string", "null"] },
            "range": { "type": ["string", "null"] },
            "ranges": { "type": "array", "items": { "type": "string" } },
            "period": { "type": ["object", "null"] },
            "computed_at": { "type": "string", "format": "date-time" },
            "cached": { "type": "boolean" },
            "records": { "type": ["object", "null"] },
            "localized": { "type": "boolean" }
        },
        "required": ["id", "kind", "title", "resource", "metric", "range", "ranges", "computed_at", "cached"],
        "oneOf": [
            {
                "properties": {
                    "data": {
                        "type": "object",
                        "properties": {
                            "kind": { "enum": ["value", "chart", "progress", "table", "key_value", "stats"] }
                        },
                        "required": ["kind"]
                    }
                },
                "required": ["data"]
            },
            {
                "properties": {
                    "error": {
                        "type": "object",
                        "properties": { "code": { "type": "string" }, "message": { "type": "string" } },
                        "required": ["code", "message"]
                    }
                },
                "required": ["error"]
            }
        ]
    });
    let mut schema = json!({
        "type": "object",
        "properties": {
            "items": { "type": "array", "items": item },
            "panel_url": { "type": "string" }
        },
        "required": ["items"]
    });
    if filters {
        schema["properties"]["filters"] = json!({
            "type": "array",
            "description": "`{name, label, kind, multiple, options, default}` per filter."
        });
        schema["required"] = json!(["items", "filters"]);
    }
    schema
}

/// The `audit_list` arguments.
pub(crate) fn audit_list_schema(slugs: &[&str]) -> Value {
    json!({
        "type": "object",
        "properties": {
            "resource": { "enum": slugs },
            "record": { "type": "string" },
            "actor": { "type": "string" },
            "actor_kind": { "enum": ["human", "agent", "service"] },
            "event": { "type": "string" },
            "outcome": { "type": "array", "items": { "enum": ["ok", "denied", "error", "pending_approval", "expired", "queued"] } },
            "surface": { "type": "array", "items": { "enum": ["web", "api", "mcp", "cli", "system", "app"] } },
            "trace": { "type": "string" },
            "token": { "type": "string" },
            "impersonator": { "type": "string" },
            "impersonated": { "type": "boolean" },
            "on_behalf_of": { "type": "string" },
            "from": { "type": "string", "format": "date-time" },
            "to": { "type": "string", "format": "date-time" },
            "page": { "type": "integer", "minimum": 1 },
            "per_page": { "type": "integer", "minimum": 1, "maximum": 100 }
        },
        "additionalProperties": false
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_ins_take_dry_run_and_reserve_the_run_tools() {
        assert_eq!(builtin_tool_schema()["properties"]["dry_run"]["type"], "boolean");
        for name in ["runs_get", "runs_list", "runs_cancel", "notify"] {
            assert!(BUILTIN_TOOLS.contains(&name), "{name}");
        }
    }

    #[test]
    fn every_outcome_branch_is_exclusive_under_an_object_root() {
        let schema = outcome_output_schema();
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["oneOf"].as_array().map(Vec::len), Some(4));
    }

    #[test]
    fn action_input_is_required_when_the_action_requires_fields() {
        let optional = json!({ "type": "object", "properties": {}, "required": [] });
        let required =
            json!({ "type": "object", "properties": { "reason": { "type": "string" } }, "required": ["reason"] });
        assert_eq!(
            action_tool_schema(&optional, ActionTarget::Records, None)["required"],
            json!(["target_ids"])
        );
        assert_eq!(
            action_tool_schema(&required, ActionTarget::Records, None)["required"],
            json!(["target_ids", "input"])
        );
        let single = action_tool_schema(&optional, ActionTarget::Single, None);
        assert_eq!(single["properties"]["target_ids"]["maxItems"], 1);
        let standalone = action_tool_schema(&required, ActionTarget::Standalone, None);
        assert!(standalone["properties"].get("target_ids").is_none());
        assert_eq!(standalone["required"], json!(["input"]));
    }

    /// The board's `widgets` tool also answers its `filters`; `metrics` and the resource widget
    /// tools answer only `items`. Both name every item kind and data kind.
    #[test]
    fn items_output_schemas_name_the_kinds() {
        let board = items_output_schema(true);
        assert_eq!(board["required"], json!(["items", "filters"]));
        let items = items_output_schema(false);
        assert_eq!(items["required"], json!(["items"]));
        assert!(items["properties"].get("filters").is_none());
        let item = &items["properties"]["items"]["items"];
        assert_eq!(item["properties"]["kind"]["enum"], json!(["widget", "metric"]));
        assert_eq!(item["oneOf"].as_array().map(Vec::len), Some(2));
    }
}
