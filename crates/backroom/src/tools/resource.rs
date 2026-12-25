//! The per-resource tools: `{slug}_*`, relation built-ins, actions, options, related lists, record widgets.

use super::*;
use crate::explain::{NoTrace, Trace};
use crate::wire::explain::{CheckKind, Verdict};

pub(crate) async fn resource_tools(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    admin: &AdminContext,
    tools: &mut Vec<ToolSpec>,
) -> BackroomResult<bool> {
    resource_tools_traced::<NoTrace>(rt, res, admin, tools, &mut |_, _, _| {}).await
}

/// [`resource_tools`], handing `sink` each gated tool's operation, whether it's listed, and the
/// trace of its gate.
pub(crate) async fn resource_tools_traced<T: Trace>(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    admin: &AdminContext,
    tools: &mut Vec<ToolSpec>,
    sink: &mut impl FnMut(ToolOp, bool, T),
) -> BackroomResult<bool> {
    let slug = res.slug();
    let label = res.plural_label();
    let first = tools.len();
    let capabilities = res.store().capabilities();
    // The inline fields whose child this actor can list: only those count as writable.
    let inline = crate::security::enforce::readable_inline(rt, admin, res).await;
    let writable = |op: WriteOp| -> Vec<_> {
        res.fields()
            .iter()
            .filter(|field| enforce::writes_on(&admin.actor, field, op, &inline))
            .collect()
    };
    let (creatable, updatable) = (writable(WriteOp::Create), writable(WriteOp::Update));
    let mut list_trace = T::default();
    let listed = enforce::authorize_traced(res, admin, Op::List, false, &mut list_trace)
        .await
        .is_ok();
    sink(ToolOp::List, listed, list_trace);
    let one = res.label().to_lowercase();
    let many = label.to_lowercase();
    let soft = res.store().soft_delete_column().is_some();
    let trash = soft && enforce::has_trash_access(res, admin).await;
    let availability = crate::relations::availability_or_none(rt, admin, res)
        .await
        .with_inline(inline.clone());

    if listed {
        let mut schema = list_schema(res, admin, &availability);
        if trash {
            schema["properties"]["trashed"] = json!({
                "enum": ["with", "only"],
                "description": "Include records in trash (`with`), or list only them (`only`)."
            });
        }
        // Here rather than in the shared list schema, which the widget and aggregate tools reuse.
        let cursors = enforce::cursor::store_ready(res) && enforce::cursor::available();
        let description = list_description(res, admin, &availability);
        if cursors {
            schema["properties"]["cursor"] = json!({
                "type": "string",
                "description": "The previous page's `next_cursor`, instead of `page`."
            });
        }
        tools.push(
            tool(registered(rt, slug, ToolOp::List)?, description, &schema, read_only())?
                .with_title(format!("List {many}")),
        );
    }
    let mut get_trace = T::default();
    let gets = enforce::authorize_traced(res, admin, Op::Get, false, &mut get_trace)
        .await
        .is_ok();
    sink(ToolOp::Get, gets, get_trace);
    if gets {
        let mut schema = json!({ "type": "object", "properties": { "id": id_schema() }, "required": ["id"], "additionalProperties": false });
        let mut readable: Vec<String> = enforce::readable_fields_with(res, &admin.actor, &availability)
            .map(|field| field.name.clone())
            .collect();
        // `fields=` names an inline field to get its rows.
        readable.extend(inline.iter().cloned());
        if !readable.is_empty() {
            schema["properties"]["fields"] = fields_schema(&readable);
        }
        if trash {
            schema["properties"]["trashed"] =
                json!({ "enum": ["with"], "description": "Also find the record in trash." });
        }
        tools.push(
            tool(
                registered(rt, slug, ToolOp::Get)?,
                format!("Get one record of {label}.{}", links_note(res, admin)),
                &schema,
                read_only(),
            )?
            .with_title(format!("Get {one}")),
        );
    }
    let found = options_tool(rt, res, admin, &availability).await?;
    built(sink, ToolOp::Options, found.is_some());
    if let Some(tool) = found {
        tools.push(tool);
    }
    let found = related_tool(rt, res, admin, &availability).await?;
    built(sink, ToolOp::Related, found.is_some());
    if let Some(tool) = found {
        tools.push(tool);
    }
    // `{slug}_tab`, listed when a related tab is published to the actor.
    let found = tab_tool(rt, res, admin).await?;
    built(sink, ToolOp::Tab, found.is_some());
    if let Some(tool) = found {
        tools.push(tool);
    }
    // `{slug}_widgets`, listed when the actor discovers a record widget.
    let found = record_widgets_tool(rt, res, admin).await?;
    built(sink, ToolOp::Widgets, found.is_some());
    if let Some(tool) = found {
        tools.push(tool);
    }
    // `{slug}_list_widgets`, listed when the actor sees a list widget.
    let found = list_widgets_tool(rt, res, admin, &availability, trash, listed).await?;
    built(sink, ToolOp::ListWidgets, found.is_some());
    if let Some(tool) = found {
        tools.push(tool);
    }
    // `{slug}_aggregate`, listed when Explore is open to the caller.
    let found = aggregate_tool(rt, res, admin, &availability, trash, listed).await?;
    built(sink, ToolOp::Aggregate, found.is_some());
    if let Some(tool) = found {
        tools.push(tool);
    }
    // `{slug}_file`, listed by readability.
    let found = Box::pin(file_tool(
        rt,
        res,
        admin,
        rt.files().uploads.mcp_inline,
        rt.api_path().is_some(),
    ))
    .await?;
    built(sink, ToolOp::File, found.is_some());
    if let Some(tool) = found {
        tools.push(tool);
    }
    if enforce::evaluate::declared(res) {
        let plans = enforce::evaluate::plans(rt, admin, res).await;
        built(sink, ToolOp::Evaluate, plans.is_some());
        if let Some(plans) = plans {
            let mut props = JsonObject::new();
            for (op, plan) in [(WriteOp::Create, &plans.create), (WriteOp::Update, &plans.update)] {
                let Some(plan) = plan else { continue };
                let mut schema = crate::schema::live_record_schema(
                    admin,
                    res.fields(),
                    writable(op).into_iter().filter(|f| plan.evaluates_on.contains(&f.name)),
                    op,
                );
                put_inline_schemas(rt, admin, res, op, &mut schema).await;
                if let Some(map) = schema["properties"].as_object() {
                    for (n, v) in map.iter().filter(|(n, _)| plan.evaluates_on.contains(n)) {
                        props.insert(n.clone(), v.clone());
                    }
                }
            }
            let mut schema = json!({"type":"object","properties":{"data":{"type":"object","properties":props,"additionalProperties":false}},"required":["data"],"additionalProperties":false});
            if plans.update.is_some() {
                schema["properties"]["id"] = key_schema();
                schema["properties"][EXPECTED_VERSION] =
                    json!({"type":"string","description":"Optional version for an edit."});
                if plans.create.is_none() {
                    schema["required"] = json!(["data", "id"]);
                }
            }
            tools.push(
                tool(
                    registered(rt, slug, ToolOp::Evaluate)?,
                    format!("Evaluate a partial draft for {label} without saving. Supply id for an edit."),
                    &schema,
                    read_only(),
                )?
                .with_title(format!("Evaluate {one}")),
            );
        }
    }
    let mut create_trace = T::default();
    let creates = enforce::store_check(res, enforce::Verb::Create, capabilities.create, &mut create_trace)
        && enforce::can_create_with_fields_traced(res, &admin.actor, &inline, &mut create_trace)
        && authorized(res, admin, Op::Create, &mut create_trace).await;
    sink(ToolOp::Create, creates, create_trace);
    if creates {
        // Descriptions built with the resource's whole field list.
        let mut schema =
            crate::schema::live_record_schema(admin, res.fields(), creatable.iter().copied(), WriteOp::Create);
        // Writable field-mode many fields take `{ "add" }`, by the one gate.
        let create = crate::relations::EligibleOp::Create;
        crate::relations::put_write_schemas(rt, admin, res, create, &mut schema).await;
        put_inline_schemas(rt, admin, res, WriteOp::Create, &mut schema).await;
        super::schemas::with_provider_notes(res, &mut schema);
        // A resource's own `dry_run` field keeps its meaning: its preflight is HTTP, `Acting` and the CLI.
        if res.field("dry_run").is_none() {
            schema["properties"]["dry_run"] = dry_run_schema();
        }
        // So does its own `idempotency_key` field; a store that can't claim the key with the
        // record takes none.
        let keyed = takes_create_key(res);
        let mut description = format!("Create a record of {label}.");
        if keyed {
            schema["properties"]["idempotency_key"] = json!({
                "type": "string",
                "minLength": 1,
                "maxLength": 128,
                "description": "The same key and data again answer the first call's record."
            });
            description = with_sentence(description, "Send an `idempotency_key` to retry it safely.");
        }
        let annotations = annotations_for(SideEffect::Mutating);
        let spec = tool(registered(rt, slug, ToolOp::Create)?, description, &schema, annotations)?
            .with_title(format!("Create {one}"));
        tools.push(if keyed { spec.with_arbitrary_key() } else { spec });
    }
    // A copy's proposal: what the panel's Duplicate prefills, for `{slug}_create`.
    let mut duplicate_trace = T::default();
    let duplicates = if res.duplicate().is_none() {
        duplicate_trace.decides(CheckKind::Declaration, Verdict::Denied, || {
            "the resource declares no `duplicate`".to_owned()
        });
        false
    } else {
        let mut ability = T::default();
        let abilities = enforce::abilities_traced(res, admin, &mut |which, _, trace: T| {
            if which == enforce::Ability::Duplicate {
                ability = trace;
            }
        })
        .await;
        duplicate_trace.absorb(&ability, true);
        abilities.duplicate
    };
    sink(ToolOp::Duplicate, duplicates, duplicate_trace);
    if duplicates {
        tools.push(
            tool(
                registered(rt, slug, ToolOp::Duplicate)?,
                format!(
                    "Propose a copy of one record of {label}: `data` is what a copy starts from and \
                     `omitted` names the fields it leaves out (unique ones need new values). Nothing \
                     is written: create the copy with `{slug}_create`, changing what you need."
                ),
                &json!({ "type": "object", "properties": { "id": key_schema() }, "required": ["id"], "additionalProperties": false }),
                read_only(),
            )?
            .with_title(format!("Duplicate {one}")),
        );
    }
    // --- A field-mode many field writable through the write gate counts.
    let mut update_trace = T::default();
    let updates = enforce::store_check(res, enforce::Verb::Update, capabilities.update, &mut update_trace)
        && (!updatable.is_empty()
            || crate::relations::sets_any_many_traced(Some(rt), admin, res, &mut update_trace).await
            || {
                update_trace.decides(CheckKind::Field, Verdict::Denied, || {
                    "no field is writable on update and no many field may be set".to_owned()
                });
                false
            });
    let update_listed = updates && authorized(res, admin, Op::Update, &mut update_trace).await;
    sink(ToolOp::Update, update_listed, update_trace);
    if update_listed {
        let mut schema =
            crate::schema::live_record_schema(admin, res.fields(), updatable.iter().copied(), WriteOp::Update);
        // Writable field-mode many fields take `{ "add", "remove" }`, by the one gate.
        let set = crate::relations::EligibleOp::Set;
        crate::relations::put_write_schemas(rt, admin, res, set, &mut schema).await;
        put_inline_schemas(rt, admin, res, WriteOp::Update, &mut schema).await;
        super::schemas::with_provider_notes(res, &mut schema);
        schema["properties"]["id"] = key_schema();
        schema["properties"][EXPECTED_VERSION] = expected_version_schema(slug);
        // A resource's own `dry_run` field keeps its meaning: its preflight is HTTP, `Acting` and the CLI.
        if res.field("dry_run").is_none() {
            schema["properties"]["dry_run"] = dry_run_schema();
        }
        schema["required"] = json!(["id"]);
        let annotations = annotations_for(SideEffect::Mutating);
        tools.push(
            tool(
                registered(rt, slug, ToolOp::Update)?,
                format!("Update a record of {label}."),
                &schema,
                annotations,
            )?
            .with_title(format!("Update {one}")),
        );
    }
    let mut reorder_trace = T::default();
    let reorders = enforce::may_reorder(res, admin).await;
    if reorders {
        reorder_trace.check(CheckKind::Tool, Verdict::Allowed, || {
            "`may_reorder` allows this list".to_owned()
        });
    } else {
        reorder_trace.decides(CheckKind::Tool, Verdict::Denied, || {
            "`may_reorder` refuses this list".to_owned()
        });
    }
    sink(ToolOp::Reorder, reorders, reorder_trace);
    if reorders {
        let neighbour =
            |description: &str| json!({ "type": ["string", "integer", "null"], "description": description });
        let schema = json!({
            "type": "object",
            "properties": {
                "id": key_schema(),
                "after": neighbour("Put the row right after this row's key; null puts it at the top."),
                "before": neighbour("Put the row right before this row's key; null puts it at the bottom."),
                EXPECTED_VERSION: expected_version_schema(slug),
            },
            "required": ["id"],
            "additionalProperties": false,
            "description": "Moves one row right after `after` or right before `before` (exactly one; null means the top or the bottom).",
        });
        tools.push(
            tool(
                registered(rt, slug, ToolOp::Reorder)?,
                format!("Move one record of {label} in the list's order."),
                &schema,
                annotations_for(SideEffect::Mutating),
            )?
            .with_title(format!("Reorder {label}")),
        );
    }
    let mut delete_trace = T::default();
    let deletes = enforce::store_check(res, enforce::Verb::Delete, capabilities.delete, &mut delete_trace)
        && authorized(res, admin, Op::Delete, &mut delete_trace).await;
    sink(ToolOp::Delete, deletes, delete_trace);
    if deletes {
        let mut schema = json!({
            "type": "object",
            "properties": {
                "id": key_schema(),
                EXPECTED_VERSION: expected_version_schema(slug),
                "dry_run": dry_run_schema(),
            },
            "required": ["id"],
            "additionalProperties": false
        });
        // A delete that waits for the owner's confirmation takes a retry key.
        let confirms = crate::approvals::delete_confirmer(res, &admin.actor).is_some();
        // Kept where calls are refused too: a key from before the panel lost its web path still
        // replays its request.
        if confirms {
            schema["properties"]["idempotency_key"] = json!({
                "type": "string",
                "minLength": 1,
                "maxLength": 128,
                "description": "The same key again answers the same confirmation request."
            });
            schema = with_reason(schema);
        }
        let (description, title, annotations) = if soft {
            (
                format!("Moves the {one} to trash; it can be restored."),
                format!("Move {one} to trash"),
                annotations_for(SideEffect::Mutating),
            )
        } else {
            (
                format!("Delete a record of {label}."),
                format!("Delete {one}"),
                annotations_for(SideEffect::Destructive),
            )
        };
        let description = if confirms && !crate::approvals::takes_confirmations(rt) {
            with_sentence(description, CALLS_REFUSED)
        } else if confirms && !crate::approvals::holds_delete_request(res) {
            with_sentence(description, DELETES_REFUSED)
        } else {
            description
        };
        let spec = tool(registered(rt, slug, ToolOp::Delete)?, description, &schema, annotations)?.with_title(title);
        tools.push(if confirms { spec.with_arbitrary_key() } else { spec });
    }
    for action in res.actions() {
        let input = match action.input_schema() {
            Ok(input) => input,
            Err(error) => {
                if !is_relation_builtin(action.as_ref()) {
                    let mut trace = T::default();
                    trace.decides(CheckKind::Input, Verdict::Denied, || {
                        format!("`{}`'s input schema is invalid: {error}", action.name())
                    });
                    sink(ToolOp::Action(action.name()), false, trace);
                }
                continue;
            }
        };
        // The relation built-ins share `{slug}_attach` / `{slug}_detach` (below).
        if is_relation_builtin(action.as_ref()) {
            continue;
        }
        let mut trace = T::default();
        let available = crate::approvals::action_available_traced(res, action.as_ref(), admin, &mut trace)
            .await
            .available;
        sink(ToolOp::Action(action.name()), available, trace);
        if !available {
            continue;
        }
        let mut description = match action.confirm_text() {
            Some(confirm) if action.description().is_empty() => confirm.to_owned(),
            Some(confirm) => format!("{} {confirm}", action.description()),
            None => action.description().to_owned(),
        };
        if let Some(sentence) = crate::transitions::sentence(res, action.name()) {
            description = with_sentence(description, &sentence);
        }
        if action.on_refusal() == crate::action::OnRefusal::SkipAndReport {
            if !description.is_empty() {
                description.push(' ');
            }
            description.push_str(
                "It runs on the targets it can and reports the rest in `outcomes.rejected` (by `reason_code`).",
            );
        }
        if unconfirmable(rt, admin, action.as_ref()) {
            description = with_sentence(description, CALLS_REFUSED);
        }
        let (schema, title) = match action.builtin() {
            Some(builtin) => (
                builtin_tool_schema(),
                match builtin.op {
                    crate::lifecycle::BuiltinOp::Restore => format!("Restore {many}"),
                    _ => format!("Delete {many} permanently"),
                },
            ),
            None => {
                // All matching: the list tool's own arguments, for actors who may list.
                let query = (listed
                    && action.target() == ActionTarget::Records
                    && action.max_targets() > crate::approvals::MAX_TARGETS)
                    .then(|| target_query_schema(res, admin, &availability, action.max_targets()));
                let input = crate::action_when::project(action.as_ref(), input, admin);
                let input = with_option_notes(&input, &format!("{slug}_options"), action.as_ref());
                let input = crate::files::action_upload::with_owner(input, slug, action.as_ref());
                let mut schema = action_tool_schema(&input, action.target(), query);
                if action.import_stage() == Some(crate::import::ImportStage::Commit) {
                    schema["properties"]["idempotency_key"]["description"] = json!("Omit, or use `import:<check>`.");
                }
                let schema = match action.target() {
                    ActionTarget::Standalone => schema,
                    _ => with_versions(
                        schema,
                        slug,
                        action.freshness() == crate::action::Freshness::Required && !admin.actor.is_human(),
                    ),
                };
                (schema, action.label().to_owned())
            }
        };
        let schema = if may_wait(admin, action.as_ref()) {
            with_reason(schema)
        } else {
            schema
        };
        let tool = tool(
            registered(rt, slug, ToolOp::Action(action.name()))?,
            description,
            &schema,
            annotations_for(action.side_effect()),
        )?
        .with_title(title);
        // An import commit's key names its check (`import:<check>`), never one the caller makes up.
        let commit = action.import_stage() == Some(crate::import::ImportStage::Commit);
        tools.push(if commit { tool } else { tool.with_arbitrary_key() });
    }
    // `{slug}_prefill`: the input values the record actions this caller may run suggest.
    let mut prefilled = Vec::new();
    let mut prefill_trace = T::default();
    for action in res.actions() {
        if action.has_prefill() && action.builtin().is_none() && action.target() != ActionTarget::Standalone {
            let mut available = T::default();
            let runs = crate::approvals::action_available_traced(res, action.as_ref(), admin, &mut available)
                .await
                .available;
            prefill_trace.absorb(&available, false);
            if runs {
                prefilled.push(action.name());
            }
        }
    }
    if prefilled.is_empty() {
        prefill_trace.decides(CheckKind::Tool, Verdict::Denied, || {
            "no action with a prefill is available to the actor".to_owned()
        });
    } else {
        prefill_trace.check(CheckKind::Tool, Verdict::Allowed, || {
            format!("prefills {}", prefilled.join(", "))
        });
    }
    sink(ToolOp::Prefill, !prefilled.is_empty(), prefill_trace);
    if !prefilled.is_empty() {
        let schema = json!({
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": prefilled, "description": "The action to open." },
                "id": key_schema(),
            },
            "required": ["action", "id"],
            "additionalProperties": false
        });
        tools.push(
            tool(
                registered(rt, slug, ToolOp::Prefill)?,
                format!(
                    "The input values an action of {label} suggests for one record, to start its input from; \
                     check and change them before you run the action."
                ),
                &schema,
                read_only(),
            )?
            .with_title(format!("{one} action values")),
        );
    }
    // --- `{slug}_attach` / `{slug}_detach`.
    tools.extend(relation_builtin_tools_traced(rt, res, admin, sink).await?);
    let data = data_schema(res, &admin.actor, &availability);
    // The written record is `{slug}_get`'s `data`: with that tool listed, the write tools point at
    // it rather than repeat every field.
    let get = registered(rt, slug, ToolOp::Get)?;
    let written = if tools[first..].iter().any(|tool| tool.name == get) {
        json!({ "type": "object", "description": format!("The record, shaped as `{get}` returns its `data`.") })
    } else {
        data.clone()
    };
    // A record that carries inline rows says so.
    let with_inline = |mut schema: Value| {
        if !inline.is_empty() {
            let mut branches: Vec<&mut Value> = match schema.get_mut("oneOf").and_then(Value::as_array_mut) {
                Some(branches) => branches.iter_mut().collect(),
                None => vec![&mut schema],
            };
            // The record branches; a receipt's `data` is `null`, and it carries no rows.
            for branch in branches.iter_mut().filter(|branch| {
                branch["properties"]["data"].is_object() && branch["properties"]["data"]["type"] != "null"
            }) {
                branch["properties"]["inline"] = json!({
                    "type": "object",
                    "description": "Each inline field's rows, in order, with the `version` a write that leaves rows out sends back.",
                });
            }
        }
        schema
    };
    for tool in &mut tools[first..] {
        // Each listed tool's operation, as the registry knows it: the schema follows what the
        // tool does, never how its name reads.
        let op = rt
            .tools()
            .get(&tool.name)
            .filter(|tool| tool.owner == slug)
            .map(|tool| tool.op);
        // An action's outcome: every action but the import's check and commit, which answer
        // their own run receipts.
        let outcome = |name: &str| {
            res.actions()
                .iter()
                .any(|action| action.name() == name && action.import_stage().is_none())
        };
        let schema = match op {
            Some(ToolOp::Get) => Some(with_inline(record_output_schema(&data))),
            Some(ToolOp::Create | ToolOp::Update) => Some(with_inline(written_output_schema(
                &written,
                res.atomic_store().is_some(),
                res.field("dry_run").is_none(),
            ))),
            Some(ToolOp::Delete) => Some(json!({ "type": "object" })),
            Some(ToolOp::Action(name)) if outcome(name) => Some(outcome_output_schema()),
            Some(ToolOp::Attach | ToolOp::Detach) => Some(outcome_output_schema()),
            Some(ToolOp::Reorder) => Some(json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "version": { "type": ["string", "null"] },
                    "position": { "type": "integer" },
                    "moved": { "type": "boolean" },
                    "renumbered": { "type": "integer" }
                },
                "required": ["id", "version", "position", "moved", "renumbered"]
            })),
            Some(ToolOp::Prefill) => Some(json!({
                "type": "object",
                "properties": { "data": { "type": "object" } },
                "required": ["data"]
            })),
            Some(ToolOp::Options) => Some(json!({
                "type": "object",
                "properties": {
                    "data": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": { "value": {}, "label": {} },
                            "required": ["value", "label"]
                        }
                    }
                },
                "required": ["data"]
            })),
            _ => None,
        };
        if let Some(Value::Object(schema)) = schema {
            tool.output_schema = Some(Value::Object(schema));
        }
    }
    Ok(listed)
}

