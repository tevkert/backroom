//! The dashboard's governance tiles: what waits for the actor, what agents did and were refused in
//! the last 24 hours, and how many tokens are active, each only for actors who may see it.

use laravel::time::Timestamp;
use serde::Serialize;

use crate::PanelRuntime;
use crate::audit::{self, AuditLog, Outcome};
use crate::context::{ActorKind, AdminContext, BackroomResult};
use crate::security::tokens;

/// Requests the actor could decide.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct Waiting {
    /// How many.
    pub count: u64,
    /// When the oldest was made.
    #[cfg_attr(feature = "wire-contract", schemars(with = "Option<crate::IsoTimestamp>"))]
    pub oldest: Option<Timestamp>,
}

/// The 24 hours the audit numbers count, `from <= created_at < to`, so a link to the audit log
/// with the same bounds lists exactly the counted rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "The 24 hours the audit numbers count, `from <= created_at < to`.")
)]
#[non_exhaustive]
pub struct Window {
    /// Start (inclusive).
    #[cfg_attr(feature = "wire-contract", schemars(with = "crate::IsoTimestamp"))]
    pub from: Timestamp,
    /// End (exclusive): when the numbers were counted.
    #[cfg_attr(feature = "wire-contract", schemars(description = "End (exclusive)."))]
    #[cfg_attr(feature = "wire-contract", schemars(with = "crate::IsoTimestamp"))]
    pub to: Timestamp,
}

/// The outcomes `agent_actions` counts: everything an agent did or asked for, not its refusals
/// (those are `refused`). The dashboard's tile links to the audit log with exactly these.
pub const AGENT_OUTCOMES: [Outcome; 4] = [Outcome::Ok, Outcome::Error, Outcome::PendingApproval, Outcome::Expired];

/// The governance row; `None` means the actor may not see that number.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(
        description = "The governance row (`backroom::governance::Governance`); `null` where the actor may not see a\nnumber."
    )
)]
#[non_exhaustive]
pub struct Governance {
    /// Requests the actor could decide (humans who aren't read-only).
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "Requests the actor could decide.")
    )]
    pub waiting: Option<Waiting>,
    /// Agent audit rows of the last 24 hours with one of [`AGENT_OUTCOMES`] (audit readers).
    #[cfg_attr(feature = "wire-contract", schemars(description = "What agents did in the window."))]
    pub agent_actions: Option<u64>,
    /// The outcomes `agent_actions` counts ([`AGENT_OUTCOMES`]), for the audit link.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(
            description = "The outcomes `agent_actions` counts, for the audit link.",
            with = "Vec<Outcome>",
            length(min = 4, max = 4)
        )
    )]
    pub agent_outcomes: [Outcome; 4],
    /// Refused audit rows of the last 24 hours (audit readers).
    #[cfg_attr(feature = "wire-contract", schemars(description = "What was refused in the window."))]
    pub refused: Option<u64>,
    /// Unrevoked, unexpired tokens (token managers).
    #[cfg_attr(feature = "wire-contract", schemars(description = "Unrevoked, unexpired tokens."))]
    pub active_tokens: Option<u64>,
    /// Active tokens a guardrail tripped, waiting for a person to clear them (token managers,
    /// on a panel with guardrails; shown with the active tokens).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "Active tokens a guardrail tripped (on a panel with guardrails).")
    )]
    pub tripped_tokens: Option<u64>,
    /// The window the audit numbers count.
    pub window: Window,
}

/// One governance tile: each is its own 1×1 dashboard item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Tile {
    /// Requests the actor could decide.
    Waiting,
    /// What agents did in the last 24 hours.
    AgentActions,
    /// What was refused in the last 24 hours.
    Refused,
    /// Active tokens.
    ActiveTokens,
}

impl Tile {
    /// The manifest key: `waiting`, `agent_actions`, `refused`, `active_tokens`.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::AgentActions => "agent_actions",
            Self::Refused => "refused",
            Self::ActiveTokens => "active_tokens",
        }
    }

    /// The tile's title.
    pub const fn title(self) -> &'static str {
        match self {
            Self::Waiting => "Waiting for you",
            Self::AgentActions => "Agent actions (24 h)",
            Self::Refused => "Refused (24 h)",
            Self::ActiveTokens => "Active tokens",
        }
    }
}

/// The tiles `actor` may see, with exactly the predicates [`summary`] uses: a human who isn't
/// read-only sees what waits; an audit reader sees agent actions and refusals; a token manager
/// sees active tokens. A frame for a number the actor can't read would leak that it exists.
pub fn tiles(rt: &PanelRuntime, ctx: &AdminContext) -> Vec<Tile> {
    let actor = &ctx.actor;
    let mut tiles = Vec::new();
    if actor.kind == ActorKind::Human && !actor.is_read_only() {
        tiles.push(Tile::Waiting);
    }
    if audit::ensure_can_read(rt, actor).is_ok() {
        tiles.extend([Tile::AgentActions, Tile::Refused]);
    }
    // No token tile while impersonating.
    if ctx.impersonating().is_none() && tokens::can_manage_tokens(actor, rt.admin_roles()) {
        tiles.push(Tile::ActiveTokens);
    }
    tiles
}

/// The governance row for `ctx`'s actor: only the numbers of its [`tiles`].
///
/// # Errors
///
/// Returns the database error.
pub async fn summary(rt: &PanelRuntime, ctx: &AdminContext) -> BackroomResult<Governance> {
    let tiles = tiles(rt, ctx);
    let waiting = if tiles.contains(&Tile::Waiting) {
        let (count, oldest) = crate::approvals::waiting(rt, ctx).await?;
        Some(Waiting { count, oldest })
    } else {
        None
    };
    let to = crate::clock::timestamp();
    let window = Window {
        from: to - jiff::SignedDuration::from_hours(24),
        to,
    };
    let (agent_actions, refused) = if tiles.contains(&Tile::AgentActions) {
        let recent = || {
            AuditLog::query().filter(
                AuditLog::panel.eq(rt.id()) & AuditLog::created_at.ge(window.from) & AuditLog::created_at.lt(window.to),
            )
        };
        let agents = recent()
            .filter(AuditLog::actor_kind.eq(ActorKind::Agent) & AuditLog::outcome.is_in(AGENT_OUTCOMES))
            .count()
            .await?;
        let refused = recent().filter(AuditLog::outcome.eq(Outcome::Denied)).count().await?;
        (Some(agents), Some(refused))
    } else {
        (None, None)
    };
    let (active_tokens, tripped_tokens) = if tiles.contains(&Tile::ActiveTokens) {
        let now = crate::clock::timestamp();
        let all = tokens::list(ctx, rt.admin_roles()).await?;
        let tripped = rt.guardrails().map(|_| crate::guardrails::tripped_count(&all, now));
        (
            Some(all.iter().filter(|token| token.is_active(now)).count() as u64),
            tripped,
        )
    } else {
        (None, None)
    };
    Ok(Governance {
        waiting,
        agent_actions,
        agent_outcomes: AGENT_OUTCOMES,
        refused,
        active_tokens,
        tripped_tokens,
        window,
    })
}
