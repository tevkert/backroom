//! The panel's tool listing for one actor.

use super::*;

/// The tools `admin` may use. Descriptions are static strings, never row data.
///
/// Under `narrowing`, nothing is asked about a tool it leaves out: a resource outside
/// the chosen ones, a panel-wide tool under `.resources(..)`, a writing panel tool under
/// `.read_only()`. The rest is narrowed after ([`Narrowing::list`]).
pub(crate) async fn list(
    rt: &PanelRuntime,
    admin: &AdminContext,
    narrowing: &Narrowing,
) -> BackroomResult<Vec<ToolSpec>> {
    let admin = &admin.fresh_form();
    let chosen = narrowing.chosen().is_some();
    let ceiling = narrowing.is_read_only();
    let build = async {
        let mut tools = Vec::new();
        let mut can_list = false;
        let mut has_metrics = false;
        for res in rt.resources().iter().filter(|res| narrowing.keeps(res.slug())) {
            can_list |= resource_tools(rt, res.as_ref(), admin, &mut tools).await?;
            has_metrics |= !crate::metric::visible(res.as_ref(), admin).await.is_empty();
        }
        // The pages' own actions (narrowed out unless `page.{id}` is named).
        for owner in rt.page_owners().iter().filter(|owner| narrowing.keeps(owner.slug())) {
            page_action_tools(rt, owner.as_ref(), admin, &mut tools).await?;
        }
        if has_metrics {
            tools.push(
                tool(
                    "metrics".into(),
                    "Read a resource's metrics: counts, sums, averages, trends, and partitions, inside your list scope. \
                     Numbers are exact: big integers and decimals are strings."
                        .into(),
                    &json!({ "type": "object", "properties": {
                        "resource": { "type": "string", "description": "The resource's slug." },
                        "name": { "type": "string", "description": "One metric's exact name. Omit to read every metric you may see on the resource; don't guess names." },
                        "range": { "type": "string", "description": "`today`, `30d`, `mtd`, `qtd`, `ytd`, or `all`." },
                        // The resource's synced metrics read the list these select.
                        "filters": { "type": "object", "description": "The list's filters, as `{resource}_list` takes them; only the resource's list-synced metrics read them." },
                        "q": { "type": "string", "description": "The list's search; only list-synced metrics read it." },
                        "view": { "type": "string", "description": "The list's view; only list-synced metrics read it." },
                        "trashed": { "enum": ["with", "only"], "description": "The list's trash mode; only list-synced metrics read it." }
                    }, "required": ["resource"], "additionalProperties": false }),
                    read_only(),
                )?
                .with_title("Metrics")
                .with_items_output(false),
            );
        }
        if !chosen {
            let catalog = crate::widget::catalog(rt, admin).await?;
            if !catalog.is_empty() {
                let filters = crate::widget::filters_manifest(rt, admin, &[crate::widget::Board::dashboard(rt)])
                    .await
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                tools.push(widgets_tool(&catalog, &filters)?);
            }
        }
        // The page tools.
        if !chosen && crate::pages::any_visible(rt, admin).await {
            tools.push(
                tool(
                    PAGES_LIST.into(),
                    "List the pages you may see: their items (as the `widgets` tool lists them), board filters, header action tools, and record sections with their update schemas. A page's tabs may hold more actions: `pages_get` lists them all.".into(),
                    &json!({ "type": "object", "properties": {}, "additionalProperties": false }),
                    read_only(),
                )?
                .with_title("Pages"),
            );
            tools.push(
                tool(
                    PAGES_GET.into(),
                    "Read one page: its items (typed, exact data, as `widgets` resolves them; an item in a tab names its `tab`), its board filters, each record section's data, opaque `version` and `editable`, and `actions`: every action of the page, those in its tabs included, with the tool that runs it.".into(),
                    &json!({ "type": "object", "properties": {
                        "id": { "type": "string", "description": "The page's id." },
                        "items": { "type": "array", "items": { "type": "string" }, "minItems": 1, "description": "Some items (all you may see when absent)." },
                        "range": { "type": "string", "description": "One of an item's ranges, such as `today`, `7d`, `30d`, `mtd`, `qtd` or `ytd`; items that don't offer it use their default. An item bound to the page's dates filter reads `filters` instead." },
                        "filters": { "type": "object", "additionalProperties": { "anyOf": [{ "type": "string" }, { "type": "array", "items": { "type": "string" } }, { "type": "null" }] }, "description": "Board filter values by name, flat, as the page's `filters` lists them, such as `{\"period\": \"7d\", \"status\": [\"refunded\"]}`: a dates filter takes one of its `presets` (`today`, `7d`, `30d`, `90d`, `mtd`, `qtd`, `ytd`), any `<n>d`, or `YYYY-MM-DD..YYYY-MM-DD`; a select an option value (an array for a multiple select). Absent uses the default; `null`, `\"\"` or `[]` clears it." },
                        "fresh": { "type": "boolean", "description": "Recompute a cached item (only with exactly one item)." },
                        "format": { "enum": ["json", "csv"], "description": "`csv`: one table item (alone in `items`) whose data has `export_csv`, also as CSV text in `csv`." }
                    }, "required": ["id"], "additionalProperties": false }),
                    read_only(),
                )?
                .with_title("Get page"),
            );
        }
        if !chosen && !ceiling && crate::pages::any_updatable(rt, admin).await {
            tools.push(
                tool(
                    PAGES_UPDATE.into(),
                    "Update a page's record section: `data` as the section's `update_schema`, with the section's `version` from `pages_get` as `expected_version`.".into(),
                    &json!({ "type": "object", "properties": {
                        "id": { "type": "string", "description": "The page's id." },
                        "section": { "type": "string", "description": "The section's id." },
                        "data": { "type": "object", "description": "The changed fields." },
                        "expected_version": { "type": "string", "description": "The section's `version` from `pages_get`." }
                    }, "required": ["id", "section", "data", "expected_version"], "additionalProperties": false }),
                    annotations_for(SideEffect::Mutating),
                )?
                .with_title("Update page section"),
            );
        }
        // `uploads_create`, listed to actors who can upload to some file field.
        if !ceiling && Box::pin(crate::files::can_upload_where(rt, admin, |slug| narrowing.keeps(slug))).await {
            tools.push(uploads_create_tool(rt)?);
        }
        if can_list {
            tools.push(tool(
                "search".into(),
                if narrowing.chosen().is_some() {
                    "Search the selected resources you can list, by their searchable fields. The panel may hold others."
                } else {
                    "Search records across every resource you can list, by their searchable fields."
                }
                .into(),
                &json!({ "type": "object", "properties": {
                    "q": { "type": "string", "minLength": 2 },
                    "limit": { "type": "integer", "minimum": 1, "maximum": enforce::SEARCH_MAX_LIMIT, "description": "Hits per resource." }
                }, "required": ["q"], "additionalProperties": false }),
                read_only(),
            )?.with_title("Search"));
        }
        tools.push(tool(
            "approvals_list".into(),
            // Only a person sees requests other than their own: an agent told less would take its own
            // for the whole inbox.
            if admin.actor.is_human() {
                "List the approval requests you can see."
            } else {
                "List the approval requests you made yourself, never the whole Approvals inbox: requests of other \
                 people and agents may wait there too, and you can't see or count them."
            }
            .into(),
            &json!({ "type": "object", "properties": {
                "status": { "type": "string", "enum": ["pending", "executed", "approved", "rejected", "expired", "stale", "withdrawn", "failed"] },
                "resource": { "type": "string", "description": "Only requests on this resource (its slug)." },
                "record": { "type": ["string", "integer"], "description": "Only requests whose targets include this record of `resource`." },
                "limit": { "type": "integer", "minimum": 1, "maximum": 200 }
            }, "additionalProperties": false }),
            read_only(),
        )?.with_title("Approvals"));
        tools.push(tool(
            "approvals_get".into(),
            "Get one approval request you can see.".into(),
            &json!({ "type": "object", "properties": { "id": { "type": "string" } }, "required": ["id"], "additionalProperties": false }),
            read_only(),
        )?);
        if let Some(tool) = tools.last_mut() {
            *tool = tool.clone().with_title("Approval");
        }
        // Not to a caller that may not write, as `runs_cancel`; a request can outlive its action,
        // so it doesn't depend on what the panel's actions need now.
        if !ceiling && !admin.actor.is_read_only() {
            tools.push(
                tool(
                    "approvals_withdraw".into(),
                    "Take back your own pending approval request, so nobody can approve it.".into(),
                    &json!({ "type": "object", "properties": {
                        "id": { "type": "string", "description": "The request's ID (`approval_id` of a pending receipt)." }
                    }, "required": ["id"], "additionalProperties": false }),
                    ToolHints::new()
                        .read_only(false)
                        .destructive(false)
                        .idempotent(false),
                )?
                .with_title("Withdraw request"),
            );
        }
        if crate::audit::ensure_can_read(rt, &admin.actor).is_ok() {
            // A page with its own actions is a filter value too.
            let slugs: Vec<&str> = rt
                .resources()
                .iter()
                .chain(rt.page_owners())
                .map(|res| res.slug())
                .collect();
            tools.push(
                tool(
                    "audit_list".into(),
                    "Read the audit log: who did what, through which surface, and what was refused.".into(),
                    &audit_list_schema(&slugs),
                    read_only(),
                )?
                .with_title("Audit log"),
            );
        }
        if has_queued_actions(rt, |slug| narrowing.keeps(slug)) {
            // A read-only actor can't cancel, so `runs_cancel` isn't listed to it.
            let read_only = admin.actor.is_read_only();
            tools.extend(
                run_tools()?
                    .into_iter()
                    .filter(|tool| !(read_only && tool.name == "runs_cancel")),
            );
        }
        if let Some(opt_in) = rt
            .agent_notifications()
            .filter(|_| !chosen && !ceiling && crate::notify::may_send(rt, &admin.actor))
        {
            tools.push(notify_tool(opt_in)?);
        }
        tools.push(
            tool(
                "whoami".into(),
                "Your actor, roles, token expiry, and request limits. Row caps are per resource: see \
                 `totals.cap` and `export_limit` in each `{slug}_list` description. `guardrails`: your \
                 trip and budget use."
                    .into(),
                &json!({ "type": "object", "properties": {}, "additionalProperties": false }),
                read_only(),
            )?
            .with_title("Who am I"),
        );
        for tool in &mut tools {
            let schema = match tool.name.as_str() {
                "approvals_list" => {
                    json!({ "type": "object", "properties": { "data": { "type": "array" } }, "required": ["data"] })
                }
                "approvals_get" | "approvals_withdraw" => {
                    json!({ "type": "object", "properties": { "data": { "type": "object" } }, "required": ["data"] })
                }
                "audit_list" => json!({
                    "type": "object",
                    "properties": { "data": { "type": "array" }, "page": { "type": "integer" }, "per_page": { "type": "integer" } },
                    "required": ["data"]
                }),
                "whoami" => json!({
                    "type": "object",
                    "properties": {
                        "actor": {
                            "type": "object",
                            "properties": {
                                "access_mode": { "enum": ["read_only", "standard", "full"] },
                                "on_behalf_of": { "type": ["string", "null"] }
                            }
                        },
                        "token": { "type": ["object", "null"] },
                        "limits": { "type": "object" },
                        "guardrails": { "type": "object" }
                    },
                    "required": ["actor", "token", "limits"]
                }),
                "runs_get" => json!({
                    "type": "object",
                    "properties": { "data": run_view_schema() },
                    "required": ["data"]
                }),
                // `runs_get` is listed beside these and spells the run out once.
                "runs_cancel" => json!({
                    "type": "object",
                    "properties": { "data": run_pointer_schema("The run, shaped as `runs_get` returns its `data`.") },
                    "required": ["data"]
                }),
                "notify" => json!({
                    "type": "object",
                    "properties": {
                        "data": {
                            "type": "object",
                            "properties": { "id": { "type": "string" } },
                            "required": ["id"]
                        }
                    },
                    "required": ["data"]
                }),
                "runs_list" => json!({
                    "type": "object",
                    "properties": {
                        "data": {
                            "type": "array",
                            "items": run_pointer_schema("A run, shaped as `runs_get` returns its `data` without its result.")
                        },
                        "page": { "type": "integer" },
                        "per_page": { "type": "integer" },
                        "has_more": { "type": "boolean" }
                    },
                    "required": ["data", "page", "per_page", "has_more"]
                }),
                _ => continue,
            };
            if let Value::Object(schema) = schema {
                tool.output_schema = Some(Value::Object(schema));
            }
        }
        BackroomResult::Ok(tools)
    };
    build.await
}

