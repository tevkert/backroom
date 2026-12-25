//! `GET /vendor/backroom/kit/v1/kit.js`: the extension kit every element imports. Its path is the
//! contract (ABI 1), so it is never versioned with `?id=`: an import of the plain path and of a
//! hashed one would be two modules. The ETag makes revalidation a `304`.

use laravel::http::Response;

use super::spa::{BuiltDir, serve_built};

const KIT: BuiltDir = BuiltDir {
    dir: "kit/v1",
    versioned: false,
    cache_control: "public, no-cache",
    nosniff: true,
};

/// The kit's module, with the SPA assets' override, debug-disk and compression rules; `404` when
/// the kit isn't built.
pub async fn kit(super::Unread(request): super::Unread) -> Response {
    serve_built(&KIT, "kit.js", &request)
}
