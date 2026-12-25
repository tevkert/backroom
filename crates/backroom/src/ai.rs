//! Running a [`laravel::ai`] agent on backroom's tools (the `ai` feature).
//!
//! ```ignore
//! let bot = panel.mint(Token::delegated(1, "editor").role("moderator")).await?.acting;
//! let bridge = bot.tools().resources(["articles"]).ai().await?;
//!
//! let agent = laravel::ai::agent(format!("{}\n\nYou help editors publish.", backroom::ai::instructions()));
//! let (prompt, run) = bridge.attach(agent.prompt("Review article 1 and ask to publish it."));
//! let reply = prompt.await?;
//!
//! for request in run.pending_approvals() {
//!     println!("waits for a person: {}", request.approval_id);
//! }
//! ```
//!
//! The agent acts through a token, as an MCP client does: every call is authorized, scoped,
//! counted against the guardrails, held for approval and audited by the same code. The SDK's own
//! `require_approval` isn't used, so there is one place where a request waits for a person.
//!
//! What the model reads goes to the AI provider: the fields its owner may read, less the `human_only` and redacted ones, and what your
//! actions answer, links included. A file read answers its type and size, never its bytes, and an
//! action that shows a secret isn't offered to an agent at all. A conversation the SDK stores holds
//! what the model read.
//!
//! The guards here cover backroom's tools. A tool of your own that changes something runs again
//! when the SDK moves to a backup provider, and still runs after [`Run::stopped`]: make it safe to
//! repeat, or check the run in it.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use laravel::ai::{
    Agent, ContentPart, Next, PendingPrompt, PendingStep, Stop, Tool, ToolContext, ToolOutput as ModelOutput,
    middleware_fn,
};
use serde_json::Value;

pub use crate::assistant::Assistant;

use crate::acting::Acting;
use crate::context::{AccessMode, Actor, ActorKind, AdminContext, BackroomError, BackroomResult, Surface};
use crate::i18n::{MessageRef, Text, msg};
use crate::security::enforce;
use crate::tools::{AgentRefusal, Narrowing, ToolContent, ToolOutput, ToolSpec, Toolset};

mod loading;

pub(crate) use loading::LOAD;
use loading::{Catalog, Offered};

/// Instructions that teach a model how the tools answer: errors, versions, approvals, runs. Put
/// them before your own.
#[must_use]
pub const fn instructions() -> &'static str {
    crate::tools::instructions::AGENT
}

/// [`instructions`] for a bridge that [offers its tools in parts](AiBridge::is_progressive): they
/// also say how the model gets the rest.
#[must_use]
pub const fn progressive_instructions() -> &'static str {
    crate::tools::instructions::AGENT_PROGRESSIVE
}

/// A request the agent made that waits for a person.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PendingRequest {
    /// The approval's id (`approvals_get`, `/approvals/{id}`).
    pub approval_id: String,
    /// The person who confirms it (`user:42`), when it waits for the agent's owner.
    pub confirm_by: Option<String>,
    /// The roles whose holders decide it, when it waits for the organization.
    pub approver_roles: Vec<String>,
    /// When it lapses (RFC 3339).
    pub expires_at: String,
    /// The tool that asked.
    pub tool: String,
    /// The model's id of the call.
    pub tool_call_id: String,
}

/// Why backroom stopped a run before the model was done.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Stopped {
    /// A request waits for a person ([`Run::pending_approvals`]).
    PendingApproval,
    /// A budget is spent, or the token's access was narrowed: only a person can widen it again.
    Guardrail {
        /// The refusal's code (`budget_exceeded`, `forbidden`).
        code: String,
        /// What it says.
        message: String,
    },
    /// The token is revoked or expired, or its owner may no longer sign in.
    Unauthenticated,
    /// The person the agent acts for switched to another tenant, where the rest of its work doesn't
    /// belong.
    TenantChanged,
    /// A provider failed after the run had changed something. The SDK would start over on the next
    /// provider, which could make the same changes again, so the prompt fails there instead.
    ProviderFailed,
    /// A write ended without saying whether it took effect. Look at the record before you run the
    /// agent again.
    OutcomeUnknown {
        /// The tool that was called.
        tool: String,
    },
}

impl Stopped {
    /// The error of a prompt that can't go on.
    fn failure(&self) -> BackroomError {
        match self {
            Self::ProviderFailed => BackroomError::Conflict(msg!("ai.provider_failed")),
            _ => self.refusal(),
        }
    }

