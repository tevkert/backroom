//! Download grants. When MCP's `{slug}_file` answers `too_large` to a token, it adds a
//! `download_url` the client can fetch without an `Authorization` header for 5 minutes. The grant
//! is bound to the token, the record, the field, the `trashed` mode and the object located; each
//! use re-resolves the token live and repeats the lookup. Every refusal is `404`.

use laravel::http::{HeaderValue, IntoResponse, Response, StatusCode, header};
use laravel::routing::Params;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::clients::hash;
use super::flows::{self, Flow};
use crate::PanelRuntime;
use crate::context::{AdminContext, BackroomResult, Surface, Trashed};
use crate::files::serve::{self, Holder, Located};

/// How long a grant lives.
const GRANT_SECONDS: u64 = 300;

/// What a grant is bound to (`target_json`).
#[derive(Debug, Serialize, Deserialize)]
struct Target {
    slug: String,
    id: String,
    field: String,
    trashed: String,
    object: String,
    /// An artifact grant (`slug`, `id` and `field` are then empty); absent in grants
    /// written by an older release.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    artifact: Option<ArtifactGrant>,
}

/// The artifact a grant serves: its route kind and holder id.
#[derive(Debug, Serialize, Deserialize)]
struct ArtifactGrant {
    kind: String,
    id: String,
}

/// A download URL for the artifact `kind` / `holder_id`, valid for 5 minutes without an
/// `Authorization` header, when the caller is an MCP token and `APP_URL` and the grant prefix
/// qualify. Each use repeats the artifact route's checks for the token's live actor.
pub(crate) async fn attach_artifact(
    rt: &PanelRuntime,
    admin: &AdminContext,
    kind: &str,
    holder_id: &str,
) -> Option<String> {
    let (Surface::Mcp, Some(token_id), Some(origin), Some(prefix)) = (
        admin.surface,
        admin.actor.token_id.as_ref(),
        super::origin(),
        rt.grant_prefix(),
    ) else {
        return None;
    };
    let secret = laravel::str::random(48);
    let now = crate::clock::timestamp();
    let expires_at = now.checked_add(std::time::Duration::from_secs(GRANT_SECONDS)).ok()?;
    let target = Target {
        slug: String::new(),
        id: String::new(),
        field: String::new(),
        trashed: String::new(),
        object: String::new(),
        artifact: Some(ArtifactGrant {
            kind: kind.to_owned(),
            id: holder_id.to_owned(),
        }),
    };
    let created = laravel::model::create!(Flow {
        id: laravel::str::uuid7().to_string(),
        kind: flows::DOWNLOAD.to_owned(),
        secret_hash: hash(&secret),
        client_id: None::<String>,
        redirect_uri: None::<String>,
        code_challenge: None::<String>,
        resource: None::<String>,
        owner_id: None::<String>,
        access_mode: None::<String>,
        ttl_seconds: None::<i64>,
        label: None::<String>,
        token_id: Some(token_id.clone()),
        target_json: serde_json::to_string(&target).ok(),
        expires_at,
        consumed_at: None::<laravel::time::Timestamp>,
        created_at: now,
        panel: rt.id().to_owned(),
    })
    .await;
    match created {
        Ok(_) => Some(format!("{origin}{prefix}/{secret}")),
        Err(error) => {
            tracing::warn!(error = %error, "backroom: an artifact's download grant couldn't be stored");
            None
        }
    }
}

/// Adds `download_url` and `expires_at` to a `too_large` answer of `{slug}_file` when the
/// caller is an MCP token and `APP_URL` qualifies; otherwise leaves it as it is.
pub(crate) async fn attach(
    admin: &AdminContext,
    located: &Located,
    slug: &str,
    id: &str,
    field: &str,
    trashed: Trashed,
    answer: &mut Value,
) -> BackroomResult<()> {
    let rt = admin.runtime().await?;
    let (Surface::Mcp, Some(token_id), Some(origin), Some(prefix)) = (
        admin.surface,
        admin.actor.token_id.as_ref(),
        super::origin(),
        rt.grant_prefix(),
    ) else {
        return Ok(());
    };
    let secret = laravel::str::random(48);
    let now = crate::clock::timestamp();
    let expires_at = now
        .checked_add(std::time::Duration::from_secs(GRANT_SECONDS))
        .map_err(|error| crate::context::BackroomError::Internal(error.to_string()))?;
    let target = Target {
        slug: slug.to_owned(),
        id: id.to_owned(),
        field: field.to_owned(),
        trashed: trashed_name(trashed).to_owned(),
        object: located.key.clone(),
        artifact: None,
    };
    laravel::model::create!(Flow {
        id: laravel::str::uuid7().to_string(),
        kind: flows::DOWNLOAD.to_owned(),
        secret_hash: hash(&secret),
        client_id: None::<String>,
        redirect_uri: None::<String>,
        code_challenge: None::<String>,
        resource: None::<String>,
        owner_id: None::<String>,
        access_mode: None::<String>,
        ttl_seconds: None::<i64>,
        label: None::<String>,
        token_id: Some(token_id.clone()),
        target_json: Some(serde_json::to_string(&target)?),
        expires_at,
        consumed_at: None::<laravel::time::Timestamp>,
        created_at: now,
        panel: rt.id().to_owned(),
    })
    .await?;
    if let Some(error) = answer.get_mut("error").and_then(Value::as_object_mut) {
        error.insert(
            "message".into(),
            json!("Too large to inline. Download it from download_url within 5 minutes."),
        );
        error.insert("download_url".into(), json!(format!("{origin}{prefix}/{secret}")));
        error.insert("expires_at".into(), json!(expires_at));
    }
    Ok(())
}

