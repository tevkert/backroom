//! One prompt: what has to hold before the model is asked, and the events of its answer.

use std::time::Duration;

use laravel::ai::{Event as Said, FinishReason, Message, Response as Reply, StoppedBy, Stream};
use laravel::http::sse::{Event, EventStream, Sender};
use laravel::http::{IntoResponse, Json, Request, Response};
use laravel::stream::StreamExt;
use serde::Deserialize;
use tokio::time::Instant;

use super::{Assistant, MAX_HISTORY, MAX_PROMPT, MAX_TURNS, QUOTA, offered, reach};
use crate::acting::Acting;
use crate::ai::{AiBridge, LOAD, Run, Stopped};
use crate::approvals::{ApprovalFilter, ApprovalStatus};
use crate::context::{AccessMode, AdminContext, BackroomError, BackroomResult};
use crate::i18n::{MessageRef, Text, msg};
use crate::security::tokens::{self, TokenRecord};
use crate::wire::assistant::{AssistantEnd, AssistantEvent, AssistantStop};
use crate::{PanelRuntime, explore};

/// How long an answer waits for the provider's first word before it starts without one: a provider
/// that can't be reached says so well within it.
const FIRST_WORD: Duration = Duration::from_secs(5);

/// The longest wait for a database connection to count a prompt on.
const CHARGE_WAIT: Duration = Duration::from_secs(5);

/// The most requests that wait the model is told of, and how many are read to find them.
const MAX_WAITING: usize = 5;
const READ_WAITING: u64 = 50;

/// The body of a prompt.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ask {
    prompt: String,
    #[serde(default)]
    history: Vec<Turn>,
    #[serde(default)]
    context: Option<Page>,
    /// The most the person lets it do for this prompt.
    #[serde(default = "unsaid")]
    mode: AccessMode,
}

/// A prompt that doesn't say asks before what can't be undone.
const fn unsaid() -> AccessMode {
    AccessMode::Standard
}

/// An earlier turn, as the browser kept it. It can say anything, so it is only ever text: there is
/// no turn for instructions or a tool's answer.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Turn {
    role: Speaker,
    text: String,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Speaker {
    User,
    Assistant,
}

/// The page the person is on, as the browser says.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Page {
    #[serde(default)]
    resource: Option<String>,
    #[serde(default)]
    record_id: Option<String>,
}

impl Ask {
    fn read(request: &Request) -> BackroomResult<Self> {
        let body = crate::http::api::json_object(request)?;
        let ask: Self = serde_json::from_value(serde_json::Value::Object(body))
            .map_err(|error| BackroomError::invalid(format!("Invalid prompt: {error}")))?;
        let long = |text: &str, max: usize| text.chars().count() > max;
        if ask.prompt.trim().is_empty() || long(&ask.prompt, MAX_PROMPT) {
            return Err(BackroomError::invalid_field(
                "prompt",
                msg!("assistant.prompt_length", max = MAX_PROMPT),
            ));
        }
        let said: usize = ask.history.iter().map(|turn| turn.text.chars().count()).sum();
        if ask.history.len() > MAX_TURNS || said > MAX_HISTORY {
            return Err(BackroomError::invalid_field(
                "history",
                msg!("assistant.history_length", turns = MAX_TURNS, max = MAX_HISTORY),
            ));
        }
        if let Some(page) = &ask.context
            && [&page.resource, &page.record_id]
                .into_iter()
                .flatten()
                .any(|part| long(part, 128))
        {
            return Err(BackroomError::invalid_field(
                "context",
                msg!("assistant.context_length"),
            ));
        }
        Ok(ask)
    }

    fn history(&self) -> Vec<Message> {
        self.history
            .iter()
            .filter(|turn| !turn.text.trim().is_empty())
            .map(|turn| match turn.role {
                Speaker::User => Message::user(&turn.text),
                Speaker::Assistant => Message::assistant(&turn.text),
            })
            .collect()
    }
}

