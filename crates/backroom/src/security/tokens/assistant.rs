//! The panel assistant's own tokens: one for each person who has used it, made and kept by
//! backroom. Its secret is dropped when it is made, so only the assistant acts with it.

use laravel::db::Json;
use laravel::model::create;
use laravel::time::Timestamp;
use sha2::{Digest, Sha256};

use super::{
    DISPLAY_PREFIX_LENGTH, SECRET_LENGTH, StoredToken, TOKEN_PREFIX, TokenRecord, ensure_can_manage, find_on,
    hash_token, is_plain_human_id, record, touch, visible,
};
use crate::context::{ActorKind, AdminContext, BackroomError};
use crate::i18n::msg;
use crate::security::enforce::transaction;

/// The label prefix of the agents backroom keeps itself, which no mint may take.
pub(super) const RESERVED_LABEL_PREFIX: &str = "backroom.";

/// The assistant's label.
const LABEL: &str = "backroom.assistant";

/// What the panel's configuration lets its assistant do: the most any of these tokens may.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Ceiling {
    /// The roles, sorted and without repeats.
    pub(crate) roles: Vec<String>,
    pub(crate) max_mode: crate::AccessMode,
}

/// The assistant's actor id for the person `owner`.
fn actor_id(owner: &str) -> String {
    format!("agent:{owner}/{LABEL}")
}

/// The id of `owner`'s assistant token on `panel`: always the same, so the primary key lets one of
/// two first prompts make it.
fn id_of(panel: &str, owner: &str) -> String {
    let mut hash = Sha256::new();
    for part in [LABEL, panel, owner] {
        hash.update(part.len().to_string());
        hash.update(":");
        hash.update(part);
    }
    hex::encode(hash.finalize())
}

/// Whether a stored token is a person's assistant: its id says so, not only its label.
pub(super) fn is_managed(token: &StoredToken) -> bool {
    token.oauth_client_id.is_none()
        && token.actor_kind == ActorKind::Agent
        && token
            .on_behalf_of
            .as_deref()
            .is_some_and(|owner| token.actor_id == actor_id(owner) && token.id == id_of(&token.panel, owner))
}

/// [`is_managed`] as a condition on the tokens of `owner` on `panel`.
pub(super) fn managed(panel: &str, owner: &str) -> laravel::db::Condition {
    StoredToken::id.eq(id_of(panel, owner))
        & StoredToken::actor_id.eq(actor_id(owner))
        & StoredToken::actor_kind.eq(ActorKind::Agent)
        & StoredToken::oauth_client_id.is_null()
}

/// Whether the person `owner` can have an assistant: an agent acts for a user id of a plain form,
/// short enough that its own fits.
pub(crate) fn serves(owner: &str) -> bool {
    is_plain_human_id(owner) && actor_id(owner).chars().count() <= 128
}

/// The token of `ctx`'s person, under `ceiling`: made at the first call, brought to the
/// configuration at a later one, and returned as it is when it is revoked or tripped. Never a new
/// one beside it.
#[cfg_attr(
    not(feature = "ai"),
    expect(dead_code, reason = "only the assistant's route makes one")
)]
pub(crate) async fn obtain(ctx: &AdminContext, ceiling: &Ceiling) -> Result<TokenRecord, BackroomError> {
    let owner = ctx.actor.id.as_str();
    let id = id_of(ctx.panel(), owner);
    let mut left = 3;
    loop {
        left -= 1;
        match settle(ctx, &id, ceiling).await {
            Err(BackroomError::Busy) if left > 0 => {}
            Ok(token) if token.revoked_at.is_none() => {
                touch(ctx.panel(), &token).await?;
                return Ok(token);
            }
            other => return other,
        }
    }
}

/// One attempt of [`obtain`].
async fn settle(ctx: &AdminContext, id: &str, ceiling: &Ceiling) -> Result<TokenRecord, BackroomError> {
    let token = match find_on(ctx.panel(), id).await? {
        Some(token) => token,
        None => match mint(ctx, id, ceiling).await {
            Ok(token) => return Ok(token),
            // Another first prompt made it: its transaction has committed, and this one is over.
            Err(error) => find_on(ctx.panel(), id).await?.ok_or(error)?,
        },
    };
    // Someone changed the row by hand, so it is another actor's now.
    if !token.managed {
        return Err(BackroomError::Forbidden(msg!("assistant.off")));
    }
    refuse_unreadable(&token)?;
    if token.revoked_at.is_some() || agrees(&token, ceiling) {
        return Ok(token);
    }
    adopt(ctx, id, ceiling).await
}

/// A stored token that doesn't read is refused as any token's is, before the panel's
/// configuration is written over it: that would turn an unknown limit into a wider one.
fn refuse_unreadable(token: &TokenRecord) -> Result<(), BackroomError> {
    if token.is_unreadable() {
        tracing::error!(token = %token.id, "backroom: an assistant's stored token doesn't read; refused");
        return Err(BackroomError::Forbidden(msg!("assistant.off")));
    }
    Ok(())
}

