//! Dispatching a tool call by name, and the argument helpers.

use super::*;

/// `{slug}_widgets`: as `GET /resources/{slug}/records/{id}/widgets`, without `actors`.
pub(crate) async fn call_record_widgets(
    rt: &PanelRuntime,
    admin: &AdminContext,
    slug: &str,
    args: &JsonObject,
) -> BackroomResult<ToolOutput> {
    ToolOp::Widgets.check_arguments(args)?;
    let names = match args.get("names") {
        None | Some(Value::Null) => None,
        Some(Value::Array(names)) => {
            let mut seen = std::collections::BTreeSet::new();
            let mut list = Vec::new();
            for name in names {
                let name = name
                    .as_str()
                    .ok_or_else(|| BackroomError::invalid_field("names", "Give widget ids as strings."))?;
                if seen.insert(name.to_owned()) {
                    list.push(name.to_owned());
                }
            }
            Some(list)
        }
        Some(_) => return Err(BackroomError::invalid_field("names", "Give an array of widget ids.")),
    };
    let range = optional_text(args, "range")?;
    let items =
        crate::record_widget::resolve_all(rt, admin, slug, &id(args)?, names.as_deref(), range.as_deref()).await?;
    items_output(items)
}

/// The list arguments `{slug}_list` takes and a synced read uses: `filters`, `q`, `view`
/// and `trashed` (paging, sorting, fields and counting don't apply).
pub(crate) fn list_arguments(args: &JsonObject) -> BackroomResult<ListRequest> {
    let (conditions, inputs) = parse_filters(args.get("filters"))?;
    Ok(ListRequest {
        search: optional_text(args, "q")?,
        conditions,
        inputs,
        view: optional_text(args, "view")?,
        trashed: trashed_arg(args, false)?,
        ..ListRequest::default()
    })
}

/// The list arguments of [`list_arguments`].
pub(crate) const LIST_ARGUMENTS: [&str; 4] = ["filters", "q", "view", "trashed"];

/// `{slug}_list_widgets`: as `GET /resources/{slug}/list-widgets[/{id}]`, without
/// `actors`.
pub(crate) async fn call_list_widgets(
    rt: &PanelRuntime,
    admin: &AdminContext,
    slug: &str,
    args: &JsonObject,
) -> BackroomResult<ToolOutput> {
    ToolOp::ListWidgets.check_arguments(args)?;
    let id = optional_text(args, "id")?;
    let range = optional_text(args, "range")?;
    // A malformed list argument answers after the widgets' visibility, as on the route.
    let (list, malformed) = match list_arguments(args) {
        Ok(list) => (list, None),
        Err(error) => (ListRequest::default(), Some(error)),
    };
    let ask = crate::list_widget::ListAsk {
        range: range.as_deref(),
        list,
        fresh: false,
        malformed,
    };
    let items = match id {
        Some(id) => vec![crate::list_widget::resolve_one(rt, admin, slug, &id, ask).await?],
        None => crate::list_widget::resolve_all(rt, admin, slug, None, ask).await?,
    };
    items_output(items)
}

/// The most table lines an aggregate's text summary carries.
const AGGREGATE_TEXT_LINES: usize = 25;

/// `{slug}_aggregate`: as `GET /resources/{slug}/aggregate`. A malformed list argument answers
/// after the aggregate's gate, as on the route; a `429` names when to try again.
pub(crate) async fn call_aggregate(
    rt: &PanelRuntime,
    admin: &AdminContext,
    slug: &str,
    mut args: JsonObject,
) -> BackroomResult<ToolOutput> {
    ToolOp::Aggregate.check_arguments(&args)?;
    let (list, malformed) = match list_arguments(&args) {
        Ok(list) => (list, None),
        Err(error) => (ListRequest::default(), Some(error)),
    };
    let spec_args: JsonObject = crate::explore::spec::SPEC_KEYS
        .iter()
        .filter_map(|key| args.remove(*key).map(|value| ((*key).to_owned(), value)))
        .collect();
    let spec = crate::explore::spec::ExploreSpec::from_json(spec_args)?;
    let ask = crate::explore::Ask {
        spec,
        list,
        malformed,
        export: false,
    };
    let mut item = match crate::explore::run(rt, admin, slug, ask).await {
        Ok(item) => item,
        // A `429` is answered as a result that says when to try again (`retry_after`, in seconds).
        Err(failure) => {
            let Some(seconds) = failure.retry_after else {
                return Err(failure.error);
            };
            let message = failure.error.public_message();
            let mut envelope = serde_json::to_value(failure.error.envelope(Some(&admin.trace_id)))?;
            envelope["error"]["retry_after"] = json!(seconds);
            let mut output = ToolOutput::error(envelope);
            output.text = Some(format!("{message} Try again in {seconds} s."));
            return Ok(output);
        }
    };
    item.actors = None;
    let mut text = crate::data::summary_line(&item);
    if let Some(crate::data::WidgetData::Chart(chart)) = item.data() {
        let lines: Vec<String> = chart
            .categories
            .iter()
            .enumerate()
            .map(|(index, category)| {
                let values: Vec<String> = chart
                    .series
                    .iter()
                    .map(|series| {
                        series
                            .values
                            .get(index)
                            .and_then(Option::as_ref)
                            .and_then(|value| serde_json::to_value(value).ok())
                            .map_or_else(
                                || "—".to_owned(),
                                |value| match value {
                                    Value::String(text) => text,
                                    other => other.to_string(),
                                },
                            )
                    })
                    .collect();
                format!("{category}: {}", values.join(", "))
            })
            .collect();
        for line in lines.iter().take(AGGREGATE_TEXT_LINES) {
            text.push('\n');
            text.push_str(line);
        }
        if lines.len() > AGGREGATE_TEXT_LINES {
            text.push_str(&format!(
                "\n… {} more rows in the structured result.",
                lines.len() - AGGREGATE_TEXT_LINES
            ));
        }
    }
    Ok(ToolOutput::with_text(
        serde_json::to_value(crate::data::ItemsOutput { items: vec![item] })?,
        text,
    ))
}

/// Items as structured content (`ItemsOutput`, never with `actors`) with one line each.
pub(crate) fn items_output(mut items: Vec<crate::data::ItemResult>) -> BackroomResult<ToolOutput> {
    for item in &mut items {
        item.actors = None;
    }
    let text = items
        .iter()
        .map(crate::data::summary_line)
        .collect::<Vec<_>>()
        .join("\n");
    Ok(ToolOutput::with_text(
        serde_json::to_value(crate::data::ItemsOutput { items })?,
        text,
    ))
}

/// `format` on `widgets` and `pages_get`: the one item a CSV export takes (named alone in
/// `list`), or `None` for the usual JSON.
fn csv_item(args: &JsonObject, list: &str) -> BackroomResult<Option<String>> {
    match args.get("format") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(format)) if format == "json" => return Ok(None),
        Some(Value::String(format)) if format == "csv" => {}
        Some(_) => return Err(BackroomError::invalid_field("format", crate::i18n::msg!("item.format"))),
    }
    match args.get(list).and_then(Value::as_array).map(Vec::as_slice) {
        Some([Value::String(id)]) => Ok(Some(id.clone())),
        _ => Err(BackroomError::invalid_field(
            "format",
            crate::i18n::msg!("item.csv_one", list = list),
        )),
    }
}

