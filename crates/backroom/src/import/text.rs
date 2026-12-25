//! The plain-text line an agent reads for an import run (`runs_get`): the counts and the first
//! errors, so it doesn't have to dig through `result.data` to decide what to do next.

use serde_json::Value;

/// How many errors the text names; the report and its errors file have the rest.
const FIRST_ERRORS: usize = 5;

/// The text for a run whose `result.data` is an import report or summary; `None` for any other
/// run, and for a viewer who isn't shown the result.
pub(crate) fn run_text(run: &Value) -> Option<String> {
    let data = run.pointer("/result/data")?;
    let id = run["id"].as_str().unwrap_or_default();
    let status = run["status"].as_str().unwrap_or_default();
    let count = |key: &str| data[key].as_u64().unwrap_or(0);
    let file = data.pointer("/file/name").and_then(Value::as_str).unwrap_or_default();
    let mut lines = Vec::new();
    match data["kind"].as_str()? {
        "import_check" => {
            lines.push(format!(
                "Run {id} {status}: checked `{file}` ({} rows, mode {}). {} to create, {} to update, {} unchanged, \
                 {} invalid; {} would be written.",
                count("rows"),
                data["mode"].as_str().unwrap_or_default(),
                count("would_create"),
                count("would_update"),
                count("unchanged"),
                count("invalid"),
                count("would_write"),
            ));
            if status == "succeeded" && count("would_write") > 0 {
                let mut next = format!(
                    "To write it, commit with the import tool and `check: \"{id}\"` before {}.",
                    data["commit_by"].as_str().unwrap_or_default()
                );
                if data.pointer("/approval/required") == Some(&Value::Bool(true)) {
                    let roles: Vec<&str> = data
                        .pointer("/approval/roles")
                        .and_then(Value::as_array)
                        .map(|roles| roles.iter().filter_map(Value::as_str).collect())
                        .unwrap_or_default();
                    next.push_str(&format!(" The commit will wait for approval by {}.", roles.join(", ")));
                }
                lines.push(next);
            }
            for error in data["sample_errors"]
                .as_array()
                .into_iter()
                .flatten()
                .take(FIRST_ERRORS)
            {
                let field = error["field"]
                    .as_str()
                    .map(|field| format!(" `{field}`"))
                    .unwrap_or_default();
                lines.push(format!(
                    "Row {}{field}: {}",
                    error["row"].as_u64().unwrap_or(0),
                    error["message"].as_str().unwrap_or_default()
                ));
            }
        }
        "import" => {
            lines.push(format!(
                "Run {id} {status}: imported `{file}` ({} rows). {} created, {} updated, {} unchanged, {} rejected, \
                 {} failed, {} not attempted.",
                count("rows"),
                count("created"),
                count("updated"),
                count("unchanged"),
                count("rejected"),
                count("failed"),
                count("not_attempted"),
            ));
            if let Some(stopped) = data["stopped"].as_str() {
                lines.push(format!("It stopped early ({stopped})."));
            }
            let outcomes = &data["outcomes"];
            let listed = |key: &str| outcomes[key].as_array().cloned().unwrap_or_default();
            for row in listed("rejected").iter().chain(&listed("failed")).take(FIRST_ERRORS) {
                let why = row["reason"]
                    .as_str()
                    .or(row["reason_code"].as_str())
                    .unwrap_or_default();
                let row = row["id"].as_str().unwrap_or_default();
                lines.push(format!("{row}: {why}"));
            }
        }
        _ => return None,
    }
    if data["errors_file"] == Value::Bool(true) {
        lines.push("Every error is in the run's errors file.".to_owned());
    }
    Some(lines.join("\n"))
}