    /// The error the calls after the stop answer.
    fn refusal(&self) -> BackroomError {
        BackroomError::Conflict(msg!("ai.stopped", reason = self.reason().english()))
    }

    /// Why, for people.
    fn reason(&self) -> Text {
        match self {
            Self::PendingApproval => msg!("ai.stopped_approval"),
            Self::Guardrail { message, .. } => Text::plain(message.clone()),
            Self::Unauthenticated => BackroomError::Unauthenticated.public_text(),
            Self::TenantChanged => msg!("ai.stopped_tenant"),
            Self::ProviderFailed => msg!("ai.stopped_provider"),
            Self::OutcomeUnknown { .. } => BackroomError::OutcomeUnknown.public_text(),
        }
    }
}

/// Backroom's tools for an agent, made by [`ActingTools::ai`](crate::ActingTools::ai).
#[derive(Clone)]
pub struct AiBridge {
    inner: Arc<Inner>,
    continue_after_approval: bool,
    /// Whether a large catalog is offered in parts.
    progressive: bool,
    /// The resource such a run starts with.
    screen: Option<String>,
}

impl std::fmt::Debug for AiBridge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AiBridge")
            .field("actor", &self.inner.acting.actor().id)
            .field("tools", &self.inner.specs.len())
            .finish_non_exhaustive()
    }
}

struct Inner {
    acting: Acting,
    narrowing: Narrowing,
    specs: Vec<ToolSpec>,
    catalog: Catalog,
    /// The agent as it started: a narrower mode later, or another tenant, stops the run.
    actor: Actor,
}

/// What one prompt's agent did in the panel, made by [`AiBridge::attach`]. Read it once the prompt
/// has answered or failed.
#[derive(Clone)]
pub struct Run {
    state: Arc<Mutex<State>>,
}

impl std::fmt::Debug for Run {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = self.state();
        f.debug_struct("Run")
            .field("stopped", &state.stopped)
            .field("pending", &state.pending)
            .field("changed", &state.changed)
            .finish_non_exhaustive()
    }
}

#[derive(Default)]
struct State {
    /// How often the SDK started the run: once for each provider it tried.
    attempts: u32,
    stopped: Option<Stopped>,
    /// The refusal a guardrail stopped the run with, which [`Stopped`] keeps in English.
    guardrail: Option<Text>,
    pending: Vec<PendingRequest>,
    changed: bool,
    notes: Vec<Note>,
    /// What the attempt that runs now has been offered.
    offered: Offered,
    /// What its requests held.
    prepared: Vec<Prepared>,
}

/// What a step's request offered the model.
#[derive(Clone, Copy, Default)]
pub(crate) struct Prepared {
    step: usize,
    pub(crate) tools: usize,
    /// The resources and pages whose tools were loaded.
    pub(crate) owners: usize,
}

/// How one call ended, for whoever shows the run to a person.
pub(crate) struct Note {
    /// The step of the call, the model's id of it there, and its tool: the next step may use the id
    /// again, and a careless provider does so in one step.
    step: usize,
    call: String,
    tool: String,
    /// The request it made, or found waiting.
    pub(crate) request: Option<PendingRequest>,
    /// Whether the panel's data may differ now.
    pub(crate) changed: bool,
    /// Why it didn't do what was asked.
    pub(crate) refusal: Option<Refusal>,
}

/// A refusal as people read it.
#[derive(Clone, Default)]
pub(crate) struct Refusal {
    pub(crate) code: String,
    pub(crate) message: String,
    /// What a client renders the message from in its own language.
    pub(crate) key: Option<MessageRef>,
}

impl Refusal {
    fn of(error: &BackroomError) -> Self {
        Self {
            code: error.code().to_owned(),
            message: error.public_message(),
            key: error.message_key().as_ref().map(MessageRef::from),
        }
    }
}

impl Run {
    /// Why backroom ended the run, or `None` when it didn't: the model finished, the SDK ended the run
    /// (`Response::stopped_by`), the prompt failed, or it still runs. Whether a failed prompt may
    /// simply run again is [`changed`](Self::changed)'s to say.
    #[must_use]
    pub fn stopped(&self) -> Option<Stopped> {
        self.state().stopped.clone()
    }

    /// The requests that wait for a person, in the order they were made.
    #[must_use]
    pub fn pending_approvals(&self) -> Vec<PendingRequest> {
        self.state().pending.clone()
    }