/// The `widgets` tool: the dashboard items `catalog` lists (non-empty).
pub(crate) fn widgets_tool(catalog: &[String], filters: &[Value]) -> BackroomResult<ToolSpec> {
    let mut description = format!(
        "Read dashboard widgets and metrics you may see, each as typed, exact data (big integers and \
         exact decimals are strings; computed averages may be numbers); an item's `kind` is `widget` or \
         `metric`. Items:\n{}",
        catalog.join("\n")
    );
    if !filters.is_empty() {
        description.push_str(&format!(
            "\nBoard filters (pass them flat in `filters`, such as `{{\"status\": [\"refunded\"], \"period\": \"7d\"}}`; \
             the items that read a filter list it in their `filters`):\n{}",
            filters.iter().map(board_filter_line).collect::<Vec<_>>().join("\n")
        ));
    }
    Ok(tool(
        "widgets".into(),
        description,
        &json!({ "type": "object", "properties": {
            "ids": { "type": "array", "items": { "type": "string" }, "minItems": 1, "description": "Some items (all you may see when absent)." },
            "range": { "type": "string", "description": "One of an item's ranges, such as `today`, `7d`, `30d`, `mtd`, `qtd` or `ytd`; items that don't offer it use their default. An item bound to the dates filter reads `filters` instead." },
            "filters": { "type": "object", "additionalProperties": { "anyOf": [{ "type": "string" }, { "type": "array", "items": { "type": "string" } }, { "type": "null" }] }, "description": "Board filter values by name, flat (not `{\"status\": {\"in\": ..}}` as list filters take them): a dates filter takes `today`, `7d`, `30d`, `90d`, `mtd`, `qtd`, `ytd`, any `<n>d`, or `YYYY-MM-DD..YYYY-MM-DD`; a select an option value (an array for a multiple select). Absent uses the default; `null`, `\"\"` or `[]` clears it." },
            "fresh": { "type": "boolean", "description": "Recompute a cached item (only with exactly one item)." },
            "format": { "enum": ["json", "csv"], "description": "`csv`: one table item (alone in `ids`) whose data has `export_csv`, also as CSV text in `csv`." }
        }, "additionalProperties": false }),
        read_only(),
    )?
    .with_title("Dashboard widgets")
    .with_items_output(true))
}

