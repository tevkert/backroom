//! The agent tools, transport-neutral: every tool's definition, listing and dispatch over
//! the security kernel, for an explicit runtime and context. MCP (`crate::mcp::handler`) is one
//! adapter over it; [`crate::Acting::tools`] calls the same tools in-process.
//!
//! A tool is listed only to an actor who may use it, but every call re-runs the full authorization
//! through the kernel, so calling a tool that was never listed changes nothing.

mod call;
mod files;
mod filters;
pub(crate) mod instructions;
mod list;
mod narrow;
mod panel_links;
pub(crate) mod registry;
mod resource;
mod schemas;
pub(crate) mod text;

// Read only by the generated protocol files' argument lists.
#[cfg(feature = "wire-contract")]
pub(crate) use call::tool_arguments;

use serde::Serialize;
use serde_json::{Value, json};

use crate::PanelRuntime;
use crate::action::{ActionTarget, SideEffect};
use crate::approvals::{self, ActionRequest, ApprovalStatus};
use crate::context::{AdminContext, BackroomError, BackroomResult};
use crate::resource::ErasedResource;
use crate::schema::WriteOp;
use crate::schema::mcp_sanitize::sanitize_for_mcp;
use crate::security::Op;
use crate::security::enforce::{self, ListRequest};
use crate::security::tokens;

use self::{call::*, files::*, resource::*, schemas::*, text::*};

pub(crate) use self::filters::parse_filters;
pub(crate) use self::narrow::{Asked, Narrowing};
pub(crate) use self::resource::{ToolOp, page_action_tools_traced, resource_tools, resource_tools_traced, tool_names};

/// A tool's arguments: a JSON object.
pub(crate) type JsonObject = serde_json::Map<String, Value>;

/// One tool as an agent sees it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct ToolSpec {
    /// The tool's name (`articles_list`, `search`, …).
    pub name: String,
    /// A short human title.
    pub title: Option<String>,
    /// What the tool does, for the model.
    pub description: String,
    /// The arguments' JSON schema, as every agent client gets it (without the SPA's `x-admin*`
    /// keys, `$schema` or local `$defs`).
    pub input_schema: Value,
    /// The structured answer's JSON schema, for the tools that declare one.
    pub output_schema: Option<Value>,
    /// What calling it does.
    pub hints: ToolHints,
    /// Whether its `idempotency_key` takes any key the caller makes up (see
    /// [`accepts_arbitrary_idempotency_key`](Self::accepts_arbitrary_idempotency_key)).
    #[serde(skip)]
    arbitrary_key: bool,
}

impl ToolSpec {
    fn new(name: String, description: String, input_schema: Value, hints: ToolHints) -> Self {
        Self {
            name,
            title: None,
            description,
            input_schema,
            output_schema: None,
            hints,
            arbitrary_key: false,
        }
    }

    pub(crate) fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Marks the tool's `idempotency_key` as one any caller-made key fits.
    pub(crate) const fn with_arbitrary_key(mut self) -> Self {
        self.arbitrary_key = true;
        self
    }

    /// Whether the tool takes an `idempotency_key` argument that any key the caller makes up
    /// fits (1–128 characters): a retry with the same key and arguments then answers the first
    /// call instead of acting twice. `false` for a tool without the argument, for a create tool
    /// whose `idempotency_key` is a field of the record, and for an import commit, whose key
    /// names its check. Not part of the tool's JSON.
    #[must_use]
    pub const fn accepts_arbitrary_idempotency_key(&self) -> bool {
        self.arbitrary_key
    }

    /// The `widgets` / `metrics` output schema ([`schemas::items_output_schema`]).
    pub(crate) fn with_items_output(mut self, filters: bool) -> Self {
        self.output_schema = Some(schemas::items_output_schema(filters));
        self
    }
}

/// What calling a tool does (MCP's annotations).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ToolHints {
    /// It changes nothing.
    pub read_only: bool,
    /// It may delete or overwrite.
    pub destructive: bool,
    /// Calling it twice does what calling it once does.
    pub idempotent: bool,
}

impl ToolHints {
    pub(crate) const fn new() -> Self {
        Self {
            read_only: false,
            destructive: false,
            idempotent: false,
        }
    }

