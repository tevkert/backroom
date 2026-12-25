//! Test-only hooks that make the client see what a wrong server would answer: a valid-looking
//! wrong row, an ignored filter, a changed outcome, a missing tool, a duplicate side effect, a
//! wrong status. They act on one labelled event of the client script, never inside backroom, so
//! they show that the script's facts and declared outcomes would catch such a server.

use serde_json::{Value, json};

/// One way a server could be wrong while every reply keeps a valid shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tamper {
    /// `parcels.pending` answers another real row of the same list in place of its own.
    WrongRow,
    /// `parcels.pending` is answered as if its filter weren't there.
    IgnoredFilter,
    /// The manifest export answers a queued receipt instead of its completed outcome, still `200`.
    ChangedOutcome,
    /// The agent's `tools/list` leaves out `parcels_get`.
    MissingTool,
    /// The keyed retry of `rebuild_routes` loses its key, so the action runs twice.
    DuplicateEffect,
    /// The hidden-field filter's refusal answers `400` with the same `forbidden` body.
    WrongStatus,
}

/// A tamper in effect, with what it saw of earlier replies.
pub struct Active {
    tamper: Tamper,
    /// The rows `parcels.all` answered, for `WrongRow`.
    rows: Vec<Value>,
}

impl Active {
    pub fn new(tamper: Tamper) -> Self {
        Self {
            tamper,
            rows: Vec::new(),
        }
    }

    /// Changes what the event `label` sends.
    pub fn request(&mut self, label: &str, path: &mut String, body: &mut Option<Value>) {
        match (self.tamper, label) {
            (Tamper::IgnoredFilter, "parcels.pending") => {
                let (base, query) = path.split_once('?').unwrap_or((path.as_str(), ""));
                let kept: Vec<&str> = query
                    .split('&')
                    .filter(|pair| !pair.is_empty() && !pair.starts_with("filter"))
                    .collect();
                *path = if kept.is_empty() {
                    base.to_owned()
                } else {
                    format!("{base}?{}", kept.join("&"))
                };
            }
            (Tamper::DuplicateEffect, "routes.retry") => {
                if let Some(Value::Object(map)) = body {
                    map.remove("idempotency_key");
                }
            }
            _ => {}
        }
    }

    /// Changes what the event `label` received, before anything is captured or checked; `true`
    /// when it changed something.
    pub fn reply(&mut self, label: &str, status: &mut u16, json: &mut Value) -> bool {
        match (self.tamper, label) {
            (Tamper::WrongRow, "parcels.all") => {
                self.rows = json["data"].as_array().cloned().unwrap_or_default();
                false
            }
            (Tamper::WrongRow, "parcels.pending") => {
                let own = json["data"][0]["id"].clone();
                match self.rows.iter().find(|row| row["id"] != own) {
                    Some(other) => {
                        json["data"][0] = other.clone();
                        true
                    }
                    None => false,
                }
            }
            (Tamper::ChangedOutcome, "manifest.export") => {
                *json = json!({
                    "status": "queued",
                    "run_id": "0190b1a0-0000-7000-8000-000000000000",
                    "message": "Queued.",
                });
                true
            }
            (Tamper::MissingTool, "mcp.tools") => {
                if let Some(tools) = json.pointer_mut("/result/tools").and_then(Value::as_array_mut) {
                    tools.retain(|tool| tool["name"] != "parcels_get");
                }
                true
            }
            (Tamper::WrongStatus, "parcels.filter.hidden") => {
                *status = 400;
                true
            }
            _ => false,
        }
    }
}
