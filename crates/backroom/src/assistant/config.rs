//! What a panel says about its assistant.

use std::time::Duration;

use laravel::ai::{Agent, IntoProvider, Model, PendingPrompt, ProviderTarget};

use super::Words;
use crate::PanelRuntime;
use crate::context::AccessMode;
use crate::security::tokens::assistant::Ceiling;
use crate::tools::Narrowing;

/// A panel's assistant (`BackroomPanel::assistant`): who gets it, what it may do, and which model
/// answers. It acts through a token of its own for each person, which holds at most
/// [`roles`](Self::roles) and [`max_mode`](Self::max_mode) and never more than the person has now.
///
/// ```
/// use backroom::{AccessMode, BackroomPanel};
///
/// let panel = BackroomPanel::new("main")
///     .guardrails(|g| g.mutations_per_hour(50))
///     .assistant(|a| {
///         a.roles(["editor"])
///             .max_mode(AccessMode::Standard)
///             .name("Editor's helper")
///             .welcome("I can find articles and ask for them to be published.")
///             .suggestions(["What waits for review?"])
///             .instructions("You help the staff review articles.")
///             .provider("anthropic")
///     });
/// ```
#[derive(Clone)]
pub struct Assistant {
    roles: Vec<String>,
    max_mode: AccessMode,
    narrowing: Narrowing,
    all_tools: bool,
    words: Words,
    instructions: String,
    provider: Option<ProviderTarget>,
    fallbacks: Vec<ProviderTarget>,
    model: Option<Model>,
    max_steps: usize,
    max_tokens: u32,
    timeout: Duration,
    prompts_per_hour: u32,
}

impl Default for Assistant {
    fn default() -> Self {
        Self {
            roles: Vec::new(),
            max_mode: AccessMode::Full,
            narrowing: Narrowing::default(),
            all_tools: false,
            words: Words::default(),
            instructions: String::new(),
            provider: None,
            fallbacks: Vec::new(),
            model: None,
            max_steps: 10,
            max_tokens: 2_048,
            timeout: Duration::from_secs(60),
            prompts_per_hour: 30,
        }
    }
}

impl std::fmt::Debug for Assistant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Assistant")
            .field("roles", &self.roles)
            .field("max_mode", &self.max_mode)
            .finish_non_exhaustive()
    }
}

impl Assistant {
    /// Who gets the assistant, and the most it may hold: of these roles, those the person has now.
    /// Boot needs one.
    #[must_use]
    pub fn roles<S: Into<String>>(mut self, roles: impl IntoIterator<Item = S>) -> Self {
        self.roles = roles.into_iter().map(Into::into).collect();
        self.roles.sort();
        self.roles.dedup();
        self
    }

    /// The most it may do (default [`AccessMode::Full`]). The person chooses among the modes up to
    /// it, and starts with [`AccessMode::Standard`]: it does what they may do, and asks them before
    /// anything that can't be undone.
    #[must_use]
    pub const fn max_mode(mut self, mode: AccessMode) -> Self {
        self.max_mode = mode;
        self
    }

    /// Only these resources' tools, as [`ActingTools::resources`](crate::ActingTools::resources).
    #[must_use]
    pub fn resources<S: Into<String>>(mut self, slugs: impl IntoIterator<Item = S>) -> Self {
        self.narrowing.resources(slugs.into_iter().map(Into::into));
        self
    }

    /// Only these tools, as [`ActingTools::only`](crate::ActingTools::only).
    #[must_use]
    pub fn only<S: Into<String>>(mut self, names: impl IntoIterator<Item = S>) -> Self {
        self.narrowing.only(names.into_iter().map(Into::into));
        self
    }

    /// Sends the model every tool at every step. By default an assistant with many of them (more
    /// than 40, or 32 KB) starts with the panel's own and, when they fit, those of the person's
    /// screen, and loads another resource's when it needs them: a step cheaper by most of its tokens, for one more
    /// step. Some providers refuse a request with more than 128 tools.
    #[must_use]
    pub const fn all_tools(mut self) -> Self {
        self.all_tools = true;
        self
    }

