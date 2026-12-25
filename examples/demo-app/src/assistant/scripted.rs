//! A model that always decides the same way. It reads what the tools answered, as a real one does,
//! so nothing here knows the seeds' ids.

use std::sync::Arc;

use laravel::ai::{
    ContentPart, FinishReason, StepEvent, StepRequest, StepResponse, StepStream, TextProvider, ToolCall, ToolResult,
};
use serde_json::{Value, json};

use super::Story;

/// What the model does next.
#[derive(Clone, Debug)]
pub enum Move {
    /// It calls a tool.
    Call(&'static str, Value),
    /// It answers, and the run is over.
    Say(String),
}

/// A call the model made, with its answer.
#[derive(Clone, Debug)]
pub struct Answered {
    pub tool: String,
    /// Whether it was refused or failed.
    pub failed: bool,
    /// The answer's JSON: a record, a receipt, or `{ "error": … }`.
    pub answer: Value,
}

impl From<&ToolResult> for Answered {
    fn from(result: &ToolResult) -> Self {
        // The JSON stands on a line of its own, between what to do next and a link to the panel.
        let text = result.output.as_text();
        let json = text.lines().rev().find_map(|line| {
            serde_json::from_str::<Value>(line)
                .ok()
                .filter(|value| value.is_object() || value.is_array())
        });
        Self {
            tool: result.name.clone(),
            failed: !result.is_ok(),
            answer: json.unwrap_or(Value::Null),
        }
    }
}

impl Answered {
    /// How the call ended, in a word or two: `ok`, a refusal's code, or that it waits.
    #[must_use]
    pub fn ending(&self) -> &str {
        if let Some(code) = self.answer["error"]["code"].as_str() {
            code
        } else if self.failed {
            "failed"
        } else if self.answer["status"] == "pending_approval" {
            "waits for a person"
        } else {
            "ok"
        }
    }
}

type Decide = Arc<dyn Fn(&[Answered]) -> Move + Send + Sync>;

/// The scripted model: from the calls so far to its next move.
#[derive(Clone)]
pub struct Scripted(Decide);

impl Scripted {
    pub fn new(decide: impl Fn(&[Answered]) -> Move + Send + Sync + 'static) -> Self {
        Self(Arc::new(decide))
    }

    /// The model of `story`.
    #[must_use]
    pub fn of(story: Story) -> Self {
        match story {
            Story::Articles => Self::new(articles),
            Story::Refunds => Self::new(refunds),
        }
    }
}

impl TextProvider for Scripted {
    async fn stream_step(&self, request: &StepRequest) -> laravel::Result<StepStream> {
        let past: Vec<Answered> = request
            .messages
            .iter()
            .flat_map(|message| &message.content)
            .filter_map(|part| match part {
                ContentPart::ToolResult(result) => Some(Answered::from(result)),
                _ => None,
            })
            .collect();
        let mut reply = StepResponse::text("", &request.provider, &request.model);
        match (self.0)(&past) {
            Move::Say(text) => reply.text = text,
            Move::Call(name, arguments) => {
                reply.finish_reason = FinishReason::ToolCalls;
                reply.tool_calls = vec![ToolCall {
                    id: format!("call_{}", past.len()),
                    name: name.to_owned(),
                    arguments,
                    result_id: None,
                }];
            }
        }
        Ok(Box::pin(laravel::stream::iter([Ok(StepEvent::Finish(reply))])))
    }
}

pub(super) fn say(text: impl Into<String>) -> Move {
    Move::Say(text.into())
}

/// The end of a story whose requests are all decided.
fn nothing_left(what: &str) -> Move {
    say(format!(
        "{what} Nothing is left to decide. `demo:reset --force` starts the demo over."
    ))
}

pub(super) fn id_of(record: &Value) -> String {
    match &record["id"] {
        Value::String(id) => id.clone(),
        id => id.to_string(),
    }
}

/// Reads the first article in review, tries to date it (which the server alone does), and asks to
/// publish it.
fn articles(past: &[Answered]) -> Move {
    match past {
        [] => Move::Call("articles_list", json!({ "view": "in_review" })),
        // Without the list or the article there is nothing to go on with.
        [only] | [_, only] if only.failed => say(format!("I can't go on: {} answered {}.", only.tool, only.ending())),
        [listed] => match listed.answer["data"].get(0) {
            Some(first) => Move::Call("articles_get", json!({ "id": id_of(first) })),
            None => nothing_left("No article is in review."),
        },
        [_, read] => Move::Call(
            "articles_update",
            json!({ "id": id_of(&read.answer["data"]), "published_at": "2027-01-01T09:00:00Z" }),
        ),
        [_, read, _] => {
            let id = id_of(&read.answer["data"]);
            Move::Call(
                "articles_action_publish",
                json!({
                    "target_ids": [&id],
                    "expected_versions": { &id: read.answer["version"] },
                    "reason": "It was reviewed. I can't set its date: publishing does.",
                }),
            )
        }
        [.., asked] => say(format!("I asked to publish it: {}.", asked.ending())),
    }
}

/// Approves a request that was decided already, which is refused, then asks to approve one that
/// waits.
fn refunds(past: &[Answered]) -> Move {
    // One request with `status`, and its version for the action to refuse if it has changed since.
    let with = |status: &str| {
        let listed = &past.first()?.answer;
        let row = listed["data"].as_array()?.iter().find(|row| row["status"] == status)?;
        let id = id_of(row);
        let read = json!({ &id: listed["versions"][&id] });
        Some((id, read))
    };
    match past.len() {
        0 => Move::Call("refund-requests_list", json!({})),
        1 if past[0].failed => say(format!(
            "I can't go on: {} answered {}.",
            past[0].tool,
            past[0].ending()
        )),
        1 => match with("declined") {
            Some((id, read)) => Move::Call(
                "refund-requests_action_approve",
                json!({ "target_ids": [id], "expected_versions": read }),
            ),
            None => say("No refund request was declined."),
        },
        2 => match with("pending") {
            Some((id, read)) => Move::Call(
                "refund-requests_action_approve",
                json!({ "target_ids": [id], "expected_versions": read }),
            ),
            None => nothing_left("No refund request waits."),
        },
        _ => say(format!("I asked to refund it: {}.", past[past.len() - 1].ending())),
    }
}
