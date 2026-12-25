//! `backroom page`.

use super::*;

/// `backroom page <id>`: the page's items (as `widgets` renders them), each record section's fields
/// (never the key) and each header action as a `backroom run` line; with `--section`, the
/// section's update (`--if-version` required, `--file` uploads first).
pub(crate) fn page_command(
    client: &Client,
    url: &str,
    token: &str,
    args: PageArgs,
    json: bool,
) -> Result<Value, Failure> {
    let manifest = manifest::holding(client, url, token, &format!("page.{}", args.id))?;
    let page = manifest["pages"]
        .as_array()
        .and_then(|pages| pages.iter().find(|page| page["id"] == args.id.as_str()))
        .cloned()
        .ok_or_else(|| unseen_page(&args.id))?;
    let base = format!("/pages/{}", segment(&args.id));
    let sections: Vec<&Value> = page["sections"].as_array().into_iter().flatten().collect();
    if let Some(section) = &args.section {
        let Some(version) = &args.if_version else {
            return Err(format!(
                "`--section` needs `--if-version` (the section's version, from `{} page`)",
                client.brand().bin()
            )
            .into());
        };
        let resource = sections
            .iter()
            .find(|block| block["kind"] == "record" && block["section"] == section.as_str())
            .and_then(|block| block["resource"].as_str())
            .ok_or_else(|| format!("page `{}` has no record section `{section}` you may see", args.id))?;
        let body = with_files(
            client,
            resource,
            read_input(&args.input, !args.files.is_empty())?,
            &args.files,
        )?;
        return client
            .patch(&format!("{base}/sections/{}", segment(section)), &body, Some(version))
            .map_err(|error| missing_input(error, !args.files.is_empty(), &args.input, &args.files));
    }
    let mut query: Vec<(String, String)> = args
        .range
        .into_iter()
        .map(|range| ("range".to_owned(), range))
        .collect();
    query.extend(board_filter_query(&args.filters)?);
    let items = if sections.iter().any(|block| block["kind"] == "board") {
        client.get(&format!("{base}/items"), &query)?["data"].clone()
    } else {
        json!([])
    };
    let mut records = Vec::new();
    for block in sections.iter().filter(|block| block["kind"] == "record") {
        let section = block["section"].as_str().unwrap_or_default();
        let mut entry = json!({ "section": section, "title": block["title"], "resource": block["resource"] });
        match client.get(&format!("{base}/sections/{}", segment(section)), &[]) {
            Ok(reply) => {
                for member in ["data", "version", "editable"] {
                    entry[member] = reply[member].clone();
                }
            }
            Err(error) if error.status == 404 => entry["unavailable"] = true.into(),
            Err(error) => return Err(error.into()),
        }
        records.push(entry);
    }
    let actions: Vec<String> = page["actions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|action| {
            Some(format!(
                "{} run {} {}",
                client.brand().bin(),
                action["resource"].as_str()?,
                action["action"].as_str()?
            ))
        })
        .collect();
    let every_action = page_actions(client.brand(), &page);
    let filters: Vec<Value> = page["filters"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|filter| {
            let mut entry = json!({ "name": filter["name"], "kind": filter["kind"], "default": filter["default"] });
            if let Some(options) = filter["options"].as_array().filter(|options| !options.is_empty()) {
                entry["options"] = options.iter().map(|option| option["value"].clone()).collect();
            }
            if let Some(presets) = filter.get("presets") {
                entry["presets"] = presets.clone();
            }
            entry
        })
        .collect();
    let tabs: Vec<Value> = page["tabs"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|tab| json!({ "id": tab["id"], "label": tab["label"] }))
        .collect();
    if json {
        return Ok(json!({
            "id": page["id"],
            "title": page["title"],
            "tabs": tabs,
            "filters": filters,
            "items": items,
            "sections": records,
            "actions": actions,
            "all_actions": every_action,
        }));
    }
    let mut out = page["title"].as_str().unwrap_or(&args.id).to_owned();
    if items.as_array().is_some_and(|items| !items.is_empty()) {
        out.push_str(&format!("\n\n{}", render_as(&json!({ "data": items }), Cards::None)));
    }
    for record in &records {
        let title = record["title"].as_str().unwrap_or_default();
        let section = record["section"].as_str().unwrap_or_default();
        if record["unavailable"] == true {
            out.push_str(&format!(
                "\n\nSection {title} ({section})\nThis section isn't available to you."
            ));
            continue;
        }
        let editable = if record["editable"] == true { "" } else { ", read-only" };
        out.push_str(&format!(
            "\n\nSection {title} ({section}{editable})\n{}",
            render_as(
                &json!({ "data": record["data"], "version": record["version"] }),
                Cards::None
            )
        ));
    }
    if !every_action.is_empty() {
        let lines: Vec<String> = every_action
            .iter()
            .map(|action| {
                let place = action["tab"]
                    .as_str()
                    .map_or_else(String::new, |tab| format!("  ({tab})"));
                format!("{}{place}", action["command"].as_str().unwrap_or_default())
            })
            .collect();
        out.push_str(&format!("\n\nActions\n{}", lines.join("\n")));
    }
    if !filters.is_empty() {
        let lines: Vec<String> = filters
            .iter()
            .map(|filter| {
                let values = filter
                    .get("options")
                    .or_else(|| filter.get("presets"))
                    .and_then(Value::as_array)
                    .map(|values| values.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("|"))
                    .unwrap_or_default();
                format!("--filter {}={values}", filter["name"].as_str().unwrap_or_default())
            })
            .collect();
        out.push_str(&format!("\n\nBoard filters\n{}", lines.join("\n")));
    }
    Ok(Value::String(out))
}