fn trashed_name(trashed: Trashed) -> &'static str {
    match trashed {
        Trashed::Without => "without",
        _ => "with",
    }
}

fn not_found() -> Response {
    let mut response = StatusCode::NOT_FOUND.into_response();
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    response
}

/// `GET {grant prefix}/{secret}` (`/api/admin/files` for `main`): no `Authorization`; the URL
/// is the credential. Another panel's grant is `404`.
pub(crate) async fn download(
    Params(secret): Params<String>,
    runtime: PanelRuntime,
    crate::http::Unread(request): crate::http::Unread,
) -> Response {
    match serve_grant(&runtime, &secret, &crate::http::trace_id(&request)).await {
        Ok(Some(response)) => response,
        Ok(None) => not_found(),
        Err(error) => {
            // An outage keeps its status (`503`); anything else is the uniform `404`.
            if matches!(
                error,
                crate::context::BackroomError::Unavailable(_) | crate::context::BackroomError::Busy
            ) {
                let mut response = crate::context::TracedError {
                    error,
                    trace_id: crate::http::trace_id(&request),
                }
                .into_response();
                response
                    .headers_mut()
                    .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
                response
            } else {
                not_found()
            }
        }
    }
}

async fn serve_grant(rt: &PanelRuntime, secret: &str, trace_id: &str) -> BackroomResult<Option<Response>> {
    // The grant stands for a token's request.
    crate::i18n::speak("en");
    if secret.len() != 48 || !secret.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return Ok(None);
    }
    let now = crate::clock::timestamp();
    let Some(grant) = Flow::query()
        .filter(
            Flow::secret_hash.eq(hash(secret))
                & Flow::kind.eq(flows::DOWNLOAD)
                & Flow::panel.eq(rt.id())
                & Flow::expires_at.gt(now),
        )
        .first()
        .await?
    else {
        return Ok(None);
    };
    let (Some(token_id), Some(target)) = (grant.token_id.as_deref(), grant.target_json.as_deref()) else {
        return Ok(None);
    };
    let Ok(target) = serde_json::from_str::<Target>(target) else {
        return Ok(None);
    };
    let Some(token) = crate::security::tokens::find_on(rt.id(), token_id).await? else {
        return Ok(None);
    };
    // A refused owner or token is `404`; an outage stays an outage (`503`).
    let actor = match crate::security::tokens::live_actor(rt, &token).await {
        Ok(actor) => actor,
        Err(
            crate::context::BackroomError::Unauthenticated
            | crate::context::BackroomError::Forbidden(_)
            | crate::context::BackroomError::NotFound,
        ) => {
            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    let mut ctx = rt.context(actor, Surface::Mcp, trace_id);
    ctx.surface = Surface::Mcp;
    // An artifact grant repeats the artifact route's checks.
    if let Some(artifact) = &target.artifact {
        let Some(kind) = crate::files::artifacts::Kind::parse(&artifact.kind) else {
            return Ok(None);
        };
        let located = match crate::files::artifacts::locate(rt, &ctx, kind, &artifact.id).await {
            Ok(located) => located,
            Err(crate::context::BackroomError::NotFound) => return Ok(None),
            Err(error) => return Err(error),
        };
        let opened = serve::open(&located, false).await?;
        let entry = crate::audit::AuditEntry::new("file.downloaded", crate::audit::Outcome::Ok)
            .after(json!({ "via": "grant", "artifact": artifact.kind, "id": artifact.id }));
        crate::audit::record(&ctx, entry).await?;
        return Ok(Some(crate::http::files::respond(&located, opened, true)));
    }
    let trashed = if target.trashed == "with" {
        Trashed::With
    } else {
        Trashed::Without
    };
    let located = match serve::locate(
        rt,
        &ctx,
        Holder::Record {
            slug: &target.slug,
            id: &target.id,
        },
        &target.field,
        trashed,
    )
    .await
    {
        Ok(located) if located.key == target.object => located,
        Ok(_) | Err(crate::context::BackroomError::NotFound) => return Ok(None),
        Err(error) => return Err(error),
    };
    let opened = serve::open(&located, false).await?;
    let entry = crate::audit::AuditEntry::new("file.downloaded", crate::audit::Outcome::Ok)
        .resource(target.slug.clone())
        .record(target.id.clone())
        .after(json!({ "field": target.field, "via": "grant", "trashed": target.trashed }));
    crate::audit::record(&ctx, entry).await?;
    Ok(Some(crate::http::files::respond(&located, opened, true)))
}
