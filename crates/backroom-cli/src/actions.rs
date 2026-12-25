//! `backroom run` and the relation built-ins: an action, its dry run, its files and following its run.

use super::*;

/// `backroom run`: the action, its dry run (`--dry-run`), or its run followed to the end
/// (`--wait`). A secret in the reply prints alone on stdout unless `--json` was given.
pub(crate) fn run_action(
    args: RunArgs,
    client: &Client,
    url: &str,
    token: &str,
    json: bool,
    explicit_json: bool,
) -> Result<Reply, Failure> {
    let path = paths::action(&args.resource, &args.action);
    let mut body = Map::new();
    let query = match (&args.target_query, args.all) {
        (Some(text), _) => Some(read_target_query(text)?),
        (None, true) => Some(target_query(args.q, args.view, &args.filters)?),
        (None, false) => None,
    };
    match query {
        Some(query) => body.insert("target_query".to_owned(), query),
        None => body.insert("target_ids".to_owned(), json!(args.targets)),
    };
    let input = read_input(&args.input, true)?;
    let refused = |error| missing_input(error, true, &args.input, &args.files);
    let input = with_action_files(client, url, token, &args.resource, &args.action, input, &args.files)?;
    body.insert("input".to_owned(), input);
    let key = match args.idempotency_key {
        Some(key) => Some(key),
        // A secret is shown once per request: each invocation is a new one.
        None if !args.dry_run && reveals(client, url, token, &args.resource, &args.action) => Some(new_key()),
        None => None,
    };
    if let Some(key) = key {
        body.insert("idempotency_key".to_owned(), key.into());
    }
    if let Some(reason) = args.reason {
        body.insert("reason".to_owned(), reason.into());
    }
    if !args.expect_versions.is_empty() {
        body.insert(
            "expected_versions".to_owned(),
            expected_versions(&args.expect_versions)?,
        );
    }
    let body = Value::Object(body);
    if args.dry_run {
        let reply = client.post(&format!("{path}/dry-run"), &body).map_err(refused)?;
        let code = reply_code(&reply).unwrap_or(0);
        return Ok(Reply {
            code,
            ..Reply::from(Some(reply))
        });
    }
    let reply = client.post(&path, &body).map_err(refused)?;
    if !explicit_json && let Some(secret) = reply["reveal"]["value"].as_str() {
        outln!("{secret}");
        if std::io::stderr().is_terminal() {
            let label = reply["reveal"]["label"].as_str().unwrap_or("Secret");
            eprintln!("{label}: shown once; it can't be shown again.");
            if let Some(note) = reply["reveal"]["note"].as_str() {
                eprintln!("{note}");
            }
        }
        return Ok(None.into());
    }
    if !args.wait {
        // Without `--wait`, a request waiting for approval still exits 6, as a delete waiting
        // for confirmation does; a queued run has started (0). An action that skipped some of its
        // targets exits 4, as a followed run that skipped some does.
        let skipped = reply["outcomes"]["rejected"]
            .as_array()
            .is_some_and(|rejected| !rejected.is_empty());
        let code = reply_code(&reply).unwrap_or(if skipped { EXIT_PARTIAL } else { 0 });
        return Ok(Reply {
            code,
            ..Reply::from(Some(reply)).cards(Cards::Outcome)
        });
    }
    follow_reply(client, reply, json)
}

/// `--expect-version ID=VERSION` flags as the request's `expected_versions` object.
pub(crate) fn expected_versions(flags: &[String]) -> Result<Value, String> {
    let mut versions = Map::new();
    for flag in flags {
        let (id, version) = flag
            .rsplit_once('=')
            .filter(|(id, version)| !id.is_empty() && !version.is_empty())
            .ok_or_else(|| format!("--expect-version looks like `ID=VERSION`, got `{flag}`"))?;
        versions.insert(id.to_owned(), version.into());
    }
    Ok(Value::Object(versions))
}

/// `backroom attach|detach <resource> <id> <relation> <ids…>`: `@attach.<relation>` /
/// `@detach.<relation>` on one record. Exits 0 when done, 6 while it waits for a person's approval,
/// 3 when refused, 1 otherwise. A dry run on a terminal reads as lines (`Would attach: Mugs (3)`).
pub(crate) fn relation_builtin(verb: &str, args: RelationArgs, client: &Client, json: bool) -> Result<Reply, Failure> {
    let path = paths::action(&args.resource, &format!("@{verb}.{}", args.relation));
    let mut body = json!({ "target_ids": [args.id], "input": { "ids": relation_ids(&args.ids) } });
    if let Some(key) = args.idempotency_key {
        body["idempotency_key"] = key.into();
    }
    if let Some(reason) = args.reason {
        body["reason"] = reason.into();
    }
    if args.dry_run {
        let reply = client.post(&format!("{path}/dry-run"), &body)?;
        if !json && let Some(text) = relation_dry_text(&reply, &args.relation) {
            outln!("{text}");
            return Ok(None.into());
        }
        return Ok(Some(reply).into());
    }
    let reply = client.post(&path, &body)?;
    let code = reply_code(&reply).unwrap_or(0);
    Ok(Reply {
        value: Some(reply),
        code,
        cards: Cards::Outcome,
    })
}

