//! Registered OAuth clients (`backroom_oauth_clients`) and the built-in CLI client.

use laravel::model::model;
use laravel::time::Timestamp;
use sha2::{Digest, Sha256};

use crate::context::BackroomResult;

/// The table.
pub(crate) const TABLE: &str = "backroom_oauth_clients";

/// The built-in public client of the backroom CLI.
pub(crate) const CLI: &str = "backroom-cli";

/// The table's columns; the migration adds its indexes.
pub(crate) fn define(table: &mut laravel::db::schema::Blueprint) {
    table.string("id").length(64).primary();
    table.string("panel").length(128).default("main");
    table.string("name").length(128);
    table.text("redirect_uris_json");
    table.string("auth_method").length(32);
    table.string("secret_hash").length(64).nullable();
    table.string("source").length(64).nullable();
    table.timestamp("created_at");
    table.timestamp("last_used_at").nullable();
}

/// The display name of a built-in client in `ctx`'s language (English without one); `None` for
/// a registered one, whose name is looked up. The loopback client can't prove which program
/// started the login (any command-line tool, a branded one included, may send its id), so it
/// shows as a neutral "Command-line application" that names no product.
pub(crate) fn builtin_name(client_id: &str, ctx: Option<&crate::AdminContext>) -> Option<String> {
    (client_id == CLI).then(|| match ctx {
        Some(ctx) => ctx.kernel_text("oauth.cli", None),
        None => crate::i18n::server::kernel_text(None, "oauth.cli", None),
    })
}

/// A row of `backroom_oauth_clients`.
#[model(table = "backroom_oauth_clients")]
pub(crate) struct StoredClient {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) redirect_uris_json: String,
    pub(crate) auth_method: String,
    pub(crate) secret_hash: Option<String>,
    pub(crate) source: Option<String>,
    pub(crate) created_at: Timestamp,
    pub(crate) last_used_at: Option<Timestamp>,
    /// The panel it registered at.
    pub(crate) panel: String,
}

/// How a client authenticates at the token and revocation endpoints (RFC 7591 §2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AuthMethod {
    /// A public client: no secret.
    None,
    /// `client_secret` in the form.
    Post,
    /// `Authorization: Basic`.
    Basic,
}

impl AuthMethod {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Post => "client_secret_post",
            Self::Basic => "client_secret_basic",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "none" => Some(Self::None),
            "client_secret_post" => Some(Self::Post),
            "client_secret_basic" => Some(Self::Basic),
            _ => None,
        }
    }
}

/// A client the authorization server knows: the built-in CLI or a registered one.
#[derive(Clone, Debug)]
pub(crate) struct Client {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) builtin: bool,
    pub(crate) redirect_uris: Vec<String>,
    pub(crate) method: AuthMethod,
    pub(crate) secret_hash: Option<String>,
}

impl Client {
    fn cli() -> Self {
        Self {
            id: CLI.to_owned(),
            name: builtin_name(CLI, None).unwrap_or_default(),
            builtin: true,
            redirect_uris: Vec::new(),
            method: AuthMethod::None,
            secret_hash: None,
        }
    }

    /// This client with a built-in one's name in `ctx`'s language; a registered client keeps
    /// the name it registered with.
    pub(crate) fn localized(mut self, ctx: &crate::AdminContext) -> Self {
        if let Some(name) = self.builtin.then(|| builtin_name(&self.id, Some(ctx))).flatten() {
            self.name = name;
        }
        self
    }

    /// Whether `redirect_uri` is valid for this client.
    pub(crate) fn allows_redirect(&self, redirect_uri: &str, configured: &[String]) -> bool {
        if self.builtin {
            super::redirect::matches_cli(redirect_uri)
        } else {
            super::redirect::matches_registered(redirect_uri, &self.redirect_uris, configured)
        }
    }

    /// The client's part of the agent identity: `cli`, or the first 16 hex characters of
    /// `sha256(client_id)`.
    pub(crate) fn key(&self) -> String {
        if self.builtin {
            "cli".to_owned()
        } else {
            hex::encode(Sha256::digest(self.id.as_bytes()))[..16].to_owned()
        }
    }

