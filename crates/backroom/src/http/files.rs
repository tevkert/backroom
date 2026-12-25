//! `GET /resources/{slug}/records/{id}/files/{field}` on both mounts: the authorized file
//! routes. The response is built inside the handler, so a missing object is backroom's uniform
//! `404` and a storage outage is `503`. `HEAD` reads the metadata only.

use laravel::http::{Download, HeaderValue, IntoResponse, Method, Request, Response, header};
use laravel::routing::Params;

use super::context;
use crate::PanelRuntime;
use crate::context::{BackroomError, TracedError, Trashed};
use crate::files::serve::{self, Holder, Located, Opened};

/// The headers of every served file.
const FIXED: [(header::HeaderName, &str); 5] = [
    (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    (header::CONTENT_SECURITY_POLICY, "sandbox; default-src 'none'"),
    (header::REFERRER_POLICY, "no-referrer"),
    (header::CACHE_CONTROL, "private, no-store"),
    (header::ACCEPT_RANGES, "none"),
];

/// `GET` / `HEAD /resources/{slug}/records/{id}/files/{field}[?trashed=with][&download=1]`.
///
/// # Errors
///
/// The uniform `404` for every refusal; `503` for a storage outage.
pub async fn record_file(
    Params((slug, id, field)): Params<(String, String, String)>,
    runtime: PanelRuntime,
    request: Request,
) -> Result<Response, TracedError> {
    let ctx = context(&request)?;
    let traced = |error: BackroomError| TracedError {
        error,
        trace_id: ctx.trace_id.clone(),
    };
    let query: std::collections::BTreeMap<String, String> =
        form_urlencoded::parse(request.uri().query().unwrap_or_default().as_bytes())
            .into_owned()
            .collect();
    // A malformed `trashed` is a refusal like any other: the uniform `404`.
    let trashed = match query.get("trashed").filter(|value| !value.is_empty()) {
        Some(value) => super::api::parse_trashed(value, true).map_err(|_| traced(BackroomError::NotFound))?,
        None => Trashed::Without,
    };
    let download = query.get("download").is_some_and(|value| value == "1");
    let head = request.method() == Method::HEAD;
    let located = serve::locate(&runtime, &ctx, Holder::Record { slug: &slug, id: &id }, &field, trashed)
        .await
        .map_err(traced)?;
    let opened = serve::open(&located, head).await.map_err(traced)?;
    Ok(respond(&located, opened, download))
}

/// The response for an opened file.
pub(crate) fn respond(located: &Located, opened: Opened, download: bool) -> Response {
    let mut response = match opened.stream {
        Some(stream) => Download::try_stream(located.name(), stream).into_response(),
        None => ().into_response(),
    };
    let headers = response.headers_mut();
    for (name, value) in FIXED {
        headers.insert(name, HeaderValue::from_static(value));
    }
    if let Ok(value) = HeaderValue::try_from(located.content_type(download)) {
        headers.insert(header::CONTENT_TYPE, value);
    }
    if let Ok(value) = HeaderValue::try_from(serve::disposition(located.inline(download), located.name())) {
        headers.insert(header::CONTENT_DISPOSITION, value);
    }
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(opened.size));
    response
}

/// Serves the artifact of `kind` / `id`.
async fn artifact(
    kind: crate::files::artifacts::Kind,
    id: &str,
    runtime: &PanelRuntime,
    request: &Request,
) -> Result<Response, TracedError> {
    let ctx = context(request)?;
    let traced = |error: BackroomError| TracedError {
        error,
        trace_id: ctx.trace_id.clone(),
    };
    let head = request.method() == Method::HEAD;
    let located = crate::files::artifacts::locate(runtime, &ctx, kind, id)
        .await
        .map_err(traced)?;
    let opened = serve::open(&located, head).await.map_err(traced)?;
    Ok(respond(&located, opened, true))
}

/// `GET` / `HEAD /runs/{id}/artifact`.
///
/// # Errors
///
/// The uniform `404` for every refusal; `503` for a storage outage.
pub async fn run_artifact(
    Params(id): Params<String>,
    runtime: PanelRuntime,
    request: Request,
) -> Result<Response, TracedError> {
    artifact(crate::files::artifacts::Kind::Run, &id, &runtime, &request).await
}

/// `GET` / `HEAD /approvals/{id}/artifact`.
///
/// # Errors
///
/// The uniform `404` for every refusal; `503` for a storage outage.
pub async fn approval_artifact(
    Params(id): Params<String>,
    runtime: PanelRuntime,
    request: Request,
) -> Result<Response, TracedError> {
    artifact(crate::files::artifacts::Kind::Approval, &id, &runtime, &request).await
}

/// `GET` / `HEAD /artifacts/{id}`: an immediate execution's artifact.
///
/// # Errors
///
/// The uniform `404` for every refusal; `503` for a storage outage.
pub async fn immediate_artifact(
    Params(id): Params<String>,
    runtime: PanelRuntime,
    request: Request,
) -> Result<Response, TracedError> {
    artifact(crate::files::artifacts::Kind::Immediate, &id, &runtime, &request).await
}

/// `GET` / `HEAD /approvals/{id}/inputs/{file_id}`: a pending request's input file, for whoever
/// may see the request. Each `GET` is audited.
///
/// # Errors
///
/// The uniform `404` for every refusal; `503` for a storage outage.
pub async fn approval_input(
    Params((id, file_id)): Params<(String, String)>,
    runtime: PanelRuntime,
    request: Request,
) -> Result<Response, TracedError> {
    let ctx = context(&request)?;
    let traced = |error: BackroomError| TracedError {
        error,
        trace_id: ctx.trace_id.clone(),
    };
    let head = request.method() == Method::HEAD;
    let (located, input) = crate::approvals::input_file(&runtime, &ctx, &id, &file_id)
        .await
        .map_err(traced)?;
    let opened = serve::open(&located, head).await.map_err(traced)?;
    if !head {
        let entry = crate::audit::AuditEntry::new("file.downloaded", crate::audit::Outcome::Ok)
            .after(serde_json::json!({ "via": "approval_input", "approval": id, "input": input }));
        crate::audit::record(&ctx, entry).await.map_err(traced)?;
    }
    Ok(respond(&located, opened, true))
}