/// A CSV export as a tool result: `wrap` with the item in `items` (as JSON reads it) and the
/// file in `csv`, which is also the text content. The item's own failure is the call's error;
/// the export is audited as the REST download is.
async fn csv_output(
    admin: &AdminContext,
    mut item: crate::data::ItemResult,
    page: Option<&str>,
    mut wrap: Value,
) -> BackroomResult<ToolOutput> {
    item.actors = None;
    if let crate::data::ItemOutcome::Error(error) = &item.outcome {
        return Ok(ToolOutput::error(json!({ "error": error })));
    }
    let csv = crate::widget::export_table(admin, &item, None, page).await?;
    wrap["items"] = serde_json::to_value([item])?;
    wrap["csv"] = csv.clone().into();
    Ok(ToolOutput::with_text(wrap, csv))
}

/// The longest `runs_get` wait, in seconds.
pub(crate) const MAX_WAIT_SECONDS: u64 = 25;

/// How often a waiting `runs_get` reads the run.
pub(crate) const WAIT_POLL: std::time::Duration = std::time::Duration::from_millis(500);

/// `target_ids` as strings: integer keys are written as their digits, like CRUD `id`s.
pub(crate) fn normalize_ids(args: &mut JsonObject) -> BackroomResult<()> {
    let Some(ids) = args.get_mut("target_ids") else {
        return Ok(());
    };
    let Value::Array(items) = ids else {
        return Err(BackroomError::invalid_field(
            "target_ids",
            "Give a list of record keys.",
        ));
    };
    for item in items.iter_mut() {
        match item {
            Value::String(_) => {}
            Value::Number(number) if number.is_i64() || number.is_u64() => *item = Value::String(number.to_string()),
            _ => {
                return Err(BackroomError::invalid_field(
                    "target_ids",
                    "Keys are strings or integers.",
                ));
            }
        }
    }
    Ok(())
}

/// A `trashed` argument: `with` or `only` (`with` only when `one`), `None` when absent.
pub(crate) fn trashed_arg(args: &JsonObject, one: bool) -> BackroomResult<Option<crate::context::Trashed>> {
    match args.get("trashed") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => crate::http::api::parse_trashed(value, one).map(Some),
        Some(_) => Err(BackroomError::invalid_field("trashed", "Use `with` or `only`.")),
    }
}

pub(crate) fn number(args: &JsonObject, key: &str) -> BackroomResult<Option<u64>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_u64()
            .map(Some)
            .ok_or_else(|| BackroomError::invalid_field(key, "Must be a positive integer.")),
    }
}

/// The `filters` and `fresh` arguments of a board tool.
pub(crate) fn board_ask<'r>(args: &JsonObject, given: usize) -> BackroomResult<crate::widget::Ask<'r>> {
    // Malformed values answer after the board's and the items' visibility (`widget::gate`), and a
    // range that isn't a string after the filters, as a bad range does.
    let (filters, mut malformed) = match crate::board_filter::RawFilters::from_mcp(args.get("filters")) {
        Ok(filters) => (filters, None),
        Err(error) => (crate::board_filter::RawFilters::default(), Some(error)),
    };
    let fresh = match args.get("fresh") {
        None | Some(Value::Bool(false)) => false,
        Some(Value::Bool(true)) => true,
        Some(_) => {
            malformed.get_or_insert(BackroomError::invalid_field(
                "fresh",
                crate::i18n::msg!("board_filter.fresh_value"),
            ));
            false
        }
    };
    // `fresh` takes one item: counted as given, before duplicates are dropped.
    if fresh && given > 1 {
        malformed.get_or_insert(BackroomError::invalid_field(
            "fresh",
            crate::i18n::msg!("board_filter.fresh_one"),
        ));
    }
    let bad_range = match args.get("range") {
        None | Some(Value::String(_)) => None,
        Some(_) => Some(BackroomError::invalid_field("range", "Must be a string.")),
    };
    Ok(crate::widget::Ask {
        range: None,
        filters,
        fresh,
        malformed,
        bad_range,
        export: false,
    })
}

