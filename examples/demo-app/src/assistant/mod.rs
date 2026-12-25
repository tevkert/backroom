//! Two AI agents that work in the panel for a person, each through a token of its own (the `ai`
//! feature). `demo:agent` runs them; the model is scripted, so it needs no API key. The panel's own
//! assistant is in [`drawer`].

pub mod command;
pub mod drawer;
pub mod scripted;

use backroom::ai::Run;
use backroom::prelude::*;
use backroom::{AccessMode, Acting};
use laravel::ai::{AnonymousAgent, IntoProvider, PendingPrompt};

use crate::models::User;

/// A prompt that hasn't run yet.
pub type Prompt = PendingPrompt<AnonymousAgent<String>>;

/// What an agent is asked to do, and for whom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Story {
    /// Mia's agent prepares an article and asks to publish it: the organization decides.
    Articles,
    /// Otto's agent answers refund requests: Otto confirms the money it gives back in his name.
    Refunds,
}

impl Story {
    pub const ALL: [Self; 2] = [Self::Articles, Self::Refunds];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Articles => "articles",
            Self::Refunds => "refunds",
        }
    }

    const fn owner(self) -> &'static str {
        match self {
            Self::Articles => "mia@example.com",
            Self::Refunds => "ops@example.com",
        }
    }

    const fn task(self) -> &'static str {
        match self {
            Self::Articles => "Take the first article in review, date it for the new year, and get it published.",
            Self::Refunds => "Approve the refund that was declined before, and the one that waits.",
        }
    }
}

/// Mints the agent's token: its owner's rights, narrowed to one role and one mode. It lives for two
/// hours, since a request that waits for a person runs only while the token does, and waits for one.
///
/// # Errors
///
/// When the demo isn't seeded, or the mint's error.
pub async fn sign_in(story: Story) -> backroom::Result<Acting> {
    let owner = User::query()
        .filter(User::email.eq(story.owner()))
        .first()
        .await?
        .ok_or_else(|| BackroomError::invalid("The demo's people are missing: run db:seed first."))?;
    let token = Token::delegated(owner.id, "assistant").expires_in(laravel::time::Span::new().hours(2));
    let token = match story {
        Story::Articles => token.role("moderator").mode(AccessMode::Standard),
        Story::Refunds => token.role("ops").mode(AccessMode::Standard),
    };
    Ok(backroom::panel().await?.mint(token).await?.acting)
}

/// `story`'s prompt with the panel's tools for `bot`, and `model` for the model: to await, or to
/// stream. The [`Run`] says what became of it, also when the prompt failed.
///
/// # Errors
///
/// When `bot` can't work as an agent.
pub async fn prepare(bot: &Acting, story: Story, model: impl IntoProvider) -> backroom::Result<(Prompt, Run)> {
    let tools = bot.tools();
    let tools = match story {
        Story::Articles => tools.only([
            "articles_list",
            "articles_get",
            "articles_update",
            "articles_action_publish",
            "approvals_get",
        ]),
        Story::Refunds => tools.resources(["refund-requests"]),
    };
    let agent = laravel::ai::agent(format!(
        "{}\n\nYou help the staff of a small shop. Say what you did in one sentence.",
        backroom::ai::instructions()
    ));
    Ok(tools
        .ai()
        .await?
        .attach(agent.prompt(story.task()).provider(model).model("scripted")))
}