    /// Whether a call may have changed something. It errs on that side: an action that got past its
    /// checks counts, also one that only reads or was refused afterwards. When the prompt failed and
    /// this is true, look at what was done before you run the agent again: a new run doesn't know
    /// about it.
    #[must_use]
    pub fn changed(&self) -> bool {
        self.state().changed
    }

    /// How the call `id` of `tool` in `step` ended, once.
    pub(crate) fn take_note(&self, step: usize, id: &str, tool: &str) -> Option<Note> {
        let mut state = self.state();
        let at = state
            .notes
            .iter()
            .position(|note| note.step == step && note.call == id && note.tool == tool)?;
        Some(state.notes.remove(at))
    }

    /// What the request of `step` offered.
    pub(crate) fn prepared(&self, step: usize) -> Prepared {
        let state = self.state();
        state
            .prepared
            .iter()
            .find(|known| known.step == step)
            .copied()
            .unwrap_or_default()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Why backroom ended the run, for people.
    pub(crate) fn stopped_because(&self) -> Option<(Stopped, Text)> {
        let state = self.state();
        let stopped = state.stopped.clone()?;
        let reason = match (&stopped, &state.guardrail) {
            (Stopped::Guardrail { .. }, Some(refusal)) => refusal.clone(),
            _ => stopped.reason(),
        };
        Some((stopped, reason))
    }

    /// `step` as the provider gets it.
    fn prepare(
        &self,
        catalog: &Catalog,
        progressive: bool,
        screen: Option<&str>,
        mut step: PendingStep,
    ) -> BackroomResult<PendingStep> {
        if progressive {
            step = self.offer(catalog, screen, step)?;
        }
        let mut state = self.state();
        let prepared = Prepared {
            step: step.number,
            tools: step.tools.len(),
            owners: state.offered.owners(),
        };
        state.prepared.push(prepared);
        Ok(step)
    }

    /// `step` with the tools it has of a large catalog. Doing it twice changes nothing.
    fn offer(&self, catalog: &Catalog, screen: Option<&str>, step: PendingStep) -> BackroomResult<PendingStep> {
        self.state().offered.prepare(catalog, screen, step)
    }

    /// What `load_resources` answers `input`. It reads nothing and changes nothing in the panel, so
    /// it is no call of the agent's there.
    fn load(&self, catalog: &Catalog, input: &Value) -> laravel::Result<ModelOutput> {
        let mut state = self.state();
        if let Some(stopped) = &state.stopped {
            return Answer::failed(&stopped.refusal(), None).into_result();
        }
        match state.offered.load(catalog, input) {
            Ok(answer) => Ok(ModelOutput::Json(answer)),
            Err(error) => Answer::failed(&error, None).into_result(),
        }
    }

    fn stop(&self, why: Stopped) {
        self.state().stopped.get_or_insert(why);
    }

    /// The SDK starts the run on a provider: a second time only after the one before failed.
    fn started(&self) {
        let mut state = self.state();
        state.attempts += 1;
        if state.attempts > 1 && state.changed {
            state.stopped.get_or_insert(Stopped::ProviderFailed);
        }
        // The next provider starts without the messages of the last: what those asked for is gone.
        state.offered = Offered::default();
        state.prepared.clear();
    }
}

/// What the model reads of a call: an output, or a failure's text.
enum Answer {
    Output(ModelOutput),
    Failed(String, Refusal),
}

/// How a call ended.
enum Done {
    /// It ran; `waits` is the request for a person when that is all it made.
    Answered {
        answer: Answer,
        waits: Option<PendingRequest>,
    },
    /// It was refused: nothing changed, unless the kernel said that something may last.
    Refused(Answer),
    /// The database was busy.
    Busy(Answer),
    /// It couldn't begin: an error whose details aren't for the model.
    NotBegun(BackroomError),
}

impl Answer {
    fn failed(error: &BackroomError, trace: Option<&str>) -> Self {
        Self::Failed(error.envelope(trace).to_string(), Refusal::of(error))
    }

    fn into_result(self) -> laravel::Result<ModelOutput> {
        match self {
            Self::Output(output) => Ok(output),
            // The SDK shows a client error's message to the model as it is; the envelope in it
            // carries the refusal's own code.
            Self::Failed(text, _) => Err(laravel::abort_with(422, text)),
        }
    }