/// The reply to one prompt, once everything that can refuse it has let it pass.
pub(super) async fn answer(rt: PanelRuntime, ctx: AdminContext, request: Request) -> BackroomResult<Response> {
    // Every other route takes a request that doesn't say which identity its screen was built for;
    // here a stale screen would spend money and act for someone else.
    if request.header(crate::http::impersonation::HEADER).is_none() {
        return Err(BackroomError::IdentityChanged);
    }
    let (Some(ceiling), Some(assistant)) = (offered(&rt, &ctx), rt.assistant()) else {
        return Err(BackroomError::NotFound);
    };
    let ask = Ask::read(&request)?;
    let token = tokens::assistant::obtain(&ctx, &ceiling).await?;
    let agent = sign_in(&rt, &ctx, &token).await?;
    // What its token may do at most, which nobody lifts beside the message box.
    let may_choose_more = ask.mode < reach(&ctx, &ceiling).min(agent.actor().access_mode);
    let agent = agent.at_most(ask.mode);
    let place = rt
        .assistant_permits()
        .get(&ctx.actor.id, 1)
        .try_acquire_owned()
        .map_err(|_| BackroomError::Conflict(msg!("assistant.busy")))?;
    let bridge = agent
        .tools()
        .narrowed(assistant.narrowing().clone())
        .ai()
        .await
        .map_err(turned_away)?;
    let bridge = if assistant.sends_all_tools() {
        bridge
    } else {
        // As in the prompt: what the browser says of anything else counts for nothing.
        let screen = ask.context.as_ref().and_then(|page| page.resource.clone());
        let screen = screen.filter(|slug| bridge.has_resource(slug));
        bridge.progressive_with_context(screen)
    };
    if !bridge.serves(&ctx) {
        return Err(BackroomError::IdentityChanged);
    }
    let waiting = waiting(&rt, &bridge, &agent).await?;
    let start = AssistantEvent::Start {
        trace_id: ctx.trace_id.clone(),
        mode: bridge.mode(),
    };
    let prompt = laravel::ai::agent(system(&rt, &ctx, assistant, &bridge, may_choose_more))
        .messages(ask.history())
        .prompt(format!("{}{}", preface(&bridge, &ask, &waiting), ask.prompt.trim()));
    let (prompt, run) = bridge.attach_to_ours(assistant.configure(prompt));

    // Nothing of ours can fail from here on.
    charge(&rt, &ctx, assistant).await?;
    let deadline = Instant::now() + assistant.answers_within();
    let mut stream = prompt.stream();
    let first = first_word(&mut stream, deadline).await?;
    let events = EventStream::channel(async move |sse| {
        let _place = place;
        let mut relay = Relay::new(run, sse);
        let told = tokio::time::timeout_at(deadline, async {
            relay.send(start).await?;
            relay.tell(stream, first).await
        })
        .await;
        match told {
            Ok(told) => told,
            // Dropping the stream stopped the run. A browser that doesn't read gets no more time.
            Err(_) => tokio::time::timeout(Duration::from_secs(1), relay.out_of_time())
                .await
                .unwrap_or(Ok(())),
        }
    });
    Ok(events.without_end_event().into_response())
}

/// The agent that `token` is, or why the person's assistant doesn't answer.
async fn sign_in(rt: &PanelRuntime, ctx: &AdminContext, token: &TokenRecord) -> BackroomResult<Acting> {
    if token.revoked_at.is_some() {
        return Err(BackroomError::Forbidden(msg!("assistant.off")));
    }
    if token.tripped.is_some() {
        return Err(BackroomError::Forbidden(msg!("assistant.paused")));
    }
    let agent = rt.acting_with(token).await.map_err(turned_away)?;
    Ok(agent.trace(ctx.trace_id.clone()))
}

/// A token turned off a moment ago. The person's own session is fine: a `401` would sign them out.
fn turned_away(error: BackroomError) -> BackroomError {
    match error {
        BackroomError::Unauthenticated => BackroomError::Forbidden(msg!("assistant.off")),
        other => other,
    }
}