    pub(crate) const fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    pub(crate) const fn destructive(mut self, destructive: bool) -> Self {
        self.destructive = destructive;
        self
    }

    pub(crate) const fn idempotent(mut self, idempotent: bool) -> Self {
        self.idempotent = idempotent;
        self
    }
}

/// What a tool answered.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ToolOutput {
    /// The structured answer; for an error answered as a result ([`ToolOutput::is_error`]), its
    /// envelope (`{"error": {..}}`).
    pub value: Value,
    /// A summary that replaces the JSON text, when the tool writes one.
    pub text: Option<String>,
    /// File bytes a read returns (`{slug}_file`).
    pub content: Vec<ToolContent>,
    /// An error answered as a result rather than a failed call (today a file read's or an
    /// upload's `too_large`, which names the HTTP route to use instead).
    pub is_error: bool,
}

/// File content a tool returns.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ToolContent {
    /// An image a client may show inline.
    Image {
        /// The file's bytes.
        bytes: Vec<u8>,
        /// Its media type.
        mime_type: String,
    },
    /// Any other file, by its URI (`backroom://files/{resource}/{id}/{field}`).
    File {
        /// The file's bytes.
        bytes: Vec<u8>,
        /// Where it lives.
        uri: String,
    },
    /// A line of text after the answer, such as the link that opens what the tool read in the
    /// panel (`Open in panel: …`).
    Text(String),
}

impl From<Value> for ToolOutput {
    fn from(value: Value) -> Self {
        Self {
            value,
            text: None,
            content: Vec::new(),
            is_error: false,
        }
    }
}

impl ToolOutput {
    /// A value with a text summary.
    pub(crate) fn with_text(value: Value, text: String) -> Self {
        Self {
            text: Some(text),
            ..Self::from(value)
        }
    }

    /// An error envelope answered as a result.
    pub(crate) fn error(envelope: Value) -> Self {
        Self {
            is_error: true,
            ..Self::from(envelope)
        }
    }

    /// The output, or its error envelope when it is an error answered as a result.
    ///
    /// # Errors
    ///
    /// The envelope (`{"error": {..}}`) when [`ToolOutput::is_error`].
    pub fn into_result(self) -> Result<Self, Value> {
        if self.is_error { Err(self.value) } else { Ok(self) }
    }
}

/// A refused call, as an agent reads it ([`Toolset::call_for_agent`]).
pub(crate) struct AgentRefusal {
    pub(crate) error: BackroomError,
    /// What to do next, in place of the envelope's JSON where the transport has room for one text.
    pub(crate) text: Option<String>,
}

/// The page tools. One name each, for the listing, the dispatch and
/// [`BUILTIN_TOOLS`]; a panel without pages doesn't list them, but their names stay reserved.
pub(crate) const PAGES_LIST: &str = "pages_list";

/// See [`PAGES_LIST`].
pub(crate) const PAGES_GET: &str = "pages_get";

/// See [`PAGES_LIST`].
pub(crate) const PAGES_UPDATE: &str = "pages_update";

/// How a tool stands for a caller ([`Toolset::offer`]).
enum Offer {
    /// `tools/list` offers it.
    Listed,
    /// Only the caller's mode rules it out: the refusal that says so.
    ModeRefused(BackroomError),
    /// It doesn't exist for this caller.
    Hidden,
}

/// The built-in (resource-independent) tools.
pub(crate) const BUILTIN_TOOLS: [&str; 16] = [
    PAGES_LIST,
    PAGES_GET,
    PAGES_UPDATE,
    "uploads_create",
    "approvals_list",
    "approvals_get",
    "approvals_withdraw",
    "search",
    "metrics",
    "widgets",
    "audit_list",
    "whoami",
    "runs_get",
    "runs_list",
    "runs_cancel",
    "notify",
];

/// The argument that makes an update or delete conditional on the record's version.
pub(crate) const EXPECTED_VERSION: &str = "expected_version";

