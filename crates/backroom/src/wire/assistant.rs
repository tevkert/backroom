//! The panel's assistant: what the manifest says of it, and the events of its reply.

use serde::Serialize;

use crate::context::AccessMode;

/// The assistant of someone who has it (`assistant` in `GET /schema`). Configuration only, so the
/// `ETag` never moves with a trip or a spent quota.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct AssistantManifest {
    /// What the panel calls it, when the app gave it a name.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub name: Option<String>,
    /// What an empty conversation says.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub welcome: Option<String>,
    /// Prompts an empty conversation offers.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "wire-contract", schemars(default))]
    pub suggestions: Vec<String>,
    /// The longest prompt, in characters.
    pub max_prompt_chars: usize,
    /// The most earlier turns a prompt may come with.
    pub max_turns: usize,
    /// The most characters those turns hold together.
    pub max_history_chars: usize,
    /// The most the assistant may do: a prompt's `mode` is this or less.
    pub max_mode: AccessMode,
}

/// One event of `POST /assistant/messages`, sent as an SSE event named by its `type`. The last one
/// is `done`; a stream that ends without it was cut off.
#[cfg(any(feature = "ai", feature = "wire-contract"))]
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AssistantEvent {
    /// The model is at work.
    Start {
        /// The trace the audit log keeps with what it does.
        trace_id: String,
        /// The mode it acts in now: the prompt's, or a narrower one after a trip or for a read-only
        /// person.
        mode: AccessMode,
    },
    /// The next part of its answer.
    Text {
        /// The text to add.
        delta: String,
    },
    /// It calls a tool.
    ToolCall {
        /// The call, within this reply.
        id: String,
        /// The tool.
        name: String,
    },
    /// The call ended.
    ToolResult {
        /// The call.
        id: String,
        /// The tool.
        name: String,
        /// Whether it did what was asked (a request that waits for a person counts).
        ok: bool,
        /// Whether the panel's data may differ now.
        changed: bool,
        /// The refusal's code.
        code: Option<String>,
        /// The refusal's message.
        message: Option<String>,
        /// The message's catalog key and parameters, when it has them.
        message_i18n: Option<crate::i18n::MessageRef>,
    },
    /// The call made a request that waits for a person.
    Approval {
        /// The call.
        id: String,
        /// The request (`/approvals/{id}`).
        approval_id: String,
        /// Whether the person who asked confirms it; the organization decides otherwise.
        confirm: bool,
        /// The roles that decide it, when the organization does.
        approver_roles: Vec<String>,
        /// The tool.
        tool: String,
        /// When it lapses (RFC 3339).
        expires_at: String,
    },
    /// Backroom ended the run.
    Stopped {
        /// Why.
        reason: AssistantStop,
        /// Why, for people.
        message: String,
        /// The message's catalog key and parameters, when it has them.
        message_i18n: Option<crate::i18n::MessageRef>,
    },
    /// The run failed.
    Error {
        /// `provider_failed` or `timeout`.
        code: String,
        /// What happened, for people.
        message: String,
        /// The message's catalog key and parameters, when it has them.
        message_i18n: Option<crate::i18n::MessageRef>,
    },
    /// Nothing follows.
    Done {
        /// How it ended.
        reason: AssistantEnd,
    },
}

/// Why backroom ended a run.
#[cfg(any(feature = "ai", feature = "wire-contract"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum AssistantStop {
    /// A request waits for a person.
    PendingApproval,
    /// A budget is spent, or its access was narrowed.
    Guardrail,
    /// It may no longer act for the person.
    Unauthenticated,
    /// The person switched to another tenant.
    TenantChanged,
    /// The provider failed after something had changed.
    ProviderFailed,
    /// A write ended without saying whether it took effect.
    OutcomeUnknown,
}

/// How a reply ended.
#[cfg(any(feature = "ai", feature = "wire-contract"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum AssistantEnd {
    /// The model was done.
    Finished,
    /// Backroom stopped it (`stopped` says why).
    Stopped,
    /// It used its last step.
    MaxSteps,
    /// The provider ended its last text early: it got too long, or a filter held the rest back.
    Incomplete,
    /// It failed (`error` says how).
    Error,
}