/// `{slug}_options`: the values the token may pick, in two independent forms:
/// relation-picker options for the relation fields it may use (the source field is readable, and
/// the target's `Op::List`, key, and display field are allowed), and the computed options of the
/// actions available to it. Listed only when either has something; it replaces a separate
/// `relation_options` tool.
pub(crate) async fn options_tool(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    admin: &AdminContext,
    availability: &crate::relations::Availability,
) -> BackroomResult<Option<ToolSpec>> {
    let mut fields = relation_option_fields(rt, res, admin).await;
    // The provider fields the token may write on create or update.
    let mut provided = false;
    for field in res.fields().iter().filter(|field| field.options_with.is_some()) {
        if enforce::field_options_gate(res, admin, field).await? {
            fields.push(field.name.clone());
            provided = true;
        }
    }
    let (what, which) = if provided {
        ("field", "The field to pick a value for.")
    } else {
        ("relation field", "The relation field to pick a value for.")
    };
    // The provider filters available to it (`List` and the filter's own availability).
    let mut filters = Vec::new();
    if enforce::authorize(res, admin, Op::List).await.is_ok() {
        for def in res.named_filters().iter().filter(|def| def.options_with.is_some()) {
            if crate::filters::filter_available_with(res, &admin.actor, def, availability) {
                filters.push(def.name.clone());
            }
        }
    }
    // Many fields the actor has a display plan for (the field's and its columns' reads, the target's `List`);
    // each write purpose has its own gate (`relations::eligible`), checked per call.
    fields.extend(
        res.fields()
            .iter()
            .filter(|field| matches!(field.kind, crate::schema::FieldType::Many(_)) && availability.has(&field.name))
            .map(|field| field.name.clone()),
    );
    let mut actions = Vec::new();
    let mut inputs: Vec<&str> = Vec::new();
    for action in res.actions() {
        if action.builtin().is_some()
            || action.option_inputs().is_empty()
            || !crate::approvals::action_available(res, action.as_ref(), admin).await
        {
            continue;
        }
        actions.push(action.name());
        for input in action.option_inputs() {
            if !inputs.contains(input) {
                inputs.push(input);
            }
        }
    }
    if fields.is_empty() && actions.is_empty() && filters.is_empty() {
        return Ok(None);
    }
    let mut properties = serde_json::Map::new();
    if !filters.is_empty() {
        properties.insert(
            "filter".into(),
            json!({ "type": "string", "enum": filters, "description": "The list filter to pick a value for." }),
        );
    }
    if !fields.is_empty() {
        properties.insert(
            "field".into(),
            json!({ "type": "string", "enum": fields, "description": which }),
        );
        // What each field's options can be for, and the parent columns a scoped field takes, so a
        // caller knows before it asks (a field that lists for display only refuses the others).
        let mut by_field = Vec::new();
        let mut scopes = Vec::new();
        let mut example = None;
        for name in &fields {
            let Some(field) = res.field(name) else { continue };
            by_field.push(format!(
                "`{name}`: {}",
                crate::relations::writable::option_purposes(field, &admin.actor).join(", ")
            ));
            if crate::relations::writable::declared(field)
                && let Some(parent) = crate::relations::writable::parent(field)
            {
                scopes.push(format!("`{name}` takes `{parent}`"));
                example.get_or_insert_with(|| parent.to_owned());
            }
        }
        properties.insert(
            "purpose".into(),
            json!({
                "enum": ["display", "create", "set", "attach", "write"],
                "description": format!(
                    "With `field`, what the options are for: `display` (the default) lists the records you can see; \
                     `create`, `set` and `attach` list what that write accepts; `write` is `set` with `id`, else \
                     `create`. By field: {}.",
                    by_field.join("; ")
                )
            }),
        );
        // A write purpose's source row, controllers and exact key.
        properties.insert(
            "id".into(),
            json!({ "type": ["string", "integer"], "description": "With `purpose: set` on a belongs-to field, the record being edited." }),
        );
        // The example names this resource's own first parent column.
        let with = match example {
            None => "A scoped field's parent column values, for a write purpose (none of these fields is scoped)."
                .to_owned(),
            Some(parent) => format!(
                "A scoped field's parent column values, for a write purpose (sending `with` implies one), such as \
                 `{{ \"{parent}\": 3 }}`. Scoped here: {}.",
                scopes.join("; ")
            ),
        };
        properties.insert(
            "with".into(),
            json!({ "type": "object", "additionalProperties": true, "description": with }),
        );
        properties.insert(
            "key".into(),
            json!({ "type": ["string", "integer"], "description": "With a write purpose, one exact key to check instead of `q`." }),
        );
    }
    if !actions.is_empty() {
        properties.insert(
            "action".into(),
            json!({ "type": "string", "enum": actions, "description": "The action whose input takes the value (with `input`)." }),
        );
        properties.insert(
            "input".into(),
            json!({ "type": "string", "enum": inputs, "description": "The action's input property (with `action`)." }),
        );
    }
    properties.insert(
        "q".into(),
        json!({ "type": "string", "description": "Text the option's label contains." }),
    );
    properties.insert(
        "limit".into(),
        json!({ "type": "integer", "minimum": 1, "maximum": crate::approvals::MAX_OPTIONS_LIMIT }),
    );
    let plural = res.plural_label();
    // The forms this resource takes, named in the description.
    let mut forms = Vec::new();
    if !fields.is_empty() {
        forms.push(format!("a {what} (`field`)"));
    }
    if !filters.is_empty() {
        forms.push("a list filter (`filter`)".to_owned());
    }
    if !actions.is_empty() {
        forms.push("an action input (`action` and `input`)".to_owned());
    }
    let named = match forms.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
        None => String::new(),
    };
    let (required, description) = match (fields.is_empty(), actions.is_empty()) {
        (true, true) if !filters.is_empty() => (
            json!(["filter"]),
            format!("The values a list filter of {plural} takes: values and labels."),
        ),
        _ if !filters.is_empty() => (
            json!([]),
            format!("The values {named} of {plural} takes: values and labels. Give one form."),
        ),
        (false, true) => (
            json!(["field"]),
            if provided {
                format!("The values a field of {plural} takes: values and labels.")
            } else {
                format!("The records a relation field of {plural} can point at: values and labels.")
            },
        ),
        (true, false) => (
            json!(["action", "input"]),
            format!("The values an action input of {plural} takes: values and labels."),
        ),
        _ => (
            json!([]),
            format!(
                "The values a {what} (`field`) or an action input (`action` and `input`) of {plural} takes: \
                 values and labels. Give one form."
            ),
        ),
    };
    let schema = json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false
    });
    Ok(Some(
        tool(
            registered(rt, res.slug(), ToolOp::Options)?,
            description,
            &schema,
            read_only(),
        )?
        .with_title(format!("{} options", res.label())),
    ))
}

