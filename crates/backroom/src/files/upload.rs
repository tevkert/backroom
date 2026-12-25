//! `POST /uploads`: the multipart route on both API mounts. laravel never reads the
//! body: the handler takes the raw request and parses it with `multer` in one streaming pass,
//! and the session mount's CSRF check ([`upload_forgery`]) reads headers only.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use bytes::Bytes;
use futures::Stream;
use laravel::axum::extract::Request as HttpRequest;
use laravel::http::{HeaderValue, IntoResponse, Json, Next, Request, Response, StatusCode, header, middleware};
use serde_json::json;

use super::FORM_OVERHEAD;
use crate::PanelRuntime;
use crate::context::{AdminContext, BackroomError, BackroomResult, TracedError};

/// A text part's cap.
const TEXT_PART: u64 = 1024;

/// The largest form the route accepts: the largest `max_size` of any file field or action upload
/// input (including page owners' actions), plus the form's overhead (64 KiB). The route's
/// `LimitUploads`, `LimitBody` and `multer`'s stream cap are this one number.
pub(crate) fn form_limit(
    resources: &[Arc<dyn crate::resource::ErasedResource>],
    page_owners: &[Arc<dyn crate::resource::ErasedResource>],
) -> u64 {
    let fields = resources
        .iter()
        .flat_map(|res| res.fields().iter())
        .filter_map(|field| match &field.kind {
            crate::schema::FieldType::File(def) => Some(def.max_size),
            _ => None,
        });
    let inputs = resources.iter().chain(page_owners).flat_map(|res| {
        res.actions()
            .iter()
            .flat_map(|action| action.upload_inputs().into_iter().map(|(_, spec)| spec.def().max_size))
            .collect::<Vec<_>>()
    });
    fields.chain(inputs).max().unwrap_or(0).saturating_add(FORM_OVERHEAD)
}

/// The session mount's CSRF check for the upload route, run instead of laravel's
/// `PreventRequestForgery` (which may read a multipart body): a request passes with
/// `Sec-Fetch-Site: same-origin`, or with an `X-XSRF-TOKEN` header that decrypts to the session's
/// token. Anything else is `403` [`TokenMismatch`](laravel::http::middleware::TokenMismatch) (with
/// `X-CSRF-Error: token-mismatch`) before any byte of the body is read; a `_token` in the body is
/// never looked for.
#[middleware]
pub async fn upload_forgery(request: Request, next: Next) -> laravel::Result<Response> {
    if request.header("sec-fetch-site") == Some("same-origin") || xsrf_matches(&request) {
        return Ok(next.run(request).await);
    }
    Err(laravel::http::middleware::TokenMismatch.into())
}

/// Whether `X-XSRF-TOKEN` decrypts to the session's token (compared in constant time).
pub(crate) fn xsrf_matches(request: &Request) -> bool {
    let Some(session) = request.extension::<laravel::session::Session>() else {
        return false;
    };
    let Some(encrypted) = request.header("x-xsrf-token") else {
        return false;
    };
    let Ok(encrypter) = request.encrypter() else {
        return false;
    };
    laravel_http::cookie::decrypt_value("XSRF-TOKEN", encrypted, encrypter)
        .is_some_and(|token| constant_time_eq(token.as_bytes(), session.token().as_bytes()))
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0_u8, |diff, (x, y)| diff | (x ^ y)) == 0
}

/// Why a form part is refused before the file (`422`, no temporary file).
fn malformed(message: &str) -> BackroomError {
    BackroomError::Validation {
        message: format!("The upload form is malformed: {message}").into(),
        fields: std::collections::BTreeMap::new(),
    }
}