    const fn refusal(&self) -> Option<&Refusal> {
        match self {
            Self::Output(_) => None,
            Self::Failed(_, refusal) => Some(refusal),
        }
    }
}

impl AiBridge {
    pub(crate) async fn new(acting: Acting, narrowing: Narrowing) -> BackroomResult<Self> {
        // Whatever surface the caller named: this is the application's own agent, and MCP's hands
        // out download links meant for an MCP client.
        let acting = acting.via(Surface::App);
        let ctx = acting.context().await?;
        ensure_agent(&ctx)?;
        let mut specs = acting.tools().narrowed(narrowing.clone()).list().await?;
        // A model can't send a file's bytes: it would have to write them out as text, which the
        // provider then keeps.
        specs.retain(|spec| spec.name != UPLOADS);
        // Nor does it get one's: the tool is offered for what it still says.
        for spec in &mut specs {
            if let Some(facts) = Toolset::file_facts(acting.panel(), &spec.name) {
                spec.description = facts;
            }
        }
        let catalog = Catalog::new(acting.panel(), &specs);
        Ok(Self {
            inner: Arc::new(Inner {
                acting,
                narrowing,
                specs,
                catalog,
                actor: ctx.actor,
            }),
            continue_after_approval: false,
            progressive: false,
            screen: None,
        })
    }

    /// Offers a large catalog in parts: the panel's own tools first, and with them
    /// `load_resources`, which lists the resources and pages the agent has tools for and gives it
    /// theirs. It costs a step and saves the tokens of all the tools that a prompt doesn't need,
    /// which every step sends again. A panel of many resources has more tools than some providers
    /// take at all.
    ///
    /// A catalog of up to 40 tools and 32 KB stays whole: [`is_progressive`](Self::is_progressive)
    /// says which it is, and then the model needs
    /// [`progressive_instructions`] in place of [`instructions`]. A step holds at most 110 tools,
    /// yours included; with more of your own, the prompt fails before that request.
    ///
    /// ```ignore
    /// let bridge = bot.tools().ai().await?.progressive();
    /// let rules = if bridge.is_progressive() { progressive_instructions() } else { instructions() };
    /// ```
    #[must_use]
    pub fn progressive(self) -> Self {
        self.progressive_with_context(None)
    }

    /// [`progressive`](Self::progressive), starting with the tools of `resource` too: the one that
    /// the work is about, such as the person's screen (`page.<page>` for a page). One that the agent has no tools for changes
    /// nothing, nor does one with more tools than a step has room for.
    #[must_use]
    pub fn progressive_with_context(mut self, resource: Option<String>) -> Self {
        self.progressive = true;
        self.screen = resource;
        self
    }

    /// Whether [`attach`](Self::attach) offers the tools in parts: it was asked to, and there are
    /// enough of them. A catalog of nothing but the panel's own tools stays whole.
    #[must_use]
    pub fn is_progressive(&self) -> bool {
        self.progressive && self.inner.catalog.is_large()
    }

    /// Lets the run go on after a request that waits for a person, for an agent that asks for
    /// several things. By default the run stops there, and the other calls of that step don't run.
    #[must_use]
    pub const fn continue_after_approval(mut self) -> Self {
        self.continue_after_approval = true;
        self
    }