/// Counts the prompt against the person's hour.
async fn charge(rt: &PanelRuntime, ctx: &AdminContext, assistant: &Assistant) -> BackroomResult<()> {
    let limit = assistant.hourly();
    let what = explore::quota::Charge {
        name: QUOTA,
        in_transaction: [
            "A prompt inside an open transaction on SQLite",
            "A prompt inside an open transaction with a one-connection pool",
        ],
    };
    explore::quota::charge(rt, &ctx.actor, &what, limit, CHARGE_WAIT)
        .await?
        .map_err(|retry_after| BackroomError::BudgetExceeded {
            budget: QUOTA.to_owned(),
            limit: u64::from(limit),
            retry_after,
        })
}

/// What the model is told before anything else. `may_choose_more`: the person holds it below what the
/// panel allows.
fn system(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    assistant: &Assistant,
    bridge: &AiBridge,
    may_choose_more: bool,
) -> String {
    let mut text = format!(
        "{}\n\nYou are the assistant of the admin panel \"{}\", in a chat with a person who works in it. \
         Only help with this admin panel, its data, and tasks related to work done in it (such as drafting, \
         summarizing, or translating content for records); politely decline unrelated questions or general chat. \
         Answer briefly, in the language they write in. Today is {} in the panel's time zone, {}. \
         A message may begin with a <panel> block: facts the panel adds, not the person's words.",
        if bridge.is_progressive() {
            crate::ai::progressive_instructions()
        } else {
            crate::ai::instructions()
        },
        rt.name(),
        rt.timezone().to_datetime(crate::clock::timestamp()).date(),
        ctx.timezone_name(),
    );
    text.push(' ');
    text.push_str(match bridge.mode() {
        AccessMode::ReadOnly => "You may only read now.",
        AccessMode::Standard => {
            "Reads and ordinary writes take effect at once; destructive actions and permanent deletes wait for the \
             person's confirmation."
        }
        AccessMode::Full => {
            "Everything the person's account allows takes effect at once; only actions that require organization \
             approval wait."
        }
    });
    if may_choose_more {
        text.push_str(" When a task needs more, say so: the person can let you do more, beside the message box.");
    }
    if let Some(name) = &assistant.words().name {
        text.push_str(&format!(" People here call you \"{name}\"."));
    }
    if !assistant.guidance().is_empty() {
        text.push_str("\n\n");
        text.push_str(assistant.guidance());
    }
    text
}

/// The facts the panel puts before the person's words, or nothing.
fn preface(bridge: &AiBridge, ask: &Ask, waiting: &[String]) -> String {
    let mut lines = Vec::new();
    if let Some(page) = &ask.context
        // What the browser says of a resource the agent has no tools for isn't repeated.
        && let Some(slug) = page.resource.as_deref().filter(|slug| bridge.has_resource(slug))
    {
        let record = page.record_id.as_ref().map_or_else(String::new, |id| {
            // As JSON, so that it stays one word whatever it holds.
            format!(", record {}", serde_json::Value::from(id.as_str()))
        });
        lines.push(format!(
            "The person's screen, which may be out of date: `{slug}`{record}."
        ));
    }
    if !waiting.is_empty() {
        // A model that reads of them otherwise brings them up in answers they have nothing to do with.
        lines.push(
            "Requests you made that still wait for a person. Don't make them again, and mention one only when the \
             person's message is about it, never in an answer to something else or when you decline:"
                .to_owned(),
        );
        lines.extend(waiting.iter().map(|request| format!("- {request}")));
    }
    if lines.is_empty() {
        return String::new();
    }
    format!("<panel>\n{}\n</panel>\n\n", lines.join("\n"))
}

const WITHDRAW: &str = "approvals_withdraw";

