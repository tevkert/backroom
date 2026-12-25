//! A strict Content Security Policy on every HTML page: scripts and inline styles only with this
//! request's nonce. backroom's SPA shell puts the nonce on its own script, on every extension
//! module it loads and on its inline styles; the login page puts it on its style.

use laravel::http::{Next, Request, Response, middleware};
use laravel::view;

/// The policy, for a nonce. `blob:` images are the SPA's preview of an image picked for upload:
/// keep it in a copy of this policy for any app with an image field. `data:` images are the SPA's
/// own icons. Nothing may frame a page, and no page frames anything.
pub fn policy(nonce: &str) -> String {
    format!(
        "default-src 'self'; script-src 'nonce-{nonce}'; style-src 'self' 'nonce-{nonce}'; img-src 'self' data: blob:; \
         font-src 'self'; connect-src 'self'; object-src 'none'; frame-src 'none'; base-uri 'none'; \
         form-action 'self'; frame-ancestors 'none'"
    )
}

/// Sets [`policy`] on every `text/html` response, replacing the one the SPA shell sends (which
/// only forbids framing). Any other response keeps its own: a stored file is answered with a
/// sandboxing policy of its own, and JSON needs none.
#[middleware]
pub async fn strict_policy(request: Request, next: Next) -> Response {
    let nonce = laravel::str::random(32);
    view::use_csp_nonce(&nonce);
    let response = next.run(request).await;
    let html = response
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.trim_start().to_ascii_lowercase().starts_with("text/html"));
    if html {
        response.with_header("content-security-policy", policy(&nonce))
    } else {
        response
    }
}