fn agrees(token: &TokenRecord, ceiling: &Ceiling) -> bool {
    token.access_mode == ceiling.max_mode && token.roles == ceiling.roles
}

async fn mint(ctx: &AdminContext, id: &str, ceiling: &Ceiling) -> Result<TokenRecord, BackroomError> {
    let owner = &ctx.actor.id;
    transaction(Some(None), async || {
        let raw = format!("{TOKEN_PREFIX}{}", laravel::str::random(SECRET_LENGTH));
        let stored = create!(StoredToken {
            id: id.to_owned(),
            panel: ctx.panel().to_owned(),
            name: "Assistant",
            actor_id: actor_id(owner),
            actor_kind: ActorKind::Agent,
            roles: Json(ceiling.roles.clone()),
            read_only: true,
            access_mode: ceiling.max_mode.as_str().to_owned(),
            on_behalf_of: Some(owner.clone()),
            token_prefix: raw.chars().take(DISPLAY_PREFIX_LENGTH).collect::<String>(),
            token_hash: hash_token(&raw),
            expires_at: None::<Timestamp>,
            last_used_at: None::<Timestamp>,
            revoked_at: None::<Timestamp>,
            created_by_id: owner.clone(),
            created_at: crate::clock::timestamp(),
            claims_json: None::<String>,
            oauth_client_id: None::<String>,
            oauth_resource: None::<String>,
        })
        .await?;
        let token = TokenRecord::from(stored);
        record(ctx, "token.minted", &token, None).await?;
        Ok(token)
    })
    .await
}

/// Writes `ceiling` to the token. Its row is written first, whatever it holds: that lock makes a
/// second prompt with the same news wait and then find nothing left to do.
async fn adopt(ctx: &AdminContext, id: &str, ceiling: &Ceiling) -> Result<TokenRecord, BackroomError> {
    let row = || StoredToken::id.eq(id) & StoredToken::panel.eq(ctx.panel());
    transaction(Some(None), async || {
        StoredToken::query().filter(row()).update().read_only(true).await?;
        let token = find_on(ctx.panel(), id).await?.ok_or(BackroomError::NotFound)?;
        refuse_unreadable(&token)?;
        if token.revoked_at.is_some() || agrees(&token, ceiling) {
            return Ok(token);
        }
        StoredToken::query()
            .filter(row())
            .update()
            .roles(Json(ceiling.roles.clone()))
            .access_mode(ceiling.max_mode.as_str().to_owned())
            .await?;
        let token = find_on(ctx.panel(), id).await?.ok_or(BackroomError::NotFound)?;
        record(ctx, "token.updated", &token, None).await?;
        Ok(token)
    })
    .await
}

/// Turns a person's revoked assistant on again (token administrators only), audited as
/// `token.restored`. A trip stays. `404` for any other token, and one the caller may not see.
pub(crate) async fn restore(
    ctx: &AdminContext,
    admin_roles: &[String],
    id: &str,
) -> Result<TokenRecord, BackroomError> {
    crate::impersonation::gate(ctx, crate::impersonation::Gate::Never)?;
    ensure_can_manage(&ctx.actor, admin_roles)?;
    let tenanted = &*ctx.with_panel_tenancy().await;
    transaction(Some(None), async || {
        match find_on(ctx.panel(), id).await? {
            Some(token) if token.managed && visible(tenanted, &token) => {}
            _ => return Err(BackroomError::NotFound),
        }
        let restored = StoredToken::query()
            .filter(StoredToken::id.eq(id) & StoredToken::panel.eq(ctx.panel()) & StoredToken::revoked_at.is_not_null())
            .update()
            .revoked_at(None::<Timestamp>)
            .await?;
        let token = find_on(ctx.panel(), id).await?.ok_or(BackroomError::NotFound)?;
        if restored > 0 {
            record(ctx, "token.restored", &token, None).await?;
        }
        Ok(token)
    })
    .await
}

/// Why a mint may not take `label`, which `field` of the request names.
pub(super) fn reserved(label: &str, field: &'static str) -> Option<BackroomError> {
    label
        .starts_with(RESERVED_LABEL_PREFIX)
        .then(|| BackroomError::invalid_field(field, msg!("rule.backroom_label_reserved")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_id_belongs_to_one_panel_and_person() {
        assert_eq!(id_of("admin", "user:1"), id_of("admin", "user:1"));
        assert_eq!(id_of("admin", "user:1").len(), 64);
        assert_ne!(id_of("admin", "user:1"), id_of("admin", "user:11"));
        assert_ne!(id_of("a", "duser:1"), id_of("ad", "user:1"));
    }

    #[test]
    fn an_assistant_serves_only_an_id_an_agent_can_act_for() {
        assert!(serves("user:1") && serves("user:ada"));
        assert!(!serves("user:\"42\""), "a text id that reads as a number");
        let long = format!("user:{}", "a".repeat(110));
        assert!(
            is_plain_human_id(&long) && !serves(&long),
            "its assistant's id wouldn't fit"
        );
    }
}