/// How a call runs, past its name and arguments.
pub(crate) struct CallOptions<'n> {
    /// The chosen resources (`.resources(..)`): what `search` reads, and where the run tools and
    /// `metrics` look for a queued action or a metric.
    pub(crate) resources: Option<&'n std::collections::BTreeSet<String>>,
    /// Whether `runs_get` is offered, so a queued action's reply may point to it.
    pub(crate) offers_runs_get: bool,
    /// In-process: an upload refuses inside an open transaction.
    pub(crate) probe_transaction: bool,
}

/// The tools for one runtime and one context.
///
/// It trusts its context as given: it never resolves the actor again, so a context held past its
/// token's revocation still answers. App code goes through [`crate::Acting::tools`], which
/// re-resolves the actor on every call.
///
/// Narrowing ([`Toolset::resources`], [`Toolset::read_only`], [`Toolset::only`]) chooses which
/// tools are offered. It is not a data boundary: the actor, its roles and its scopes are unchanged,
/// and an offered tool behaves as on MCP. A narrowed-out tool answers as an unknown one (`404`).
#[derive(Clone)]
pub struct Toolset<'a> {
    rt: &'a PanelRuntime,
    ctx: std::borrow::Cow<'a, AdminContext>,
    narrowing: narrow::Narrowing,
    in_process: bool,
}

impl std::fmt::Debug for Toolset<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Toolset")
            .field("actor", &self.ctx.actor.id)
            .field("narrowing", &self.narrowing)
            .finish_non_exhaustive()
    }
}

/// The refusal of a write tool only the caller's tripped guardrail holds.
fn trip_refusal() -> BackroomError {
    BackroomError::Forbidden(crate::i18n::msg!("refusal.guardrail_tripped"))
}

impl<'a> Toolset<'a> {
    /// The tools `ctx`'s actor may use on `rt`'s panel. Built inside a child's hook during an
    /// inline write, it acts outside it: its calls are the child's direct ones.
    #[must_use]
    pub fn new(rt: &'a PanelRuntime, ctx: &'a AdminContext) -> Self {
        let ctx = if ctx.inline_parent().is_some() {
            std::borrow::Cow::Owned(ctx.outside_inline())
        } else {
            std::borrow::Cow::Borrowed(ctx)
        };
        Self {
            rt,
            ctx,
            narrowing: narrow::Narrowing::default(),
            in_process: false,
        }
        .keeping_ceiling()
    }

    /// A toolset made inside a read-only toolset's call (its context carries the ceiling) is
    /// read-only too.
    fn keeping_ceiling(mut self) -> Self {
        if self.ctx.under_tool_ceiling() {
            self.narrowing.read_only();
        }
        self
    }

    /// Only the tools of these resources: their `{slug}_*` tools, and the panel tools
    /// narrowed to them (`search`, `metrics`, approvals, runs, the audit log and uploads see only
    /// these resources; `widgets`, the page tools and `notify` are left out). Called again, it
    /// narrows within the earlier choice. A slug that names no resource, or nothing left to
    /// choose, makes `list` and `call` answer `422`.
    #[must_use]
    pub fn resources<S: Into<String>>(mut self, slugs: impl IntoIterator<Item = S>) -> Self {
        self.narrowing.resources(slugs.into_iter().map(Into::into));
        self
    }

    /// Only the tools that neither write nor defer: no create, update, delete,
    /// restore, attach or detach, no action that writes, is queued or needs approval, and no
    /// `pages_update`, `uploads_create`, `notify`, `runs_cancel` or `approvals_withdraw`. The actor is unchanged: a
    /// read tool it may not use is still unlisted (`404`), and a read of a record outside its
    /// scope is refused as before.
    #[must_use]
    pub fn read_only(mut self) -> Self {
        self.narrowing.read_only();
        self
    }

