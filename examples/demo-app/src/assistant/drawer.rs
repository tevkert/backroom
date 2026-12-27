//! The panel's own assistant, in a drawer beside the page. A scripted model answers, so it needs no
//! API key; `DEMO_AI_PROVIDER=anthropic` (or another provider's name, with its key) asks a real one.

use backroom::ai::Assistant;
use laravel::ai::{
    ContentPart, FinishReason, Message, ProviderTarget, Role, StepEvent, StepRequest, StepResponse, StepStream,
    TextProvider, ToolCall, custom_provider,
};
use laravel::config::ai::ProviderConfig;
use laravel::stream::{self, StreamExt};
use laravel::time::ToSpan;
use serde_json::{Value, json};

use super::scripted::{Answered, Move, id_of, say};

/// Who gets the assistant, what it may do and which model answers.
#[must_use]
pub fn configure(assistant: Assistant) -> Assistant {
    let assistant = assistant
        .roles(["admin", "moderator"])
        .name("Shop helper")
        .suggestions(["What waits for review?", "Publish the article in review"])
        .instructions("You help the staff of a small shop with its orders, products, metrics, refunds, and articles.");
    let assistant = match std::env::var("DEMO_AI_ALL_TOOLS") {
        Ok(value) if matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "true") => assistant.all_tools(),
        _ => assistant,
    };
    let model = std::env::var("DEMO_AI_MODEL")
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    match std::env::var("DEMO_AI_PROVIDER") {
        Ok(name) if name.trim().eq_ignore_ascii_case("openrouter") => {
            let base_url = std::env::var("OPENROUTER_BASE_URL")
                .ok()
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| "https://openrouter.ai/api/v1".to_owned());
            let mut openrouter = ProviderConfig::openai_compatible(base_url);
            if let Ok(key) = std::env::var("OPENROUTER_API_KEY")
                && !key.trim().is_empty()
            {
                openrouter = openrouter.api_key(key.trim().to_owned());
            }
            if let Some(ref model_id) = model {
                openrouter = openrouter.default_model(model_id.clone());
            }
            let assistant = assistant
                .welcome("Hi! I can look through orders, products, metrics, and articles, and run or request actions.")
                .provider(ProviderTarget::from(ProviderConfig::from(openrouter)).with_name("openrouter"))
                .prompts_per_hour(1_000);
            match model {
                Some(model_id) => assistant.model(model_id),
                None => assistant,
            }
        }
        Ok(name) if !name.trim().is_empty() => {
            let assistant = assistant
                .welcome("Hi! I can look through orders, products, metrics, and articles, and run or request actions.")
                .provider(name.trim().to_owned());
            match model {
                Some(model_id) => assistant.model(model_id),
                None => assistant,
            }
        }
        // It costs nothing, and the visitors of a public demo share a few logins.
        _ => assistant
            .welcome("Hi! I can look through the articles and ask for one to be published. A script plays the model in this demo, so stick to questions like these:")
            .provider(custom_provider(Clerk))
            .model("scripted")
            .prompts_per_hour(1_000),
    }
}

/// The tool that gives the model the tools of more resources.
const LOAD: &str = "load_resources";

/// The model: it knows what waits for review, what the open article is, and how to ask for an
/// article to be published.
#[derive(Clone, Copy, Debug)]
pub struct Clerk;

impl TextProvider for Clerk {
    async fn stream_step(&self, request: &StepRequest) -> laravel::Result<StepStream> {
        let asked = request.messages.iter().rposition(|message| message.role == Role::User);
        let (asked, since) = asked.map_or((String::new(), &[][..]), |at| {
            (text_of(&request.messages[at]), &request.messages[at + 1..])
        });
        let past: Vec<Answered> = since
            .iter()
            .flat_map(|message| &message.content)
            .filter_map(|part| match part {
                ContentPart::ToolResult(result) => Some(Answered::from(result)),
                _ => None,
            })
            .collect();
        let calls = past.len();
        // What the panel answered about its tools says nothing of the articles.
        let (loads, past): (Vec<_>, Vec<_>) = past.into_iter().partition(|call| call.tool == LOAD);
        let may = |tool: &str| request.tools.iter().any(|known| known.name() == tool);

        let mut reply = StepResponse::text("", &request.provider, &request.model);
        let next = match decide(&Ask::read(&asked), &past, may) {
            // Like a real model, it can only call what it was given, and asks for the rest first.
            Move::Call(name, _) if !may(name) && may(LOAD) && loads.is_empty() => {
                Move::Call(LOAD, json!({ "resources": ["articles"] }))
            }
            Move::Call(name, _) if !may(name) => say("I don't have the tool for that here."),
            next => next,
        };
        let events = match next {
            Move::Say(text) => {
                reply.text.clone_from(&text);
                words(&text)
            }
            Move::Call(name, arguments) => {
                let call = ToolCall {
                    id: format!("call_{calls}"),
                    name: name.to_owned(),
                    arguments,
                    result_id: None,
                };
                reply.finish_reason = FinishReason::ToolCalls;
                reply.tool_calls = vec![call.clone()];
                vec![StepEvent::ToolCall(call)]
            }
        };
        let events = events.into_iter().chain([StepEvent::Finish(reply)]);
        // A model writes a word at a time.
        Ok(Box::pin(stream::iter(events).then(async |event| {
            laravel::task::sleep(15.milliseconds()).await;
            Ok(event)
        })))
    }
}