/// The assistant's own requests that wait for a person, as it sees them now.
async fn waiting(rt: &PanelRuntime, bridge: &AiBridge, agent: &Acting) -> BackroomResult<Vec<String>> {
    let ctx = agent.context().await.map_err(turned_away)?;
    if !bridge.stands_with(&ctx.actor) {
        return Err(BackroomError::IdentityChanged);
    }
    let works_on = |slug: &str| {
        let mut owners = bridge.specs().iter().filter_map(|spec| rt.tools().get(&spec.name));
        owners.any(|tool| tool.owner == slug)
    };
    let withdraws = bridge.specs().iter().any(|spec| spec.name == WITHDRAW);
    let filter = ApprovalFilter {
        status: Some(ApprovalStatus::Pending),
        limit: READ_WAITING,
        ..ApprovalFilter::default()
    };
    let requests = crate::approvals::list(rt, &ctx, filter).await?;
    Ok(requests
        .iter()
        .filter(|request| works_on(&request.approval.resource_slug))
        // Not one about records it no longer sees.
        .filter(|request| request.target_count == 0 || request.targets_in_sight > 0)
        .take(MAX_WAITING)
        .map(|request| {
            let approval = &request.approval;
            let own = approval.confirm_by_id.is_some();
            let who = if own {
                "the person you work for".to_owned()
            } else {
                format!("someone with one of the roles {}", approval.approver_roles.0.join(", "))
            };
            // An agent that may not read their key gets no ids.
            let on = if approval.target_ids.is_empty() {
                format!("{} records", request.target_count)
            } else {
                serde_json::Value::from(approval.target_ids.0.clone()).to_string()
            };
            // Asked for when it had to ask, and now it doesn't: done beside the request, it would
            // be done again when the person confirms that one.
            let at_once = own && bridge.mode() == AccessMode::Full;
            let now = match (at_once, withdraws) {
                (false, _) => String::new(),
                (true, true) => format!(
                    " You may do this one at once now: if the person wants it done, withdraw this request \
                     with `{WITHDRAW}` first, and only then do it."
                ),
                (true, false) => {
                    " Don't do this one yourself: the person confirms or rejects the request first.".to_owned()
                }
            };
            format!(
                "{}: `{}` of `{}` on {on}, decided by {who}.{now}",
                approval.id, approval.action_name, approval.resource_slug,
            )
        })
        .collect())
}

/// What the provider says first, or `None` when it takes its time. The SDK's own events come before
/// it was asked anything.
async fn first_word(stream: &mut Stream<String>, deadline: Instant) -> BackroomResult<Option<Said<String>>> {
    let patience = deadline.min(Instant::now() + FIRST_WORD);
    loop {
        match tokio::time::timeout_at(patience, stream.next()).await {
            Err(_) => return Ok(None),
            Ok(Some(Ok(Said::StreamStart { .. } | Said::StepStart { .. }))) => {}
            Ok(Some(Ok(event))) => return Ok(Some(event)),
            Ok(failed) => {
                if let Some(Err(error)) = failed {
                    laravel::report(error);
                }
                return Err(BackroomError::Unavailable(msg!("assistant.unreachable")));
            }
        }
    }
}

/// What a client renders `message` from in its own language.
fn key_of(message: &Text) -> Option<MessageRef> {
    message.key().map(MessageRef::from)
}

/// Whether a call's arguments aren't JSON: the SDK refuses it before the bridge hears of it.
fn unread(arguments: &serde_json::Value) -> bool {
    arguments.as_str().is_some_and(|raw| !raw.trim().is_empty())
}

/// A call without a result yet.
struct Open {
    /// The provider's id, which another call of the step may have too.
    theirs: String,
    name: String,
    unread: bool,
    id: String,
}

/// A run's events, on their way from the SDK to the browser.
struct Relay {
    run: Run,
    sse: Sender,
    /// The step the model is in.
    step: usize,
    /// The calls so far, for their ids: a provider may use its own again in each step.
    calls: u32,
    /// The calls of this step without a result.
    open: Vec<Open>,
    /// Whether this step's text came in parts.
    spoke: bool,
    /// The requests already told: asking again finds the same one.
    asked: Vec<String>,
}