/// Keys as typed: the literal strings. The kernel canonicalizes each by the target's declared key
/// type (`"3"` is the integer key 3; on a text key `"001"` stays `"001"`).
pub(crate) fn relation_ids(ids: &[String]) -> Value {
    Value::Array(ids.iter().map(|id| Value::from(id.as_str())).collect())
}

/// A relation built-in's dry run as lines: what would be attached and detached (`Title (key)`),
/// how many requested keys would stay unchanged, and the approval it would wait for.
pub(crate) fn relation_dry_text(reply: &Value, relation: &str) -> Option<String> {
    let plan = reply["changes"].get(0)?.get("relations")?.get(relation)?;
    let keys = |entries: &Value| -> String {
        let names: Vec<String> = entries
            .as_array()
            .into_iter()
            .flatten()
            .map(|entry| {
                let key = match &entry["id"] {
                    Value::String(key) => key.clone(),
                    other => other.to_string(),
                };
                match entry["title"].as_str() {
                    Some(title) => format!("{title} ({key})"),
                    None => key,
                }
            })
            .collect();
        if names.is_empty() {
            "none".to_owned()
        } else {
            names.join(", ")
        }
    };
    let approval = match reply["approval"]["by"].as_array() {
        Some(by) => format!(
            "needed ({})",
            by.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")
        ),
        None => "none".to_owned(),
    };
    Some(format!(
        "Would attach: {}\nWould detach: {}\nUnchanged: {}\nApproval: {approval}",
        keys(&plan["attach"]),
        keys(&plan["detach"]),
        plan["unchanged"].as_u64().unwrap_or_default()
    ))
}

/// `--wait` on an action's reply: a queued run is followed to its end; a pending approval exits 6
/// at once; a replayed receipt of a run that ended exits by its status; a replayed approval that
/// handed off to a run follows the run.
fn follow_reply(client: &Client, reply: Value, json: bool) -> Result<Reply, Failure> {
    let status = reply["status"].as_str().unwrap_or_default().to_owned();
    // Piped, `--wait` prints one JSON value per line.
    let shown = |code: u8| {
        if json {
            outln!("{}", serde_json::to_string(&reply).unwrap_or_default());
            Reply {
                value: None,
                code,
                cards: Cards::None,
            }
        } else {
            Reply {
                value: Some(reply.clone()),
                code,
                cards: Cards::Outcome,
            }
        }
    };
    if reply.get("approval_id").is_some() {
        return match (status.as_str(), reply["run_id"].as_str()) {
            ("pending_approval", _) => Ok(shown(EXIT_PENDING)),
            ("approved", Some(run_id)) => follow(client, run_id, json),
            ("executed", _) => Ok(shown(0)),
            _ => Ok(shown(EXIT_ENDED_BADLY)),
        };
    }
    let Some(run_id) = reply["run_id"].as_str() else {
        return Ok(shown(0));
    };
    if status == "queued" {
        return follow(client, run_id, json);
    }
    let run = match reply.get("run").filter(|run| run.is_object()) {
        Some(run) => run.clone(),
        None => client.get(&format!("/runs/{}", segment(run_id)), &[])?["data"].clone(),
    };
    Ok(shown(exit_code(&run)))
}

/// How often `--wait` reads the run.
const WAIT_POLL: std::time::Duration = std::time::Duration::from_secs(1);

/// Follows run `id` to its end: one JSON line per change when piped (or with `--json`), a progress
/// line on a terminal, then the run. Exits by how it ended.
pub(crate) fn follow(client: &Client, id: &str, json: bool) -> Result<Reply, Failure> {
    let run = watch(client, id, json, json)?;
    let code = exit_code(&run);
    Ok(Reply {
        value: (!json).then_some(run),
        code,
        cards: Cards::Run,
    })
}

/// Follows run `id` to its end quietly, with the progress line on a terminal: the run as it ended.
pub(crate) fn wait(client: &Client, id: &str, json: bool) -> Result<Value, Failure> {
    watch(client, id, json, false)
}

