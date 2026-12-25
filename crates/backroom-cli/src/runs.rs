//! `backroom runs`.

use super::*;

/// `backroom runs …`.
pub(crate) fn runs(command: RunsCommand, client: &Client, json: bool) -> Result<Reply, Failure> {
    match command {
        RunsCommand::List {
            scope,
            status,
            resource,
            page,
            per_page,
        } => {
            let query: Vec<(String, String)> = [
                ("scope", scope),
                ("status", status),
                ("resource", resource),
                ("page", page.map(|page| page.to_string())),
                ("per_page", per_page.map(|per_page| per_page.to_string())),
            ]
            .into_iter()
            .filter_map(|(key, value)| Some((key.to_owned(), value?)))
            .collect();
            let page = client.get("/runs", &query)?;
            Ok(Some(if json { page } else { run_rows(page) }).into())
        }
        RunsCommand::Get { id, wait: true } => follow(client, &id, json),
        RunsCommand::Get { id, wait: false } => {
            Ok(Reply::from(Some(client.get(&format!("/runs/{}", segment(&id)), &[])?)).cards(Cards::Run))
        }
        RunsCommand::Cancel { id } => {
            Ok(Some(client.post(&format!("/runs/{}/cancel", segment(&id)), &json!({}))?).into())
        }
    }
}

/// A page of runs with the columns a terminal table can hold.
fn run_rows(mut page: Value) -> Value {
    if let Some(rows) = page.get_mut("data").and_then(Value::as_array_mut) {
        for row in rows.iter_mut() {
            *row = json!({
                "id": row["id"],
                "resource": row["resource"],
                "action": row["action_label"],
                "status": row["status"],
                "progress": progress_line(&json!({ "status": "", "progress": row["progress"] })).trim().to_owned(),
                "requested_by": row["requested_by"],
                "queued_at": row["queued_at"],
                "finished_at": row["finished_at"],
            });
        }
    }
    if let Some(object) = page.as_object_mut() {
        object.remove("actors");
    }
    page
}