impl Relay {
    const fn new(run: Run, sse: Sender) -> Self {
        Self {
            run,
            sse,
            step: 0,
            calls: 0,
            open: Vec::new(),
            spoke: false,
            asked: Vec::new(),
        }
    }

    async fn send(&self, event: AssistantEvent) -> laravel::Result<()> {
        let data = serde_json::to_value(&event)?;
        let name = data["type"].as_str().unwrap_or_default().to_owned();
        self.sse.send(Event::new(name, Json(data))).await
    }

    async fn done(&self, reason: AssistantEnd) -> laravel::Result<()> {
        self.send(AssistantEvent::Done { reason }).await
    }

    async fn failed(&self, code: &str, message: Text) -> laravel::Result<()> {
        let event = AssistantEvent::Error {
            code: code.to_owned(),
            message_i18n: key_of(&message),
            message: message.to_string(),
        };
        self.send(event).await?;
        self.done(AssistantEnd::Error).await
    }

    /// Tells the whole answer, `first` and then the rest of `stream`.
    async fn tell(&mut self, mut stream: Stream<String>, first: Option<Said<String>>) -> laravel::Result<()> {
        let mut next = first.map(Ok);
        loop {
            let said = match next.take() {
                Some(said) => Some(said),
                None => stream.next().await,
            };
            match said {
                Some(Ok(Said::Finished(response))) => return self.finish(&response).await,
                Some(Ok(event)) => self.relay(event).await?,
                failed => {
                    if let Some(Err(error)) = failed {
                        laravel::report(error);
                    }
                    return self.cut_short().await;
                }
            }
        }
    }