    /// Gives `prompt`'s agent the tools, beside its own, and the [`Run`] that says what became of
    /// it. The run ends early on a pending approval, a spent budget, a tripped guardrail, a revoked
    /// token, a write whose outcome is unknown, and a provider that fails after something changed
    /// ([`Run::stopped`] says which). Before the first change the SDK's backup providers work as
    /// always.
    ///
    /// Call `.output::<T>()` before this: it drops a prompt's tools. A structured agent that is
    /// stopped early has no output to parse and fails with `InvalidOutput`; prefer plain text for
    /// an agent that may need approval. With a tool of your own that uses the SDK's
    /// `require_approval`, read [`Run::stopped`] and the reply's `stopped_by` before its output: a
    /// paused structured prompt answers a value the SDK made up.
    ///
    /// A prompt that ends with one of backroom's tool names given twice (attached twice, or a tool
    /// of your own by the same name) fails before its first request, unless its `prepare_step` or a
    /// middleware before this takes one of the two out of the step.
    ///
    /// Middleware of yours that changes a step's tools goes on the prompt before this: the SDK runs
    /// it in the order it was added, and what comes later is past these checks and past
    /// [`progressive`](Self::progressive)'s limit.
    ///
    /// Don't run it inside an open database transaction: the locks would be held while the model
    /// thinks.
    pub fn attach<A: Agent>(&self, mut prompt: PendingPrompt<A>) -> (PendingPrompt<A>, Run) {
        let run = Run { state: Arc::default() };
        let rt = self.inner.acting.panel();
        let progressive = self.is_progressive();
        for spec in &self.inner.specs {
            let writes = Toolset::writes_on(rt, &spec.name);
            let call = Arc::new(Call {
                inner: Arc::clone(&self.inner),
                run: run.clone(),
                tool: spec.name.clone(),
                writes,
                looks: Toolset::only_looks(rt, &spec.name),
                outcome: Toolset::answers_outcome(rt, &spec.name),
                continue_after_approval: self.continue_after_approval,
                progressive,
            });
            let tool = Tool::<A>::dynamic(
                spec.name.clone(),
                spec.description.clone(),
                spec.input_schema.clone(),
                move |context, input| {
                    let call = Arc::clone(&call);
                    async move { call.run(&context, input).await }
                },
            );
            // One sequential tool makes its whole step run in order, so a stop holds for every
            // call after it, and multiple aggregate calls in one step don't collide on an agent's
            // single Explore slot.
            let sequential = writes || Toolset::is_aggregate(rt, &spec.name);
            prompt = prompt.tool(tool.sequential(sequential));
        }
        if progressive {
            let (inner, asked) = (Arc::clone(&self.inner), run.clone());
            let loader = Tool::<A>::dynamic(
                LOAD,
                self.inner.catalog.description(),
                loading::schema(),
                move |_, input| std::future::ready(asked.load(&inner.catalog, &input)),
            );
            // In order with the calls beside it, so what fits doesn't depend on which came first.
            prompt = prompt.tool(loader.sequential(true));
        }
        let (started, ended, gate) = (run.clone(), run.clone(), run.clone());
        let (inner, screen) = (Arc::clone(&self.inner), self.screen.clone());
        let prompt = prompt
            .on_start(move |_, _, _| {
                started.started();
                std::future::ready(())
            })
            .stop_when(Stop::when(move |_| ended.state().stopped.is_some()))
            // The stop condition is read after a step's tools: a stop from anywhere else, which is a
            // provider's failure, has to hold before the next request. It is an error, as it is
            // with no backup provider: ended quietly, the prompt would answer an empty text, or a
            // structured value the SDK makes up.
            .middleware(middleware_fn(move |step: PendingStep, next: Next| {
                let step = match gate.stopped() {
                    Some(stopped) => Err(stopped.failure()),
                    None => inner
                        .given_once(&step, progressive)
                        .and_then(|()| gate.prepare(&inner.catalog, progressive, screen.as_deref(), step)),
                };
                async move {
                    match step {
                        Ok(step) => next.run(step).await,
                        Err(error) => Err(error.into_laravel()),
                    }
                }
            }));
        (prompt, run)
    }

    /// [`attach`](Self::attach) for a prompt of backroom's own, which has no `prepare_step`. There
    /// the tools are left out before the SDK notes which ones a step has, so what it tells a model
    /// that calls a tool nobody knows names only those.
    pub(crate) fn attach_to_ours<A: Agent>(&self, prompt: PendingPrompt<A>) -> (PendingPrompt<A>, Run) {
        let (prompt, run) = self.attach(prompt);
        if !self.is_progressive() {
            return (prompt, run);
        }
        let (gate, inner, screen) = (run.clone(), Arc::clone(&self.inner), self.screen.clone());
        let prompt = prompt.prepare_step(move |step: PendingStep| {
            std::future::ready(
                gate.offer(&inner.catalog, screen.as_deref(), step)
                    .map_err(BackroomError::into_laravel),
            )
        });
        (prompt, run)
    }

    /// The agent as the bridge was made.
    pub(crate) fn actor(&self) -> &Actor {
        &self.inner.actor
    }

    /// The mode the agent started with.
    pub(crate) fn mode(&self) -> AccessMode {
        self.inner.actor.access_mode
    }

    /// Whether `actor` is in the tenant the bridge was made in.
    pub(crate) fn stands_with(&self, actor: &Actor) -> bool {
        self.inner.stands_with(actor)
    }

    /// Whether the agent has tools for resource `slug`.
    pub(crate) fn has_resource(&self, slug: &str) -> bool {
        self.inner.catalog.has_resource(slug)
    }

    /// The tools the agent gets: what the token is offered, without `uploads_create`.
    #[must_use]
    pub fn specs(&self) -> &[ToolSpec] {
        &self.inner.specs
    }
}

impl Inner {
    fn stands_with(&self, actor: &Actor) -> bool {
        let rt = self.acting.panel();
        rt.tenant_of_actor(actor) == rt.tenant_of_actor(&self.actor)
    }

