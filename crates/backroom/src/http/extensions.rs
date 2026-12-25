//! `GET` / `HEAD /vendor/backroom/ext/{panel}/{ext}/{*path}`, an extension's embedded
//! modules and stylesheets. Registered per panel (the panel id is a literal segment) outside every
//! middleware group: no session, no cookies, no CSRF, like `/vendor/backroom/app`.
//!
//! Only `.js` / `.mjs` / `.css` files of an extension registered on this panel, at a plain path, are
//! served, with a fixed MIME type and `nosniff`. Any embedded file of those types is served, so an
//! entry's relative imports resolve. `?id=<hash>` matching the file is cached immutably; anything
//! else revalidates (`public, no-cache` with a strong ETag), so a deploy never pairs a new entry with
//! a stale helper.

use laravel::http::{HeaderValue, IntoResponse, Method, Response, StatusCode, header};
use laravel::routing::Params;

use super::spa::{cached_embedded_hash, if_none_match_matches};
use crate::PanelRuntime;
use crate::extension::{self, Extension};

/// The route's path for panel `panel`.
pub(crate) fn route_path(panel: &str) -> String {
    format!("{}/ext/{panel}/{{ext}}/{{*path}}", super::ASSET_PREFIX)
}

/// The content type of a servable extension file, or `None` for any other file.
fn content_type(path: &str) -> Option<&'static str> {
    if extension::is_module(path) {
        Some("text/javascript; charset=utf-8")
    } else if path.ends_with(".css") {
        Some("text/css; charset=utf-8")
    } else {
        None
    }
}

/// `file`'s `?id=` hash, cached per compiled-in byte slice (its address and length): two apps in
/// one process may embed different files under the same panel, extension and path.
fn file_hash(bytes: &'static [u8]) -> String {
    cached_embedded_hash(&format!("ext:{:p}:{}", bytes.as_ptr(), bytes.len()), bytes)
}

/// The versioned URL of extension file `path` on `panel` (module tags and `host.stylesheets`), or
/// `None` when the file isn't embedded (boot refuses that for declared files).
pub(crate) fn file_url(panel: &str, extension: &Extension, path: &str) -> Option<String> {
    let bytes = extension.file(path)?;
    let hash = file_hash(bytes);
    Some(format!(
        "{}/ext/{panel}/{}/{path}?id={hash}",
        super::ASSET_PREFIX,
        extension.id()
    ))
}

/// Serves an extension file.
pub async fn asset(
    Params((ext, path)): Params<(String, String)>,
    runtime: PanelRuntime,
    super::Unread(request): super::Unread,
) -> Response {
    // The parameter is decoded: `%2e%2e` is `..` here, and the plain-path rule refuses it.
    if extension::path_problem(&path).is_some() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(content_type) = content_type(&path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(extension) = runtime.extension(&ext) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(bytes) = extension.file(&path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let hash = file_hash(bytes);
    let etag_value = format!("\"{hash}\"");
    let etag = HeaderValue::from_str(&etag_value).expect("a hex ETag is a valid header");
    let versioned = request
        .uri()
        .query()
        .is_some_and(|query| query.split('&').any(|pair| pair == format!("id={hash}")));
    let cache_control = if versioned {
        "public, max-age=31536000, immutable"
    } else {
        "public, no-cache"
    };
    let fresh = request
        .headers()
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .any(|value| if_none_match_matches(value.as_bytes(), etag_value.as_bytes()));
    let mut response = if fresh {
        StatusCode::NOT_MODIFIED.into_response()
    } else if *request.method() == Method::HEAD {
        StatusCode::OK.into_response()
    } else {
        bytes::Bytes::from_static(bytes).into_response()
    };
    let headers = response.headers_mut();
    if !fresh {
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
        headers.insert(header::CONTENT_LENGTH, HeaderValue::from(bytes.len()));
    }
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(header::ETAG, etag);
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache_control));
    response
}

/// What the shell carries for `runtime`'s extensions: each eager entry module's versioned URL, in
/// registration order (extensions, then modules), and `bootstrap.extensions` (`None` without
/// extensions, so the key is absent). `elements` lists every declared tag, of every kind, so the
/// SPA knows which tags to wait for; lazy entry modules are only in `lazy`, for the SPA to load when
/// a form needs one.
pub(crate) fn shell(runtime: &PanelRuntime) -> (Vec<String>, Option<Vec<crate::wire::bootstrap::ExtensionBoot>>) {
    let panel = runtime.id();
    let extensions = runtime.extensions();
    if extensions.is_empty() {
        return (Vec::new(), None);
    }
    let modules = extensions
        .iter()
        .flat_map(|extension| {
            extension
                .modules
                .iter()
                .filter_map(move |module| file_url(panel, extension, module))
        })
        .collect();
    let bootstrap = extensions
        .iter()
        .map(|extension| crate::wire::bootstrap::ExtensionBoot {
            id: extension.id().to_owned(),
            elements: extension.tags.iter().map(|declared| declared.tag.clone()).collect(),
            stylesheets: extension
                .stylesheets
                .iter()
                .filter_map(|sheet| file_url(panel, extension, sheet))
                .collect(),
            lazy: (!extension.lazy_modules.is_empty()).then(|| {
                extension
                    .lazy_modules
                    .iter()
                    .filter_map(|lazy| {
                        Some(crate::wire::bootstrap::LazyModuleBoot {
                            url: file_url(panel, extension, &lazy.path)?,
                            elements: lazy.tags.clone(),
                        })
                    })
                    .collect()
            }),
            lazy_only: extension.modules.is_empty(),
        })
        .collect();
    (modules, Some(bootstrap))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same panel, extension and path with other bytes gets its own hash.
    #[test]
    fn the_hash_follows_the_bytes_not_the_name() {
        let one = Extension::new("ext", laravel::embed!("tests/m32_ext"))
            .abi(1)
            .module("a.js");
        let two = Extension::new("ext", laravel::embed!("tests/m32_ext_v2"))
            .abi(1)
            .module("a.js");
        let first = file_url("main", &one, "a.js").expect("embedded");
        let second = file_url("main", &two, "a.js").expect("embedded");
        assert_ne!(first, second);
        assert_eq!(
            file_url("main", &one, "a.js").as_deref(),
            Some(first.as_str()),
            "stable"
        );
    }
}