/// One board filter as the `widgets` description lists it: its name, kind, values and default.
pub(crate) fn board_filter_line(filter: &Value) -> String {
    let name = filter["name"].as_str().unwrap_or_default();
    let values = match &filter["options"] {
        Value::Array(options) if !options.is_empty() => options
            .iter()
            .filter_map(|option| option["value"].as_str())
            .collect::<Vec<_>>()
            .join(" | "),
        Value::String(_) => "the values its options list".to_owned(),
        _ => filter["presets"]
            .as_array()
            .map(|presets| {
                let mut values: Vec<&str> = presets.iter().filter_map(Value::as_str).collect();
                values.push("YYYY-MM-DD..YYYY-MM-DD");
                values.join(" | ")
            })
            .unwrap_or_default(),
    };
    let kind = match (filter["kind"].as_str(), filter["multiple"] == true) {
        (Some("dates"), _) => "dates",
        (_, true) => "multi-select, an array",
        _ => "select",
    };
    let default = match &filter["default"] {
        Value::Null => String::new(),
        Value::String(text) => format!("; default `{text}`"),
        other => format!("; default `{other}`"),
    };
    format!("- `{name}` ({kind}): {values}{default}")
}

/// Whether any resource, or any page's own actions, has a queued action: the run
/// tools are listed only then.
pub(crate) fn has_queued_actions(rt: &PanelRuntime, keeps: impl Fn(&str) -> bool) -> bool {
    rt.resources()
        .iter()
        .chain(rt.page_owners())
        .filter(|res| keeps(res.slug()))
        .any(|res| {
            res.actions()
                .iter()
                .any(|action| action.builtin().is_none() && action.queue().is_some())
        })
}

