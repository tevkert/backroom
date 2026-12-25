//! `POST /assistant/messages`: one prompt, answered as a stream of events.

use laravel::http::{IntoResponse, Next, Request, Response, middleware};

use crate::PanelRuntime;
use crate::context::TracedError;

/// The session's own CSRF token, from the header the panel sends. laravel lets a same-origin
/// request pass without it; this route spends money, so it doesn't.
#[middleware]
pub(crate) async fn forgery(request: Request, next: Next) -> laravel::Result<Response> {
    if crate::files::xsrf_matches(&request) {
        return Ok(next.run(request).await);
    }
    Err(laravel::http::middleware::TokenMismatch.into())
}

/// `POST /assistant/messages` (session API): an SSE stream of
/// [`AssistantEvent`](crate::wire::assistant::AssistantEvent)s. `404` on a panel without an
/// assistant and for someone who doesn't have it, `403` when theirs is off or paused, `409` for a
/// screen of another identity and while an answer is still running, `422` for a prompt out of
/// bounds, `429` past the hour's prompts, `503` when the provider can't be reached.
pub(crate) async fn messages(runtime: PanelRuntime, request: Request) -> Result<Response, TracedError> {
    let ctx = crate::http::context(&request)?;
    let trace_id = ctx.trace_id.clone();
    answer(runtime, ctx, request)
        .await
        .map(IntoResponse::into_response)
        .map_err(|error| TracedError { error, trace_id })
}

#[cfg(feature = "ai")]
use super::stream::answer;

#[cfg(not(feature = "ai"))]
#[expect(clippy::unused_async, reason = "the route awaits it with the `ai` feature")]
async fn answer(_: PanelRuntime, _: crate::AdminContext, _: Request) -> crate::BackroomResult<Response> {
    Err(crate::BackroomError::NotFound)
}
