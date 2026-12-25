//! `backroom import`: a CSV or JSONL file checked, then committed through the panel's two import
//! actions, with each run's errors file saved next to the file (when there is one: `--commit` takes
//! a run id, no local file).

use super::*;

/// `backroom import`'s arguments.
#[derive(Args)]
pub(crate) struct ImportArgs {
    resource: String,
    /// The CSV or JSONL file (omit when using `--commit`).
    #[arg(required_unless_present = "commit", conflicts_with = "commit")]
    file: Option<String>,
    /// Commit a succeeded `--check-only` run by its run id, instead of uploading and checking
    /// again. It takes no file, so no errors file is saved either: if the summary counts rejected
    /// or failed rows, download it with `{bin} artifact run <id>`, the id of the commit's own run
    /// (`commit.id` with `--json`, or from `{bin} runs list`).
    #[arg(long, value_name = "RUN_ID", conflicts_with_all = ["file", "check_only", "mode", "format", "delimiter", "maps"])]
    commit: Option<String>,
    /// How rows become records (the resource's only mode by default).
    #[arg(long, value_parser = ["create", "update", "upsert"])]
    mode: Option<String>,
    /// The file's format (by default from its extension).
    #[arg(long, value_parser = ["csv", "jsonl"])]
    format: Option<String>,
    /// The CSV delimiter: `,`, `;` or `tab` (default `,`).
    #[arg(long, value_parser = [",", ";", "tab"])]
    delimiter: Option<String>,
    /// A header that isn't a field name, as `Header=field` (repeatable).
    #[arg(long = "map")]
    maps: Vec<String>,
    /// Check the file and stop: nothing is written.
    #[arg(long, conflicts_with = "yes")]
    check_only: bool,
    /// Commit without asking.
    #[arg(long)]
    yes: bool,
    /// Why you ask, shown to whoever approves a commit that waits. Not kept when it runs at once.
    #[arg(long, conflicts_with = "check_only")]
    reason: Option<String>,
}

/// How many row errors a terminal shows; the errors file has them all.
const SHOWN_ERRORS: usize = 20;