/// `runs_get`, `runs_list` and `runs_cancel`.
pub(crate) fn run_tools() -> BackroomResult<Vec<ToolSpec>> {
    let id = json!({ "type": "string", "description": "The run's ID (`run_id` of a queued receipt)." });
    Ok(vec![
        tool(
            "runs_get".into(),
            "Get one run you can see: its status, progress, and (for its requester) its result. With \
             `wait_seconds`, waits until its status, progress or note changes, at most that long; a run \
             that ended comes back at once. A run is waiting while `queued` or `running`, and has ended \
             as `succeeded`, `failed`, `cancelled`, `denied` or `stale`. A `succeeded` run can still have \
             failed or skipped targets: check `progress.failed` and `outcomes.failed`. A run's file is at \
             `result.download.url` (an HTTP GET with this token)."
                .into(),
            &json!({ "type": "object", "properties": {
                "id": id,
                "wait_seconds": { "type": "integer", "minimum": 0, "maximum": MAX_WAIT_SECONDS }
            }, "required": ["id"], "additionalProperties": false }),
            read_only(),
        )?
        .with_title("Run"),
        tool(
            "runs_list".into(),
            "List runs, newest first: yours (`mine`, the default) or every run you can see (`visible`). \
             Lists carry no results; `runs_get` shows one."
                .into(),
            &json!({ "type": "object", "properties": {
                "scope": { "type": "string", "enum": ["mine", "visible"] },
                "status": {
                    "type": "string",
                    "description": "`active`, `done`, or one status: `queued`, `running`, `succeeded`, `failed`, `cancelled`, `denied`, `stale`."
                },
                "resource": { "type": "string", "description": "Only runs on this resource (its slug)." },
                "page": { "type": "integer", "minimum": 1 },
                "per_page": { "type": "integer", "minimum": 1, "maximum": 100 }
            }, "additionalProperties": false }),
            read_only(),
        )?
        .with_title("Runs"),
        tool(
            "runs_cancel".into(),
            "Cancel a run: one that waits ends at once, a running one at its next checkpoint.".into(),
            &json!({ "type": "object", "properties": { "id": id }, "required": ["id"], "additionalProperties": false }),
            ToolHints::new()
                .read_only(false)
                .destructive(false)
                .idempotent(true),
        )?
        .with_title("Cancel run"),
    ])
}