    /// Only the tools named here, exactly (`["articles_list", "articles_get"]`). Nothing is added:
    /// a caller that runs a queued action and wants to follow it names `runs_get`, one that may
    /// meet an approval names `approvals_get`, and `whoami` is offered only when named. Called
    /// again, it narrows within the earlier choice; with [`Toolset::resources`] and
    /// [`Toolset::read_only`] the tools offered are those all of them keep. It chooses tools, not
    /// data: an offered `search`, `approvals_list` or `audit_list` still reads every resource
    /// unless `.resources(..)` narrows it.
    ///
    /// A name that is no tool of the panel, `.only([])`, or a choice the chosen resources leave
    /// nothing of makes `list` and `call` answer `422`. A chosen tool this actor may not use is
    /// simply not offered (`list` leaves it out, `call` answers `404`).
    #[must_use]
    pub fn only<S: Into<String>>(mut self, names: impl IntoIterator<Item = S>) -> Self {
        self.narrowing.only(names.into_iter().map(Into::into));
        self
    }

    /// This toolset under `narrowing` (`Acting::tools` keeps its own).
    #[must_use]
    pub(crate) fn narrowed(mut self, narrowing: Narrowing) -> Self {
        self.narrowing = narrowing;
        self.keeping_ceiling()
    }

    /// An in-process toolset (`Acting::tools`): uploads refuse inside an open transaction.
    #[must_use]
    pub(crate) const fn in_process(mut self) -> Self {
        self.in_process = true;
        self
    }

    /// The tools the actor may use, in MCP's order.
    ///
    /// # Errors
    ///
    /// `422` for a narrowing that names no resource; a failure building a tool's schema (a panel
    /// misconfiguration) or reading what the actor may see.
    pub async fn list(&self) -> BackroomResult<Vec<ToolSpec>> {
        self.narrowing.check(self.rt)?;
        let tools = Box::pin(list::list(self.rt, &self.ctx, &self.narrowing)).await?;
        if self.narrowing.is_open() {
            return Ok(tools);
        }
        Ok(self.narrowing.list(self.rt, &self.ctx, tools))
    }

    /// Whether [`Toolset::list`] offers the tool `name` to this actor: a resource's or a page's
    /// tool among its owner's tools alone, a panel tool in the whole listing (`whoami` and the
    /// approval tools are listed to everyone).
    async fn listed(&self, name: &str) -> BackroomResult<bool> {
        if matches!(name, "whoami" | "approvals_list" | "approvals_get") {
            return Ok(true);
        }
        if BUILTIN_TOOLS.contains(&name) {
            return Ok(Box::pin(self.list()).await?.iter().any(|tool| tool.name == name));
        }
        let Some(tool) = self.rt.tools().get(name) else {
            return Ok(false);
        };
        let mut tools = Vec::new();
        if let Some(res) = self.rt.resources().iter().find(|res| res.slug() == tool.owner) {
            resource_tools(self.rt, res.as_ref(), &self.ctx, &mut tools).await?;
        } else if let Some(owner) = self.rt.page_owners().iter().find(|owner| owner.slug() == tool.owner) {
            page_action_tools(self.rt, owner.as_ref(), &self.ctx, &mut tools).await?;
        }
        Ok(tools.iter().any(|tool| tool.name == name))
    }

    /// How the tool `name` stands for this caller: offered, refused only because a guardrail
    /// tripped its token, or not there at all.
    async fn offer(&self, name: &str) -> BackroomResult<Offer> {
        if Box::pin(self.listed(name)).await? {
            return Ok(Offer::Listed);
        }
        if Box::pin(self.held_by_trip(name)).await? {
            return Ok(Offer::ModeRefused(trip_refusal()));
        }
        Ok(Offer::Hidden)
    }

    /// Whether only the caller's tripped guardrail keeps the tool `name` from it: its token's own
    /// mode would offer it. The agent is told to stop and report rather than look for a way
    /// around a tool that seems gone.
    async fn held_by_trip(&self, name: &str) -> BackroomResult<bool> {
        let Some(id) = &self.ctx.actor.token_id else {
            return Ok(false);
        };
        let Some(token) = tokens::find_on(self.rt.id(), id).await? else {
            return Ok(false);
        };
        let Some(tripped) = &token.tripped else {
            return Ok(false);
        };
        // Only where the trip is what holds the caller's mode down, not its owner's read-only
        // state.
        if tripped.mode != self.ctx.actor.access_mode {
            return Ok(false);
        }
        let mode = tokens::untripped_mode(self.rt, &token).await?;
        if mode <= tripped.mode {
            return Ok(false);
        }
        let mut untripped = self.ctx.as_ref().clone();
        untripped.actor.access_mode = mode;
        let untripped = Toolset {
            rt: self.rt,
            ctx: std::borrow::Cow::Owned(untripped),
            narrowing: self.narrowing.clone(),
            in_process: self.in_process,
        };
        Box::pin(untripped.listed(name)).await
    }