/// Checks the file, prints the report and saves its errors file; then, unless `--check-only`,
/// asks (or takes `--yes`), commits and follows the commit, printing its summary and saving its
/// errors file. With `--commit RUN_ID`, commits an existing check run directly: there is no local
/// file to save an errors file next to, so its rejected rows stay in the run's artifact. Exits as
/// `run --wait` does: 0 clean, 3 refused, 4 with invalid or rejected rows, 5 when a run ended
/// badly, 6 while the commit waits for approval.
pub(crate) fn import(args: ImportArgs, client: &Client, json: bool) -> Result<Reply, Failure> {
    let actions = paths::collection(&args.resource, "actions");
    if let Some(check_id) = args.commit {
        if !args.yes {
            if json || !std::io::stdin().is_terminal() {
                return Err("refusing to commit without `--yes` when not interactive"
                    .to_owned()
                    .into());
            }
            eprint!("Commit check run {check_id}? [y/N] ");
            let mut answer = String::new();
            std::io::stdin()
                .read_line(&mut answer)
                .map_err(|error| error.to_string())?;
            if !matches!(answer.trim(), "y" | "Y" | "yes") {
                return Err("aborted".to_owned().into());
            }
        }
        return run_commit(
            client,
            &actions,
            &check_id,
            Value::Null,
            Vec::new(),
            None,
            args.reason,
            json,
        );
    }

    let file = args
        .file
        .as_deref()
        .ok_or_else(|| "pass a file path or `--commit <RUN_ID>`".to_owned())?;
    let path = Path::new(file);
    if !path.is_file() {
        return Err(format!("can't read {}: not a file", path.display()).into());
    }
    let columns = columns(&args.maps)?;
    // Both errors files are refused up front when they exist, before anything is sent.
    let extension = match args.format.as_deref() {
        Some(format) => format,
        None if has_extension(path, &["jsonl"]) => "jsonl",
        None => "csv",
    };
    let check_errors = sibling(path, "errors", extension);
    let commit_errors = sibling(path, "commit-errors", extension);
    for file in [&check_errors, &commit_errors] {
        if file.exists() {
            return Err(format!("{} exists", file.display()).into());
        }
    }

    let receipt = client.upload(&args.resource, "@import_check.file", path)?;
    let upload = receipt["upload"]
        .as_str()
        .ok_or_else(|| "the server's reply has no upload token".to_owned())?;
    let mut input = json!({ "file": { "upload": upload } });
    for (key, value) in [("mode", &args.mode), ("format", &args.format)] {
        if let Some(value) = value {
            input[key] = value.as_str().into();
        }
    }
    if let Some(delimiter) = &args.delimiter {
        input["delimiter"] = if delimiter == "tab" { "\t" } else { delimiter.as_str() }.into();
    }
    if !columns.is_empty() {
        input["columns"] = Value::Object(columns);
    }
    let reply = refused_as_3(client.post(&format!("{actions}/@import_check"), &json!({ "input": input })))?;
    let check = wait(client, run_id(&reply)?, json)?;
    let report = check["result"]["data"].clone();
    let mut files = Vec::new();
    if check["status"] != "succeeded" || report["kind"] != "import_check" {
        if !json {
            outln!("The check {}.", check["status"].as_str().unwrap_or("ended"));
        }
        return Ok(ended(json, check, None, files, EXIT_ENDED_BADLY));
    }
    if report["errors_file"] == true {
        files.push(save(client, &check, &check_errors)?);
    }
    if !json {
        print_report(&report, &files);
    }
    let count = |key: &str| report[key].as_u64().unwrap_or(0);
    let invalid = count("invalid") > 0 || count("codec_errors") > 0;
    let clean = if invalid { EXIT_PARTIAL } else { 0 };
    if args.check_only {
        return Ok(ended(json, check, None, files, clean));
    }
    if count("would_write") == 0 {
        if !json {
            outln!("Nothing to write.");
        }
        return Ok(ended(json, check, None, files, clean));
    }
    if !args.yes {
        if json || !std::io::stdin().is_terminal() {
            return Err("refusing to commit without `--yes` when not interactive"
                .to_owned()
                .into());
        }
        eprint!("Commit {} rows? [y/N] ", count("would_write"));
        let mut answer = String::new();
        std::io::stdin()
            .read_line(&mut answer)
            .map_err(|error| error.to_string())?;
        if !matches!(answer.trim(), "y" | "Y" | "yes") {
            return Err("aborted".to_owned().into());
        }
    }
    let id = check["id"].as_str().unwrap_or_default().to_owned();
    run_commit(
        client,
        &actions,
        &id,
        check,
        files,
        Some(&commit_errors),
        args.reason,
        json,
    )
}

#[allow(clippy::too_many_arguments)] // The commit's parts, spelled out at both calls.
fn run_commit(
    client: &Client,
    actions: &str,
    id: &str,
    check: Value,
    mut files: Vec<String>,
    commit_errors: Option<&Path>,
    reason: Option<String>,
    json: bool,
) -> Result<Reply, Failure> {
    let mut body = json!({ "input": { "check": id } });
    if let Some(reason) = reason {
        body["reason"] = reason.into();
    }
    let reply = refused_as_3(client.post(&format!("{actions}/@import"), &body))?;
    if reply.get("approval_id").is_some() {
        let code = reply_code(&reply).unwrap_or(EXIT_ENDED_BADLY);
        if !json && code == EXIT_PENDING {
            let roles: Vec<&str> = reply["approver_roles"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            outln!(
                "The commit waits for approval by {} (approval {}).",
                roles.join(", "),
                reply["approval_id"].as_str().unwrap_or_default()
            );
        }
        if code != 0 || reply["run_id"].as_str().is_none() {
            return Ok(ended(json, check, Some(reply), files, code));
        }
    }
    let commit = wait(client, run_id(&reply)?, json)?;
    let summary = &commit["result"]["data"];
    if summary["errors_file"] == true
        && let Some(commit_errors) = commit_errors
    {
        files.push(save(client, &commit, commit_errors)?);
    }
    if !json {
        print_summary(
            &commit,
            commit_errors.and_then(|_| files.last().filter(|_| summary["errors_file"] == true)),
        );
    }
    let count = |key: &str| summary[key].as_u64().unwrap_or(0);
    let code = match commit["status"].as_str() {
        Some("succeeded") if ["rejected", "failed", "not_attempted"].iter().any(|key| count(key) > 0) => EXIT_PARTIAL,
        Some("succeeded") => 0,
        _ => EXIT_ENDED_BADLY,
    };
    Ok(ended(json, check, Some(commit), files, code))
}

/// `--map Header=field` flags as the check's `columns` object.
fn columns(maps: &[String]) -> Result<Map<String, Value>, String> {
    let mut columns = Map::new();
    for map in maps {
        let (header, field) = map
            .rsplit_once('=')
            .filter(|(header, field)| !header.is_empty() && !field.is_empty())
            .ok_or_else(|| format!("--map looks like `Header=field`, got `{map}`"))?;
        if columns.insert(header.to_owned(), field.into()).is_some() {
            return Err(format!("`{header}` is mapped more than once"));
        }
    }
    Ok(columns)
}

fn has_extension(path: &Path, extensions: &[&str]) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extensions.iter().any(|known| extension.eq_ignore_ascii_case(known)))
}