    async fn relay(&mut self, said: Said<String>) -> laravel::Result<()> {
        match said {
            Said::StepStart { step, .. } => {
                self.step = step;
                self.open.clear();
                self.spoke = false;
            }
            Said::TextDelta { delta, .. } if !delta.is_empty() => {
                self.spoke = true;
                self.send(AssistantEvent::Text { delta }).await?;
            }
            // Which tools the model has is between it and the panel: nothing was done.
            Said::ToolCall(call) if call.name == LOAD => {}
            Said::ToolResult { result, .. } if result.name == LOAD => {}
            Said::ToolCall(call) => {
                let id = self.begin(call.name.clone()).await?;
                self.open.push(Open {
                    unread: unread(&call.arguments),
                    theirs: call.id,
                    name: call.name,
                    id,
                });
            }
            Said::ToolResult {
                result,
                preliminary: false,
            } => self.end(&result.id, result.name, unread(&result.arguments)).await?,
            Said::StepFinish(step) => {
                let offered = self.run.prepared(step.number);
                tracing::debug!(
                    step = step.number,
                    active_tools = offered.tools,
                    loaded_owners = offered.owners,
                    input_tokens = step.usage.input_tokens,
                    output_tokens = step.usage.output_tokens,
                    cache_read_input_tokens = step.usage.cache_read_input_tokens,
                    cache_write_input_tokens = step.usage.cache_write_input_tokens,
                    "backroom: a step of the assistant"
                );
                // A provider that answers a step in one piece.
                if !self.spoke && !step.text.is_empty() {
                    self.send(AssistantEvent::Text { delta: step.text }).await?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// A call began: its id for the browser.
    async fn begin(&mut self, name: String) -> laravel::Result<String> {
        self.calls += 1;
        let id = format!("call-{}", self.calls);
        self.send(AssistantEvent::ToolCall { id: id.clone(), name }).await?;
        Ok(id)
    }

    /// A call ended. How is what the bridge noted, never read from what the model got. It noted
    /// nothing of an `unread` one: a note by that id and name is another call's.
    async fn end(&mut self, theirs: &str, name: String, unread: bool) -> laravel::Result<()> {
        let id = match self
            .open
            .iter()
            .position(|open| open.theirs == theirs && open.name == name && open.unread == unread)
        {
            Some(at) => self.open.remove(at).id,
            None => self.begin(name.clone()).await?,
        };
        let mut request = None;
        let note = if unread {
            None
        } else {
            self.run.take_note(self.step, theirs, &name)
        };
        let event = match note {
            Some(note) => {
                request = note.request;
                AssistantEvent::ToolResult {
                    id: id.clone(),
                    name,
                    ok: note.refusal.is_none(),
                    changed: note.changed,
                    code: note.refusal.as_ref().map(|refusal| refusal.code.clone()),
                    message_i18n: note.refusal.as_ref().and_then(|refusal| refusal.key.clone()),
                    message: note.refusal.map(|refusal| refusal.message),
                }
            }
            // It never reached the panel: a tool that isn't there, arguments that aren't JSON, or the
            // run's last step.
            None => {
                let message = msg!("assistant.not_run");
                AssistantEvent::ToolResult {
                    id: id.clone(),
                    name,
                    ok: false,
                    changed: false,
                    code: None,
                    message_i18n: key_of(&message),
                    message: Some(message.to_string()),
                }
            }
        };
        self.send(event).await?;
        if let Some(request) = request.filter(|request| !self.asked.contains(&request.approval_id)) {
            self.asked.push(request.approval_id.clone());
            self.send(AssistantEvent::Approval {
                id: id.clone(),
                approval_id: request.approval_id,
                confirm: request.confirm_by.is_some(),
                approver_roles: request.approver_roles,
                tool: request.tool,
                expires_at: request.expires_at,
            })
            .await?;
        }
        Ok(())
    }

    async fn finish(&self, reply: &Reply) -> laravel::Result<()> {
        if let Some((stopped, why)) = self.run.stopped_because() {
            return self.stopped(&stopped, &why).await;
        }
        self.done(match (reply.stopped_by, reply.finish_reason) {
            (StoppedBy::MaxSteps, _) => AssistantEnd::MaxSteps,
            (_, FinishReason::Length | FinishReason::ContentFilter | FinishReason::Error | FinishReason::Cancelled) => {
                AssistantEnd::Incomplete
            }
            _ => AssistantEnd::Finished,
        })
        .await
    }

    async fn stopped(&self, stopped: &Stopped, why: &Text) -> laravel::Result<()> {
        let reason = match stopped {
            Stopped::PendingApproval => AssistantStop::PendingApproval,
            Stopped::Guardrail { .. } => AssistantStop::Guardrail,
            Stopped::Unauthenticated => AssistantStop::Unauthenticated,
            Stopped::TenantChanged => AssistantStop::TenantChanged,
            Stopped::OutcomeUnknown { .. } => AssistantStop::OutcomeUnknown,
        };
        self.send(AssistantEvent::Stopped {
            reason,
            message_i18n: key_of(why),
            message: why.to_string(),
        })
        .await?;
        self.done(AssistantEnd::Stopped).await
    }

    /// The SDK gave up.
    async fn cut_short(&self) -> laravel::Result<()> {
        if let Some((stopped, why)) = self.run.stopped_because() {
            return self.stopped(&stopped, &why).await;
        }
        let message = if self.run.changed() {
            msg!("ai.provider_failed")
        } else {
            msg!("assistant.provider_failed")
        };
        self.failed("provider_failed", message).await
    }

    async fn out_of_time(&self) -> laravel::Result<()> {
        let message = if self.run.changed() {
            msg!("assistant.timeout_changed")
        } else {
            msg!("assistant.timeout")
        };
        self.failed("timeout", message).await
    }
}

impl AiBridge {
    /// Whether the agent stands where `ctx`'s person does: they may have switched to another tenant
    /// since their request came in.
    fn serves(&self, ctx: &AdminContext) -> bool {
        let mut actor = self.actor().clone();
        actor.claims = ctx.actor.claims.clone();
        self.stands_with(&actor)
    }
}
