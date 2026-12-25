//! Links into the panel in tool replies: what a tool read or did, opened in the SPA by the person
//! who reads the reply. A link carries no token, tenant or impersonation: the panel signs its
//! reader in and shows only what that reader may see.

use super::*;

/// Whether `ctx`'s replies carry panel links: the panel has a web path, the context isn't
/// impersonating, and someone reads the reply — a person, an agent acting for one, or (with the
/// panel's opt-in) any agent or service.
pub(crate) fn links_for(rt: &PanelRuntime, ctx: &AdminContext) -> bool {
    if rt.web_path().is_none() || ctx.impersonating().is_some() {
        return false;
    }
    ctx.actor.is_human() || ctx.actor.on_behalf_of.is_some() || rt.agent_panel_links()
}

/// The link for what `op` on `slug` answered with `output`, from the call's arguments.
fn panel_path(rt: &PanelRuntime, slug: &str, op: &ToolOp, args: &JsonObject, output: &ToolOutput) -> Option<String> {
    let web = rt.web_path()?;
    let key = |value: &Value| match value {
        Value::String(key) => Some(key.clone()),
        Value::Number(key) => Some(key.to_string()),
        _ => None,
    };
    match op {
        ToolOp::Get | ToolOp::Widgets => Some(crate::link::panel_record_path(web, slug, &key(args.get("id")?)?)),
        ToolOp::List => crate::link::panel_list_path(web, slug, &call::list_request(args).ok()?),
        ToolOp::ListWidgets => crate::link::panel_list_path(web, slug, &call::list_arguments(args).ok()?),
        // The list's own query, then the Explore tab's keys in the SPA's order.
        ToolOp::Aggregate => {
            let list = crate::link::panel_list_path(web, slug, &call::list_arguments(args).ok()?)?;
            let mut keys = form_urlencoded::Serializer::new(String::new());
            keys.append_pair("explore", "1");
            keys.append_pair("measure", args.get("measure")?.as_str()?);
            for by in args.get("by").and_then(Value::as_array).into_iter().flatten() {
                keys.append_pair("by", by.as_str()?);
            }
            for key in ["over", "range"] {
                if let Some(value) = args.get(key).and_then(Value::as_str) {
                    keys.append_pair(key, value);
                }
            }
            if let Some(top) = args.get("top").and_then(Value::as_u64) {
                keys.append_pair("top", &top.to_string());
            }
            let separator = if list.contains('?') { '&' } else { '?' };
            Some(format!("{list}{separator}{}", keys.finish()))
        }
        ToolOp::Action(_) => {
            let outcome = &output.value;
            if outcome["status"] != "completed" {
                return None;
            }
            let rejected: Vec<&str> = outcome["outcomes"]["rejected"]
                .as_array()
                .map(|rejected| rejected.iter().filter_map(|target| target["id"].as_str()).collect())
                .unwrap_or_default();
            let completed: Vec<String> = args
                .get("target_ids")?
                .as_array()?
                .iter()
                .filter_map(key)
                .filter(|id| !rejected.contains(&id.as_str()))
                .collect();
            match completed.as_slice() {
                [] => None,
                [one] => Some(crate::link::panel_record_path(web, slug, one)),
                several => {
                    let res = rt.resource(slug)?;
                    let request = ListRequest {
                        conditions: vec![crate::security::enforce::Condition {
                            field: res.id_field().to_owned(),
                            op: Some("in".to_owned()),
                            value: Value::Array(several.iter().cloned().map(Value::String).collect()),
                            explicit_op: true,
                        }],
                        ..ListRequest::default()
                    };
                    crate::link::panel_list_path(web, slug, &request)
                }
            }
        }
        _ => None,
    }
}

/// Adds the panel link to `output` (`panel_url`, and an `Open in panel` line after the answer)
/// when `ctx`'s replies carry one and the call has a page in the panel.
pub(crate) fn attach(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    op: &ToolOp,
    args: &JsonObject,
    output: &mut ToolOutput,
) {
    if output.is_error || !links_for(rt, ctx) {
        return;
    }
    let Some(path) = panel_path(rt, slug, op, args, output) else {
        return;
    };
    let Some(object) = output.value.as_object_mut() else {
        return;
    };
    let (url, line) = match crate::oauth::origin() {
        Some(origin) => {
            let url = format!("{origin}{path}");
            let line = format!("Open in panel: {url}");
            (url, line)
        }
        None => {
            let line = format!("Open in panel (relative to the panel's site): {path}");
            (path, line)
        }
    };
    object.insert("panel_url".to_owned(), Value::String(url));
    output.content.push(ToolContent::Text(line));
}