/// `orders.csv` → `orders.csv.errors.csv`, next to the file.
fn sibling(path: &Path, what: &str, extension: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{what}.{extension}"));
    path.with_file_name(name)
}

/// A `403` or a `422` on a request refuses it (3), as `--dry-run`'s `refused` does.
fn refused_as_3(reply: Result<Value, ApiError>) -> Result<Value, Failure> {
    reply.map_err(|error| {
        let refused = error.status == 422;
        let mut failure = Failure::from(error);
        if refused {
            failure.code = EXIT_REFUSED;
        }
        failure
    })
}

fn run_id(reply: &Value) -> Result<&str, Failure> {
    reply["run_id"]
        .as_str()
        .ok_or_else(|| "the server's reply has no run".to_owned().into())
}

/// Saves `run`'s errors file at `file`; the path written.
fn save(client: &Client, run: &Value, file: &Path) -> Result<String, Failure> {
    let id = run["id"].as_str().unwrap_or_default();
    let (written, _) = client.download(&format!("/runs/{}/artifact", segment(id)), |_| file.to_path_buf())?;
    Ok(written.to_string_lossy().into_owned())
}

/// The command's end: with `--json`, one object (`check`, `commit`, `files`); on a terminal the
/// lines are already printed.
fn ended(json: bool, check: Value, commit: Option<Value>, files: Vec<String>, code: u8) -> Reply {
    Reply {
        value: json.then(|| json!({ "check": check, "commit": commit, "files": files })),
        code,
        cards: Cards::None,
    }
}

fn print_report(report: &Value, files: &[String]) {
    let count = |key: &str| report[key].as_u64().unwrap_or(0);
    outln!(
        "Checked {} ({} rows, mode {}): {} to create, {} to update, {} unchanged, {} invalid.",
        report["file"]["name"].as_str().unwrap_or_default(),
        count("rows"),
        report["mode"].as_str().unwrap_or_default(),
        count("would_create"),
        count("would_update"),
        count("unchanged"),
        count("invalid"),
    );
    let ignored: Vec<String> = report["ignored_columns"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|column| {
            format!(
                "{} ({})",
                column["column"].as_str().unwrap_or_default(),
                column["reason"].as_str().unwrap_or_default()
            )
        })
        .collect();
    if !ignored.is_empty() {
        outln!("Ignored columns: {}", ignored.join(", "));
    }
    for error in report["sample_errors"]
        .as_array()
        .into_iter()
        .flatten()
        .take(SHOWN_ERRORS)
    {
        let field = error["field"]
            .as_str()
            .map(|field| format!(" {field}"))
            .unwrap_or_default();
        outln!(
            "  row {}{field}: {}",
            error["row"].as_u64().unwrap_or(0),
            error["message"].as_str().unwrap_or_default()
        );
    }
    if let Some(file) = files.first() {
        outln!("Every error: {file}");
    }
    if report["approval"]["required"] == true {
        let roles: Vec<&str> = report["approval"]["roles"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        outln!("The commit needs approval by {}.", roles.join(", "));
    }
}

fn print_summary(commit: &Value, errors: Option<&String>) {
    let summary = &commit["result"]["data"];
    let count = |key: &str| summary[key].as_u64().unwrap_or(0);
    outln!(
        "Import {}: {} created, {} updated, {} unchanged, {} rejected, {} failed, {} not attempted.",
        commit["status"].as_str().unwrap_or_default(),
        count("created"),
        count("updated"),
        count("unchanged"),
        count("rejected"),
        count("failed"),
        count("not_attempted"),
    );
    if let Some(stopped) = summary["stopped"].as_str() {
        outln!("It stopped early ({stopped}).");
    }
    if let Some(file) = errors {
        outln!("Every error: {file}");
    }
}