    /// Whether the tool `name` writes or may defer (a record's create, update, delete, reorder,
    /// attach or detach, any action, `pages_update`, `uploads_create`, `notify`, `runs_cancel`):
    /// such a tool runs only when it is offered.
    fn writes(&self, name: &str) -> bool {
        Self::writes_on(self.rt, name)
    }

    /// [`Toolset::writes`] for the panel `rt`, before there is a context.
    pub(crate) fn writes_on(rt: &PanelRuntime, name: &str) -> bool {
        matches!(
            name,
            PAGES_UPDATE | "uploads_create" | "notify" | "runs_cancel" | "approvals_withdraw"
        ) || rt.tools().get(name).is_some_and(|tool| {
            matches!(
                tool.op,
                ToolOp::Create
                    | ToolOp::Update
                    | ToolOp::Delete
                    | ToolOp::Reorder
                    | ToolOp::Attach
                    | ToolOp::Detach
                    | ToolOp::Action(_)
            )
        })
    }

    /// Whether `name` is an Explore aggregate tool (agents hold one concurrent Explore slot).
    #[cfg(feature = "ai")]
    pub(crate) fn is_aggregate(rt: &PanelRuntime, name: &str) -> bool {
        rt.tools()
            .get(name)
            .is_some_and(|tool| matches!(tool.op, ToolOp::Aggregate))
    }

    /// Whether the authorization the handler of the resource or page tool `name` runs first (its
    /// operation's policy, or an action's gates) refuses this caller. Nothing is written or
    /// audited here.
    async fn policy_refuses(&self, name: &str, args: &serde_json::Map<String, Value>) -> bool {
        let Some(tool) = self.rt.tools().get(name) else {
            return false;
        };
        // A resource, or a page's owner of its actions.
        let Some(res) = self.rt.resource(&tool.owner) else {
            return false;
        };
        let (res, ctx) = (res.as_ref(), self.ctx.as_ref());
        let refused = |result: BackroomResult<Option<crate::security::FilterExpr>>| {
            result.is_err_and(|error| error.is_forbidden())
        };
        let action = match tool.op {
            ToolOp::Create => return refused(enforce::authorize(res, ctx, Op::Create).await),
            ToolOp::Update => return refused(enforce::authorize(res, ctx, Op::Update).await),
            ToolOp::Delete => return refused(enforce::authorize(res, ctx, Op::Delete).await),
            ToolOp::Reorder => {
                return refused(enforce::authorize(res, ctx, Op::Update).await)
                    || refused(enforce::authorize(res, ctx, Op::List).await);
            }
            ToolOp::Action(action) => action.to_owned(),
            ToolOp::Attach | ToolOp::Detach => {
                let verb = if matches!(tool.op, ToolOp::Attach) {
                    "attach"
                } else {
                    "detach"
                };
                let Some(Value::String(relation)) = args.get("relation") else {
                    return false;
                };
                format!("@{verb}.{relation}")
            }
            _ => return false,
        };
        let Some(erased) = res.action(&action) else {
            return false;
        };
        // A built-in (`@restore`, a relation's attach or detach) also reads the records it names.
        refused(Box::pin(approvals::authorize_action(res, erased.as_ref(), ctx)).await)
            || (erased.builtin().is_some()
                && refused(enforce::authorize(res, &approvals::target_context(ctx, erased.as_ref()), Op::Get).await))
    }

    /// Whether the tool `name` may be refused with `record_changed` (a record's update, delete or
    /// reorder, or `pages_update`); a cheap lookup, before the call.
    fn may_be_stale(&self, name: &str) -> bool {
        name == PAGES_UPDATE
            || self
                .rt
                .tools()
                .get(name)
                .is_some_and(|tool| matches!(tool.op, ToolOp::Update | ToolOp::Delete | ToolOp::Reorder))
    }