/// Whether a `multer` error means the body passed the route's cap: `multer`'s own size limit, or a
/// `Limited` body's `LengthLimitError` anywhere in its sources.
fn over_cap(error: &multer::Error) -> bool {
    match error {
        multer::Error::StreamSizeExceeded { .. } | multer::Error::FieldSizeExceeded { .. } => true,
        multer::Error::StreamReadFailed(source) => {
            let source: &(dyn std::error::Error + 'static) = source.as_ref().as_ref();
            std::iter::successors(Some(source), |&error| error.source())
                .any(<dyn std::error::Error>::is::<http_body_util::LengthLimitError>)
        }
        _ => false,
    }
}

/// What reading the form found wrong.
enum Fault {
    /// Past the route's cap: `413`.
    TooLarge,
    /// No ingress permit: `429` with `Retry-After: 1`, unaudited.
    Ingress,
    /// Any other answer.
    Error(BackroomError),
}

impl From<BackroomError> for Fault {
    fn from(error: BackroomError) -> Self {
        Self::Error(error)
    }
}

fn fault(error: &multer::Error) -> Fault {
    if over_cap(error) {
        Fault::TooLarge
    } else {
        Fault::Error(malformed(&error.to_string()))
    }
}

/// Reads the next part, which must be the text part `name`.
async fn text_part(multipart: &mut multer::Multipart<'static>, name: &str) -> Result<String, Fault> {
    let field = multipart
        .next_field()
        .await
        .map_err(|error| fault(&error))?
        .ok_or_else(|| Fault::Error(malformed(&format!("the `{name}` part is missing"))))?;
    if field.name() != Some(name) || field.file_name().is_some() {
        return Err(Fault::Error(malformed(&format!(
            "expected the text part `{name}` (send `resource`, then `field`, then the file part `file`)"
        ))));
    }
    field.text().await.map_err(|error| fault(&error))
}

/// The file part's bytes, ending with the form: when the part ends, the next part is read, and
/// any part after the file is an error (the end-of-form check).
fn file_bytes(
    field: multer::Field<'static>,
    multipart: multer::Multipart<'static>,
    too_large: Arc<AtomicBool>,
) -> impl Stream<Item = Result<Bytes, BackroomError>> + Send + Unpin {
    enum State {
        File(Box<(multer::Field<'static>, multer::Multipart<'static>)>),
        Done,
    }
    let flag = move |error: &multer::Error| match fault(error) {
        Fault::TooLarge => {
            too_large.store(true, Ordering::SeqCst);
            malformed("the form is larger than this route accepts")
        }
        Fault::Error(error) => error,
        Fault::Ingress => BackroomError::RateLimited,
    };
    Box::pin(futures::stream::unfold(
        (State::File(Box::new((field, multipart))), flag),
        |(state, flag)| async move {
            let State::File(parts) = state else {
                return None;
            };
            let (mut field, mut multipart) = *parts;
            match field.chunk().await {
                Ok(Some(chunk)) => Some((Ok(chunk), (State::File(Box::new((field, multipart))), flag))),
                Ok(None) => {
                    drop(field);
                    match multipart.next_field().await {
                        Ok(None) => None,
                        Ok(Some(_)) => Some((
                            Err(malformed("a part follows the file part; the file must come last")),
                            (State::Done, flag),
                        )),
                        Err(error) => {
                            let error = flag(&error);
                            Some((Err(error), (State::Done, flag)))
                        }
                    }
                }
                Err(error) => {
                    let error = flag(&error);
                    Some((Err(error), (State::Done, flag)))
                }
            }
        },
    ))
}

/// The `413` the route answers for a form past its cap, in backroom's envelope.
fn too_large_response(trace_id: &str) -> Response {
    let body = crate::wire::errors::UploadTooLarge {
        error: crate::wire::errors::UploadTooLargeDetail {
            code: "too_large",
            message: "The upload is larger than this route accepts.",
            key: "error.upload_too_large",
            params: crate::wire::errors::Params::new(),
            trace_id: trace_id.to_owned(),
        },
    };
    (StatusCode::PAYLOAD_TOO_LARGE, Json(body)).into_response()
}

/// `POST /uploads`: reads `resource` and `field`, authorizes, admits to ingress, then
/// streams the file part into `files::ingest`. Answers `201` with the receipt.
pub async fn upload(request: HttpRequest) -> Response {
    let Some(ctx) = request.extensions().get::<AdminContext>().cloned() else {
        return BackroomError::Unauthenticated.into_response();
    };
    let trace_id = ctx.trace_id.clone();
    let traced = |error: BackroomError| {
        TracedError {
            error,
            trace_id: trace_id.clone(),
        }
        .into_response()
    };
    let runtime = match ctx.runtime().await {
        Ok(runtime) => runtime,
        Err(error) => return traced(error),
    };
    match run(&runtime, &ctx, request).await {
        Ok(receipt) => {
            let mut response = (StatusCode::CREATED, Json(receipt)).into_response();
            no_store(&mut response);
            response
        }
        Err(Fault::TooLarge) => too_large_response(&trace_id),
        Err(Fault::Ingress) => {
            let mut response = traced(BackroomError::RateLimited);
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
            no_store(&mut response);
            response
        }
        Err(Fault::Error(error)) => {
            let mut response = traced(error);
            no_store(&mut response);
            response
        }
    }
}

fn no_store(response: &mut Response) {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
}

async fn run(rt: &PanelRuntime, ctx: &AdminContext, request: HttpRequest) -> Result<super::UploadReceipt, Fault> {
    let content_type = request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let boundary = multer::parse_boundary(&content_type)
        .map_err(|_| Fault::Error(malformed("send multipart/form-data with a boundary")))?;
    let limit = form_limit(rt.resources(), rt.page_owners());
    let constraints = multer::Constraints::new().size_limit(
        multer::SizeLimit::new()
            .whole_stream(limit)
            .for_field("resource", TEXT_PART)
            .for_field("field", TEXT_PART),
    );
    let body = request.into_body().into_data_stream();
    let mut multipart = multer::Multipart::with_constraints(body, boundary, constraints);
    let slug = text_part(&mut multipart, "resource").await?;
    let field = text_part(&mut multipart, "field").await?;
    let target = super::authorize(rt, ctx, &slug, &field).await?;
    let admission = super::admit(rt, &ctx.actor).map_err(|_| Fault::Ingress)?;
    let part = multipart
        .next_field()
        .await
        .map_err(|error| fault(&error))?
        .ok_or_else(|| Fault::Error(malformed("the file part `file` is missing")))?;
    if part.name() != Some("file") || part.file_name().is_none() {
        return Err(Fault::Error(malformed(
            "expected the file part `file` after `resource` and `field`",
        )));
    }
    let client_name = part.file_name().unwrap_or("file").to_owned();
    let too_large = Arc::new(AtomicBool::new(false));
    let bytes = file_bytes(part, multipart, Arc::clone(&too_large));
    match super::ingest(rt, ctx, admission, &target, &client_name, bytes).await {
        Ok(receipt) => Ok(receipt),
        Err(_) if too_large.load(Ordering::SeqCst) => Err(Fault::TooLarge),
        Err(error) => Err(Fault::Error(error)),
    }
}

// --- MCP's `uploads_create` -----------------------------------------------------------------

/// The `too_large` result's structured content: sizes, the limit and the HTTP route on
/// the panel's Bearer API (MCP clients authenticate to it with the same token). A panel
/// without a Bearer API has no `route`.
pub(crate) fn too_large(size: u64, limit: u64, exact: bool, route: Option<&str>, trace_id: &str) -> serde_json::Value {
    let mut error = json!({
        "code": "too_large",
        "message": match route {
            Some(_) => format!(
                "The file is {size} bytes; MCP carries at most {limit} inline. Use the HTTP route with the same token."
            ),
            None => format!("The file is {size} bytes; MCP carries at most {limit} inline."),
        },
        "size": size,
        "limit": limit,
        "exact": exact,
        "trace_id": trace_id,
    });
    if let Some(route) = route {
        error["route"] = json!(route);
    }
    json!({ "error": error })
}

/// The exact decoded size of standard, padded base64 `data`, from its length and padding, before
/// any decoding; `None` when it isn't standard base64.
pub(crate) fn decoded_len(data: &str) -> Option<u64> {
    let bytes = data.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    let padding = bytes.iter().rev().take_while(|&&b| b == b'=').count();
    if padding > 2 {
        return None;
    }
    let body = &bytes[..bytes.len() - padding];
    if !body
        .iter()
        .all(|&b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/')
    {
        return None;
    }
    u64::try_from(bytes.len() / 4 * 3 - padding).ok()
}

/// Whether the last quartet of `data` (already checked by [`decoded_len`]) decodes: only it can be
/// padded, so only its trailing bits can be non-canonical. Checked after the size (an oversized
/// upload stays `too_large`) and before the in-process transaction probe, so a bad
/// tail is `422` before that refusal.
pub(crate) fn canonical_tail(data: &str) -> bool {
    use base64::Engine as _;
    data.get(data.len().saturating_sub(4)..)
        .is_none_or(|last| last.is_empty() || base64::engine::general_purpose::STANDARD.decode(last).is_ok())
}

/// Decodes `data` (already checked by [`decoded_len`]) in 64 KiB pieces of base64, stopping at
/// `limit` decoded bytes: the temporary file never holds more.
pub(crate) fn decoded(data: String, limit: u64) -> impl Stream<Item = BackroomResult<Bytes>> + Send + Unpin {
    use base64::Engine as _;
    const PIECE: usize = 64 * 1024;
    let mut at = 0;
    let mut total: u64 = 0;
    futures::stream::poll_fn(move |_| {
        if at >= data.len() {
            return std::task::Poll::Ready(None);
        }
        let end = (at + PIECE).min(data.len());
        let piece = data.get(at..end).unwrap_or_default();
        let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(piece) else {
            at = data.len();
            return std::task::Poll::Ready(Some(Err(BackroomError::invalid_field(
                "file",
                "The file's data must be standard base64.",
            ))));
        };
        at = end;
        total = total.saturating_add(u64::try_from(decoded.len()).unwrap_or(u64::MAX));
        if total > limit {
            at = data.len();
            return std::task::Poll::Ready(Some(Err(BackroomError::invalid_field(
                "file",
                "The file is larger than MCP carries inline.",
            ))));
        }
        std::task::Poll::Ready(Some(Ok(Bytes::from(decoded))))
    })
}

#[cfg(test)]
mod tests {
    use base64::Engine as _;
    use futures::StreamExt as _;

    use super::{canonical_tail, decoded, decoded_len};

    #[test]
    fn the_decoded_size_comes_from_length_and_padding() {
        let encode = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
        for len in [0, 1, 2, 3, 4, 5, 1024, 1025] {
            assert_eq!(decoded_len(&encode(&vec![7; len])), Some(len as u64), "{len}");
        }
        for bad in ["abc", "a===", "ab=c", "a b=", "YQ-_"] {
            assert_eq!(decoded_len(bad), None, "{bad}");
        }
        for (data, canonical) in [
            ("", true),
            ("QQ==", true),
            ("QUI=", true),
            ("QR==", false),
            ("QUJ=", false),
        ] {
            assert_eq!(canonical_tail(data), canonical, "{data}");
        }
    }

    #[tokio::test]
    async fn decoding_stops_at_the_limit() {
        let data = base64::engine::general_purpose::STANDARD.encode(vec![1u8; 200_000]);
        let whole: Vec<_> = decoded(data.clone(), 200_000).collect().await;
        let total: usize = whole
            .iter()
            .map(|chunk| chunk.as_ref().map_or(0, |bytes| bytes.len()))
            .sum();
        assert_eq!(total, 200_000);
        assert!(whole.iter().all(Result::is_ok));
        let cut: Vec<_> = decoded(data, 100_000).collect().await;
        let written: usize = cut
            .iter()
            .filter_map(|chunk| chunk.as_ref().ok())
            .map(|bytes| bytes.len())
            .sum();
        assert!(written <= 100_000, "{written}");
        assert!(cut.last().is_some_and(Result::is_err));
    }
}