/// The relation fields of `res` whose options `admin` may read (the same source check
/// `enforce::options` makes: some access to the resource itself).
pub(crate) async fn relation_option_fields(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    admin: &AdminContext,
) -> Vec<String> {
    let mut fields = Vec::new();
    let mut source = false;
    for op in [Op::List, Op::Get, Op::Create, Op::Update] {
        if enforce::authorize(res, admin, op).await.is_ok() {
            source = true;
            break;
        }
    }
    if !source {
        return fields;
    }
    for field in enforce::readable_fields(res, &admin.actor) {
        let Some(relation) = field.relation() else {
            continue;
        };
        let Some(target) = rt.resource(&relation.target_resource) else {
            continue;
        };
        let readable = |name: &str| {
            target
                .field(name)
                .is_some_and(|field| crate::security::can_read_field(&admin.actor, field))
        };
        if readable(target.id_field())
            && readable(&relation.display_field)
            && enforce::authorize(target.as_ref(), admin, Op::List).await.is_ok()
        {
            fields.push(field.name.clone());
        }
    }
    fields
}

/// `{slug}_related`: one page of a record's many relation, as the target lists it, for
/// the many fields the actor has a display plan for. Listed only when there is one and the
/// actor may open the resource's records.
pub(crate) async fn related_tool(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    admin: &AdminContext,
    availability: &crate::relations::Availability,
) -> BackroomResult<Option<ToolSpec>> {
    let relations: Vec<String> = res
        .fields()
        .iter()
        .filter(|field| matches!(field.kind, crate::schema::FieldType::Many(_)) && availability.has(&field.name))
        .map(|field| field.name.clone())
        .collect();
    if relations.is_empty() || enforce::authorize(res, admin, Op::Get).await.is_err() {
        return Ok(None);
    }
    let schema = json!({
        "type": "object",
        "properties": {
            "id": key_schema(),
            "relation": { "type": "string", "enum": relations, "description": "The many relation to page." },
            "page": { "type": "integer", "minimum": 1 },
            "per_page": { "type": "integer", "minimum": 1, "maximum": enforce::MAX_PER_PAGE },
            "q": { "type": "string", "description": "Free-text search over the related records." },
            "sort": { "type": "string", "description": "A sortable field of the related records, or `-field`; pivot columns don't sort." },
            "fields": { "type": "array", "items": { "type": "string" }, "description": "Only these fields of the related records." },
            "filters": { "type": "object", "description": "Field conditions or named filters of the selected relation’s target." }
        },
        "required": ["id", "relation"],
        "additionalProperties": false
    });
    Ok(Some(
        tool(
            registered(rt, res.slug(), ToolOp::Related)?,
            format!(
                "Page the records related to one of {} through a many relation (past a field's `max_items`), \
                 with the link's pivot columns and what you may change on it.",
                res.plural_label()
            ),
            &schema,
            read_only(),
        )?
        .with_title(format!("{} relations", res.label())),
    ))
}

