//! The panel's own assistant: a drawer in the panel where a person asks an AI model for work, which
//! acts as an agent of theirs with less than they may do. Off unless the panel turns it on
//! (`BackroomPanel::assistant`, the `ai` feature).

#[cfg(feature = "ai")]
mod config;
mod route;
#[cfg(feature = "ai")]
mod stream;

#[cfg(feature = "ai")]
pub use config::Assistant;
pub(crate) use route::{forgery, messages};

use crate::PanelRuntime;
use crate::context::{AccessMode, AdminContext};
use crate::security::tokens::{self, assistant::Ceiling};
use crate::wire::assistant::AssistantManifest;

/// The hourly prompts' `name` in `backroom_quotas`.
pub(crate) const QUOTA: &str = "assistant_prompts";

/// The longest prompt, in characters.
const MAX_PROMPT: usize = 4_000;
/// The most earlier turns.
const MAX_TURNS: usize = 20;
/// The most characters in them together.
const MAX_HISTORY: usize = 32_000;

/// The app's words for its assistant, as written: the browser translates them.
#[derive(Clone, Debug, Default)]
pub(crate) struct Words {
    pub(crate) name: Option<String>,
    pub(crate) welcome: Option<String>,
    pub(crate) suggestions: Vec<String>,
}

impl PanelRuntime {
    /// How the app presents the panel's assistant, or `None` without one.
    #[cfg(feature = "ai")]
    pub(crate) fn assistant_words(&self) -> Option<&Words> {
        self.assistant().map(Assistant::words)
    }

    /// Without the `ai` feature no panel has an assistant.
    #[cfg(not(feature = "ai"))]
    #[expect(clippy::unused_self, reason = "the panel answers it with the `ai` feature")]
    pub(crate) const fn assistant_words(&self) -> Option<&Words> {
        None
    }

    /// What the panel's assistant may do at most, or `None` without one.
    #[cfg(feature = "ai")]
    pub(crate) fn assistant_ceiling(&self) -> Option<Ceiling> {
        self.assistant().map(Assistant::ceiling)
    }

    /// Without the `ai` feature no panel has an assistant.
    #[cfg(not(feature = "ai"))]
    #[expect(clippy::unused_self, reason = "the panel answers it with the `ai` feature")]
    pub(crate) const fn assistant_ceiling(&self) -> Option<Ceiling> {
        None
    }
}

/// What the panel's assistant may do for `ctx`'s person, when they have it: signed in with the
/// panel's own session, as themselves, holding one of its roles, and with an id an agent can act for.
pub(crate) fn offered(rt: &PanelRuntime, ctx: &AdminContext) -> Option<Ceiling> {
    let ceiling = rt.assistant_ceiling()?;
    (ctx.in_own_session() && ctx.actor.has_any_role(&ceiling.roles) && tokens::assistant::serves(&ctx.actor.id))
        .then_some(ceiling)
}

/// The most `ctx`'s person can choose for it: someone who may only read has nothing more to give.
fn reach(ctx: &AdminContext, ceiling: &Ceiling) -> AccessMode {
    if ctx.actor.is_read_only() {
        AccessMode::ReadOnly
    } else {
        ceiling.max_mode
    }
}

/// What the manifest says of it, to someone who has it.
pub(crate) fn manifest(rt: &PanelRuntime, ctx: &AdminContext) -> Option<AssistantManifest> {
    let words = rt.assistant_words().cloned().unwrap_or_default();
    offered(rt, ctx).map(|ceiling| AssistantManifest {
        name: words.name,
        welcome: words.welcome,
        suggestions: words.suggestions,
        max_prompt_chars: MAX_PROMPT,
        max_turns: MAX_TURNS,
        max_history_chars: MAX_HISTORY,
        max_mode: reach(ctx, &ceiling),
    })
}