/// Runs tool `name` with full kernel authorization, regardless of `list_tools`.
pub(crate) async fn call(
    rt: &PanelRuntime,
    admin: &AdminContext,
    name: &str,
    args: JsonObject,
    options: &CallOptions<'_>,
) -> BackroomResult<ToolOutput> {
    let keeps = |slug: &str| options.resources.is_none_or(|chosen| chosen.contains(slug));
    // The run tools are listed only beside a queued action; without one they don't exist.
    if matches!(name, "runs_get" | "runs_list" | "runs_cancel") && !super::list::has_queued_actions(rt, keeps) {
        return Err(BackroomError::NotFound);
    }
    match name {
        "metrics" => {
            check_builtin("metrics", &args)?;
            let text = |key: &str| match args.get(key) {
                None => Ok(None),
                Some(Value::String(text)) => Ok(Some(text.clone())),
                Some(_) => Err(BackroomError::invalid_field(key, "Must be a string.")),
            };
            // List arguments read one resource's synced metrics.
            let listed = LIST_ARGUMENTS
                .iter()
                .any(|key| args.get(*key).is_some_and(|value| !value.is_null()));
            let resource = match text("resource")? {
                Some(resource) => resource,
                None if listed => {
                    return Err(BackroomError::invalid_field(
                        "resource",
                        crate::i18n::msg!("metric.list_needs_resource"),
                    ));
                }
                None => return Err(BackroomError::invalid_field("resource", "Give the resource.")),
            };
            let range = text("range")?;
            let list = list_arguments(&args)?;
            let items = match text("name")? {
                Some(name) => {
                    vec![crate::metric::resolve_in(rt, admin, &resource, &name, range.as_deref(), list).await?]
                }
                None => crate::metric::resolve_all_in(rt, admin, &resource, range.as_deref(), list).await?,
            };
            // Listed only beside a metric the caller may read; without one it doesn't exist. Only
            // an empty answer asks (an item proves one).
            if items.is_empty() && !metrics_listed(rt, admin, keeps).await {
                return Err(BackroomError::NotFound);
            }
            items_output(items)
        }
        "widgets" => {
            check_builtin("widgets", &args)?;
            let ids = match args.get("ids") {
                None => None,
                Some(Value::Array(ids)) => {
                    let mut seen = std::collections::BTreeSet::new();
                    let mut list = Vec::new();
                    for id in ids {
                        let id = id
                            .as_str()
                            .ok_or_else(|| BackroomError::invalid_field("ids", "Give item ids as strings."))?;
                        if seen.insert(id.to_owned()) {
                            list.push(id.to_owned());
                        }
                    }
                    Some(list)
                }
                Some(_) => return Err(BackroomError::invalid_field("ids", "Give an array of item ids.")),
            };
            let given = args.get("ids").and_then(Value::as_array).map_or(0, Vec::len);
            let csv = csv_item(&args, "ids")?;
            let range = args.get("range").and_then(Value::as_str);
            let mut ask = board_ask(&args, given)?;
            ask.range = range;
            let board = [crate::widget::Board::dashboard(rt)];
            if let Some(id) = csv {
                ask.export = true;
                let item = crate::widget::resolve_one_in(rt, admin, &board, &id, &ask).await?;
                let filters = crate::widget::filters_manifest(rt, admin, &board).await;
                return csv_output(admin, item, None, json!({ "filters": filters })).await;
            }
            let items = crate::widget::resolve_all_in(rt, admin, &board, ids.as_deref(), &ask).await?;
            // Every item the caller may see, and none: the tool isn't listed, so it doesn't exist.
            if ids.is_none() && items.is_empty() {
                return Err(BackroomError::NotFound);
            }
            let filters = crate::widget::filters_manifest(rt, admin, &board).await;
            let mut output = items_output(items)?;
            if let Some(object) = output.value.as_object_mut() {
                object.insert("filters".to_owned(), filters);
            }
            Ok(output)
        }
        // The page tools.
        PAGES_LIST => {
            check_builtin(PAGES_LIST, &args)?;
            let list = crate::pages::mcp_list(rt, admin).await?;
            // No page the caller may see: the tool isn't listed, so it doesn't exist.
            if list["pages"].as_array().is_none_or(Vec::is_empty) {
                return Err(BackroomError::NotFound);
            }
            Ok(list.into())
        }
        PAGES_GET => {
            check_builtin(PAGES_GET, &args)?;
            let id = args
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| BackroomError::invalid_field("id", "Give the page's id."))?;
            let ids = match args.get("items") {
                None => None,
                Some(Value::Array(items)) => Some(
                    items
                        .iter()
                        .map(|item| item.as_str().map(str::to_owned))
                        .collect::<Option<Vec<_>>>()
                        .ok_or_else(|| BackroomError::invalid_field("items", "Give an array of item ids."))?,
                ),
                Some(_) => return Err(BackroomError::invalid_field("items", "Give an array of item ids.")),
            };
            let given = args.get("items").and_then(Value::as_array).map_or(0, Vec::len);
            let csv = csv_item(&args, "items")?;
            let range = args.get("range").and_then(Value::as_str);
            let mut ask = board_ask(&args, given)?;
            ask.range = range;
            if let Some(item) = csv {
                ask.export = true;
                let resolved = crate::pages::item(rt, admin, id, &item, &ask).await?;
                return csv_output(admin, resolved, Some(id), json!({ "id": id })).await;
            }
            Ok(crate::pages::mcp_get(rt, admin, id, ids.as_deref(), &ask).await?.into())
        }
        PAGES_UPDATE => {
            check_builtin(PAGES_UPDATE, &args)?;
            let text = |name: &str| args.get(name).and_then(Value::as_str).map(str::to_owned);
            let (Some(id), Some(section)) = (text("id"), text("section")) else {
                return Err(BackroomError::NotFound);
            };
            // The static gate before the body and the version.
            crate::pages::section_gate(rt, admin, &id, &section).await?;
            let data = match args.get("data") {
                Some(Value::Object(data)) => data.clone().into_iter().collect(),
                _ => {
                    return Err(BackroomError::invalid_field(
                        "data",
                        "Give the changed fields as an object.",
                    ));
                }
            };
            Ok(
                crate::pages::section_update(rt, admin, &id, &section, data, text("expected_version").as_deref())
                    .await?
                    .into(),
            )
        }
        "notify" => {
            let id = crate::notify::send_request(rt, admin, &args).await?;
            Ok(json!({ "data": { "id": id } }).into())
        }
        // An import run's text names its counts and first errors.
        "runs_get" => runs_get(rt, admin, args)
            .await
            .map(|value| match crate::import::run_text(&value["data"]) {
                Some(text) => ToolOutput::with_text(value, text),
                None => value.into(),
            }),
        "runs_list" => runs_list(rt, admin, args).await.map(ToolOutput::from),
        "uploads_create" => Box::pin(call_upload(rt, admin, args, options.probe_transaction)).await,
        "runs_cancel" => {
            check_builtin("runs_cancel", &args)?;
            let run = crate::runs::cancel(rt, admin, &text_arg(&args, "id")?).await?;
            Ok(json!({ "data": run }).into())
        }
        _ => {
            // A resource's tool is boxed: an action run inside it is deep, and a debug build would
            // otherwise keep every other tool's future in this frame on its way down.
            if let Some(tool) = rt.tools().get(name) {
                let (owner, op) = (tool.owner.as_str(), tool.op);
                if rt.resources().iter().any(|res| res.slug() == owner) {
                    return Box::pin(call_resource(rt, admin, owner, op, args, options.offers_runs_get)).await;
                }
                // A page action's tool, after the preflight; a hidden one is answered as an
                // unknown tool, before its arguments are read.
                if let ToolOp::Action(action) | ToolOp::PageOptions(action) = op {
                    match crate::page_actions::preflight(rt, admin, owner, action).await {
                        Ok(()) => {
                            return Box::pin(call_resource(rt, admin, owner, op, args, options.offers_runs_get)).await;
                        }
                        Err(BackroomError::NotFound) => {}
                        Err(error) => return Err(error),
                    }
                }
            }
            call_value(rt, admin, name, args, options).await.map(ToolOutput::from)
        }
    }
}

/// The top-level arguments each built-in tool takes, as its call checks them. `whoami`,
/// `audit_list` and `notify` aren't here: each reads its arguments through its own parser, which
/// refuses any other key.
pub(crate) const BUILTIN_ARGUMENTS: &[(&str, &[&str])] = &[
    (PAGES_LIST, &[]),
    (PAGES_GET, &["id", "items", "range", "filters", "fresh", "format"]),
    (PAGES_UPDATE, &["id", "section", "data", "expected_version"]),
    ("uploads_create", &["resource", "field", "file"]),
    ("approvals_list", &["status", "resource", "record", "limit"]),
    ("approvals_get", &["id"]),
    ("approvals_withdraw", &["id"]),
    ("search", &["q", "limit"]),
    (
        "metrics",
        &["resource", "name", "range", "filters", "q", "view", "trashed"],
    ),
    ("widgets", &["ids", "range", "filters", "fresh", "format"]),
    ("runs_get", &["id", "wait_seconds"]),
    ("runs_list", &["scope", "status", "resource", "page", "per_page"]),
    ("runs_cancel", &["id"]),
];

/// The arguments [`BUILTIN_ARGUMENTS`] gives the built-in tool `name`.
pub(crate) fn builtin_arguments(name: &str) -> Option<&'static [&'static str]> {
    BUILTIN_ARGUMENTS
        .iter()
        .find(|(builtin, _)| *builtin == name)
        .map(|(_, arguments)| *arguments)
}

/// `422` for an argument the built-in tool `name` doesn't take.
pub(crate) fn check_builtin(name: &str, args: &JsonObject) -> BackroomResult<()> {
    only_arguments(args, builtin_arguments(name).unwrap_or_default())
}

