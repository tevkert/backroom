//! The impersonation routes and the per-request identity check.

use laravel::http::{IntoResponse, Json, Request, Response};

use crate::PanelRuntime;
use crate::context::{AdminContext, BackroomError, TracedError};
use crate::i18n::msg;
use crate::impersonation::{self, Resolved, Stopped};

/// The header a screen sends its identity in.
pub(crate) const HEADER: &str = "x-backroom-identity";

/// The session API's base path (`/admin/api/v2`), when the panel has a web path.
fn api_base(rt: &PanelRuntime) -> Option<String> {
    rt.session_api()
}

/// Whether `request` is one of the impersonation routes.
fn is_route(rt: &PanelRuntime, request: &Request) -> bool {
    api_base(rt).is_some_and(|base| request.uri().path() == format!("{base}/impersonation"))
}

/// Whether `request` is `DELETE /impersonation`, which resolves the row itself.
pub(crate) fn is_stop(rt: &PanelRuntime, request: &Request) -> bool {
    request.method() == laravel::http::Method::DELETE && is_route(rt, request)
}

/// Requests the identity check leaves alone: `/schema` reports the identity, and the
/// impersonation routes check it themselves.
fn exempt(rt: &PanelRuntime, request: &Request) -> bool {
    is_route(rt, request) || is_schema(rt, request)
}

/// `GET /schema`.
pub(crate) fn is_schema(rt: &PanelRuntime, request: &Request) -> bool {
    api_base(rt).is_some_and(|base| request.uri().path() == format!("{base}/schema"))
}

/// A body of `{"all": true}` (stop-all, before signing out).
pub(crate) fn wants_all(request: &Request) -> bool {
    request
        .content()
        .filter(|body| !body.is_empty())
        .and_then(|body| serde_json::from_slice::<serde_json::Value>(body).ok())
        .is_some_and(|body| body.get("all") == Some(&serde_json::Value::Bool(true)))
}

/// The identity `request` was built for: the header, or (a `GET` the browser loads itself)
/// `?identity=`.
pub(crate) fn sent(request: &Request) -> Option<String> {
    if let Some(value) = request.header(HEADER) {
        return Some(value.to_owned());
    }
    if request.method() != laravel::http::Method::GET && request.method() != laravel::http::Method::HEAD {
        return None;
    }
    form_urlencoded::parse(request.uri().query().unwrap_or_default().as_bytes())
        .find(|(key, _)| key == "identity")
        .map(|(_, value)| value.into_owned())
}

/// The session login's context `admin`, as the request runs it: the person while an
/// impersonation is live. `shell`: the SPA shell, which renders whatever the identity is now.
pub(crate) async fn context(
    rt: &PanelRuntime,
    request: &Request,
    admin: AdminContext,
    shell: bool,
) -> Result<AdminContext, BackroomError> {
    if !shell && is_stop(rt, request) {
        return Ok(admin);
    }
    match impersonation::resolve(rt, request, &admin).await? {
        Resolved::None => Ok(admin),
        Resolved::Live(live) => {
            let (target, live) = *live;
            Ok(admin.impersonate(target, live))
        }
        Resolved::Ended if shell || exempt(rt, request) => Ok(admin),
        Resolved::Ended => Err(BackroomError::IdentityChanged),
    }
}

/// Refuses a session request built for another identity, before dispatch. A request that
/// sends no identity passes only where nothing can change it: a panel without impersonation, or a
/// request-guard user (it never resolves an impersonation).
pub(crate) fn check(rt: &PanelRuntime, request: &Request, ctx: &AdminContext) -> Result<(), BackroomError> {
    if exempt(rt, request) {
        return Ok(());
    }
    match sent(request) {
        Some(sent) if sent == impersonation::identity_of(rt, ctx) => Ok(()),
        Some(_) => Err(BackroomError::IdentityChanged),
        // A panel others view as someone needs the identity too.
        None => match crate::view_as::verifier(rt) {
            Some(user) if !user.request_guarded(request) => Err(BackroomError::IdentityChanged),
            _ => Ok(()),
        },
    }
}

fn no_session() -> BackroomError {
    BackroomError::Forbidden(msg!("impersonation.no_session"))
}