/// `notify`: listed for agent and service tokens holding a `from` role of the opt-in.
pub(crate) fn notify_tool(opt_in: &crate::notify::AgentNotifications) -> BackroomResult<ToolSpec> {
    let tones = ["neutral", "positive", "info", "warning", "critical"];
    Ok(tool(
        "notify".into(),
        format!(
            "Send a saved notice to the people holding some roles. Plain text, shown with your name. At \
             most {} per hour. A link is a record you can see (`{{resource, id}}`) or a list you can see, \
             filtered by field comparisons (`{{resource, filters: {{field: {{op: value}}}}}}`).",
            opt_in.hourly()
        ),
        &json!({ "type": "object", "properties": {
            "to_roles": { "type": "array", "items": { "type": "string", "enum": opt_in.recipients() }, "minItems": 1 },
            "title": { "type": "string", "minLength": 1, "maxLength": 200 },
            "body": { "type": "string", "maxLength": 2000 },
            "tone": { "type": "string", "enum": tones },
            "link": {
                "type": "object",
                "description": "`{resource, id}` for a record, or `{resource, filters}` for a filtered list.",
                "properties": {
                    "resource": { "type": "string" },
                    "id": { "type": ["string", "integer"] },
                    "filters": { "type": "object" }
                },
                "required": ["resource"],
                "additionalProperties": false
            }
        }, "required": ["to_roles", "title"], "additionalProperties": false }),
        ToolHints::new().read_only(false).destructive(false).idempotent(false),
    )?
    .with_title("Notify"))
}