/// The top-level arguments the tool `name` takes, as its call checks them, whoever calls: a
/// built-in's from [`BUILTIN_ARGUMENTS`], a resource's or a page's from its kind
/// ([`ToolOp::arguments`]). `None` for a tool that has no fixed set (a create or update, whose
/// other arguments are the record's data; `whoami`, `audit_list` and `notify`), or no such tool.
#[cfg(feature = "wire-contract")]
pub(crate) fn tool_arguments(rt: &PanelRuntime, name: &str) -> Option<&'static [&'static str]> {
    match builtin_arguments(name) {
        Some(arguments) => Some(arguments),
        None => rt.tools().get(name).and_then(|tool| tool.op.arguments()),
    }
}

/// `422` for an argument outside `known`.
pub(crate) fn only_arguments(args: &JsonObject, known: &[&str]) -> BackroomResult<()> {
    match args.keys().find(|key| !known.contains(&key.as_str())) {
        Some(key) => Err(BackroomError::invalid_field(key.clone(), "Unknown argument.")),
        None => Ok(()),
    }
}

/// A required string argument.
pub(crate) fn text_arg(args: &JsonObject, key: &str) -> BackroomResult<String> {
    match args.get(key) {
        Some(Value::String(text)) => Ok(text.clone()),
        None | Some(Value::Null) => Err(BackroomError::invalid_field(key, "Required.")),
        Some(_) => Err(BackroomError::invalid_field(key, "Must be a string.")),
    }
}

/// An optional string argument.
pub(crate) fn optional_text(args: &JsonObject, key: &str) -> BackroomResult<Option<String>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(BackroomError::invalid_field(key, "Must be a string.")),
    }
}

/// `runs_get {id, wait_seconds?}`: the run at once when it ended or no wait was asked
/// for; otherwise when its status, progress or (visible) note changes, or the wait ends. The row
/// is read every 500 ms; what comes back is always projected for the caller afresh.
pub(crate) async fn runs_get(rt: &PanelRuntime, admin: &AdminContext, args: JsonObject) -> BackroomResult<Value> {
    check_builtin("runs_get", &args)?;
    let id = text_arg(&args, "id")?;
    let wait = match args.get("wait_seconds") {
        None | Some(Value::Null) => 0,
        Some(value) => value
            .as_u64()
            .filter(|seconds| *seconds <= MAX_WAIT_SECONDS)
            .ok_or_else(|| {
                BackroomError::invalid_field("wait_seconds", "Use a whole number of seconds from 0 to 25.")
            })?,
    };
    // The view and the wait's baseline come from the same read.
    let (mut view, mut seen) = crate::runs::get_with_row(rt, admin, &id).await?;
    if wait == 0 || view.status.is_terminal() {
        return Ok(json!({ "data": view }));
    }
    let moved = |run: &crate::runs::Run, before: &crate::runs::Run| {
        run.status != before.status
            || run.progress_total != before.progress_total
            || run.progress_done != before.progress_done
            || run.progress_failed != before.progress_failed
            || run.progress_skipped != before.progress_skipped
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(wait);
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            break;
        }
        tokio::time::sleep(left.min(WAIT_POLL)).await;
        let Some(now) = crate::runs::find_on(rt.id(), &id).await? else {
            break;
        };
        if moved(&now, &seen) {
            break;
        }
        if now.note != seen.note {
            // A note is stored output: it wakes only a caller who is shown it.
            let fresh = crate::runs::get(rt, admin, &id).await?;
            if fresh.note != view.note {
                return Ok(json!({ "data": fresh }));
            }
            view = fresh;
        }
        seen = now;
    }
    view = crate::runs::get(rt, admin, &id).await?;
    Ok(json!({ "data": view }))
}

/// `runs_list {scope?, status?, resource?, page?, per_page?}`: the run-list contract every surface
/// shares.
pub(crate) async fn runs_list(rt: &PanelRuntime, admin: &AdminContext, args: JsonObject) -> BackroomResult<Value> {
    check_builtin("runs_list", &args)?;
    let scope = match optional_text(&args, "scope")?.as_deref() {
        None | Some("mine") => crate::runs::RunScope::Mine,
        Some("visible") => crate::runs::RunScope::Visible,
        Some(_) => return Err(BackroomError::invalid_field("scope", "Use `mine` or `visible`.")),
    };
    let status = optional_text(&args, "status")?
        .map(|status| crate::runs::StatusFilter::parse(&status))
        .transpose()?;
    let query = crate::runs::RunQuery {
        scope,
        status,
        resource: optional_text(&args, "resource")?,
        page: number(&args, "page")?.unwrap_or(1),
        per_page: number(&args, "per_page")?.unwrap_or(20),
    };
    let page = crate::runs::list(rt, admin, query).await?;
    Ok(json!({
        "data": page.data,
        "page": page.page,
        "per_page": page.per_page,
        "has_more": page.has_more,
    }))
}

/// The tools without a text summary.
pub(crate) async fn call_value(
    rt: &PanelRuntime,
    admin: &AdminContext,
    name: &str,
    mut args: JsonObject,
    options: &CallOptions<'_>,
) -> BackroomResult<Value> {
    match name {
        "approvals_list" => {
            check_builtin("approvals_list", &args)?;
            let status = args
                .remove("status")
                .map(serde_json::from_value::<ApprovalStatus>)
                .transpose()
                .map_err(|_| BackroomError::invalid_field("status", "Unknown status."))?;
            let limit = number(&args, "limit")?.unwrap_or(50).min(200);
            let resource = match args.remove("resource") {
                None => None,
                Some(Value::String(resource)) => Some(resource),
                Some(_) => return Err(BackroomError::invalid_field("resource", "Must be a string.")),
            };
            let record = match args.remove("record") {
                None => None,
                Some(Value::String(record)) => Some(record),
                Some(Value::Number(record)) if record.is_i64() || record.is_u64() => Some(record.to_string()),
                Some(_) => return Err(BackroomError::invalid_field("record", "Must be a record key.")),
            };
            let filter = approvals::ApprovalFilter {
                status,
                resource,
                record,
                limit,
            };
            Ok(json!({ "data": approvals::list(rt, admin, filter).await? }))
        }
        "whoami" => {
            if let Some(key) = args.keys().next() {
                return Err(BackroomError::invalid_field(key.clone(), "Unknown argument."));
            }
            Ok(serde_json::to_value(crate::acting::whoami_guarded(rt, admin).await?)?)
        }
        "audit_list" => {
            crate::audit::ensure_can_read(rt, &admin.actor)?;
            let query = audit_query(args)?;
            Ok(serde_json::to_value(crate::audit::list(rt, admin, query).await?)?)
        }
        "approvals_get" => {
            check_builtin("approvals_get", &args)?;
            Ok(json!({ "data": approvals::get(rt, admin, &id(&args)?).await? }))
        }
        "approvals_withdraw" => {
            check_builtin("approvals_withdraw", &args)?;
            Ok(json!({ "data": approvals::withdraw(rt, admin, &id(&args)?).await? }))
        }
        "search" => {
            check_builtin("search", &args)?;
            let q = args.get("q").and_then(Value::as_str).unwrap_or_default().to_owned();
            let hits = enforce::search_in(rt, admin, &q, number(&args, "limit")?, options.resources).await?;
            // A hit proves a listable resource; only an empty answer checks that the tool is
            // listed at all (some resource the caller can list, and under a narrowing a chosen
            // one it can search), and answers as a nonexistent tool when it isn't.
            if hits.is_empty() && !search_listed(rt, admin, options.resources).await {
                return Err(BackroomError::NotFound);
            }
            Ok(json!({ "data": hits }))
        }
        _ => Err(BackroomError::NotFound),
    }
}

