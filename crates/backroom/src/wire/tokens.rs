//! The envelopes of API tokens (`GET /tokens`, `POST /tokens`, `DELETE /tokens/{id}`, `POST
//! /tokens/{id}/clear-trip`) and of the caller's own guardrails (`GET /guardrails`).

use serde::Serialize;

use crate::actors::ActorNames;
use crate::security::tokens::TokenRecord;

/// `GET /tokens`.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct TokenList {
    /// The tokens the caller may see.
    pub data: Vec<TokenRecord>,
    /// The names of their actors, owners and minters.
    pub actors: ActorNames,
}

/// `POST /tokens` (`201`): the new token, and its secret, shown once.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct TokenMinted<'a> {
    /// The token.
    pub data: MintedToken<'a>,
    /// The raw token.
    pub reveal: TokenReveal<'a>,
}

/// The new token's record.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct MintedToken<'a> {
    /// The token.
    pub token: &'a TokenRecord,
}

/// A minted token's secret.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct TokenReveal<'a> {
    /// What it is.
    pub label: &'a str,
    /// The raw token.
    pub value: &'a str,
    /// A warning about what the token can't do here: on a panel without a web path, the
    /// requests of a delegated `standard` token that need its owner's confirmation
    /// are refused.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub note: Option<&'a str>,
}

/// `DELETE /tokens/{id}`: the revoked token.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct TokenRevoked {
    /// The token.
    pub data: TokenRecord,
}

/// `POST /tokens/{id}/clear-trip`: the token, its trip cleared.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct TokenTripCleared {
    /// The token.
    pub data: TokenRecord,
}

/// `POST /tokens/{id}/restore`: the assistant's token, on again.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct TokenRestored {
    /// The token.
    pub data: TokenRecord,
}

/// `GET /guardrails`: the caller's tripped circuit breaker and budgets, read fresh.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct GuardrailsReply {
    /// The caller's guardrails.
    pub data: crate::guardrails::GuardrailsView,
}

impl<'a> TokenMinted<'a> {
    /// The reply for a freshly minted token: its record and its secret, the one place the secret
    /// is written.
    pub(crate) fn of(minted: &'a crate::security::tokens::MintedToken, note: Option<&'a str>) -> Self {
        Self {
            data: MintedToken { token: &minted.token },
            reveal: TokenReveal {
                label: minted.secret.label(),
                value: minted.secret.expose(),
                note,
            },
        }
    }
}
