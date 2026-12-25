//! Every command that talks to a panel, and the helpers they share.

use super::*;

pub(crate) fn remote(
    command: Command,
    client: &Client,
    url: &str,
    token: &str,
    json: bool,
) -> Result<Option<Value>, Failure> {
    Ok(Some(match command {
        Command::Schema {
            index: true, refresh, ..
        } => manifest::index(client, url, token, refresh)?,
        Command::Schema {
            part: Some(part),
            refresh,
            ..
        } => manifest::part(client, url, token, &part, refresh)?,
        Command::Schema { refresh, .. } => manifest::full(client, url, token, refresh)?,
        Command::List {
            resource,
            page,
            cursor,
            per_page,
            sort,
            q,
            filters,
            fields,
            view,
            no_count,
            trashed,
            versions,
            group_by,
            summaries,
            widgets,
            range,
        } => {
            // The list widgets take the list's narrowing flags and a range.
            if widgets {
                let mut query: Vec<(String, String)> =
                    [("q", q), ("view", view), ("trashed", trashed), ("range", range)]
                        .into_iter()
                        .filter_map(|(key, value)| value.map(|value| (key.to_owned(), value)))
                        .collect();
                query.extend(filter_query(&filters)?);
                return Ok(Some(client.get(&paths::collection(&resource, "list-widgets"), &query)?));
            }
            let mut query: Vec<(String, String)> = Vec::new();
            for (key, value) in [
                ("page", page.map(|v| v.to_string())),
                ("cursor", cursor),
                ("per_page", per_page.map(|v| v.to_string())),
                ("sort", sort),
                ("q", q),
                ("fields", fields),
                ("view", view),
                ("count", no_count.then(|| "false".to_owned())),
                ("trashed", trashed),
                ("versions", versions.then(|| "1".to_owned())),
                ("group_by", group_by),
                ("with", summaries.then(|| "summaries".to_owned())),
            ] {
                if let Some(value) = value {
                    query.push((key.to_owned(), value));
                }
            }
            query.extend(filter_query(&filters)?);
            let page = client.get(&paths::resource(&resource), &query)?;
            if json {
                page
            } else {
                with_labels(page, &resource, client, url, token)
            }
        }
        Command::Export {
            resource,
            format,
            q,
            filters,
            sort,
            view,
            fields,
            output,
            trashed,
        } => {
            let mut query: Vec<(String, String)> = vec![("format".to_owned(), format)];
            for (key, value) in [
                ("q", q),
                ("sort", sort),
                ("view", view),
                ("fields", fields),
                ("trashed", trashed),
            ] {
                if let Some(value) = value {
                    query.push((key.to_owned(), value));
                }
            }
            query.extend(filter_query(&filters)?);
            let path = paths::collection(&resource, "export");
            // The file is created only once the server accepts the export.
            let written = match &output {
                Some(file) => client.stream(&path, &query, || {
                    std::fs::File::create(file)
                        .map(|sink| Box::new(sink) as Box<dyn std::io::Write>)
                        .map_err(|error| format!("can't write {file}: {error}"))
                })?,
                None => client.stream(&path, &query, || {
                    Ok(Box::new(std::io::stdout()) as Box<dyn std::io::Write>)
                })?,
            };
            return Ok(output.map(|file| json!({ "file": file, "bytes": written })));
        }
        Command::Search { q, limit } => {
            let mut query = vec![("q".to_owned(), q)];
            if let Some(limit) = limit {
                query.push(("limit".to_owned(), limit.to_string()));
            }
            client.get("/search", &query)?
        }
        Command::Metrics { resource, name, range } => {
            let query: Vec<(String, String)> = range.into_iter().map(|range| ("range".to_owned(), range)).collect();
            let path = match name {
                Some(name) => format!("/metrics/{}/{}", segment(&resource), segment(&name)),
                None => format!("/metrics/{}", segment(&resource)),
            };
            client.get(&path, &query)?
        }
        Command::Aggregate {
            resource,
            measure,
            by,
            over,
            range,
            top,
            filters,
            q,
            view,
            trashed,
            format,
        } => {
            let query = aggregate_query(measure, by, over, range, top, &filters, q, view, trashed)?;
            let path = paths::collection(&resource, "aggregate");
            match format.as_str() {
                "csv" => {
                    let mut query = query;
                    query.push(("format".to_owned(), "csv".to_owned()));
                    client.stream(&path, &query, || {
                        Ok(Box::new(std::io::stdout()) as Box<dyn std::io::Write>)
                    })?;
                    return Ok(None);
                }
                "json" => {
                    render::print(&client.get(&path, &query)?, true, render::Cards::None);
                    return Ok(None);
                }
                _ => client.get(&path, &query)?,
            }
        }
        Command::Pages => {
            let manifest = manifest::index(client, url, token, false)?;
            let pages: Vec<Value> = manifest["pages"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|page| json!({ "id": page["id"], "title": page["title"], "group": page["group"] }))
                .collect();
            Value::Array(pages)
        }
        // One item, or its CSV.
        Command::Page {
            id,
            range,
            filters,
            item: Some(item),
            format,
            ..
        } => {
            let mut query: Vec<(String, String)> = range.into_iter().map(|range| ("range".to_owned(), range)).collect();
            query.extend(board_filter_query(&filters)?);
            let path = format!("/pages/{}/items/{}", segment(&id), segment(&item));
            if let Some(format) = format {
                query.push(("format".to_owned(), format));
                client.stream(&path, &query, || {
                    Ok(Box::new(std::io::stdout()) as Box<dyn std::io::Write>)
                })?;
                return Ok(None);
            }
            client.get(&path, &query)?
        }
        Command::Page {
            id,
            range,
            filters,
            section,
            input,
            if_version,
            files,
            item: None,
            format: _,
        } => page_command(
            client,
            url,
            token,
            PageArgs {
                id,
                range,
                filters,
                section,
                input,
                if_version,
                files,
            },
            json,
        )?,
        Command::Widgets {
            ids,
            range,
            filters,
            format,
        } => {
            let mut query: Vec<(String, String)> = range.into_iter().map(|range| ("range".to_owned(), range)).collect();
            query.extend(board_filter_query(&filters)?);
            if let Some(format) = format {
                // The CSV of exactly one item.
                let [id] = ids.as_slice() else {
                    return Err(format!("`--format {format}` takes exactly one widget id").into());
                };
                query.push(("format".to_owned(), format));
                let path = format!("/widgets/{}", segment(id));
                client.stream(&path, &query, || {
                    Ok(Box::new(std::io::stdout()) as Box<dyn std::io::Write>)
                })?;
                return Ok(None);
            }
            match ids.as_slice() {
                [] => client.get("/widgets", &query)?,
                [id] => client.get(&format!("/widgets/{}", segment(id)), &query)?,
                several => {
                    query.push(("ids".to_owned(), several.join(",")));
                    client.get("/widgets", &query)?
                }
            }
        }
        Command::Get {
            resource,
            id,
            fields,
            trashed,
            widgets,
            range,
        } => {
            let mut query: Vec<(String, String)> =
                fields.into_iter().map(|fields| ("fields".to_owned(), fields)).collect();
            if trashed {
                query.push(("trashed".to_owned(), "with".to_owned()));
            }
            let mut record = client.get(&paths::record(&resource, &id), &query)?;
            // The Widgets block; a record without widgets you may see has none.
            if widgets {
                let query: Vec<(String, String)> = range.into_iter().map(|range| ("range".to_owned(), range)).collect();
                record["widgets"] = match client.get(&paths::record_sub(&resource, &id, &["widgets"]), &query) {
                    Ok(reply) => reply["data"].clone(),
                    Err(error) if error.status == 404 => json!([]),
                    Err(error) => return Err(error.into()),
                };
            }
            if json {
                record
            } else {
                with_labels(record, &resource, client, url, token)
            }
        }
        Command::Notify {
            to,
            title,
            body,
            tone,
            link,
        } => {
            let mut notice = json!({ "to_roles": to, "title": title });
            if let Some(body) = body {
                notice["body"] = json!(body);
            }
            if let Some(tone) = tone {
                notice["tone"] = json!(tone);
            }
            if let Some(link) = link {
                let (resource, id) = link
                    .split_once('/')
                    .filter(|(resource, id)| !resource.is_empty() && !id.is_empty())
                    .ok_or_else(|| format!("`--link` is `resource/id`, such as `orders/42` (got `{link}`)."))?;
                notice["link"] = json!({ "resource": resource, "id": id });
            }
            client.post("/notifications", &notice)?
        }
        Command::Whoami => {
            let manifest = manifest::index(client, url, token, false)?;
            // The budgets' use now, which the index doesn't carry. An older panel has no such route.
            let guardrails = match client.get("/guardrails", &[]) {
                Ok(reply) => reply["data"].clone(),
                Err(error) if error.status == 404 => Value::Null,
                Err(error) => return Err(error.into()),
            };
            let mut who = json!({
                "actor": {
                    "id": manifest["actor"]["id"],
                    "kind": manifest["actor"]["kind"],
                    "roles": manifest["actor"]["roles"],
                    "read_only": manifest["actor"]["read_only"],
                    "access_mode": manifest["actor"]["access_mode"],
                    "on_behalf_of": manifest["actor"]["on_behalf_of"],
                },
                "token": manifest["actor"]["token"],
                "limits": manifest["panel"]["limits"],
            });
            // Left out for a caller nothing is counted for, such as a person.
            let budgeted = guardrails["budgets"]
                .as_array()
                .is_some_and(|budgets| !budgets.is_empty());
            if budgeted || !guardrails["tripped"].is_null() {
                who["guardrails"] = guardrails;
            }
            who
        }
        Command::Options {
            resource,
            field,
            filter,
            action,
            input,
            purpose,
            id,
            with,
            key,
            q,
            limit,
        } => {
            // `--with` without `--purpose` is `--purpose write`, as the help says; `--id` and
            // `--key` need one or the other.
            let purpose = purpose.or_else(|| (!with.is_empty()).then(|| "write".to_owned()));
            if purpose.is_none()
                && let Some(flag) = [("--id", id.is_some()), ("--key", key.is_some())]
                    .into_iter()
                    .find_map(|(flag, given)| given.then_some(flag))
            {
                // A usage error, as clap reports one (exit 2).
                <Cli as clap::CommandFactory>::command()
                    .error(
                        clap::error::ErrorKind::MissingRequiredArgument,
                        format!("`{flag}` needs `--purpose` (or `--with`, which means `--purpose write`)"),
                    )
                    .exit();
            }
            let mut query: Vec<(String, String)> = q.map(|q| ("q".to_owned(), q)).into_iter().collect();
            // The source row, the `scoped_by` controllers and one exact key.
            query.extend(id.map(|id| ("id".to_owned(), id)));
            for pair in with {
                let (column, value) = pair
                    .split_once('=')
                    .ok_or_else(|| format!("`--with` is `column=value` (got `{pair}`)."))?;
                query.push((format!("with[{column}]"), value.to_owned()));
            }
            query.extend(key.map(|key| ("key".to_owned(), key)));
            query.extend(limit.map(|limit| ("limit".to_owned(), limit.to_string())));
            match (field, action, input) {
                // A list filter's provider options.
                (None, None, None) if let Some(filter) = filter => client.get(
                    &paths::collection(&resource, &format!("filters/{}/options", segment(&filter))),
                    &query,
                )?,
                (Some(field), None, None) => {
                    // A many field's options say what they are for, after the field.
                    if let Some(purpose) = purpose {
                        query.insert(0, ("purpose".to_owned(), purpose));
                    }
                    query.insert(0, ("field".to_owned(), field));
                    client.get(&paths::collection(&resource, "options"), &query)?
                }
                (None, Some(action), Some(input)) => client.get(
                    &format!("{}/options/{}", paths::action(&resource, &action), segment(&input)),
                    &query,
                )?,
                _ => {
                    return Err("give a field, `--filter`, or `--action` and `--input`"
                        .to_owned()
                        .into());
                }
            }
        }
        Command::Related {
            resource,
            id,
            relation,
            page,
            per_page,
            q,
            sort,
            fields,
            filters,
        } => {
            let mut query: Vec<(String, String)> = Vec::new();
            for (key, value) in [
                ("page", page.map(|v| v.to_string())),
                ("per_page", per_page.map(|v| v.to_string())),
                ("q", q),
                ("sort", sort),
                ("fields", fields),
            ] {
                if let Some(value) = value {
                    query.push((key.to_owned(), value));
                }
            }
            query.extend(filter_query(&filters)?);
            client.get(&paths::record_sub(&resource, &id, &["relations", &relation]), &query)?
        }
        Command::Tab {
            resource,
            id,
            tab,
            page,
            per_page,
            q,
            sort,
            fields,
            filters,
        } => {
            let mut query: Vec<(String, String)> = Vec::new();
            for (key, value) in [
                ("page", page.map(|v| v.to_string())),
                ("per_page", per_page.map(|v| v.to_string())),
                ("q", q),
                ("sort", sort),
                ("fields", fields),
            ] {
                if let Some(value) = value {
                    query.push((key.to_owned(), value));
                }
            }
            query.extend(filter_query(&filters)?);
            client.get(&paths::record_sub(&resource, &id, &["tabs", &tab]), &query)?
        }
        Command::Audit {
            resource,
            record,
            actor,
            actor_kind,
            event,
            outcome,
            surface,
            trace,
            token,
            since,
            from,
            to,
            page,
            per_page,
        } => {
            let from = match since {
                Some(since) => Some(since_to_from(&since)?),
                None => from,
            };
            let mut query: Vec<(String, String)> = Vec::new();
            for (key, value) in [
                ("resource", resource),
                ("record", record),
                ("actor", actor),
                ("actor_kind", actor_kind),
                ("event", event),
                ("outcome", outcome),
                ("surface", surface),
                ("trace", trace),
                ("token", token),
                ("from", from),
                ("to", to),
                ("page", page.map(|v| v.to_string())),
                ("per_page", per_page.map(|v| v.to_string())),
            ] {
                if let Some(value) = value {
                    query.push((key.to_owned(), value));
                }
            }
            client.get("/audit", &query)?
        }
        Command::Restore {
            resource,
            ids,
            idempotency_key,
            reason,
            dry_run,
        } => {
            let mut body = json!({ "target_ids": ids });
            if let Some(key) = idempotency_key {
                body["idempotency_key"] = key.into();
            }
            if let Some(reason) = reason {
                body["reason"] = reason.into();
            }
            let path = paths::action(&resource, "@restore");
            client.post(&if dry_run { format!("{path}/dry-run") } else { path }, &body)?
        }
        Command::Create {
            resource,
            input,
            files,
            dry_run,
            idempotency_key,
        } => {
            // A dry run uploads nothing and claims no key; a real create's `--file` uploads a
            // fresh single-use token each run, so its retry would never be the same request.
            if !dry_run && idempotency_key.is_some() && !files.is_empty() {
                return Err(format!(
                    "`--idempotency-key` can't be used with `--file`: each run uploads the file again, so a \
                     retry is a different request. Upload it with `{} upload` and pass its token in the \
                     input, or leave out the key",
                    client.brand().bin()
                )
                .into());
            }
            let body = read_input(&input, !files.is_empty())?;
            let refused = |error| missing_input(error, !files.is_empty(), &input, &files);
            if dry_run {
                // No file is uploaded; each is reported.
                let (body, would) = files_unsent(body, &files)?;
                let mut reply = client
                    .post(&paths::collection(&resource, "dry-run"), &body)
                    .map_err(refused)?;
                if !would.is_empty() {
                    reply["would_upload"] = json!(would);
                }
                reply
            } else {
                let body = with_files(client, &resource, body, &files)?;
                client
                    .post_keyed(&paths::resource(&resource), &body, idempotency_key.as_deref())
                    .map_err(refused)?
            }
        }
        Command::Update {
            resource,
            id,
            input,
            if_version,
            files,
            dry_run,
        } => {
            let body = read_input(&input, !files.is_empty())?;
            let refused = |error| missing_input(error, !files.is_empty(), &input, &files);
            if dry_run {
                let (body, would) = files_unsent(body, &files)?;
                let path = paths::record_sub(&resource, &id, &["dry-run"]);
                let mut reply = client.patch(&path, &body, if_version.as_deref()).map_err(refused)?;
                if !would.is_empty() {
                    reply["would_upload"] = json!(would);
                }
                reply
            } else {
                let body = with_files(client, &resource, body, &files)?;
                client
                    .patch(&paths::record(&resource, &id), &body, if_version.as_deref())
                    .map_err(refused)?
            }
        }
        Command::Reorder {
            resource,
            id,
            after,
            before,
            top,
            bottom: _,
            if_version,
        } => {
            // clap requires exactly one place; `--bottom` is what's left.
            let body = match (after, before) {
                (Some(after), _) => json!({ "id": id, "after": after }),
                (_, Some(before)) => json!({ "id": id, "before": before }),
                _ if top => json!({ "id": id, "after": null }),
                _ => json!({ "id": id, "before": null }),
            };
            let path = paths::collection(&resource, "reorder");
            client.patch(&path, &body, if_version.as_deref())?
        }
        Command::Download {
            resource,
            id,
            field,
            output,
        } => {
            let path = paths::record_sub(&resource, &id, &["files", &field]);
            let (file, bytes) = client.download(&path, |name| match &output {
                Some(output) => PathBuf::from(output),
                None => PathBuf::from(download_name(name)),
            })?;
            json!({ "file": file.to_string_lossy(), "bytes": bytes })
        }
        Command::Artifact { kind, id, output } => {
            let path = match kind.as_str() {
                "run" => format!("/runs/{}/artifact", segment(&id)),
                "approval" => format!("/approvals/{}/artifact", segment(&id)),
                _ => format!("/artifacts/{}", segment(&id)),
            };
            let (file, bytes) = client.download(&path, |name| match &output {
                Some(output) => PathBuf::from(output),
                None => PathBuf::from(download_name(name)),
            })?;
            json!({ "file": file.to_string_lossy(), "bytes": bytes })
        }
        Command::Delete {
            resource,
            ids,
            yes,
            if_version,
            force,
            idempotency_key,
            reason,
            dry_run,
        } => {
            if !force && ids.len() != 1 {
                return Err("`delete` takes one id; `--force` takes up to 100".to_owned().into());
            }
            let id = ids.join(" ");
            // A dry run changes nothing, so it asks nothing.
            if !yes && !dry_run {
                if json || !std::io::stdin().is_terminal() {
                    return Err("refusing to delete without `--yes` when not interactive"
                        .to_owned()
                        .into());
                }
                let question = if force { "Delete permanently" } else { "Delete" };
                eprint!("{question} {resource} {id}? [y/N] ");
                let mut answer = String::new();
                std::io::stdin()
                    .read_line(&mut answer)
                    .map_err(|error| error.to_string())?;
                if !matches!(answer.trim(), "y" | "Y" | "yes") {
                    return Err("aborted".to_owned().into());
                }
            }
            if force {
                let mut body = json!({ "target_ids": ids });
                if let Some(key) = idempotency_key {
                    body["idempotency_key"] = key.into();
                }
                if let Some(reason) = reason {
                    body["reason"] = reason.into();
                }
                let path = paths::action(&resource, "@force_delete");
                client.post(&if dry_run { format!("{path}/dry-run") } else { path }, &body)?
            } else if dry_run {
                let path = paths::record_sub(&resource, &id, &["dry-run"]);
                client.delete(&path, if_version.as_deref())?
            } else {
                let reply = client.delete_keyed(
                    &paths::record(&resource, &id),
                    if_version.as_deref(),
                    idempotency_key.as_deref(),
                    reason.as_deref(),
                )?;
                // `202` with a receipt when the delete waits for the owner's confirmation,
                // or (a replayed key) the request as it ended.
                if reply.get("approval_id").is_some() {
                    reply
                } else {
                    json!({ "deleted": true, "resource": resource, "id": id })
                }
            }
        }
        Command::Approvals(command) => {
            let value = match command {
                ApprovalsCommand::List {
                    view,
                    status,
                    resource,
                    record,
                    page,
                    per_page,
                } => {
                    let query: Vec<(String, String)> = [
                        ("view", view),
                        ("status", status),
                        ("resource", resource),
                        ("record", record),
                        ("page", page.map(|page| page.to_string())),
                        ("per_page", per_page.map(|per_page| per_page.to_string())),
                    ]
                    .into_iter()
                    .filter_map(|(key, value)| Some((key.to_owned(), value?)))
                    .collect();
                    client.get("/approvals", &query)?
                }
                ApprovalsCommand::Waiting => client.get("/approvals/waiting", &[])?,
                ApprovalsCommand::Get { id } => client.get(&format!("/approvals/{}", segment(&id)), &[])?,
                ApprovalsCommand::Approve { id, reason } => client.post(
                    &format!("/approvals/{}/approve", segment(&id)),
                    &json!({ "reason": reason }),
                )?,
                ApprovalsCommand::Reject { id, reason } => client.post(
                    &format!("/approvals/{}/reject", segment(&id)),
                    &json!({ "reason": reason }),
                )?,
                ApprovalsCommand::Withdraw { id } => {
                    client.post(&format!("/approvals/{}/withdraw", segment(&id)), &json!({}))?
                }
            };
            if json { value } else { without_presentation(value) }
        }
        Command::Prefill { resource, action, id } => {
            let path = format!(
                "{}/actions/{}/prefill/{}",
                paths::resource(&resource),
                segment(&action),
                segment(&id)
            );
            let reply = client.get(&path, &[])?;
            if json { reply } else { reply["data"].clone() }
        }
        Command::Duplicate { resource, id, data } => {
            let draft = client.get(&paths::record_sub(&resource, &id, &["duplicate"]), &[])?;
            match data {
                None => draft,
                Some(text) => {
                    let Value::Object(changes) =
                        serde_json::from_str(&text).map_err(|error| format!("`--data` is not JSON: {error}"))?
                    else {
                        return Err("`--data` must be a JSON object".to_owned().into());
                    };
                    let mut record = match draft.get("data") {
                        Some(Value::Object(data)) => data.clone(),
                        _ => Map::new(),
                    };
                    record.extend(changes);
                    client.post(&paths::resource(&resource), &Value::Object(record))?
                }
            }
        }
        Command::Login { .. } | Command::Logout { .. } | Command::Profile(_) => {
            unreachable!("handled before connecting")
        }
        Command::Run(_) | Command::Runs(_) | Command::Import(_) | Command::Attach(_) | Command::Detach(_) => {
            unreachable!("handled with their exit codes")
        }
        Command::Tokens(_) => unreachable!("handled with its stdout rule"),
        Command::Upload { .. } => unreachable!("handled with its stdout rule"),
    }))
}