/// Whether `metrics` is listed: some kept resource has a metric the caller may read.
pub(crate) async fn metrics_listed(rt: &PanelRuntime, admin: &AdminContext, keeps: impl Fn(&str) -> bool) -> bool {
    for res in rt.resources().iter().filter(|res| keeps(res.slug())) {
        if !crate::metric::visible(res.as_ref(), admin).await.is_empty() {
            return true;
        }
    }
    false
}

/// Whether `search` is listed: some kept resource the caller can list, and, under a narrowing,
/// a chosen one it can search.
async fn search_listed(
    rt: &PanelRuntime,
    admin: &AdminContext,
    only: Option<&std::collections::BTreeSet<String>>,
) -> bool {
    let kept = || {
        rt.resources()
            .iter()
            .filter(|res| only.is_none_or(|only| only.contains(res.slug())))
    };
    if only.is_some() && !kept().any(|res| enforce::searchable_for(res.as_ref(), &admin.actor)) {
        return false;
    }
    for res in kept() {
        if enforce::authorize(res.as_ref(), admin, Op::List).await.is_ok() {
            return true;
        }
    }
    false
}

/// The version a retry sends after the write tool `name` was refused with `record_changed`: the
/// record's (or the page section's) version as the caller reads it now, `None` for another tool
/// or when the caller can no longer read it.
pub(crate) async fn current_version(
    rt: &PanelRuntime,
    admin: &AdminContext,
    name: &str,
    args: &JsonObject,
) -> Option<String> {
    if name == PAGES_UPDATE {
        let text = |key: &str| args.get(key).and_then(Value::as_str);
        let body = crate::pages::section_get(rt, admin, text("id")?, text("section")?)
            .await
            .ok()?;
        return Some(body.version);
    }
    let tool = rt.tools().get(name)?;
    if !matches!(tool.op, ToolOp::Update | ToolOp::Delete | ToolOp::Reorder) {
        return None;
    }
    let id = id(args).ok()?;
    enforce::get_fields(rt, admin, &tool.owner, &id, None)
        .await
        .ok()
        .map(|record| record.version)
}

/// Takes the optional `expected_version` string out of `args` (`422` for any other value).
pub(crate) fn expected_version(args: &mut JsonObject) -> BackroomResult<Option<String>> {
    match args.remove(EXPECTED_VERSION) {
        None => Ok(None),
        Some(Value::String(version)) => Ok(Some(version)),
        Some(_) => Err(BackroomError::invalid_field(EXPECTED_VERSION, "Must be a string.")),
    }
}

pub(crate) async fn call_resource(
    rt: &PanelRuntime,
    admin: &AdminContext,
    slug: &str,
    op: ToolOp,
    args: JsonObject,
    offers_runs_get: bool,
) -> BackroomResult<ToolOutput> {
    // The arguments, kept for the panel link of what the call read or did.
    let linked = matches!(
        op,
        ToolOp::Get | ToolOp::List | ToolOp::Widgets | ToolOp::ListWidgets | ToolOp::Aggregate | ToolOp::Action(_)
    ) && super::panel_links::links_for(rt, admin);
    let kept = linked.then(|| args.clone());
    let mut output = call_resource_op(rt, admin, slug, &op, args, offers_runs_get).await?;
    if let Some(args) = kept {
        super::panel_links::attach(rt, admin, slug, &op, &args, &mut output);
    }
    Ok(output)
}

async fn call_resource_op(
    rt: &PanelRuntime,
    admin: &AdminContext,
    slug: &str,
    op: &ToolOp,
    args: JsonObject,
    offers_runs_get: bool,
) -> BackroomResult<ToolOutput> {
    match *op {
        ToolOp::Action(action) => Box::pin(call_action(rt, admin, slug, action, args, offers_runs_get)).await,
        ToolOp::Attach => Box::pin(call_relation_builtin(rt, admin, slug, "attach", args)).await,
        ToolOp::Detach => Box::pin(call_relation_builtin(rt, admin, slug, "detach", args)).await,
        ToolOp::Options => call_options(rt, admin, slug, &args).await.map(ToolOutput::from),
        ToolOp::Prefill => {
            ToolOp::Prefill.check_arguments(&args)?;
            let action = args
                .get("action")
                .and_then(Value::as_str)
                .ok_or_else(|| BackroomError::invalid_field("action", crate::i18n::msg!("rule.name_the_action")))?
                .to_owned();
            let data = approvals::action_prefill(rt, admin, slug, &action, &id(&args)?).await?;
            Ok(ToolOutput::from(json!({ "data": data })))
        }
        // `{action, input, q?, limit?}`, the action being the tool's own.
        ToolOp::PageOptions(action) => {
            if args.get("action").and_then(Value::as_str) != Some(action) {
                // The schema's enum names the one action.
                return Err(BackroomError::invalid_field("action", crate::i18n::msg!("rule.one_of")));
            }
            call_options(rt, admin, slug, &args).await.map(ToolOutput::from)
        }
        // Widgets and aggregates are boxed so their large futures stay off the stack of an action
        // run through this same match.
        ToolOp::Widgets => Box::pin(call_record_widgets(rt, admin, slug, &args)).await,
        ToolOp::ListWidgets => Box::pin(call_list_widgets(rt, admin, slug, &args)).await,
        ToolOp::Aggregate => Box::pin(call_aggregate(rt, admin, slug, args)).await,
        ToolOp::File => Box::pin(call_file(rt, admin, slug, args)).await,
        op => Box::pin(call_record_tool(rt, admin, slug, op, args))
            .await
            .map(ToolOutput::from),
    }
}