    /// Refuses a step with one of backroom's tools in it twice: the SDK would call the first,
    /// which may be another run's or not backroom's at all.
    fn given_once(&self, step: &PendingStep, progressive: bool) -> BackroomResult<()> {
        let given = |name: &str| step.tools.iter().filter(|tool| tool.name() == name).count();
        let names = self.specs.iter().map(|spec| spec.name.as_str());
        match names.chain(progressive.then_some(LOAD)).find(|name| given(name) > 1) {
            Some(name) => Err(BackroomError::Config(format!(
                "the agent has two tools named `{name}`: attach the bridge once, and rename or leave out the other"
            ))),
            None => Ok(()),
        }
    }
}

/// The tool a bridge never gives.
const UPLOADS: &str = "uploads_create";

/// `403` unless the actor is an agent or a service with a token of its own. A person's identity
/// would send the provider fields that agents don't see. An actor without a token keeps the roles it
/// was made with: nobody can revoke it or narrow it while it runs.
fn ensure_agent(ctx: &AdminContext) -> BackroomResult<()> {
    if ctx.actor.kind == ActorKind::Human || ctx.actor.token_id.is_none() {
        return Err(BackroomError::Forbidden(msg!("ai.token_required")));
    }
    Ok(())
}

/// One tool, as one run calls it.
struct Call {
    inner: Arc<Inner>,
    run: Run,
    tool: String,
    /// Whether a call may change something. Every action counts, one that only reads too: it can
    /// queue a run, ask a person, keep a file or call another system.
    writes: bool,
    /// Whether it is an action that only reads and answers at once: nothing the panel shows is
    /// different after it.
    looks: bool,
    /// Whether it answers an action's outcome or a receipt.
    outcome: bool,
    continue_after_approval: bool,
    /// Whether the tools are offered in parts.
    progressive: bool,
}

impl Call {
    async fn run(&self, context: &ToolContext, input: Value) -> laravel::Result<ModelOutput> {
        let changes = self.writes && !Toolset::is_dry_run(self.inner.acting.panel(), &self.tool, &input);
        let changed = {
            let mut state = self.run.state();
            if let Some(stopped) = &state.stopped {
                let refusal = stopped.refusal();
                state.notes.push(Note {
                    step: context.step_number,
                    call: context.tool_call_id.clone(),
                    tool: self.tool.clone(),
                    request: None,
                    changed: false,
                    refusal: Some(Refusal::of(&refusal)),
                });
                return Answer::failed(&refusal, None).into_result();
            }
            // Counted before it runs, so a call that is cut off counts too.
            let before = state.changed;
            state.changed |= changes;
            if self.progressive {
                state.offered.called(&self.inner.catalog, &self.tool);
            }
            before
        };
        tracing::debug!(tool = %self.tool, call = %context.tool_call_id, run = %context.invocation_id, "backroom: an AI agent's call");
        // Boxed: a call is a large future, held here inside the SDK's own.
        let (done, lasting) = enforce::noting_lasting(Box::pin(self.execute(context, input))).await;
        if !lasting && matches!(done, Ok(Done::Refused(_) | Done::Busy(_) | Done::NotBegun(_))) {
            self.run.state().changed = changed;
        }
        self.note(context, changes, lasting, &done);
        match done {
            Ok(Done::Busy(answer)) => {
                // The database undid its own part for a concurrent write, and only that.
                if changes && lasting {
                    self.outcome_unknown();
                }
                answer.into_result()
            }
            Ok(Done::Answered { answer, .. } | Done::Refused(answer)) => answer.into_result(),
            Ok(Done::NotBegun(error)) => Err(error.into_laravel()),
            Err(error) => {
                if changes {
                    self.outcome_unknown();
                }
                // The SDK reports a server error to the application and tells the model only that
                // the call failed.
                Err(error.into_laravel())
            }
        }
    }

    /// Notes how the call ended, for the application.
    fn note(&self, context: &ToolContext, changes: bool, lasting: bool, done: &BackroomResult<Done>) {
        let changes = changes && !self.looks;
        let request = match done {
            Ok(Done::Answered { waits, .. }) => waits.clone(),
            _ => None,
        };
        let (changed, refusal) = match done {
            Ok(Done::Answered { answer, .. }) => (changes && request.is_none(), answer.refusal().cloned()),
            Ok(Done::Refused(answer)) => (false, answer.refusal().cloned()),
            Ok(Done::Busy(answer)) => (changes && lasting, answer.refusal().cloned()),
            Ok(Done::NotBegun(error)) => (false, Some(Refusal::of(error))),
            Err(error) => (changes, Some(Refusal::of(error))),
        };
        self.run.state().notes.push(Note {
            step: context.step_number,
            call: context.tool_call_id.clone(),
            tool: self.tool.clone(),
            request,
            changed,
            refusal,
        });
    }

