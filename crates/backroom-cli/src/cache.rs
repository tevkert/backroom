//! The schema cache: `~/.cache/<cli name>/<sha256(url + "\n" + api_base + "\n" + sha256(token))>.json`
//! for the whole manifest, with `"\n" + route` hashed too for a part of it read alone; revalidated
//! with the server's `ETag` (`If-None-Match` → `304` reuses it).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::Brand;
use crate::config::cache_dir;

/// The whole manifest's route.
pub const MANIFEST: &str = "/schema";

/// A cached manifest, or a cached part of one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CachedSchema {
    /// The server's `ETag`.
    pub etag: String,
    /// The manifest, or the part.
    pub schema: Value,
}

fn sha256(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

/// The cache file for a connection: the panel URL, the API base it calls and the token (hashed
/// before it touches the path), and the route it reads (`/schema`, or a part's own).
pub fn path(brand: &Brand, url: &str, api_base: &str, token: &str, route: &str) -> PathBuf {
    let mut key = format!("{url}\n{api_base}\n{}", sha256(token));
    if route != MANIFEST {
        key.push('\n');
        key.push_str(route);
    }
    cache_dir(brand).join(format!("{}.json", sha256(&key)))
}

/// The cached schema, if any.
pub fn load(brand: &Brand, url: &str, api_base: &str, token: &str, route: &str) -> Option<CachedSchema> {
    let text = std::fs::read_to_string(path(brand, url, api_base, token, route)).ok()?;
    serde_json::from_str(&text).ok()
}

/// Stores the schema (best effort: a cache failure never fails the command).
pub fn store(brand: &Brand, url: &str, api_base: &str, token: &str, route: &str, cached: &CachedSchema) {
    let path = path(brand, url, api_base, token, route);
    if let Some(dir) = path.parent()
        && std::fs::create_dir_all(dir).is_ok()
        && let Ok(text) = serde_json::to_string(cached)
    {
        let _ = std::fs::write(path, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "https://app.example.com";
    const BASE: &str = "https://app.example.com/api/admin/v2";

    #[test]
    fn cache_paths_never_contain_the_token() {
        let file = path(&Brand::backroom(), URL, BASE, "bkrm_secret", MANIFEST);
        let name = file.file_name().unwrap().to_string_lossy().into_owned();
        assert!(!name.contains("secret"));
        assert_eq!(name.len(), 64 + ".json".len());
        assert_ne!(file, path(&Brand::backroom(), URL, BASE, "bkrm_other", MANIFEST));
    }

    #[test]
    fn two_mounts_on_one_url_keep_their_own_manifests() {
        assert_ne!(
            path(&Brand::backroom(), URL, BASE, "bkrm_secret", MANIFEST),
            path(
                &Brand::backroom(),
                URL,
                "https://app.example.com/api/ops/v2",
                "bkrm_secret",
                MANIFEST
            )
        );
    }

    #[test]
    fn each_part_of_the_schema_has_its_own_file() {
        let file = |route| path(&Brand::backroom(), URL, BASE, "bkrm_secret", route);
        let routes = [
            MANIFEST,
            "/schema/index",
            "/schema/resources/orders",
            "/schema/pages/orders",
        ];
        for (at, route) in routes.iter().enumerate() {
            for other in &routes[at + 1..] {
                assert_ne!(file(route), file(other), "{route} {other}");
            }
        }
    }
}