/// `{slug}_options`: `field` for a relation field's options, or `action` and `input` for
/// an action's computed options; exactly one form. An action the caller couldn't run (or doesn't
/// exist) is `403`, before the input is checked against it (`422`).
pub(crate) async fn call_options(
    rt: &PanelRuntime,
    admin: &AdminContext,
    slug: &str,
    args: &JsonObject,
) -> BackroomResult<Value> {
    ToolOp::Options.check_arguments(args)?;
    let q = optional_text(args, "q")?;
    let field = optional_text(args, "field")?;
    // A list filter's provider options.
    if let Some(filter) = optional_text(args, "filter")? {
        for other in ["field", "action", "input", "purpose", "id", "with", "key"] {
            if args.get(other).is_some_and(|value| !value.is_null()) {
                return Err(BackroomError::invalid_field(
                    other,
                    crate::i18n::msg!("options.filter_alone"),
                ));
            }
        }
        let limit = number(args, "limit")?.unwrap_or(20);
        if !(1..=approvals::MAX_OPTIONS_LIMIT).contains(&limit) {
            return Err(BackroomError::invalid_field(
                "limit",
                format!("Must be 1 to {}.", approvals::MAX_OPTIONS_LIMIT),
            ));
        }
        let choices = crate::filters::filter_options(rt, admin, slug, &filter, q.as_deref(), limit).await?;
        return Ok(json!({ "data": choices }));
    }
    let (action, input) = (optional_text(args, "action")?, optional_text(args, "input")?);
    if action.is_none() && input.is_none() {
        let field =
            field.ok_or_else(|| BackroomError::invalid_field("field", crate::i18n::msg!("options.give_one_form")))?;
        let limit = number(args, "limit")?.unwrap_or(20);
        if !(1..=approvals::MAX_OPTIONS_LIMIT).contains(&limit) {
            return Err(BackroomError::invalid_field(
                "limit",
                format!("Must be 1 to {}.", approvals::MAX_OPTIONS_LIMIT),
            ));
        }
        // The `field` branch with its `purpose`.
        let purpose = match args.get("purpose") {
            None | Some(Value::Null) => None,
            Some(Value::String(purpose)) => Some(purpose.as_str()),
            Some(_) => return Err(BackroomError::invalid_field("purpose", "Must be a string.")),
        };
        // The source row, the `scoped_by` controllers and one exact key.
        let with = match args.get("with") {
            None | Some(Value::Null) => std::collections::BTreeMap::new(),
            Some(Value::Object(with)) => with.iter().map(|(name, value)| (name.clone(), value.clone())).collect(),
            Some(_) => {
                return Err(BackroomError::invalid_field(
                    "with",
                    crate::i18n::msg!("options.with_object"),
                ));
            }
        };
        let id = match args.get("id") {
            None | Some(Value::Null) => None,
            Some(Value::String(id)) => Some(id.clone()),
            Some(Value::Number(id)) => Some(id.to_string()),
            Some(_) => {
                return Err(BackroomError::invalid_field(
                    "id",
                    crate::i18n::msg!("options.key_type"),
                ));
            }
        };
        // `write` (the manifest's `picker.purpose`) and a bare `with` pick `create` or `set`.
        let purpose = enforce::OptionsPurpose::resolve(purpose, id.is_some(), !with.is_empty())?;
        let extra = enforce::OptionsArgs {
            id,
            with,
            key: args.get("key").filter(|key| !key.is_null()).cloned(),
        };
        let options = enforce::options_for(rt, admin, slug, &field, purpose, q.as_deref(), limit, &extra).await?;
        return Ok(json!({ "data": options }));
    }
    for name in ["purpose", "id", "with", "key"] {
        if args.get(name).is_some_and(|value| !value.is_null()) {
            return Err(BackroomError::invalid_field(
                name,
                crate::i18n::msg!("options.write_argument", name = name),
            ));
        }
    }
    if field.is_some() {
        return Err(BackroomError::invalid_field(
            "field",
            "Give `field`, or `action` and `input`, not both.",
        ));
    }
    let action = action.ok_or_else(|| BackroomError::invalid_field("action", "Give the action with `input`."))?;
    let input = input.ok_or_else(|| BackroomError::invalid_field("input", "Give the input with `action`."))?;
    let limit = number(args, "limit")?.unwrap_or(approvals::MAX_OPTIONS_LIMIT);
    if !(1..=approvals::MAX_OPTIONS_LIMIT).contains(&limit) {
        return Err(BackroomError::invalid_field(
            "limit",
            format!("Must be 1 to {}.", approvals::MAX_OPTIONS_LIMIT),
        ));
    }
    let res = enforce::action_owner(rt, slug)?;
    let Some(erased) = res.action(&action).filter(|erased| erased.builtin().is_none()) else {
        return Err(BackroomError::forbidden());
    };
    if !approvals::action_available(res.as_ref(), erased.as_ref(), admin).await {
        return Err(BackroomError::forbidden());
    }
    if !erased.option_inputs().contains(&input.as_str()) {
        return Err(BackroomError::invalid_field(
            "input",
            format!("Action `{action}` has no computed options for `{input}`."),
        ));
    }
    let choices = approvals::action_options(rt, admin, slug, &action, &input, q.as_deref(), limit).await?;
    Ok(json!({ "data": choices }))
}

/// `{slug}_list`'s arguments as a list request.
pub(crate) fn list_request(args: &JsonObject) -> BackroomResult<ListRequest> {
    let text = |key: &str| args.get(key).and_then(Value::as_str).map(str::to_owned);
    let (conditions, inputs) = parse_filters(args.get("filters"))?;
    let count = match args.get("count") {
        None | Some(Value::Null) => None,
        Some(Value::Bool(count)) => Some(*count),
        Some(_) => return Err(BackroomError::invalid_field("count", "Must be true or false.")),
    };
    // A cursor is a string or a refusal, never read as absent; beside one, `page` is only noted,
    // so the list refuses the pair before any value of it.
    let cursor = match args.get("cursor") {
        None => None,
        Some(Value::String(cursor)) => Some(cursor.clone()),
        Some(_) => {
            return Err(BackroomError::invalid_field(
                "cursor",
                crate::i18n::msg!("refusal.cursor_type"),
            ));
        }
    };
    let page_sent = cursor.is_some() && args.get("page").is_some_and(|page| !page.is_null());
    Ok(ListRequest {
        page: if cursor.is_some() { None } else { number(args, "page")? },
        cursor,
        page_sent,
        per_page: number(args, "per_page")?,
        sort: text("sort"),
        search: text("q"),
        conditions,
        inputs,
        fields: fields_arg(args)?,
        count,
        view: text("view"),
        trashed: trashed_arg(args, false)?,
        group_by: text("group_by"),
        with_summaries: match args.get("summaries") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(summaries)) => *summaries,
            Some(_) => return Err(BackroomError::invalid_field("summaries", "Must be true or false.")),
        },
        ..ListRequest::default()
    })
}