    /// The `record_changed` refusal of the write tool `name` called with `args`, answered as a
    /// result with `error.current_version` (the version a retry sends as `expected_version`) as
    /// REST answers it, when the caller can still read the record.
    async fn record_changed(&self, name: &str, args: &serde_json::Map<String, Value>) -> ToolOutput {
        let mut error = BackroomError::RecordChanged.detail(Some(&self.ctx.trace_id));
        error.current_version = call::current_version(self.rt, &self.ctx, name, args).await;
        let envelope = serde_json::to_value(crate::wire::errors::ErrorEnvelope { error }).unwrap_or_default();
        ToolOutput::error(envelope)
    }

    /// What an agent reads for an app action tool's refusal that says what to do next: re-read
    /// stale records before deciding again, or stop retrying targets that can't run. `None` for
    /// every other tool and error (its envelope's JSON is the text).
    fn refusal_text(&self, name: &str, error: &BackroomError) -> Option<String> {
        let tool = self.rt.tools().get(name)?;
        // The app's own actions; the built-ins and the import's stages answer their own errors.
        let ToolOp::Action(action) = tool.op else {
            return None;
        };
        if action.starts_with('@') {
            return None;
        }
        match error {
            BackroomError::StaleContext { .. } => Some(format!(
                "The records changed after you read them. Read them again with `{}`, decide whether the \
                 action still applies, and only then call it again; don't resend the same request.",
                self.rt.tools().name(&tool.owner, ToolOp::Get).unwrap_or("the get tool")
            )),
            BackroomError::NothingRunnable { rejected, .. } => {
                let reasons: Vec<String> = rejected
                    .iter()
                    .map(|target| {
                        format!(
                            "#{} {}",
                            target.id,
                            target.reason.as_deref().unwrap_or(&target.reason_code)
                        )
                    })
                    .collect();
                Some(format!(
                    "None of the targets can run: {}. Don't retry with the same targets.",
                    reasons.join("; ")
                ))
            }
            _ => None,
        }
    }

    /// [`Toolset::call`] as an agent transport answers it, MCP's and the AI bridge's alike: the call
    /// is the boundary its refusal counts at, a stale write names the version now, and a refusal
    /// carries what the agent should do next, when there is something to say.
    pub(crate) async fn call_for_agent(
        &self,
        name: &str,
        args: serde_json::Map<String, Value>,
    ) -> Result<ToolOutput, AgentRefusal> {
        // A write that can be refused as stale keeps its arguments to read the current version.
        let kept = self.may_be_stale(name).then(|| args.clone());
        // Its own boundary, also inside another one: an agent that a request or an action runs
        // answers for its refusals itself, and the outer call may well succeed.
        let called = crate::guardrails::scoped(self.call(name, args)).await;
        if called.as_ref().is_err_and(BackroomError::is_forbidden) {
            crate::guardrails::charge_model_refusal(self.rt, &self.ctx).await;
        }
        match called {
            Err(BackroomError::RecordChanged) if let Some(kept) = kept => Ok(self.record_changed(name, &kept).await),
            Ok(output) => Ok(output),
            Err(error) => Err(AgentRefusal {
                text: self.refusal_text(name, &error),
                error,
            }),
        }
    }

    /// What the tool `name` does for an agent that gets no file's bytes, when it reads files.
    #[cfg(feature = "ai")]
    pub(crate) fn file_facts(rt: &PanelRuntime, name: &str) -> Option<String> {
        let tool = rt.tools().get(name).filter(|tool| tool.op == ToolOp::File)?;
        let res = rt.resources().iter().find(|res| res.slug() == tool.owner)?;
        Some(format!(
            "What one file of one of {} is: its name, type and size, never its contents. A large one answers \
             `too_large` with its size.",
            res.plural_label()
        ))
    }

    /// Whether the tool `name` answers an action's outcome or a receipt, and not a record, whose own
    /// fields may be named like one's.
    #[cfg(feature = "ai")]
    pub(crate) fn answers_outcome(rt: &PanelRuntime, name: &str) -> bool {
        rt.tools().get(name).is_some_and(|tool| {
            matches!(
                tool.op,
                ToolOp::Delete | ToolOp::Attach | ToolOp::Detach | ToolOp::Action(_)
            )
        })
    }