/// Reads run `id` until it ends: each change as a JSON line when `lines`, else a progress line
/// on a terminal (unless `json`).
fn watch(client: &Client, id: &str, json: bool, lines: bool) -> Result<Value, Failure> {
    let line = !json && std::io::stderr().is_terminal();
    let mut last: Option<Value> = None;
    loop {
        let run = client.get(&format!("/runs/{}", segment(id)), &[])?["data"].clone();
        let changed = last
            .as_ref()
            .is_none_or(|before| ["status", "progress", "note"].iter().any(|key| before[key] != run[key]));
        if changed && lines {
            outln!("{}", serde_json::to_string(&run).unwrap_or_default());
        } else if changed && line {
            eprint!("\r\x1b[2K{}", progress_line(&run));
        }
        if is_terminal(&run) {
            if line {
                eprintln!();
            }
            return Ok(run);
        }
        last = Some(run);
        std::thread::sleep(WAIT_POLL);
    }
}

fn is_terminal(run: &Value) -> bool {
    !matches!(run["status"].as_str(), Some("queued" | "running"))
}

/// 0 for a clean success, 4 with failed or skipped targets, 5 for any other end.
fn exit_code(run: &Value) -> u8 {
    let count = |key: &str| run["progress"][key].as_u64().unwrap_or(0);
    match run["status"].as_str() {
        Some("succeeded") if count("failed") > 0 || count("skipped") > 0 => EXIT_PARTIAL,
        Some("succeeded") => 0,
        _ => EXIT_ENDED_BADLY,
    }
}

/// `running  12/40  failed 1  skipped 2  Sweeping.`
pub(crate) fn progress_line(run: &Value) -> String {
    let progress = &run["progress"];
    let total = progress["total"]
        .as_u64()
        .map_or_else(|| "?".to_owned(), |total| total.to_string());
    let mut line = format!(
        "{}  {}/{total}",
        run["status"].as_str().unwrap_or_default(),
        progress["done"].as_u64().unwrap_or(0)
    );
    for key in ["failed", "skipped"] {
        if let Some(count) = progress[key].as_u64().filter(|count| *count > 0) {
            line.push_str(&format!("  {key} {count}"));
        }
    }
    if let Some(note) = run["note"].as_str() {
        line.push_str(&format!("  {note}"));
    }
    line
}

/// The cached manifest's entry for `action` of `resource`.
fn manifest_action(client: &Client, url: &str, token: &str, resource: &str, action: &str) -> Option<Value> {
    let manifest = manifest::holding(client, url, token, resource).ok()?;
    find_manifest_action(&manifest, resource, action)
}

/// `action` of `resource` in `manifest`: a resource's own action, or a `page.{id}`
/// owner's, from the page's header actions and its action sections, its tabs' included.
fn find_manifest_action(manifest: &Value, resource: &str, action: &str) -> Option<Value> {
    if let Some(page) = resource.strip_prefix("page.") {
        let page = manifest["pages"]
            .as_array()?
            .iter()
            .find(|candidate| candidate["id"] == page)?;
        let tabs = page["tabs"].as_array().into_iter().flatten();
        let sections = page["sections"]
            .as_array()
            .into_iter()
            .flatten()
            .chain(tabs.flat_map(|tab| tab["sections"].as_array().into_iter().flatten()));
        let entries = page["actions"].as_array().into_iter().flatten().chain(
            sections
                .filter(|section| section["kind"] == "actions")
                .flat_map(|section| section["actions"].as_array().into_iter().flatten()),
        );
        return entries
            .filter(|entry| entry["resource"] == resource && entry["action"] == action)
            .find_map(|entry| entry.get("schema").filter(|schema| schema.is_object()).cloned());
    }
    manifest["resources"]
        .as_array()
        .and_then(|resources| resources.iter().find(|res| res["slug"] == resource))
        .and_then(|res| res["actions"].as_array())
        .and_then(|actions| actions.iter().find(|candidate| candidate["name"] == action))
        .cloned()
}

/// Whether an input's schema takes a list of files: it has `items`, or its `type` is `array`
/// (alone, or in a list such as `Option<Vec<Upload>>`'s `["array", "null"]`).
fn takes_list(property: &Value) -> bool {
    property.get("items").is_some()
        || property["type"] == "array"
        || property["type"]
            .as_array()
            .is_some_and(|types| types.iter().any(|kind| kind == "array"))
}

/// Whether the cached manifest says `action` of `resource` shows a secret.
fn reveals(client: &Client, url: &str, token: &str, resource: &str, action: &str) -> bool {
    manifest_action(client, url, token, resource, action).is_some_and(|found| found["reveals"] == true)
}