    /// What people call it, in place of "Assistant" on its button and its drawer (at most 40
    /// characters). The model is told it too.
    #[must_use]
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.words.name = Some(name.into());
        self
    }

    /// What an empty conversation says, as text (at most 500 characters; default: nothing).
    #[must_use]
    pub fn welcome(mut self, text: impl Into<String>) -> Self {
        self.words.welcome = Some(text.into());
        self
    }

    /// Prompts an empty conversation offers, each sent with one click (at most 6, of at most 200
    /// characters).
    #[must_use]
    pub fn suggestions<S: Into<String>>(mut self, prompts: impl IntoIterator<Item = S>) -> Self {
        self.words.suggestions = prompts.into_iter().map(Into::into).collect();
        self
    }

    /// What the model is told about its work, after backroom's own: [`ai::instructions`], or
    /// [`ai::progressive_instructions`] in a panel whose tools it gets in parts.
    ///
    /// [`ai::instructions`]: crate::ai::instructions
    /// [`ai::progressive_instructions`]: crate::ai::progressive_instructions
    #[must_use]
    pub fn instructions(mut self, text: impl Into<String>) -> Self {
        self.instructions = text.into();
        self
    }

    /// The AI provider (default: the one of the application's AI configuration).
    #[must_use]
    pub fn provider(mut self, provider: impl IntoProvider) -> Self {
        self.provider = Some(provider.into_provider());
        self
    }

    /// A provider to turn to when the one before it can't be reached; call it again for another.
    #[must_use]
    pub fn fallback(mut self, provider: impl IntoProvider) -> Self {
        self.fallbacks.push(provider.into_provider());
        self
    }

    /// The model (default: the provider's).
    #[must_use]
    pub fn model(mut self, model: impl Into<Model>) -> Self {
        self.model = Some(model.into());
        self
    }

    /// The most steps a prompt takes (default 10, at least 2: no tool runs in the last one). Loading
    /// a resource's tools takes one, so with 2 the assistant can't use what it loads.
    #[must_use]
    pub const fn max_steps(mut self, steps: usize) -> Self {
        self.max_steps = steps;
        self
    }

    /// The most tokens the model writes in a step (default 2,048).
    #[must_use]
    pub const fn max_tokens(mut self, tokens: u32) -> Self {
        self.max_tokens = tokens;
        self
    }

    /// How long an answer may take, tools included (default 1 minute, at most 10).
    #[must_use]
    pub const fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// How many prompts one person sends in a clock hour (default 30).
    #[must_use]
    pub const fn prompts_per_hour(mut self, prompts: u32) -> Self {
        self.prompts_per_hour = prompts;
        self
    }

    pub(super) const fn answers_within(&self) -> Duration {
        self.timeout
    }

    pub(super) const fn hourly(&self) -> u32 {
        self.prompts_per_hour
    }

    pub(super) const fn narrowing(&self) -> &Narrowing {
        &self.narrowing
    }

    pub(super) const fn sends_all_tools(&self) -> bool {
        self.all_tools
    }

    pub(super) const fn words(&self) -> &Words {
        &self.words
    }

    pub(super) fn guidance(&self) -> &str {
        self.instructions.trim()
    }

    pub(super) fn ceiling(&self) -> Ceiling {
        Ceiling {
            roles: self.roles.clone(),
            max_mode: self.max_mode,
        }
    }

    /// `prompt` with the configured provider, model and limits.
    pub(super) fn configure<A: Agent>(&self, mut prompt: PendingPrompt<A>) -> PendingPrompt<A> {
        if let Some(provider) = &self.provider {
            prompt = prompt.provider(provider.clone());
        }
        for provider in &self.fallbacks {
            prompt = prompt.fallback(provider.clone());
        }
        if let Some(model) = &self.model {
            prompt = prompt.model(model.clone());
        }
        // A tool that isn't there is told to the model, which can go on; the SDK would end the run.
        prompt
            .cache_instructions(true)
            .cache_tool_definitions(true)
            .max_steps(self.max_steps)
            .max_tokens(self.max_tokens)
            .repair_unknown_tools(true)
    }

    /// Why boot refuses this configuration on `rt`.
    pub(crate) fn problems(&self, rt: &PanelRuntime) -> Vec<String> {
        let mut problems = Vec::new();
        if self.roles.is_empty() {
            problems.push("`.roles(..)` names no role".to_owned());
        }
        let fits = |text: &str, max: usize| !text.trim().is_empty() && text.chars().count() <= max;
        if self.words.name.as_deref().is_some_and(|name| !fits(name, 40)) {
            problems.push("`.name(..)` takes 1 to 40 characters".to_owned());
        }
        if self.words.welcome.as_deref().is_some_and(|text| !fits(text, 500)) {
            problems.push("`.welcome(..)` takes 1 to 500 characters".to_owned());
        }
        if self.words.suggestions.len() > 6 || !self.words.suggestions.iter().all(|prompt| fits(prompt, 200)) {
            problems.push("`.suggestions(..)` takes up to 6 prompts of 1 to 200 characters".to_owned());
        }
        if self.max_steps < 2 {
            problems.push("`.max_steps(..)` takes at least 2: no tool runs in the last step".to_owned());
        }
        if self.max_tokens == 0 {
            problems.push("`.max_tokens(..)` takes at least 1".to_owned());
        }
        if self.timeout.is_zero() || self.timeout > Duration::from_secs(600) {
            problems.push("`.timeout(..)` takes up to 10 minutes".to_owned());
        }
        if self.prompts_per_hour == 0 {
            problems.push("`.prompts_per_hour(..)` takes at least 1".to_owned());
        }
        if let Err(error) = self.narrowing.check(rt) {
            problems.push(format!("`.resources(..)` and `.only(..)`: {}", error.public_message()));
        }
        if rt.web_path().is_none() {
            problems.push("the panel has no web path to show it on".to_owned());
        }
        if rt.guardrails().is_none() {
            problems.push("it needs `.guardrails(..)`, which stop it when it goes wrong".to_owned());
        }
        problems
    }
}