fn traced(ctx: &AdminContext) -> impl Fn(BackroomError) -> TracedError + '_ {
    super::api::traced(ctx)
}

/// `POST /impersonation` `{ "record_id": "…" }`: starts viewing as the person with that
/// user record; answers the new identity.
pub async fn start(runtime: PanelRuntime, request: Request) -> Result<Response, TracedError> {
    let ctx = super::context(&request)?;
    let started = async {
        let login = impersonation::verified_login(&runtime, &request)
            .await
            .ok_or_else(no_session)?;
        if ctx.impersonating().is_some() {
            return Err(impersonation::Refusal::Already.error());
        }
        if !impersonation::admin_may(&runtime, &ctx) {
            return Err(impersonation::Refusal::NotAllowed.error());
        }
        if sent(&request).as_deref() != Some(impersonation::own_identity(&runtime, &ctx).as_str()) {
            return Err(BackroomError::IdentityChanged);
        }
        let body = super::api::json_object(&request)?;
        let Some(key) = body.get("record_id").and_then(crate::security::enforce::key_text) else {
            return Err(BackroomError::invalid_field("record_id", msg!("rule.required")));
        };
        // Another panel's people, read-only.
        let panel = match body.get("panel") {
            None | Some(serde_json::Value::Null) => None,
            Some(serde_json::Value::String(panel)) if panel == runtime.id() => None,
            Some(serde_json::Value::String(panel)) => Some(panel.clone()),
            Some(_) => return Err(BackroomError::invalid_field("panel", msg!("rule.type_mismatch"))),
        };
        if let Some(panel) = panel {
            let registry = crate::panels::registry().await?;
            let target_rt = registry
                .get(&panel)
                .filter(|target_rt| crate::view_as::edge(&runtime, target_rt))
                .ok_or(BackroomError::NotFound)?;
            // Boot refuses an edge to a panel without a web path; one is refused all the same.
            let (Some(url), Some(target_api)) = (target_rt.web_path(), api_base(target_rt)) else {
                return Err(BackroomError::NotFound);
            };
            let (person, key) = crate::view_as::cross_target(&runtime, target_rt, &ctx, &key)
                .await
                .map_err(impersonation::Refusal::error)?;
            let row = crate::view_as::start(&runtime, target_rt, &request, &ctx, &login, &key, &person).await?;
            let cross = crate::wire::session::ImpersonationCrossPanel {
                identity: impersonation::identity(target_rt.id(), &person.id, Some(&row.id)),
                panel: target_rt.id().to_owned(),
                url: url.to_owned(),
                api_base: target_api,
            };
            return Ok(Json(cross).into_response());
        }
        let (target, key) = impersonation::target(&runtime, &ctx, &key)
            .await
            .map_err(impersonation::Refusal::error)?;
        let row = impersonation::start(&runtime, &request, &ctx, &login, &key, &target).await?;
        let identity = impersonation::identity(runtime.id(), &target.id, Some(&row.id));
        Ok(Json(crate::wire::session::IdentityReply { identity }).into_response())
    };
    started.await.map_err(traced(&ctx))
}

/// `DELETE /impersonation`: stops the session's impersonation when the screen is its;
/// answers the identity after.
pub async fn stop(runtime: PanelRuntime, request: Request) -> Result<Response, TracedError> {
    let ctx = super::context(&request)?;
    let stopped = async {
        let login = impersonation::verified_login(&runtime, &request)
            .await
            .ok_or_else(no_session)?;
        // Stop-all, before signing out (best effort).
        if wants_all(&request) {
            // Signing out ends every view of the session, whichever screen asks.
            crate::view_as::stop_all(&runtime, &request, &login, &ctx.trace_id).await?;
            return Ok(impersonation::own_identity(&runtime, &ctx.without_impersonation()));
        }
        match impersonation::stop(&runtime, &request, &ctx, &login, sent(&request).as_deref()).await? {
            Stopped::Inactive | Stopped::Ended => Ok(impersonation::own_identity(&runtime, &ctx)),
            Stopped::Mismatch => Err(BackroomError::IdentityChanged),
        }
    };
    let identity = stopped.await.map_err(traced(&ctx))?;
    Ok(Json(crate::wire::session::IdentityReply { identity }).into_response())
}