/// `input` with each `--file INPUT=PATH` uploaded to `@action.input` and set to
/// `{ "upload": token }`. An input given more than once, or a list in the action's schema, collects
/// its tokens into an array in order. Every flag is checked (its form, its file, an input not
/// already in `input`) before the first upload.
fn with_action_files(
    client: &Client,
    url: &str,
    token: &str,
    resource: &str,
    action: &str,
    mut input: Value,
    files: &[String],
) -> Result<Value, Failure> {
    if files.is_empty() {
        return Ok(input);
    }
    let mut groups: Vec<(&str, Vec<&Path>)> = Vec::new();
    for flag in files {
        let Some((name, path)) = flag
            .split_once('=')
            .filter(|(name, path)| !name.is_empty() && !path.is_empty())
        else {
            return Err(format!("`--file` takes INPUT=PATH; got `{flag}`").into());
        };
        if input.get(name).is_some() {
            return Err(format!("`{name}` is given more than once").into());
        }
        let path = Path::new(path);
        if !path.is_file() {
            return Err(format!("can't read {}: not a file", path.display()).into());
        }
        match groups.iter_mut().find(|(seen, _)| *seen == name) {
            Some((_, paths)) => paths.push(path),
            None => groups.push((name, vec![path])),
        }
    }
    let entry = manifest_action(client, url, token, resource, action);
    for (name, paths) in groups {
        let list = paths.len() > 1
            || entry
                .as_ref()
                .is_some_and(|entry| takes_list(&entry["input_schema"]["properties"][name]));
        // A kernel action's own leading `@` is dropped, as the server names the target.
        let field = format!("@{}.{name}", action.strip_prefix('@').unwrap_or(action));
        let mut tokens = Vec::new();
        for path in paths {
            let receipt = client.upload(resource, &field, path)?;
            let upload = receipt["upload"]
                .as_str()
                .ok_or_else(|| "the server's reply has no upload token".to_owned())?;
            tokens.push(json!({ "upload": upload }));
        }
        input[name] = if list { Value::Array(tokens) } else { tokens.remove(0) };
    }
    Ok(input)
}

/// A fresh idempotency key: `cli-` and 32 hex digits from the clock, the process, and a counter.
fn new_key() -> String {
    use sha2::{Digest, Sha256};
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let mut hasher = Sha256::new();
    hasher.update(now.as_nanos().to_le_bytes());
    hasher.update(std::process::id().to_le_bytes());
    hasher.update(COUNTER.fetch_add(1, Ordering::Relaxed).to_le_bytes());
    let digest = hex::encode(hasher.finalize());
    format!("cli-{}", &digest[..32])
}

/// `--target-query JSON` or `--target-query @file`: a JSON object.
fn read_target_query(text: &str) -> Result<Value, String> {
    let text = match text.strip_prefix('@') {
        Some(path) => std::fs::read_to_string(path).map_err(|error| format!("can't read {path}: {error}"))?,
        None => text.to_owned(),
    };
    let value: Value = serde_json::from_str(&text).map_err(|error| format!("`--target-query` is not JSON: {error}"))?;
    if value.is_object() {
        Ok(value)
    } else {
        Err("`--target-query` must be a JSON object".to_owned())
    }
}

/// `--all` with `-q`, `--view` and `--filter`s as a target query: `field[op]=value` goes to
/// `filters` (`{ field: { op: value } }`), `name=value` to `inputs` (as `filter[name]=value` in a
/// list URL: a field's equality or a named filter's input).
fn target_query(q: Option<String>, view: Option<String>, filters: &[String]) -> Result<Value, String> {
    let mut query = Map::new();
    let mut conditions = Map::new();
    let mut inputs = Map::new();
    for filter in filters {
        let (key, value) = filter
            .split_once('=')
            .ok_or_else(|| format!("filters look like `field=value`, got `{filter}`"))?;
        match key.split_once('[') {
            Some((field, op)) => {
                let op = op
                    .strip_suffix(']')
                    .filter(|op| !op.is_empty())
                    .ok_or_else(|| format!("filters look like `field[op]=value`, got `{filter}`"))?;
                let entry = conditions
                    .entry(field.to_owned())
                    .or_insert_with(|| Value::Object(Map::new()));
                if let Some(entry) = entry.as_object_mut() {
                    entry.insert(op.to_owned(), value.into());
                }
            }
            None => {
                inputs.insert(key.to_owned(), value.into());
            }
        }
    }
    if let Some(q) = q {
        query.insert("q".to_owned(), q.into());
    }
    if !conditions.is_empty() {
        query.insert("filters".to_owned(), Value::Object(conditions));
    }
    if !inputs.is_empty() {
        query.insert("inputs".to_owned(), Value::Object(inputs));
    }
    if let Some(view) = view {
        query.insert("view".to_owned(), view.into());
    }
    Ok(Value::Object(query))
}
