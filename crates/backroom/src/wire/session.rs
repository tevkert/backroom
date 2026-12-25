//! The session's own replies: impersonation, OAuth consent and redirects.

use serde::Serialize;

use crate::AccessMode;

/// `POST` and `DELETE /impersonation` on one panel: the screen's new identity.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct IdentityReply {
    /// The screen's identity.
    pub identity: String,
}

/// `POST /impersonation` of a person on another panel: the identity there, and where to go.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ImpersonationCrossPanel {
    /// The identity on the other panel.
    pub identity: String,
    /// The other panel's ID.
    pub panel: String,
    /// The other panel's web path.
    pub url: String,
    /// The other panel's API base.
    pub api_base: String,
}

/// `DELETE /impersonation` of a view started from another panel: the screen's identity, and that
/// panel's web path when it is still registered (`backroom::http::authenticate_session`, from
/// `backroom::view_as::Stop::Ended`).
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct IdentityReturn {
    /// The screen's own identity now, or `null` for an older screen going back while a newer view
    /// stays live.
    pub identity: Option<String>,
    /// Where to return.
    #[serde(rename = "return")]
    pub back: Option<String>,
}

/// What the consent page shows (`backroom::oauth::authorize`'s `show`).
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct OAuthConsent {
    /// The client asking.
    pub client: OAuthClient,
    /// The redirect's host, as the page shows it.
    pub redirect_host: String,
    /// Whether the redirect goes to this machine.
    pub loopback: bool,
    /// The resource the token would be bound to.
    pub resource_kind: OAuthResource,
    /// The mode the client asked for, capped by the panel.
    pub requested_mode: AccessMode,
    /// The most a token may do.
    pub max_mode: AccessMode,
    /// The modes the person may pick.
    pub modes: Vec<AccessMode>,
    /// The longest lifetime, in seconds.
    pub max_ttl_seconds: u64,
    /// The lifetime picked at first, in seconds.
    pub default_ttl_seconds: u64,
    /// The person's live OAuth tokens.
    pub active_count: u64,
    /// The most live OAuth tokens per person.
    pub max_per_user: u32,
    /// The panel's brand.
    pub brand: String,
    /// The client's redirect, carrying `error=access_denied`.
    pub cancel_redirect: String,
}

/// The client of a consent request.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct OAuthClient {
    /// Its id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// The built-in command-line client, or one registered by an app.
    pub kind: OAuthClientKind,
}

/// Where an OAuth client comes from.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum OAuthClientKind {
    /// The built-in command-line client.
    Cli,
    /// A client the app registered.
    Registered,
}

/// The resource an OAuth token is bound to.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum OAuthResource {
    /// The panel's MCP endpoint.
    Mcp,
    /// The panel's Bearer API.
    Api,
}

/// Where the consent page sends the person next: the client's redirect, with a code or an error.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct OAuthRedirect {
    /// The URL to follow.
    pub redirect: String,
}
