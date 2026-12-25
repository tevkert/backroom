//! The page routes on both mounts: `/pages/{page}/items[/{item}]` (as `/widgets`),
//! `GET` / `PATCH /pages/{page}/sections/{section}` and the section's files route.

use laravel::http::{IntoResponse, Json, Method, Request, Response};
use laravel::routing::Params;
use serde_json::json;

use super::api::{batch_ask, board_ask, csv_reply, if_match, item_response, json_object, query_map, traced, wants_csv};
use super::context;
use crate::PanelRuntime;
use crate::context::{BackroomError, TracedError};

type ApiResult = Result<Response, TracedError>;

/// `GET /pages/{page}/items?ids=a,b&range=`: the page's visible items (`404` for a hidden page).
pub async fn items(Params(page): Params<String>, runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let query = query_map(&request);
    let ids: Option<Vec<String>> = query.get("ids").map(|text| {
        let mut ids: Vec<String> = text
            .split(',')
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .collect();
        let mut seen = std::collections::BTreeSet::new();
        ids.retain(|id| seen.insert(id.clone()));
        ids
    });
    let ask = batch_ask(&request, &query);
    let data = crate::pages::items(&runtime, &ctx, &page, ids.as_deref(), &ask)
        .await
        .map_err(traced(&ctx))?;
    Ok(Json(crate::wire::items::ItemsReply { data }).into_response())
}

/// `GET /pages/{page}/filters/{name}/options?q=&limit=`: a page filter's provider
/// options.
pub async fn filter_options(
    Params((page, name)): Params<(String, String)>,
    runtime: PanelRuntime,
    request: Request,
) -> ApiResult {
    let ctx = context(&request)?;
    let query = query_map(&request);
    let limit = super::api::query_number(&query, "limit")
        .map_err(traced(&ctx))?
        .unwrap_or(200);
    let choices = crate::pages::filter_options(&runtime, &ctx, &page, &name, query.get("q").map(String::as_str), limit)
        .await
        .map_err(traced(&ctx))?;
    Ok(Json(crate::wire::lookups::FilterOptions { data: choices }).into_response())
}

/// `GET /pages/{page}/items/{item}?range=`: one item, as `/widgets/{id}`.
pub async fn item(
    Params((page, item)): Params<(String, String)>,
    runtime: PanelRuntime,
    request: Request,
) -> ApiResult {
    let ctx = context(&request)?;
    let query = query_map(&request);
    let csv = wants_csv(&query).map_err(traced(&ctx))?;
    let mut ask = board_ask(&request, &query);
    ask.export = csv;
    let data = crate::pages::item(&runtime, &ctx, &page, &item, &ask)
        .await
        .map_err(traced(&ctx))?;
    if csv {
        return csv_reply(&ctx, data, None, Some(&page)).await;
    }
    Ok(item_response(
        &runtime,
        &request,
        &ctx,
        data,
        json!({ "route": "page", "page": page, "item": item }),
    ))
}

/// `GET /pages/{page}/sections/{section}`.
pub async fn section(
    Params((page, section)): Params<(String, String)>,
    runtime: PanelRuntime,
    request: Request,
) -> ApiResult {
    let ctx = context(&request)?;
    let body = crate::pages::section_get(&runtime, &ctx, &page, &section)
        .await
        .map_err(traced(&ctx))?;
    let tag = super::api::version_tag(&body.version);
    Ok(super::api::with_version_tag(Json(body).into_response(), tag))
}

/// `PATCH /pages/{page}/sections/{section}` with the section version in `If-Match` (required).
pub async fn update_section(
    Params((page, section)): Params<(String, String)>,
    runtime: PanelRuntime,
    request: Request,
) -> ApiResult {
    let ctx = super::api::form_context(&request)?;
    // The static checks come first: a hidden section's body is the masking `404` whatever was sent.
    // The shared static gate, before the body and the version are looked at.
    crate::pages::section_gate(&runtime, &ctx, &page, &section)
        .await
        .map_err(traced(&ctx))?;
    let version = if_match(&request).ok().flatten();
    let data = json_object(&request).map_err(traced(&ctx))?;
    let body = match crate::pages::section_update(&runtime, &ctx, &page, &section, data, version.as_deref()).await {
        Ok(body) => body,
        Err(BackroomError::RecordChanged) => {
            let current = crate::pages::section_get(&runtime, &ctx, &page, &section)
                .await
                .ok()
                .map(|body| body.version);
            return Ok(super::api::record_changed(&ctx, current));
        }
        Err(error) => return Err(traced(&ctx)(error)),
    };
    Ok(Json(body).into_response())
}

/// `GET` / `HEAD /pages/{page}/sections/{section}/files/{field}[?download=1]`.
///
/// # Errors
///
/// The uniform `404` for every refusal; `503` for a storage outage.
pub async fn section_file(
    Params((page, section, field)): Params<(String, String, String)>,
    runtime: PanelRuntime,
    request: Request,
) -> Result<Response, TracedError> {
    let ctx = context(&request)?;
    let traced = |error: BackroomError| TracedError {
        error,
        trace_id: ctx.trace_id.clone(),
    };
    let download = query_map(&request).get("download").is_some_and(|value| value == "1");
    let head = request.method() == Method::HEAD;
    let located = crate::pages::section_file(&runtime, &ctx, &page, &section, &field)
        .await
        .map_err(traced)?;
    let opened = crate::files::serve::open(&located, head).await.map_err(traced)?;
    Ok(super::files::respond(&located, opened, download))
}