/// The record tools: list, get, create, update, delete.
pub(crate) async fn call_record_tool(
    rt: &PanelRuntime,
    admin: &AdminContext,
    slug: &str,
    op: ToolOp,
    mut args: JsonObject,
) -> BackroomResult<Value> {
    // A reorder's keys are checked as the HTTP body's are, with that message.
    if !matches!(op, ToolOp::Reorder) {
        op.check_arguments(&args)?;
    }
    match op {
        ToolOp::List => Ok(serde_json::to_value(
            enforce::list_labelled(rt, admin, slug, list_request(&args)?).await?,
        )?),
        ToolOp::Get => {
            let trashed = trashed_arg(&args, true)?.unwrap_or_default();
            Ok(serde_json::to_value(
                enforce::get_trashed(rt, admin, slug, &id(&args)?, fields_arg(&args)?, trashed).await?,
            )?)
        }
        ToolOp::Evaluate => {
            let record = args.contains_key("id").then(|| id(&args)).transpose()?;
            let expected = expected_version(&mut args)?;
            let Some(Value::Object(data)) = args.remove("data") else {
                return Err(BackroomError::invalid(crate::i18n::msg!("refusal.draft_data")));
            };
            Ok(serde_json::to_value(
                Box::pin(enforce::evaluate::evaluate(
                    rt,
                    admin,
                    slug,
                    record.as_deref(),
                    expected.as_deref(),
                    data,
                ))
                .await?,
            )?)
        }
        ToolOp::Create => {
            // `idempotency_key` is the call's own where the record has no field of that name.
            let keyed = rt.resource(slug).is_some_and(|res| takes_create_key(res.as_ref()));
            // `dry_run: true` answers what the create would write; it ignores the key.
            if preflights(rt, slug) && dry_run(&mut args)? {
                if keyed {
                    args.remove("idempotency_key");
                }
                return Ok(serde_json::to_value(
                    enforce::create_dry_run(rt, admin, slug, args).await?,
                )?);
            }
            // Only a missing argument is no key: `null` (or any other non-string) is refused, never
            // a create without one.
            let key = match keyed.then(|| args.remove("idempotency_key")).flatten() {
                None => None,
                Some(Value::String(key)) => Some(key),
                Some(_) => {
                    return Err(BackroomError::invalid_field(
                        "idempotency_key",
                        crate::i18n::msg!("rule.idempotency_key_string"),
                    ));
                }
            };
            // The key's request is the record's data alone: the call's own arguments are gone.
            Ok(serde_json::to_value(
                enforce::create_keyed(rt, admin, slug, args, key.as_deref()).await?,
            )?)
        }
        ToolOp::Update => {
            let id = id(&args)?;
            args.remove("id");
            let expected = expected_version(&mut args)?;
            if preflights(rt, slug) && dry_run(&mut args)? {
                return Ok(serde_json::to_value(
                    enforce::update_dry_run(rt, admin, slug, &id, args, expected.as_deref()).await?,
                )?);
            }
            Ok(serde_json::to_value(
                enforce::update(rt, admin, slug, &id, args, expected.as_deref()).await?,
            )?)
        }
        ToolOp::Reorder => {
            let expected = expected_version(&mut args)?;
            let (id, place) = crate::reorder::request(&args)?;
            Ok(serde_json::to_value(
                enforce::reorder(rt, admin, slug, &id, place, expected.as_deref()).await?,
            )?)
        }
        ToolOp::Delete => {
            let expected = expected_version(&mut args)?;
            let reason = approvals::sent_reason(&args)?;
            args.remove("reason");
            if dry_run(&mut args)? {
                approvals::checked_reason(reason.as_deref())?;
                args.remove("idempotency_key");
                return Ok(serde_json::to_value(
                    enforce::delete_dry_run(rt, admin, slug, &id(&args)?, expected.as_deref()).await?,
                )?);
            }
            // A delete the owner confirms answers its receipt.
            let key = match args.remove("idempotency_key") {
                None | Some(Value::Null) => None,
                Some(Value::String(key)) => Some(key),
                Some(_) => return Err(BackroomError::invalid_field("idempotency_key", "Must be a string.")),
            };
            let held = approvals::Held {
                key: key.as_deref(),
                reason: reason.as_deref(),
            };
            match enforce::delete_held(rt, admin, slug, &id(&args)?, expected.as_deref(), held).await? {
                enforce::Deleted::PendingConfirmation(receipt) => Ok(serde_json::to_value(receipt)?),
                _ => Ok(json!({ "deleted": true })),
            }
        }
        ToolOp::Related | ToolOp::Tab => {
            let (conditions, inputs) = parse_filters(args.get("filters"))?;
            let request = ListRequest {
                page: number(&args, "page")?,
                per_page: number(&args, "per_page")?,
                sort: optional_text(&args, "sort")?,
                search: optional_text(&args, "q")?,
                fields: fields_arg(&args)?,
                conditions,
                inputs,
                ..ListRequest::default()
            };
            if matches!(op, ToolOp::Tab) {
                let tab = optional_text(&args, "tab")?
                    .ok_or_else(|| BackroomError::invalid_field("tab", crate::i18n::msg!("tab.name_it")))?;
                Ok(serde_json::to_value(
                    crate::tabs::tab(rt, admin, slug, &id(&args)?, &tab, request).await?,
                )?)
            } else {
                let relation = optional_text(&args, "relation")?
                    .ok_or_else(|| BackroomError::invalid_field("relation", "Name the relation."))?;
                Ok(serde_json::to_value(
                    crate::relations::related(rt, admin, slug, &id(&args)?, &relation, request).await?,
                )?)
            }
        }
        ToolOp::Duplicate => Ok(serde_json::to_value(
            enforce::duplicate(rt, admin, slug, &id(&args)?).await?,
        )?),
        ToolOp::Options
        | ToolOp::Prefill
        | ToolOp::Action(_)
        | ToolOp::Attach
        | ToolOp::Detach
        | ToolOp::Widgets
        | ToolOp::ListWidgets
        | ToolOp::Aggregate
        | ToolOp::File
        | ToolOp::PageOptions(_) => Err(BackroomError::NotFound),
    }
}

/// `{slug}_attach` / `{slug}_detach`: `@attach.<relation>` / `@detach.<relation>` on
/// record `id` with input `{ ids }`. The relation is looked up first (`422` for one the resource
/// doesn't have), then `dry_run` (a boolean), then authorization (audited like the run's own,
/// except in a dry run), then the other arguments (unknown ones refused), then the built-in's run
/// or dry run.
pub(crate) async fn call_relation_builtin(
    rt: &PanelRuntime,
    admin: &AdminContext,
    slug: &str,
    verb: &str,
    mut args: JsonObject,
) -> BackroomResult<ToolOutput> {
    let res = enforce::resource(rt, slug)?;
    let dry_flag = args.remove("dry_run");
    let mode = match dry_flag {
        Some(Value::Bool(true)) => approvals::Mode::DryRun,
        _ => approvals::Mode::Run,
    };
    let relation = match args.get("relation") {
        Some(Value::String(relation)) => relation.clone(),
        _ => return Err(BackroomError::invalid_field("relation", "Name the relation.")),
    };
    let name = format!("@{verb}.{relation}");
    let Some(erased) = res.action(&name).filter(|erased| is_relation_builtin(erased.as_ref())) else {
        return Err(BackroomError::invalid_field("relation", "Unknown relation."));
    };
    let id = id(&args)?;
    // A malformed `dry_run` is refused before the authorization, which
    // would read it as a run (a permission probe and, when refused, a denied audit row).
    if dry_flag.as_ref().is_some_and(|flag| !flag.is_boolean()) {
        return Err(BackroomError::invalid_field("dry_run", "Must be true or false."));
    }
    approvals::authorize_builtin(res.as_ref(), erased.as_ref(), admin, std::slice::from_ref(&id), mode).await?;
    ToolOp::Attach.check_arguments(&args)?;
    let idempotency_key = match args.get("idempotency_key") {
        None | Some(Value::Null) => None,
        Some(Value::String(key)) => Some(key.clone()),
        Some(_) => return Err(BackroomError::invalid_field("idempotency_key", "Must be a string.")),
    };
    let request = ActionRequest {
        target_ids: vec![id],
        input: json!({ "ids": args.get("ids").cloned().unwrap_or(Value::Null) }),
        idempotency_key,
        reason: approvals::sent_reason(&args)?,
        ..ActionRequest::default()
    };
    if mode == approvals::Mode::DryRun {
        return Ok(serde_json::to_value(approvals::dry_run(rt, admin, slug, &name, request).await?)?.into());
    }
    let outcome = approvals::run_action(rt, admin, slug, &name, request).await?;
    Ok(serde_json::to_value(&outcome)?.into())
}