    /// Runs the call; `Err` is an error whose details aren't for the model.
    async fn execute(&self, context: &ToolContext, input: Value) -> BackroomResult<Done> {
        let acting = self
            .inner
            .acting
            .clone()
            .trace_if_none(|| format!("ai:{}", context.invocation_id));
        let ctx = match acting.context().await {
            Ok(ctx) => ctx,
            // The token is gone, or its person may no longer sign in.
            Err(error @ (BackroomError::Unauthenticated | BackroomError::Forbidden(_))) => {
                self.run.stop(Stopped::Unauthenticated);
                return self.refused(None, error, None);
            }
            Err(error) => return Ok(Done::NotBegun(error)),
        };
        if let Err(error) = ensure_agent(&ctx) {
            return self.refused(Some(&ctx), error, None);
        }
        if !self.inner.stands_with(&ctx.actor) {
            self.run.stop(Stopped::TenantChanged);
            return self.refused(Some(&ctx), Stopped::TenantChanged.refusal(), None);
        }
        if ctx.actor.access_mode < self.inner.actor.access_mode {
            let error = BackroomError::Forbidden(msg!("ai.access_narrowed"));
            self.guardrail(&error);
            return self.refused(Some(&ctx), error, None);
        }
        let args = match input {
            Value::Object(args) => args,
            // Some models send nothing at all to a tool whose arguments are all optional.
            Value::Null => serde_json::Map::new(),
            _ => {
                let error = BackroomError::invalid_field("arguments", msg!("tools.arguments_object"));
                return self.refused(Some(&ctx), error, None);
            }
        };
        let tools = Toolset::new(acting.panel(), &ctx)
            .in_process()
            .narrowed(self.inner.narrowing.clone());
        match tools.call_for_agent(&self.tool, args).await {
            Ok(output) => Ok(self.answered(context, output)),
            Err(AgentRefusal { error, text }) => {
                // The refusal that spends a budget trips the token after it is counted.
                if (error.is_forbidden() || matches!(error, BackroomError::BudgetExceeded { .. }))
                    && let Ok(Some(_)) = crate::guardrails::narrowed_now(acting.panel(), &ctx).await
                {
                    self.guardrail(&error);
                }
                self.refused(Some(&ctx), error, text)
            }
        }
    }

    fn outcome_unknown(&self) {
        self.run.stop(Stopped::OutcomeUnknown {
            tool: self.tool.clone(),
        });
    }

    fn guardrail(&self, error: &BackroomError) {
        self.run.state().guardrail.get_or_insert_with(|| error.public_text());
        self.run.stop(Stopped::Guardrail {
            code: error.code().to_owned(),
            message: error.public_message(),
        });
    }

    /// What the model reads of `error`; `Err` when that is only that the call failed.
    fn refused(&self, ctx: Option<&AdminContext>, error: BackroomError, text: Option<String>) -> BackroomResult<Done> {
        let mut settled = true;
        match &error {
            BackroomError::Unauthenticated => self.run.stop(Stopped::Unauthenticated),
            // An action's own budget leaves the rest of the panel to the agent.
            BackroomError::BudgetExceeded { budget, .. } if !budget.contains("action:") => self.guardrail(&error),
            // Its message says what the model must know: the change is saved, don't make it again.
            BackroomError::AfterCommit(_) => settled = false,
            BackroomError::OutcomeUnknown => {
                self.outcome_unknown();
                settled = false;
            }
            BackroomError::Busy => {}
            _ if error.status().is_server_error() => return Err(error),
            _ => {}
        }
        let envelope = error.envelope(ctx.map(|ctx| ctx.trace_id.as_str())).to_string();
        let text = match text {
            Some(text) => format!("{text}\n{envelope}"),
            None => envelope,
        };
        let answer = Answer::Failed(text, Refusal::of(&error));
        if matches!(error, BackroomError::Busy) {
            return Ok(Done::Busy(answer));
        }
        if matches!(error, BackroomError::AfterCommit(_)) {
            laravel::report(error.into_laravel());
        }
        Ok(if settled {
            Done::Refused(answer)
        } else {
            Done::Answered { answer, waits: None }
        })
    }