    /// Whether the tool `name` is an action that only reads and answers at once.
    #[cfg(feature = "ai")]
    pub(crate) fn only_looks(rt: &PanelRuntime, name: &str) -> bool {
        rt.tools().get(name).is_some_and(|tool| match &tool.op {
            ToolOp::Action(action) => crate::security::enforce::action_owner(rt, &tool.owner)
                .ok()
                .and_then(|res| res.action(action))
                .is_some_and(|action| action.side_effect() == crate::SideEffect::ReadOnly && action.queue().is_none()),
            _ => false,
        })
    }

    /// Whether `args` ask the tool `name` only to say what it would do.
    #[cfg(feature = "ai")]
    pub(crate) fn is_dry_run(rt: &PanelRuntime, name: &str, args: &Value) -> bool {
        args["dry_run"] == true
            && rt.tools().get(name).is_some_and(|tool| match tool.op {
                ToolOp::Create | ToolOp::Update => call::preflights(rt, &tool.owner),
                ToolOp::Delete | ToolOp::Attach | ToolOp::Detach | ToolOp::Action(_) => true,
                _ => false,
            })
    }

    /// Calls the tool `name` with `args`, through the same checks as every surface.
    ///
    /// A tool the listing doesn't offer answers as one that doesn't exist (`404`). A tool that
    /// writes or may defer (a record's create, update, delete, reorder, attach or detach, any
    /// action, `pages_update`, `uploads_create`, `notify`, `runs_cancel`) is checked against the
    /// listing before it runs, so an unlisted one writes nothing; one its policy refuses still
    /// reaches its handler, which refuses it before writing and audits the denial. A read runs
    /// first, and only its refusal pays for the listing. A narrowing (`.resources(..)`, `.read_only()`, `.only(..)`) answers before
    /// any of this: a tool it leaves out is `404` whatever the arguments.
    ///
    /// # Errors
    ///
    /// The kernel's refusal (`401`/`403`/`404`/`409`/`422`, …), as MCP answers it in its error
    /// envelope; an unknown, narrowed-out or unlisted tool is `404`; a narrowing that names no
    /// resource is `422`, whatever the tool.
    pub async fn call(&self, name: &str, mut args: serde_json::Map<String, Value>) -> BackroomResult<ToolOutput> {
        // A narrowing that names no resource, or one the panel doesn't have, is the caller's
        // mistake whatever tool it calls: it answers `422` before the tool is even looked up.
        if !self.narrowing.is_open() {
            self.narrowing.check(self.rt)?;
        }
        // A write that succeeded can't be answered as a nonexistent tool afterwards: it is checked
        // first. The narrowing answers before anything else, as it does for a read, so a tool it
        // leaves out is a nonexistent one's whatever the caller's mode would say.
        // A token tripped since this toolset's context was resolved writes as its trip allows.
        if self.writes(name)
            && let Some(ctx) = crate::guardrails::narrowed(self.rt, &self.ctx).await?
        {
            let narrowed = Toolset {
                rt: self.rt,
                ctx: std::borrow::Cow::Owned(ctx),
                narrowing: self.narrowing.clone(),
                in_process: self.in_process,
            };
            return Box::pin(narrowed.call(name, args)).await;
        }
        if self.writes(name) {
            Box::pin(self.admit(name, &mut args)).await?;
            match Box::pin(self.offer(name)).await? {
                Offer::Listed => return Box::pin(self.call_admitted(name, args)).await,
                Offer::ModeRefused(refusal) => return Err(refusal),
                Offer::Hidden => {
                    // Its policy's refusal is still audited, as on every surface: the handler
                    // refuses it at that same check, before it writes, and only then is it a
                    // nonexistent tool's answer.
                    if Box::pin(self.policy_refuses(name, &args)).await
                        && Box::pin(self.call_admitted(name, args)).await.is_ok()
                    {
                        tracing::error!(tool = name, "backroom: an unlisted tool ran past its refused policy");
                    }
                    return Err(BackroomError::NotFound);
                }
            }
        }
        match Box::pin(self.call_unchecked(name, args)).await {
            Ok(output) => Ok(output),
            // Whatever refused it (an argument, a scope, a policy), a refusal of a tool the listing
            // doesn't offer is a nonexistent tool's, so it never tells that the tool exists. Only
            // a refusal pays for the listing; a listed tool keeps its own error.
            Err(error) => {
                if matches!(error, BackroomError::NotFound) || Box::pin(self.listed(name)).await.unwrap_or(true) {
                    Err(error)
                } else {
                    Err(BackroomError::NotFound)
                }
            }
        }
    }