    /// The delegated label of this client's tokens: `oauth.<key>`.
    pub(crate) fn label(&self) -> String {
        format!("{}{}", crate::security::tokens::OAUTH_LABEL_PREFIX, self.key())
    }

    /// Whether `secret` is this client's secret (constant time over the hashes).
    pub(crate) fn secret_matches(&self, secret: &str) -> bool {
        use subtle::ConstantTimeEq;
        self.secret_hash.as_deref().is_some_and(|stored| {
            let given = hash(secret);
            given.len() == stored.len() && bool::from(given.as_bytes().ct_eq(stored.as_bytes()))
        })
    }
}

/// `hex(sha256(secret))`, as codes, grants and client secrets are stored.
pub(crate) fn hash(secret: &str) -> String {
    hex::encode(Sha256::digest(secret.as_bytes()))
}

/// The client `id` names at panel `panel`: the CLI (every panel has its own), or a client
/// registered there (`None` when unknown, or registered at another panel).
pub(crate) async fn find(panel: &str, id: &str) -> BackroomResult<Option<Client>> {
    if id == CLI {
        return Ok(Some(Client::cli()));
    }
    if !id.starts_with("brc_") || id.len() > 64 {
        return Ok(None);
    }
    let stored = StoredClient::query()
        .filter(StoredClient::id.eq(id) & StoredClient::panel.eq(panel))
        .first()
        .await?;
    Ok(stored.map(from_stored))
}

/// [`find`] for a registered client, its row locked for this transaction (code issuance
/// and eviction both take it). `None` once it is gone.
pub(crate) async fn lock(panel: &str, id: &str) -> BackroomResult<Option<Client>> {
    Ok(lock_stored(panel, id).await?.map(from_stored))
}

/// [`lock`]'s row as stored, with its `last_used_at`, read under the lock.
pub(crate) async fn lock_stored(panel: &str, id: &str) -> BackroomResult<Option<StoredClient>> {
    super::flows::writer_lock(TABLE).await?;
    Ok(StoredClient::query()
        .filter(StoredClient::id.eq(id) & StoredClient::panel.eq(panel))
        .lock_for_update()
        .first()
        .await?)
}

fn from_stored(stored: StoredClient) -> Client {
    Client {
        redirect_uris: serde_json::from_str(&stored.redirect_uris_json).unwrap_or_default(),
        method: AuthMethod::parse(&stored.auth_method).unwrap_or(AuthMethod::None),
        id: stored.id,
        name: stored.name,
        builtin: false,
        secret_hash: stored.secret_hash,
    }
}

/// The display name of client `id` for a token record of `ctx`'s panel: the CLI's in `ctx`'s
/// language, a client registered there, or `None` once it was pruned.
pub(crate) async fn names(
    ctx: &crate::AdminContext,
    ids: &[String],
) -> BackroomResult<std::collections::HashMap<String, String>> {
    let panel = ctx.panel();
    let mut names = std::collections::HashMap::new();
    let registered: Vec<String> = ids.iter().filter(|id| id.as_str() != CLI).cloned().collect();
    if ids.iter().any(|id| id == CLI) {
        names.insert(CLI.to_owned(), builtin_name(CLI, Some(ctx)).unwrap_or_default());
    }
    if !registered.is_empty() {
        for client in StoredClient::query()
            .filter(StoredClient::panel.eq(panel) & StoredClient::id.is_in(registered))
            .get()
            .await?
        {
            names.insert(client.id, client.name);
        }
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_keys_derive_from_the_id_not_the_name() {
        let mut one = Client::cli();
        assert_eq!(one.key(), "cli");
        assert_eq!(one.label(), "oauth.cli");
        one.builtin = false;
        one.id = "brc_a".to_owned();
        let mut two = one.clone();
        two.id = "brc_b".to_owned();
        assert_eq!(one.key().len(), 16);
        assert_ne!(one.key(), two.key());
    }

    #[test]
    fn secrets_compare_by_hash() {
        let mut client = Client::cli();
        client.secret_hash = Some(hash("brs_secret"));
        assert!(client.secret_matches("brs_secret"));
        assert!(!client.secret_matches("brs_other"));
        client.secret_hash = None;
        assert!(!client.secret_matches(""));
    }
}