/// `{slug}_tab { id, tab, page?, per_page? }`: one page of a record's related tab (the
/// tab route's read), over the tabs published to `admin`; listed when there is one and the actor
/// may open the resource's records.
pub(crate) async fn tab_tool(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    admin: &AdminContext,
) -> BackroomResult<Option<ToolSpec>> {
    let mut tabs = Vec::new();
    for list in res.related() {
        // A tab that can't be planned is left out, as the schema leaves it out, rather than
        // failing the whole tool list.
        match enforce::published_list(rt, admin, res, list).await {
            Ok(Some(_)) => tabs.push((list.tab.clone(), list.label.clone(), list.resource.clone())),
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(resource = res.slug(), tab = %list.tab, %error, "backroom: a related tab couldn't be planned; it's hidden");
            }
        }
    }
    if tabs.is_empty() || enforce::authorize(res, admin, Op::Get).await.is_err() {
        return Ok(None);
    }
    let branches: Vec<Value> = tabs
        .iter()
        .map(|(tab, label, child)| {
            let title = label.clone().unwrap_or_else(|| {
                rt.resource(child)
                    .map_or_else(|| child.clone(), |child| child.plural_label().to_owned())
            });
            json!({ "const": tab, "title": title })
        })
        .collect();
    let names: Vec<&String> = tabs.iter().map(|(tab, ..)| tab).collect();
    let schema = json!({
        "type": "object",
        "properties": {
            "id": key_schema(),
            "tab": { "type": "string", "enum": names, "oneOf": branches, "description": "The related tab to page." },
            "page": { "type": "integer", "minimum": 1 },
            "per_page": { "type": "integer", "minimum": 1, "maximum": enforce::MAX_PER_PAGE },
            "q": { "type": "string", "description": "Search the selected tab’s child records." },
            "sort": { "type": "string", "description": "A sortable child field, or `-field` for descending." },
            "fields": { "type": "array", "items": { "type": "string" }, "description": "Only these child fields." },
            "filters": { "type": "object", "description": "Field conditions or named filters of the selected tab’s child resource." }
        },
        "required": ["id", "tab"],
        "additionalProperties": false
    });
    Ok(Some(
        tool(
            registered(rt, res.slug(), ToolOp::Tab)?,
            format!(
                "Page a related tab of one of {}: its child records, as the record page shows them. Children: {}.",
                res.plural_label(),
                tabs.iter()
                    .map(|(tab, _, child)| format!("{tab} ({child})"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            &schema,
            read_only(),
        )?
        .with_title(format!("{} tabs", res.label())),
    ))
}

/// `{slug}_widgets { id, names?, range? }` (read-only): the record widgets `admin` discovers on
/// `res`, listed only when there is one (which includes the source `Get`).
pub(crate) async fn record_widgets_tool(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    admin: &AdminContext,
) -> BackroomResult<Option<ToolSpec>> {
    let catalog = crate::record_widget::catalog(rt, admin, res).await;
    if catalog.is_empty() {
        return Ok(None);
    }
    let description = format!(
        "Read the widgets of one of {}, each as typed, exact data (big integers and decimals are strings). \
         Widgets:\n{}",
        res.plural_label(),
        catalog.join("\n")
    );
    Ok(Some(
        tool(
            registered(rt, res.slug(), ToolOp::Widgets)?,
            description,
            &json!({ "type": "object", "properties": {
                "id": key_schema(),
                "names": { "type": "array", "items": { "type": "string" }, "minItems": 1, "description": "Some widgets (all you may see when absent)." },
                "range": { "type": "string", "description": "`today`, `30d`, `mtd`, `qtd`, or `ytd`; widgets that don't offer it use their default." }
            }, "required": ["id"], "additionalProperties": false }),
            read_only(),
        )?
        .with_title(format!("{} widgets", res.label()))
        .with_items_output(false),
    ))
}

/// `{slug}_list_widgets { id?, range?, filters?, q?, view?, trashed? }` (read-only): the
/// list widgets `admin` sees above `res`'s list, listed only when there is one. Synced ones read
/// the list's rows, from the same `filters`, `q`, `view` and `trashed` as `{slug}_list` (`listed`:
/// whether that tool is listed too).
pub(crate) async fn list_widgets_tool(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    admin: &AdminContext,
    availability: &crate::relations::Availability,
    trash: bool,
    listed: bool,
) -> BackroomResult<Option<ToolSpec>> {
    let catalog = crate::list_widget::catalog(rt, admin, res).await;
    if catalog.is_empty() {
        return Ok(None);
    }
    let description = format!(
        "Read the widgets shown above the list of {}, each as typed, exact data (big integers and decimals \
         are strings). Synced widgets read only the records the list's `filters`, `q`, `view` and `trashed` \
         select (as `{}_list` takes them); the others ignore them. Widgets:\n{}",
        res.plural_label(),
        res.slug(),
        catalog.join("\n")
    );
    let mut schema = list_schema(res, admin, availability);
    if let Some(properties) = schema["properties"].as_object_mut() {
        // A widget reads the list's rows, not a page of them, a grouping or a summary.
        for ignored in ["page", "per_page", "sort", "fields", "count", "group_by", "summaries"] {
            properties.remove(ignored);
        }
        // With `{slug}_list` beside it, its `filters` schema is spelled out once, there.
        if listed && properties.contains_key("filters") {
            properties.insert("filters".to_owned(), list_filters_pointer(res.slug()));
        }
        properties.insert(
            "id".to_owned(),
            json!({ "type": "string", "description": "One widget (all you may see when absent)." }),
        );
        properties.insert(
            "range".to_owned(),
            json!({ "type": "string", "description": "`today`, `30d`, `mtd`, `qtd`, or `ytd`; widgets that don't offer it use their default." }),
        );
        if trash {
            properties.insert(
                "trashed".to_owned(),
                json!({ "enum": ["with", "only"], "description": "Synced widgets read records in trash too (`with`), or only them (`only`)." }),
            );
        }
    }
    Ok(Some(
        tool(
            registered(rt, res.slug(), ToolOp::ListWidgets)?,
            description,
            &schema,
            read_only(),
        )?
        .with_title(format!("{} list widgets", res.label()))
        .with_items_output(false),
    ))
}

/// `{slug}_aggregate { measure, by?, over?, range?, top?, filters?, q?, view?, trashed? }`
/// (read-only): one aggregate over the records `{slug}_list` returns for the same list
/// arguments, listed when Explore is open to the caller. The enums are exactly what the caller's
/// gate admits.
pub(crate) async fn aggregate_tool(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    admin: &AdminContext,
    availability: &crate::relations::Availability,
    trash: bool,
    listed: bool,
) -> BackroomResult<Option<ToolSpec>> {
    let Some(ability) = crate::explore::ability(rt, res, admin).await else {
        return Ok(None);
    };
    let payer = admin.impersonator().unwrap_or(&admin.actor);
    let hourly = {
        let panel = rt.explore().settings.hourly(payer.is_human());
        res.aggregates().per_hour.map_or(panel, |own| own.min(panel))
    };
    let slug = res.slug();
    let mut by: Vec<String> = Vec::new();
    let mut dates: Vec<String> = Vec::new();
    for dimension in &ability.dimensions {
        if dimension.kind == crate::wire::manifest::ExploreDimensionKind::Date {
            dates.push(dimension.field.clone());
            for unit in &ability.units {
                if *unit != crate::metric::Bucketing::Hourly || dimension.hourly {
                    by.push(format!(
                        "{}:{}",
                        dimension.field,
                        crate::explore::spec::unit_name(*unit)
                    ));
                }
            }
        } else {
            by.push(dimension.field.clone());
        }
    }
    // A large table takes no all-time range unless it says so.
    let all = ability.ranges.contains(&crate::metric::Range::All);
    let description = format!(
        "Counts, sums, averages, minimums, maximums or distinct counts of {plural}, over the records \
         `{slug}_list` returns for the same `filters`, `q`, `view` \
         and `trashed`. If a metric the `metrics` tool lists for {slug} answers the question, use it instead. \
         Big numbers are strings. {hourly} calls an hour.",
        plural = res.plural_label(),
    );
    let mut schema = list_schema(res, admin, availability);
    if let Some(properties) = schema["properties"].as_object_mut() {
        // An aggregate groups by `by`, not by the list's grouping, and has no summaries.
        for ignored in [
            "page",
            "per_page",
            "sort",
            "fields",
            "count",
            "trashed",
            "group_by",
            "summaries",
        ] {
            properties.remove(ignored);
        }
        if listed && properties.contains_key("filters") {
            properties.insert("filters".to_owned(), list_filters_pointer(slug));
        }
        properties.insert("measure".to_owned(), json!({ "enum": ability.measures }));
        if !by.is_empty() {
            properties.insert(
                "by".to_owned(),
                json!({
                    "type": "array",
                    "maxItems": 2,
                    "uniqueItems": true,
                    "items": { "enum": by },
                    "description": "At most one date (`field:unit`) and one other field."
                }),
            );
        }
        if !dates.is_empty() {
            properties.insert(
                "over".to_owned(),
                json!({
                    "enum": dates,
                    "description": "Date field `range` applies to. Required when `range` is set and `by` has no date field; omit when `by` already has a date field."
                }),
            );
        }
        properties.insert(
            "range".to_owned(),
            json!({
                "type": "string",
                "pattern": "^(today|mtd|qtd|ytd|all|[0-9]{1,3}d)$",
                "description": if all {
                    "`Nd` (1 to 730), `today`, `mtd`, `qtd`, `ytd` or `all` (default `30d` with a date, else `all`)."
                } else {
                    "`Nd` (1 to 730), `today`, `mtd`, `qtd` or `ytd` (default `30d`)."
                }
            }),
        );
        properties.insert(
            "top".to_owned(),
            json!({ "type": "integer", "minimum": 1, "maximum": 20, "description": "Groups of a text field to show." }),
        );
        if trash {
            properties.insert(
                "trashed".to_owned(),
                json!({ "enum": ["with", "only"], "description": "Include records in trash (`with`), or only them (`only`)." }),
            );
        }
    }
    schema["required"] = json!(["measure"]);
    schema["additionalProperties"] = json!(false);
    Ok(Some(
        tool(
            registered(rt, slug, ToolOp::Aggregate)?,
            description,
            &schema,
            read_only(),
        )?
        .with_title(format!("Aggregate {}", res.plural_label().to_lowercase()))
        .with_items_output(false),
    ))
}

/// What a resource tool does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ToolOp {
    Evaluate,
    List,
    Get,
    Create,
    Update,
    Delete,
    Action(&'static str),
    Options,
    /// `{slug}_related`.
    Related,
    /// `{slug}_tab`.
    Tab,
    /// `{slug}_duplicate`: a copy's proposal.
    Duplicate,
    /// `{slug}_attach`.
    Attach,
    /// `{slug}_detach`.
    Detach,
    /// `{slug}_widgets`.
    Widgets,
    /// `{slug}_list_widgets`.
    ListWidgets,
    /// `{slug}_file`.
    File,
    /// `page_{id}_action_{name}_options`, a page action's computed options.
    PageOptions(&'static str),
    /// `{slug}_prefill`: an action's suggested input values for one record.
    Prefill,
    /// `{slug}_aggregate`: one Explore aggregate.
    Aggregate,
    /// `{slug}_reorder`: one row moved in a reorderable list.
    Reorder,
}

impl ToolOp {
    /// Every top-level argument a tool of this kind can take, whoever calls it. Its input schema in
    /// `tools/list` names some of them, depending on the caller and the resource, never another
    /// (`a_listed_schema_names_only_its_arguments` holds every listed tool to this). The call refuses
    /// a key outside the set (`422`, "Unknown argument.") before it reads any, without looking at
    /// the caller or the other tools, and leaves a key inside it to the call's own checks, which
    /// refuse one the caller may not use as before (`trashed` without trash access is `403`).
    /// `None` for a create or an update: their other arguments are the record's data, which the
    /// write checks field by field.
    pub(crate) fn arguments(self) -> Option<&'static [&'static str]> {
        Some(match self {
            Self::List => &[
                "page",
                "per_page",
                "filters",
                "q",
                "sort",
                "count",
                "fields",
                "view",
                "trashed",
                "group_by",
                "summaries",
                "cursor",
            ],
            Self::Get => &["id", "fields", "trashed"],
            Self::Evaluate => &["data", "id", EXPECTED_VERSION],
            Self::Create | Self::Update => return None,
            Self::Delete => &["id", EXPECTED_VERSION, "dry_run", "idempotency_key", "reason"],
            Self::Reorder => &["id", "after", "before", EXPECTED_VERSION],
            Self::Action(_) => &[
                "target_ids",
                "target_query",
                "input",
                "idempotency_key",
                "dry_run",
                "expected_versions",
                "reason",
            ],
            Self::Options | Self::PageOptions(_) => &[
                "field", "filter", "action", "input", "purpose", "q", "limit", "id", "with", "key",
            ],
            Self::Related => &["id", "relation", "page", "per_page", "q", "sort", "fields", "filters"],
            Self::Tab => &["id", "tab", "page", "per_page", "q", "sort", "fields", "filters"],
            Self::Duplicate => &["id"],
            Self::Attach | Self::Detach => &["id", "relation", "ids", "idempotency_key", "dry_run", "reason"],
            Self::Widgets => &["id", "names", "range"],
            Self::ListWidgets => &["id", "range", "filters", "q", "view", "trashed"],
            Self::File => &["id", "field", "trashed"],
            Self::Prefill => &["action", "id"],
            Self::Aggregate => &[
                "measure", "by", "over", "range", "top", "filters", "q", "view", "trashed",
            ],
        })
    }

    /// `422` for a key in `args` outside [`ToolOp::arguments`].
    pub(crate) fn check_arguments(self, args: &JsonObject) -> BackroomResult<()> {
        match self.arguments() {
            Some(known) => only_arguments(args, known),
            None => Ok(()),
        }
    }
}

/// Every tool name `res` can produce (for the operations its store supports), whoever asks: the catalog for exact dispatch and for the
/// boot-time collision check.
pub(crate) fn tool_names(res: &dyn ErasedResource) -> Vec<(String, ToolOp)> {
    // A page's action owner has its action tools only.
    if let Some(page) = res.page_owner() {
        let mut names = Vec::new();
        for action in res.actions() {
            let name = page_action_tool(page, action.name());
            if !action.option_inputs().is_empty() {
                names.push((format!("{name}_options"), ToolOp::PageOptions(action.name())));
            }
            names.push((name, ToolOp::Action(action.name())));
        }
        return names;
    }
    let slug = res.slug();
    let capabilities = res.store().capabilities();
    let mut names = vec![
        (format!("{slug}_list"), ToolOp::List),
        (format!("{slug}_get"), ToolOp::Get),
    ];
    for (supported, suffix, op) in [
        (enforce::evaluate::declared(res), "evaluate", ToolOp::Evaluate),
        (capabilities.create, "create", ToolOp::Create),
        (capabilities.update, "update", ToolOp::Update),
        (capabilities.delete, "delete", ToolOp::Delete),
    ] {
        if supported {
            names.push((format!("{slug}_{suffix}"), op));
        }
    }
    if capabilities.create && res.duplicate().is_some() {
        names.push((format!("{slug}_duplicate"), ToolOp::Duplicate));
    }
    if capabilities.update && res.reorder().is_some() {
        names.push((format!("{slug}_reorder"), ToolOp::Reorder));
    }
    let many = res
        .fields()
        .iter()
        .any(|field| matches!(field.kind, crate::schema::FieldType::Many(_)));
    if many
        || res.fields().iter().any(|field| field.relation().is_some())
        // A field or a list filter with an option provider.
        || res.fields().iter().any(|field| field.options_with.is_some())
        || res.named_filters().iter().any(|def| def.options_with.is_some())
        || res
            .actions()
            .iter()
            .any(|action| action.builtin().is_none() && !action.option_inputs().is_empty())
    {
        names.push((format!("{slug}_options"), ToolOp::Options));
    }
    if res
        .actions()
        .iter()
        .any(|action| action.has_prefill() && action.builtin().is_none() && action.target() != ActionTarget::Standalone)
    {
        names.push((format!("{slug}_prefill"), ToolOp::Prefill));
    }
    if many {
        names.push((format!("{slug}_related"), ToolOp::Related));
    }
    if !res.related().is_empty() {
        names.push((format!("{slug}_tab"), ToolOp::Tab));
    }
    if !res.record_widgets().is_empty() {
        names.push((format!("{slug}_widgets"), ToolOp::Widgets));
    }
    if !res.list_widgets().is_empty() {
        names.push((format!("{slug}_list_widgets"), ToolOp::ListWidgets));
    }
    if crate::explore::gate::offered(res) {
        names.push((format!("{slug}_aggregate"), ToolOp::Aggregate));
    }
    if res
        .fields()
        .iter()
        .any(|field| matches!(field.kind, crate::schema::FieldType::File(_)))
    {
        names.push((format!("{slug}_file"), ToolOp::File));
    }
    names.extend(
        res.actions()
            .iter()
            .filter(|action| !is_relation_builtin(action.as_ref()))
            .map(|action| (action_tool_name(slug, action.as_ref()), ToolOp::Action(action.name()))),
    );
    // One tool per direction for every relation built-in.
    if res.actions().iter().any(|action| is_relation_builtin(action.as_ref())) {
        names.push((format!("{slug}_attach"), ToolOp::Attach));
        names.push((format!("{slug}_detach"), ToolOp::Detach));
    }
    names
}

/// What a tool's description says when every call would need the owner's confirmation on a
/// panel that can't take one.
const CALLS_REFUSED: &str = "Calls are refused: this needs your owner's confirmation, which this panel can't take.";

/// What a delete tool's description says when every call would need the owner's confirmation and
/// the resource's store can't hold the request.
const DELETES_REFUSED: &str =
    "Calls are refused: this needs your owner's confirmation, which a delete on this resource can't wait for.";

/// Whether `admin`'s calls of `action` need its owner's confirmation on a panel that can't take
/// one (so they are refused).
fn unconfirmable(rt: &PanelRuntime, admin: &AdminContext, action: &dyn crate::action::ErasedAction) -> bool {
    !crate::approvals::takes_confirmations(rt)
        && crate::approvals::confirmation_owner(
            &crate::approvals::approval_for(action, admin),
            &admin.actor,
            action.side_effect(),
        )
        .is_some()
}

/// Whether a call of `action` by `admin` may wait for a person: an approval its policy asks for, the
/// confirmation of the person the actor acts for, or an import whose size may need an approval (its
/// own policy says none, because the check's counts decide).
fn may_wait(admin: &AdminContext, action: &dyn crate::action::ErasedAction) -> bool {
    let policy = crate::approvals::approval_for(action, admin);
    policy != crate::action::ApprovalPolicy::None
        || crate::approvals::confirmation_owner(&policy, &admin.actor, action.side_effect()).is_some()
        || (action.import_stage() == Some(crate::import::ImportStage::Commit) && action.may_require_approval())
}

/// `description` with `sentence` after it.
fn with_sentence(mut description: String, sentence: &str) -> String {
    if !description.is_empty() {
        description.push(' ');
    }
    description.push_str(sentence);
    description
}

/// Whether `action` is a relation built-in (`@attach.<rel>` / `@detach.<rel>`).
pub(crate) fn is_relation_builtin(action: &dyn crate::action::ErasedAction) -> bool {
    crate::relations::builtin::relation_of(action.builtin()).is_some()
}

/// `{slug}_attach` / `{slug}_detach`: `relation` names the many field among those whose
/// built-in is available to `admin`; listed only when one is. A detach tool is destructive when
/// any of its relations' join rows hold data.
pub(crate) async fn relation_builtin_tools_traced<T: Trace>(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    admin: &AdminContext,
    sink: &mut impl FnMut(ToolOp, bool, T),
) -> BackroomResult<Vec<ToolSpec>> {
    let slug = res.slug();
    let mut tools = Vec::new();
    for attach in [true, false] {
        let (verb, op, title, description, preposition) = if attach {
            (
                "attach",
                ToolOp::Attach,
                "Attach",
                "Links records to a many field of one record",
                "to",
            )
        } else {
            (
                "detach",
                ToolOp::Detach,
                "Detach",
                "Unlinks records from a many field of one record",
                "from",
            )
        };
        let mut relations = Vec::new();
        // The relations whose calls need the owner's confirmation the panel can't take.
        let mut refused = Vec::new();
        let mut destructive = false;
        let mut waits = false;
        let mut trace = T::default();
        let mut any = false;
        for action in res.actions() {
            let relation = match action.builtin().map(|builtin| builtin.op) {
                Some(crate::lifecycle::BuiltinOp::Attach { relation }) if attach => relation,
                Some(crate::lifecycle::BuiltinOp::Detach { relation }) if !attach => relation,
                _ => continue,
            };
            any = true;
            let mut available = T::default();
            let runs = crate::approvals::action_available_traced(res, action.as_ref(), admin, &mut available)
                .await
                .available;
            trace.absorb(&available, false);
            if !runs {
                continue;
            }
            destructive |= action.side_effect() == SideEffect::Destructive;
            waits |= may_wait(admin, action.as_ref());
            if unconfirmable(rt, admin, action.as_ref()) {
                refused.push(relation);
            }
            relations.push(relation);
        }
        if relations.is_empty() {
            if any {
                trace.decides(CheckKind::Tool, Verdict::Denied, || {
                    format!("no `{verb}` built-in is available to the actor")
                });
                sink(op, false, trace);
            }
            continue;
        }
        trace.check(CheckKind::Tool, Verdict::Allowed, || {
            format!("`{verb}` reaches {}", relations.join(", "))
        });
        sink(op, true, trace);
        let schema = json!({
            "type": "object",
            "properties": {
                "id": key_schema(),
                "relation": {
                    "type": "string",
                    "enum": relations,
                    "description": format!("The many field to {verb} {preposition}.")
                },
                "ids": {
                    "type": "array",
                    "items": { "type": ["integer", "string"] },
                    "minItems": 1,
                    "maxItems": crate::relations::builtin::MAX_IDS,
                    "description": format!(
                        "Keys of the related records to {verb} (`{slug}_options` lists them with `field` and `purpose: attach`)."
                    )
                },
                "idempotency_key": { "type": "string", "minLength": 1, "maxLength": 128 },
                "dry_run": dry_run_schema()
            },
            "required": ["id", "relation", "ids"],
            "additionalProperties": false
        });
        let schema = if waits { with_reason(schema) } else { schema };
        let effect = if destructive {
            SideEffect::Destructive
        } else {
            SideEffect::Mutating
        };
        let description = format!("{description} of {}.", res.plural_label());
        let description = if refused.is_empty() {
            description
        } else if refused.len() == relations.len() {
            with_sentence(description, CALLS_REFUSED)
        } else {
            let names = refused
                .iter()
                .map(|name| format!("`{name}`"))
                .collect::<Vec<_>>()
                .join(", ");
            let gerund = if attach { "Attaching" } else { "Detaching" };
            with_sentence(
                description,
                &format!(
                    "{gerund} {names} is refused: this needs your owner's confirmation, which this panel can't take."
                ),
            )
        };
        tools.push(
            tool(registered(rt, slug, op)?, description, &schema, annotations_for(effect))?
                .with_title(format!("{title} related records of {}", res.label().to_lowercase()))
                .with_arbitrary_key(),
        );
    }
    Ok(tools)
}

/// Whether `{slug}_create` takes an `idempotency_key` argument: only on a store that claims the
/// key in the record's own transaction, and not where the record has a field of that name.
pub(crate) fn takes_create_key(res: &dyn ErasedResource) -> bool {
    res.atomic_store().is_some() && res.field("idempotency_key").is_none()
}

/// The name the panel's tool registry gives `owner`'s tool for `op`. A listed tool always has one:
/// the listing offers a subset of the operations the registry was built from.
pub(crate) fn registered(rt: &PanelRuntime, owner: &str, op: ToolOp) -> BackroomResult<String> {
    rt.tools()
        .name(owner, op)
        .map(str::to_owned)
        .ok_or_else(|| BackroomError::Internal(format!("`{owner}` has no tool for {op:?}")))
}

/// A page action's tool, `page_{page_id}_action_{name}` (the one mapper for listing,
/// calls, `pages_list`, options and narrowing).
pub(crate) fn page_action_tool(page: &str, action: &str) -> String {
    format!("page_{page}_action_{action}")
}

/// The tools of page `owner`'s actions available to `admin`: one per action, and an
/// options tool for an action with computed option inputs.
pub(crate) async fn page_action_tools(
    rt: &PanelRuntime,
    owner: &dyn ErasedResource,
    admin: &AdminContext,
    tools: &mut Vec<ToolSpec>,
) -> BackroomResult<()> {
    page_action_tools_traced::<NoTrace>(rt, owner, admin, tools, &mut |_, _, _| {}).await
}

/// [`page_action_tools`], handing `sink` each action tool's (and options tool's) gate.
pub(crate) async fn page_action_tools_traced<T: Trace>(
    rt: &PanelRuntime,
    owner: &dyn ErasedResource,
    admin: &AdminContext,
    tools: &mut Vec<ToolSpec>,
    sink: &mut impl FnMut(ToolOp, bool, T),
) -> BackroomResult<()> {
    if owner.page_owner().is_none() {
        return Ok(());
    }
    for action in owner.actions() {
        let mut trace = T::default();
        let input = match action.input_schema() {
            Ok(input) => input,
            Err(error) => {
                trace.decides(CheckKind::Input, Verdict::Denied, || {
                    format!("`{}`'s input schema is invalid: {error}", action.name())
                });
                if !action.option_inputs().is_empty() {
                    sink(ToolOp::PageOptions(action.name()), false, trace.clone());
                }
                sink(ToolOp::Action(action.name()), false, trace);
                continue;
            }
        };
        let available = crate::approvals::action_available_traced(owner, action.as_ref(), admin, &mut trace)
            .await
            .available;
        if !action.option_inputs().is_empty() {
            let mut options = trace.clone();
            options.check(CheckKind::Declaration, Verdict::Allowed, || {
                format!("`{}` has option inputs", action.name())
            });
            sink(ToolOp::PageOptions(action.name()), available, options);
        }
        sink(ToolOp::Action(action.name()), available, trace);
        if !available {
            continue;
        }
        let name = registered(rt, owner.slug(), ToolOp::Action(action.name()))?;
        let description = match action.confirm_text() {
            Some(confirm) if action.description().is_empty() => confirm.to_owned(),
            Some(confirm) => format!("{} {confirm}", action.description()),
            None => action.description().to_owned(),
        };
        let description = if unconfirmable(rt, admin, action.as_ref()) {
            with_sentence(description, CALLS_REFUSED)
        } else {
            description
        };
        let input = crate::action_when::project(action.as_ref(), input, admin);
        let input = with_option_notes(&input, &format!("{name}_options"), action.as_ref());
        let input = crate::files::action_upload::with_owner(input, owner.slug(), action.as_ref());
        let schema = action_tool_schema(&input, ActionTarget::Standalone, None);
        let schema = if may_wait(admin, action.as_ref()) {
            with_reason(schema)
        } else {
            schema
        };
        let mut spec = tool(
            name.clone(),
            description,
            &schema,
            annotations_for(action.side_effect()),
        )?
        .with_title(action.label());
        spec.output_schema = Some(outcome_output_schema());
        // A page action takes any key its caller makes up, as a resource's own actions do.
        tools.push(spec.with_arbitrary_key());
        if !action.option_inputs().is_empty() {
            let mut options = tool(
                registered(rt, owner.slug(), ToolOp::PageOptions(action.name()))?,
                format!("The values the inputs of action `{}` take.", action.name()),
                &json!({ "type": "object", "properties": {
                    "action": { "type": "string", "enum": [action.name()] },
                    "input": { "type": "string", "enum": action.option_inputs() },
                    "q": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": crate::approvals::MAX_OPTIONS_LIMIT }
                }, "required": ["action", "input"], "additionalProperties": false }),
                read_only(),
            )?
            .with_title(format!("{} options", action.label()));
            options.output_schema = Some(json!({
                "type": "object",
                "properties": {
                    "data": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": { "value": {}, "label": {} },
                            "required": ["value", "label"]
                        }
                    }
                },
                "required": ["data"]
            }));
            tools.push(options);
        }
    }
    Ok(())
}