/// Takes the `dry_run` argument of a create, update or delete tool.
/// Whether `slug`'s `_create` and `_update` take `dry_run`: not when it is one of the
/// resource's own fields, which keeps its meaning as record data.
pub(super) fn preflights(rt: &PanelRuntime, slug: &str) -> bool {
    rt.resource(slug).is_none_or(|res| res.field("dry_run").is_none())
}

fn dry_run(args: &mut JsonObject) -> BackroomResult<bool> {
    match args.remove("dry_run") {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(dry)) => Ok(dry),
        Some(_) => Err(BackroomError::invalid_field(
            "dry_run",
            crate::i18n::msg!("rule.shape.boolean"),
        )),
    }
}

/// An action tool (or `{slug}_restore` / `{slug}_force_delete`): its outcome, a queued receipt,
/// or a dry run. A queued receipt and a completed outcome carrying a `view` or a secret get a
/// text of their own; everything else is the structured value. A queued receipt's text points to
/// `runs_get` only when `offers_runs_get`.
pub(crate) async fn call_action(
    rt: &PanelRuntime,
    admin: &AdminContext,
    slug: &str,
    action: &str,
    mut args: JsonObject,
    offers_runs_get: bool,
) -> BackroomResult<ToolOutput> {
    let res = enforce::action_owner(rt, slug)?;
    let erased = res.action(action).ok_or(BackroomError::NotFound)?;
    // `dry_run` is read first: a built-in's pre-authorization audits only real runs.
    let dry_flag = args.remove("dry_run");
    let mode = match dry_flag {
        Some(Value::Bool(true)) => approvals::Mode::DryRun,
        _ => approvals::Mode::Run,
    };
    if erased.builtin().is_some() {
        // Authorization comes before argument checks: a caller that may not run it learns
        // nothing about its arguments. A denial is audited like the run's own.
        let named: Vec<String> = match args.get("target_ids") {
            Some(Value::Array(ids)) => ids
                .iter()
                .filter_map(|id| match id {
                    Value::String(id) => Some(id.clone()),
                    Value::Number(id) => Some(id.to_string()),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        approvals::authorize_builtin(res.as_ref(), erased.as_ref(), admin, &named, mode).await?;
        if let Some(key) = args
            .keys()
            .find(|key| !matches!(key.as_str(), "target_ids" | "idempotency_key" | "reason"))
        {
            return Err(BackroomError::invalid_field(key.clone(), "Unknown argument."));
        }
        normalize_ids(&mut args)?;
    } else {
        ToolOp::Action("").check_arguments(&args)?;
    }
    if dry_flag.as_ref().is_some_and(|flag| !flag.is_boolean()) {
        return Err(BackroomError::invalid_field("dry_run", "Must be true or false."));
    }
    let request = ActionRequest::from_body(args)?;
    if mode == approvals::Mode::DryRun {
        return Ok(serde_json::to_value(approvals::dry_run(rt, admin, slug, action, request).await?)?.into());
    }
    let outcome = approvals::run_action(rt, admin, slug, action, request).await?;
    let text = match &outcome {
        approvals::ActionOutcome::Queued(receipt) if receipt.status == "queued" => Some(if offers_runs_get {
            format!(
                "Queued as run {}. Runs in the background; poll runs_get.",
                receipt.run_id
            )
        } else {
            format!("Queued as run {}. Runs in the background.", receipt.run_id)
        }),
        approvals::ActionOutcome::Queued(receipt) => Some(if offers_runs_get {
            format!(
                "Run {} already ended: {}. runs_get shows it.",
                receipt.run_id, receipt.status
            )
        } else {
            format!("Run {} already ended: {}.", receipt.run_id, receipt.status)
        }),
        _ => None,
    };
    let value = serde_json::to_value(&outcome)?;
    let text = text.or_else(|| outcome_text(&value));
    Ok(ToolOutput {
        text,
        ..ToolOutput::from(value)
    })
}

/// The `fields` argument: an array of field names (`None` when absent).
pub(crate) fn fields_arg(args: &JsonObject) -> BackroomResult<Option<Vec<String>>> {
    match args.get("fields") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(names)) => names
            .iter()
            .map(|name| {
                name.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| BackroomError::invalid_field("fields", "Name fields as strings."))
            })
            .collect::<BackroomResult<Vec<_>>>()
            .map(Some),
        Some(_) => Err(BackroomError::invalid_field(
            "fields",
            "Must be an array of field names.",
        )),
    }
}

pub(crate) fn id(args: &JsonObject) -> BackroomResult<String> {
    match args.get("id") {
        Some(Value::String(id)) => Ok(id.clone()),
        Some(Value::Number(id)) => Ok(id.to_string()),
        _ => Err(BackroomError::invalid_field("id", "A record id is required.")),
    }
}

/// `audit_list`'s arguments as an audit query (`422` for an unknown key or a malformed value).
pub(crate) fn audit_query(mut args: JsonObject) -> BackroomResult<crate::audit::AuditQuery> {
    fn take<T: serde::de::DeserializeOwned>(args: &mut JsonObject, key: &str) -> BackroomResult<Option<T>> {
        args.remove(key)
            .filter(|value| !value.is_null())
            .map(|value| serde_json::from_value(value).map_err(|_| BackroomError::invalid_field(key, "Invalid value.")))
            .transpose()
    }
    let query = crate::audit::AuditQuery {
        resource: take(&mut args, "resource")?,
        subject: take(&mut args, "record")?,
        actor: take(&mut args, "actor")?,
        actor_kind: take(&mut args, "actor_kind")?,
        event: take(&mut args, "event")?,
        outcomes: take(&mut args, "outcome")?.unwrap_or_default(),
        surfaces: take(&mut args, "surface")?.unwrap_or_default(),
        trace: take(&mut args, "trace")?,
        token: take(&mut args, "token")?,
        impersonator: take(&mut args, "impersonator")?,
        impersonated: take(&mut args, "impersonated")?,
        on_behalf_of: take(&mut args, "on_behalf_of")?,
        from: take(&mut args, "from")?,
        to: take(&mut args, "to")?,
        page: take(&mut args, "page")?,
        per_page: take(&mut args, "per_page")?,
    };
    if let Some(key) = args.keys().next() {
        return Err(BackroomError::invalid_field(key.clone(), "Unknown argument."));
    }
    Ok(query)
}