/// The fields the API adds to approvals for the SPA, left out of the terminal tables.
const PRESENTATION: [&str; 9] = [
    "provenance",
    "can_withdraw",
    "action_label",
    "action_description",
    "decision",
    "decided_by_id",
    "decision_kind",
    "target_ids_truncated",
    "target_query_hidden",
];

/// The records that changed since a request was made and their fields: `7: title, status; 9: title`.
fn changed_fields(changed: &Value) -> String {
    let texts = |value: &Value| -> Vec<String> {
        let values = value.as_array().into_iter().flatten();
        values.filter_map(Value::as_str).map(str::to_owned).collect()
    };
    let records = changed.as_array().into_iter().flatten();
    records
        .map(|record| {
            format!(
                "{}: {}",
                record["id"].as_str().unwrap_or_default(),
                texts(&record["fields"]).join(", ")
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// `value` without the approval presentation fields, so the tables keep their columns; an
/// approval's `run` sidecar reads `id (status)`, and `changed_since` stays when something changed,
/// as `id: field, field`.
pub(crate) fn without_presentation(mut value: Value) -> Value {
    let strip = |row: &mut Value| {
        if let Some(row) = row.as_object_mut() {
            for key in PRESENTATION {
                row.remove(key);
            }
            if let Some(preview) = row.get_mut("diff_preview").and_then(Value::as_object_mut) {
                preview.remove("changes_hidden");
            }
            let changed = changed_fields(&row.remove("changed_since").unwrap_or_default());
            if !changed.is_empty() {
                row.insert("changed_since".to_owned(), changed.into());
            }
            if let Some(run) = row.get_mut("run").filter(|run| run.is_object()) {
                *run = format!(
                    "{} ({})",
                    run["id"].as_str().unwrap_or_default(),
                    run["status"].as_str().unwrap_or_default()
                )
                .into();
            }
        }
    };
    match value.get_mut("data") {
        Some(Value::Array(rows)) => rows.iter_mut().for_each(strip),
        Some(row) => strip(row),
        None => {}
    }
    value
}

/// `--filter` arguments as query pairs (`field=value` → `filter[field]=value`).
pub(crate) fn filter_query(filters: &[String]) -> Result<Vec<(String, String)>, String> {
    filters
        .iter()
        .map(|filter| {
            let (field, value) = filter
                .split_once('=')
                .ok_or_else(|| format!("filters look like `field=value`, got `{filter}`"))?;
            Ok((filter_key(field), value.to_owned()))
        })
        .collect()
}

/// A page or record with its enum values replaced by their labels, read from the cached manifest
/// (for tables only; `--json` keeps raw values).
fn with_labels(mut response: Value, resource: &str, client: &Client, url: &str, token: &str) -> Value {
    let Ok(manifest) = manifest::holding(client, url, token, resource) else {
        return response;
    };
    let Some(res) = manifest["resources"]
        .as_array()
        .and_then(|resources| resources.iter().find(|res| res["slug"] == resource))
    else {
        return response;
    };
    // Record links print with their labels.
    label_record_links(&mut response, res);
    // Row tones are keyed by the record's key.
    if response.get("tones").is_some()
        && let Some(key) = res["id_field"].as_str()
    {
        response["key_field"] = key.into();
    }
    match res["fields"].as_array() {
        Some(fields) => relabel(response, fields),
        None => response,
    }
}

/// [`with_labels`] with the resource's manifest `fields`: an enum shows its option title, and
///  a `tags` or `multi_select` column joins its items as `a, b`, each mapped
/// through `items.oneOf`. Every other array (`Many` keys, raw JSON) is left as it is.
pub(crate) fn relabel(mut response: Value, fields: &[Value]) -> Value {
    let titles = |branches: &Value| -> Map<String, Value> {
        branches
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|branch| Some((branch["const"].as_str()?.to_owned(), branch.get("title")?.clone())))
            .collect()
    };
    let labels: Vec<(String, Map<String, Value>)> = fields
        .iter()
        .filter_map(|field| {
            let name = field["x-admin"]["name"].as_str()?.to_owned();
            let options = titles(&field["oneOf"]);
            (!options.is_empty()).then_some((name, options))
        })
        .collect();
    let joined: Vec<(String, Map<String, Value>)> = fields
        .iter()
        .filter(|field| matches!(field["x-admin"]["kind"].as_str(), Some("tags" | "multi_select")))
        .filter_map(|field| {
            Some((
                field["x-admin"]["name"].as_str()?.to_owned(),
                titles(&field["items"]["oneOf"]),
            ))
        })
        .collect();
    let relabel = |row: &mut Value| {
        for (name, options) in &labels {
            if let Some(value) = row.get_mut(name)
                && let Some(label) = value.as_str().and_then(|text| options.get(text))
            {
                *value = label.clone();
            }
        }
        for (name, options) in &joined {
            if let Some(value) = row.get_mut(name)
                && let Some(items) = value.as_array()
            {
                let text: Vec<String> = items
                    .iter()
                    .map(|item| item.as_str().and_then(|text| options.get(text)).unwrap_or(item))
                    .map(cell)
                    .collect();
                *value = Value::String(text.join(", "));
            }
        }
    };
    match response.get_mut("data") {
        Some(Value::Array(rows)) => rows.iter_mut().for_each(relabel),
        Some(row @ Value::Object(_)) => relabel(row),
        _ => {}
    }
    // A grouped page's run keys read as their rows do: an enum's option title.
    let by = response["groups"]["by"].as_str().map(str::to_owned);
    if let Some(options) = by.and_then(|by| labels.iter().find(|(name, _)| *name == by).map(|(_, options)| options))
        && let Some(Value::Array(items)) = response.get_mut("groups").and_then(|groups| groups.get_mut("items"))
    {
        for item in items {
            if let Some(key) = item.get_mut("key")
                && let Some(label) = key.as_str().and_then(|text| options.get(text))
            {
                *key = label.clone();
            }
        }
    }
    response
}

/// A nested problem's place: `variants[3].sku`, quoting keys that aren't plain identifiers
/// (`attributes["a.b"]`).
pub(crate) fn path_text(path: &Value) -> String {
    let mut text = path["field"].as_str().unwrap_or_default().to_owned();
    for segment in path["path"].as_array().into_iter().flatten() {
        match segment {
            Value::Number(index) => text.push_str(&format!("[{index}]")),
            Value::String(key)
                if key.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                    && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') =>
            {
                text.push('.');
                text.push_str(key);
            }
            other => text.push_str(&format!("[{other}]")),
        }
    }
    text
}

/// `10000` → `10,000`.
pub(crate) fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// `status` → `filter[status]`, `status[ne]` → `filter[status][ne]`.
pub(crate) fn filter_key(field: &str) -> String {
    match field.split_once('[') {
        Some((name, op)) => format!("filter[{name}][{op}"),
        None => format!("filter[{field}]"),
    }
}

/// `--filter name=value` flags as board-filter query pairs, `filter[name]=value`; a name given
/// more than once joins its values with commas (a multi-select's form).
pub(crate) fn board_filter_query(filters: &[String]) -> Result<Vec<(String, String)>, String> {
    let mut pairs: Vec<(String, Vec<String>)> = Vec::new();
    for flag in filters {
        let (name, value) = flag
            .split_once('=')
            .filter(|(name, _)| !name.is_empty())
            .ok_or_else(|| format!("`--filter` is `name=value` (got `{flag}`)."))?;
        match pairs.iter_mut().find(|(known, _)| known == name) {
            Some((_, values)) => values.push(value.to_owned()),
            None => pairs.push((name.to_owned(), vec![value.to_owned()])),
        }
    }
    Ok(pairs
        .into_iter()
        .map(|(name, values)| (format!("filter[{name}]"), values.join(",")))
        .collect())
}

/// `aggregate`'s query: the spec keys (each `--by` as its own `by`), then the list's narrowing
/// parameters, `--filter` parsed as `list` parses it.
#[expect(clippy::too_many_arguments, reason = "the command's flags, spelled out")]
pub(crate) fn aggregate_query(
    measure: String,
    by: Vec<String>,
    over: Option<String>,
    range: Option<String>,
    top: Option<u8>,
    filters: &[String],
    q: Option<String>,
    view: Option<String>,
    trashed: Option<String>,
) -> Result<Vec<(String, String)>, String> {
    let mut query = vec![("measure".to_owned(), measure)];
    query.extend(by.into_iter().map(|by| ("by".to_owned(), by)));
    for (key, value) in [
        ("over", over),
        ("range", range),
        ("top", top.map(|top| top.to_string())),
        ("q", q),
        ("view", view),
        ("trashed", trashed),
    ] {
        if let Some(value) = value {
            query.push((key.to_owned(), value));
        }
    }
    query.extend(filter_query(filters)?);
    Ok(query)
}

/// The JSON body from `--data`, `--input FILE` (`-` for stdin), or, where the command needs one,
/// piped stdin.
///
/// A command that can do without a body reads stdin only when told to. A pipe it was merely started
/// with may never close (an agent's harness, a job runner), or may belong to someone else: the list
/// a `while read` loop is working through.
pub(crate) fn read_input(args: &InputArgs, optional: bool) -> Result<Value, String> {
    let text = match (&args.data, &args.input) {
        (Some(data), _) => data.clone(),
        (None, Some(path)) if path == "-" => read_stdin()?,
        (None, Some(path)) => std::fs::read_to_string(path).map_err(|error| format!("can't read {path}: {error}"))?,
        (None, None) if optional => return Ok(Value::Object(Map::new())),
        (None, None) if !std::io::stdin().is_terminal() => read_stdin()?,
        (None, None) => return Err("provide the record as `--data JSON`, `--input FILE`, or on stdin".to_owned()),
    };
    if text.trim().is_empty() && optional {
        return Ok(Value::Object(Map::new()));
    }
    let value: Value = serde_json::from_str(&text).map_err(|error| format!("invalid JSON: {error}"))?;
    if value.is_object() {
        Ok(value)
    } else {
        Err("the body must be a JSON object".to_owned())
    }
}

/// `error`, with how to send a body when the server refused inputs that a request without one left
/// out. `optional` as [`read_input`] got it: with a required body, a piped one was read and sent.
/// `files` came as `--file`, so their problems aren't a missing body's.
pub(crate) fn missing_input(error: ApiError, optional: bool, args: &InputArgs, files: &[String]) -> Failure {
    /// The request's own members, never an input.
    const ENVELOPE: [&str; 4] = ["target_ids", "target_query", "expected_versions", "idempotency_key"];
    let sent = |field: &str| {
        ENVELOPE.contains(&field)
            // A condition of `--filter` or `--query`.
            || field.starts_with("filter.")
            || field.starts_with("filters.")
            || files
                .iter()
                .any(|file| file.split_once('=').is_some_and(|(name, _)| name == field))
    };
    let missing = optional
        && error.status == 422
        && args.data.is_none()
        && args.input.is_none()
        && error.body["error"]["fields"]
            .as_object()
            .is_some_and(|fields| fields.keys().any(|field| !sent(field)));
    let mut failure = Failure::from(error);
    if missing {
        failure.hint =
            Some("no body was sent; pass one with `--data JSON` or `--input FILE` (`--input -` reads stdin)");
    }
    failure
}

fn read_stdin() -> Result<String, String> {
    let mut text = String::new();
    std::io::stdin()
        .read_to_string(&mut text)
        .map_err(|error| error.to_string())?;
    Ok(text)
}