/// An action's tool: `{slug}_action_{name}`, or `{slug}_restore` / `{slug}_force_delete` for the
/// built-ins (never `{slug}_action_@…`).
pub(crate) fn action_tool_name(slug: &str, action: &dyn crate::action::ErasedAction) -> String {
    match action.builtin() {
        Some(_) => format!("{slug}_{}", action.name().trim_start_matches('@')),
        // The kernel's import actions: `{slug}_import_check`, `{slug}_import`.
        None if action.import_stage().is_some() => format!("{slug}_{}", action.name().trim_start_matches('@')),
        None => format!("{slug}_action_{}", action.name()),
    }
}

/// The `dry_run` argument of a create, update or delete tool.
fn dry_run_schema() -> Value {
    json!({
        "type": "boolean",
        "description": "true: only say what it would write."
    })
}

/// Each inline field of `schema` (a `{slug}_create` or `{slug}_update` body) as the actor writes
/// it on `op`: its rows' own schema, or nothing when the actor doesn't read it.
async fn put_inline_schemas(
    rt: &PanelRuntime,
    admin: &AdminContext,
    res: &dyn ErasedResource,
    op: WriteOp,
    schema: &mut Value,
) {
    for field in res
        .fields()
        .iter()
        .filter(|field| matches!(field.kind, crate::schema::FieldType::Inline(_)))
    {
        let Some(properties) = schema["properties"].as_object_mut() else {
            return;
        };
        if !properties.contains_key(&field.name) {
            continue;
        }
        match enforce::inline_tool_schema(rt, admin, res, field, op).await {
            Some(inline) => {
                properties.insert(field.name.clone(), inline);
            }
            None => {
                properties.remove(&field.name);
                if let Some(required) = schema["required"].as_array_mut() {
                    required.retain(|name| name != field.name.as_str());
                }
            }
        }
    }
}