/// `text` as a model streams it.
fn words(text: &str) -> Vec<StepEvent> {
    text.split_inclusive(' ')
        .map(|word| StepEvent::TextDelta {
            id: "text".to_owned(),
            delta: word.to_owned(),
        })
        .collect()
}

fn text_of(message: &Message) -> String {
    message
        .content
        .iter()
        .filter_map(|part| match part {
            ContentPart::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

/// A message, taken apart: what the panel put before it, and the person's words.
struct Ask<'a> {
    /// The article on the person's screen.
    open: Option<String>,
    /// Whether a request to publish waits already.
    waits: bool,
    words: &'a str,
}

impl<'a> Ask<'a> {
    fn read(message: &'a str) -> Self {
        let (facts, words) = message
            .strip_prefix("<panel>")
            .and_then(|rest| rest.split_once("</panel>"))
            .unwrap_or(("", message));
        let open = facts
            .lines()
            .find_map(|line| line.split_once("`articles`, record ")?.1.strip_suffix('.'))
            .and_then(|id| serde_json::from_str(id).ok());
        Self {
            open,
            waits: facts.contains("`publish` of `articles`"),
            words: words.trim(),
        }
    }

    fn mentions(&self, any: &[&str]) -> bool {
        let words = self.words.to_lowercase();
        any.iter().any(|word| words.contains(word))
    }
}

fn decide(ask: &Ask<'_>, past: &[Answered], may: impl Fn(&str) -> bool) -> Move {
    if ask.mentions(&["publish", "опублик"]) {
        if ask.waits && past.is_empty() {
            return say(
                "I asked for that already, and it still waits for a person. **Approvals** shows who decides it.",
            );
        }
        return publish(ask.open.as_deref(), past, may);
    }
    if ask.mentions(&["this", "open", "эта", "эту"])
        && let Some(id) = &ask.open
    {
        return match past {
            [] => Move::Call("articles_get", json!({ "id": id })),
            [read, ..] if read.failed => say("I can't see that article."),
            [read, ..] => {
                let article = &read.answer["data"];
                say(format!(
                    "**{}** is {}.",
                    article["title"].as_str().unwrap_or("The article"),
                    status(article)
                ))
            }
        };
    }
    if ask.mentions(&["review", "article", "wait", "проверк", "стать"]) {
        return match past {
            [] => Move::Call("articles_list", json!({ "view": "in_review" })),
            [listed, ..] => match titles(&listed.answer) {
                titles if titles.is_empty() => say("No article is in review."),
                titles => say(format!("In review:\n\n{titles}")),
            },
        };
    }
    say(
        "I'm the demo's scripted assistant: no model answers here. Ask me *what waits for review*, \
         *what this article is* with one open, or to *publish the article in review*.",
    )
}

/// Reads the open article (or the first article in review when none is open), tries to date it
/// (which only publishing does), and asks to publish it.
fn publish(open: Option<&str>, past: &[Answered], may: impl Fn(&str) -> bool) -> Move {
    if let Some(id) = open {
        let Some(read) = past.first() else {
            return Move::Call("articles_get", json!({ "id": id }));
        };
        if read.failed {
            return say("I can't see that article.");
        }
        let last = &past[past.len() - 1];
        if last.tool == "articles_action_publish" {
            let title = read.answer["data"]["title"].as_str().unwrap_or("The article");
            return say(format!("**{title}** isn't published: {}.", last.ending()));
        }
        if past.len() == 1 && may("articles_update") {
            return Move::Call(
                "articles_update",
                json!({ "id": id, "published_at": "2027-01-01T09:00:00Z" }),
            );
        }
        return Move::Call(
            "articles_action_publish",
            json!({
                "target_ids": [id],
                "expected_versions": { id: read.answer["version"] },
                "reason": "It was reviewed. I can't set its date: publishing does.",
            }),
        );
    }
    let Some(listed) = past.first() else {
        return Move::Call("articles_list", json!({ "view": "in_review" }));
    };
    let Some(first) = listed.answer["data"].get(0) else {
        return say("No article is in review.");
    };
    let Some(read) = past.get(1) else {
        return Move::Call("articles_get", json!({ "id": id_of(first) }));
    };
    let last = &past[past.len() - 1];
    // One that waits for a person ends the answer: this one was refused.
    if last.tool == "articles_action_publish" {
        let title = first["title"].as_str().unwrap_or("The article");
        return say(format!("**{title}** isn't published: {}.", last.ending()));
    }
    // A read-only assistant has no tool to edit with.
    if past.len() == 2 && may("articles_update") {
        return Move::Call(
            "articles_update",
            json!({ "id": id_of(first), "published_at": "2027-01-01T09:00:00Z" }),
        );
    }
    let id = id_of(first);
    Move::Call(
        "articles_action_publish",
        json!({
            "target_ids": [&id],
            "expected_versions": { &id: read.answer["version"] },
            "reason": "It was reviewed. I can't set its date: publishing does.",
        }),
    )
}

fn status(article: &Value) -> String {
    article["status"].as_str().unwrap_or("there").replace('_', " ")
}

/// The titles of a list, one a line.
fn titles(listed: &Value) -> String {
    listed["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|article| article["title"].as_str())
        .map(|title| format!("- {title}"))
        .collect::<Vec<_>>()
        .join("\n")
}