    /// [`Toolset::call`] before an unlisted tool's refusal is answered as a nonexistent one's.
    async fn call_unchecked(&self, name: &str, mut args: serde_json::Map<String, Value>) -> BackroomResult<ToolOutput> {
        Box::pin(self.admit(name, &mut args)).await?;
        Box::pin(self.call_admitted(name, args)).await
    }

    /// The narrowing's admission of a call (nothing without one): the tool's name first, then,
    /// for a built-in that admission reads arguments for, whether its listing offers it at all
    /// (so an unlisted one is `404` whatever its arguments), then its arguments.
    async fn admit(&self, name: &str, args: &mut serde_json::Map<String, Value>) -> BackroomResult<()> {
        if self.narrowing.is_open() {
            return Ok(());
        }
        self.narrowing.admit_name(self.rt, &self.ctx, name)?;
        let held = Box::pin(self.admit_listed(name)).await?;
        // What the narrowing leaves out is a nonexistent tool's answer, tripped or not.
        Box::pin(self.narrowing.admit_args(self.rt, name, args)).await?;
        if held { Err(trip_refusal()) } else { Ok(()) }
    }

    /// For a built-in whose admission reads its arguments, the rule its listing offers it by: an
    /// unlisted one is `404` before any argument is read. `true` when only the caller's trip keeps it
    /// off the list.
    async fn admit_listed(&self, name: &str) -> BackroomResult<bool> {
        let keeps = |slug: &str| self.narrowing.keeps(slug);
        let listed = match name {
            "runs_get" | "runs_list" => list::has_queued_actions(self.rt, keeps),
            "runs_cancel" => {
                !self.ctx.actor.is_read_only()
                    && !self.narrowing.is_read_only()
                    && list::has_queued_actions(self.rt, keeps)
            }
            "approvals_withdraw" => !self.ctx.actor.is_read_only() && !self.narrowing.is_read_only(),
            "audit_list" => crate::audit::ensure_can_read(self.rt, &self.ctx.actor).is_ok(),
            "metrics" => call::metrics_listed(self.rt, &self.ctx, keeps).await,
            "uploads_create" => Box::pin(self.uploads(&self.ctx)).await,
            _ => true,
        };
        if listed {
            return Ok(false);
        }
        if self.writes(name) && Box::pin(self.held_by_trip(name)).await? {
            return Ok(true);
        }
        Err(BackroomError::NotFound)
    }

    /// Whether the listing offers `uploads_create` to `ctx`'s actor under this narrowing.
    async fn uploads(&self, ctx: &AdminContext) -> bool {
        !self.narrowing.is_read_only()
            && crate::files::can_upload_where(self.rt, ctx, |slug| self.narrowing.keeps(slug)).await
    }

    /// [`Toolset::call_unchecked`] once the narrowing has admitted the call.
    async fn call_admitted(&self, name: &str, args: serde_json::Map<String, Value>) -> BackroomResult<ToolOutput> {
        let options = CallOptions {
            resources: self.narrowing.chosen(),
            offers_runs_get: self.narrowing.selects("runs_get"),
            probe_transaction: self.in_process,
        };
        // Boxed: a call is a large future, and a `sync` queue nests a whole run inside it.
        if self.narrowing.is_read_only() {
            let ceiling = self.ctx.as_ref().clone().with_tool_ceiling();
            return Box::pin(call::call(self.rt, &ceiling, name, args, &options)).await;
        }
        Box::pin(call::call(self.rt, &self.ctx, name, args, &options)).await
    }
}