    /// What the model reads of `output`, once the run has noted what is for the application.
    fn answered(&self, context: &ToolContext, output: ToolOutput) -> Done {
        if output.is_error {
            let said = |key: &str| output.value["error"][key].as_str().unwrap_or_default().to_owned();
            let refusal = Refusal {
                code: said("code"),
                message: said("message"),
                key: serde_json::from_value(output.value["error"].clone()).ok(),
            };
            let text = match output.text {
                Some(text) => format!("{text}\n{}", output.value),
                None => output.value.to_string(),
            };
            return Done::Refused(Answer::Failed(text, refusal));
        }
        let waits = if self.outcome {
            self.waiting(context, &output.value)
        } else {
            None
        };
        Done::Answered {
            answer: Answer::Output(readable(output)),
            waits,
        }
    }

    /// The request that waits when `value` is its receipt, which the run then keeps.
    fn waiting(&self, context: &ToolContext, value: &Value) -> Option<PendingRequest> {
        let (Some("pending_approval"), Some(id)) = (value["status"].as_str(), value["approval_id"].as_str()) else {
            return None;
        };
        let request = PendingRequest {
            approval_id: id.to_owned(),
            confirm_by: value["confirm_by"].as_str().map(str::to_owned),
            approver_roles: value["approver_roles"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|role| role.as_str().map(str::to_owned))
                .collect(),
            expires_at: value["expires_at"].as_str().unwrap_or_default().to_owned(),
            tool: self.tool.clone(),
            tool_call_id: context.tool_call_id.clone(),
        };
        let mut state = self.run.state();
        if state.pending.iter().all(|known| known.approval_id != id) {
            state.pending.push(request.clone());
        }
        if !self.continue_after_approval {
            state.stopped.get_or_insert(Stopped::PendingApproval);
        }
        drop(state);
        Some(request)
    }
}

/// `output` as the providers send it. They send a result's text alone: a file in it would be
/// dropped without a word.
fn readable(output: ToolOutput) -> ModelOutput {
    let ToolOutput {
        value, text, content, ..
    } = output;
    // An export's text is its `csv` value: once is enough.
    let text = text.filter(|text| value["csv"].as_str() != Some(text));
    if text.is_none() && content.is_empty() {
        return ModelOutput::Json(value);
    }
    let lines = content.into_iter().map(|part| match part {
        ToolContent::Text(line) => line,
        ToolContent::Image { bytes, mime_type } => {
            format!("File not included: {mime_type}, {} bytes.", bytes.len())
        }
        ToolContent::File { bytes, uri } => format!("File not included: {uri}, {} bytes.", bytes.len()),
    });
    let parts = text.into_iter().chain([value.to_string()]).chain(lines);
    ModelOutput::Content(parts.map(|text| ContentPart::Text { text }).collect())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_model_reads_a_text_once_and_no_bytes() {
        let read = |output: ToolOutput| match readable(output) {
            ModelOutput::Json(value) => vec![value.to_string()],
            ModelOutput::Content(parts) => parts
                .into_iter()
                .map(|part| match part {
                    ContentPart::Text { text } => text,
                    other => panic!("not a text: {other:?}"),
                })
                .collect(),
            other => panic!("neither: {other:?}"),
        };
        let output = |value: Value, text: Option<&str>, content: Vec<ToolContent>| ToolOutput {
            value,
            text: text.map(str::to_owned),
            content,
            is_error: false,
        };
        assert_eq!(read(output(json!({ "id": 1 }), None, vec![])), [r#"{"id":1}"#]);
        assert_eq!(
            read(output(json!({ "csv": "a,b" }), Some("a,b"), vec![])),
            [r#"{"csv":"a,b"}"#]
        );
        assert_eq!(
            read(output(json!({ "status": "queued" }), Some("Queued."), vec![])),
            ["Queued.", r#"{"status":"queued"}"#]
        );
        let image = ToolContent::Image {
            bytes: b"PNG!".to_vec(),
            mime_type: "image/png".into(),
        };
        let file = ToolContent::File {
            bytes: b"%PDF-".to_vec(),
            uri: "backroom://memos/1".into(),
        };
        assert_eq!(
            read(output(
                json!({ "name": "a" }),
                None,
                vec![image, file, ToolContent::Text("Open it.".into())]
            )),
            [
                r#"{"name":"a"}"#,
                "File not included: image/png, 4 bytes.",
                "File not included: backroom://memos/1, 5 bytes.",
                "Open it.",
            ]
        );
    }
}