/// Whether `op` is authorized for a tool, absorbing its trace (controlling when refused).
async fn authorized<T: Trace>(res: &dyn ErasedResource, admin: &AdminContext, op: Op, trace: &mut T) -> bool {
    let mut sub = T::default();
    let granted = enforce::authorize_traced(res, admin, op, false, &mut sub).await.is_ok();
    trace.absorb(&sub, !granted);
    granted
}

/// A tool its own builder lists or leaves out: one check with the builder's answer.
fn built<T: Trace>(sink: &mut impl FnMut(ToolOp, bool, T), op: ToolOp, listed: bool) {
    let mut trace = T::default();
    if listed {
        trace.check(CheckKind::Tool, Verdict::Allowed, || {
            "its builder lists it for the actor".to_owned()
        });
    } else {
        trace.decides(CheckKind::Tool, Verdict::Denied, || {
            match op {
                ToolOp::Options => "no field of this resource offers options to the actor",
                ToolOp::Related => "no related list is published to the actor",
                ToolOp::Tab => "no tab is published to the actor",
                ToolOp::Widgets => "no record widget is discoverable to the actor",
                ToolOp::ListWidgets => "no list widget is visible to the actor",
                ToolOp::Aggregate => "aggregates are off for the actor",
                ToolOp::File => "no file field is readable to the actor",
                _ => "its builder leaves it out for the actor",
            }
            .to_owned()
        });
    }
    sink(op, listed, trace);
}