/// Every action of a page: its header actions, then those of its action sections, then those
/// in its tabs, each `{ resource, action, label, tab, inputs, command }` (`tab` is the tab's label,
/// `null` outside tabs).
fn page_actions(brand: &Brand, page: &Value) -> Vec<Value> {
    let mut found: Vec<Value> = Vec::new();
    let mut add = |action: &Value, tab: Option<&Value>| {
        let (Some(resource), Some(name)) = (action["resource"].as_str(), action["action"].as_str()) else {
            return;
        };
        if found
            .iter()
            .any(|known| known["resource"] == resource && known["action"] == name)
        {
            return;
        }
        let schema = &action["schema"];
        let inputs: Vec<&String> = schema["input_schema"]["properties"]
            .as_object()
            .map(|properties| properties.keys().collect())
            .unwrap_or_default();
        found.push(json!({
            "resource": resource,
            "action": name,
            "label": schema["label"],
            "tab": tab.cloned().unwrap_or(Value::Null),
            "inputs": inputs,
            "command": format!("{} run {resource} {name}", brand.bin()),
        }));
    };
    let blocks = |sections: &Value| -> Vec<Value> {
        sections
            .as_array()
            .into_iter()
            .flatten()
            .filter(|block| block["kind"] == "actions")
            .flat_map(|block| block["actions"].as_array().cloned().unwrap_or_default())
            .collect()
    };
    for action in page["actions"].as_array().into_iter().flatten() {
        add(action, None);
    }
    for action in blocks(&page["sections"]) {
        add(&action, None);
    }
    for tab in page["tabs"].as_array().into_iter().flatten() {
        let label = if tab["label"].is_string() {
            &tab["label"]
        } else {
            &tab["id"]
        };
        for action in blocks(&tab["sections"]) {
            add(&action, Some(label));
        }
    }
    found
}

/// A page the schema doesn't list for this token: hidden or missing, the same `not_found` the
/// panel answers for it (no request was made).
fn unseen_page(id: &str) -> Failure {
    Failure {
        message: format!("no page `{id}` you may see (not found)"),
        body: Some(json!({ "error": {
            "code": "not_found",
            "status": 404,
            "message": format!("No page `{id}` you may see."),
        } })),
        hint: None,
        code: 1,
    }
}
