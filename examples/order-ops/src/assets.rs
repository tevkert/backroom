//! The panel's own files, as its page links them, so the login page can start loading them while the
//! person signs in: they are `immutable`, and the panel then finds them in the browser's cache.

use std::sync::LazyLock;

use serde_json::Value;

/// The bundle's manifest, or `{}` when the app was built without one (`build.rs`).
const MANIFEST: &str = include_str!(concat!(env!("OUT_DIR"), "/distribution.json"));

/// The URLs the panel's page loads first. Each is empty when the bundle isn't built.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Assets {
    /// The entry script and the chunks it imports.
    pub modules: Vec<String>,
    /// `app.css`.
    pub stylesheet: Option<String>,
    /// The Latin face of the panel's font.
    pub font: Option<String>,
}

impl Assets {
    /// What `manifest` (a `distribution.json`) names, with the `?id=` the panel's page uses: any
    /// other URL would be downloaded again.
    fn read(manifest: &str) -> Self {
        let manifest: Value = serde_json::from_str(manifest).unwrap_or_default();
        let url = |path: &Value| {
            let file = manifest["files"]
                .as_array()?
                .iter()
                .find(|file| file["path"] == *path)?;
            let url = file["url"].as_str()?;
            Some(match file["cache"].as_str()? {
                "versioned" => format!("{url}?id={}", file["id"].as_str()?),
                _ => url.to_owned(),
            })
        };
        let entries = &manifest["entries"];
        let list = |name: &str| entries[name].as_array().into_iter().flatten();
        Self {
            modules: std::iter::once(&entries["script"])
                .chain(list("preload"))
                .filter_map(url)
                .collect(),
            stylesheet: url(&entries["stylesheet"]),
            font: list("fonts")
                .find(|font| font["script"] == "latin")
                .and_then(|font| url(&font["path"])),
        }
    }
}

/// The files of the bundle this binary embeds.
pub fn assets() -> &'static Assets {
    static ASSETS: LazyLock<Assets> = LazyLock::new(|| Assets::read(MANIFEST));
    &ASSETS
}

/// The login page's hints, all for the next page, so nothing here waits for them. A module needs the
/// page's `nonce` under the app's policy, as the panel's own script does.
pub fn hints(nonce: &str) -> String {
    let assets = assets();
    let mut html = String::new();
    for url in &assets.modules {
        html += &format!(r#"<link rel="modulepreload" href="{url}" nonce="{nonce}">"#);
    }
    if let Some(url) = &assets.stylesheet {
        html += &format!(r#"<link rel="prefetch" href="{url}" as="style">"#);
    }
    if let Some(url) = &assets.font {
        html += &format!(r#"<link rel="prefetch" href="{url}" as="font" type="font/woff2" crossorigin>"#);
    }
    html
}

#[cfg(test)]
mod tests {
    use super::Assets;

    #[test]
    fn a_missing_bundle_names_nothing() {
        assert_eq!(Assets::read("{}"), Assets::default());
        assert_eq!(Assets::read("not json"), Assets::default());
    }

    #[test]
    fn a_versioned_file_carries_its_id_and_a_hashed_chunk_does_not() {
        let manifest = r#"{
            "entries": {
                "script": "public/app/app.js",
                "preload": ["public/app/core-1.js"],
                "stylesheet": "public/app/app.css",
                "fonts": [
                    { "path": "public/app/c.woff2", "script": "cyrillic" },
                    { "path": "public/app/l.woff2", "script": "latin" }
                ]
            },
            "files": [
                { "path": "public/app/app.js", "url": "/v/app.js", "cache": "versioned", "id": "a1" },
                { "path": "public/app/core-1.js", "url": "/v/core-1.js", "cache": "immutable", "id": "b2" },
                { "path": "public/app/app.css", "url": "/v/app.css", "cache": "versioned", "id": "c3" },
                { "path": "public/app/l.woff2", "url": "/v/l.woff2", "cache": "versioned", "id": "d4" }
            ]
        }"#;
        assert_eq!(
            Assets::read(manifest),
            Assets {
                modules: vec!["/v/app.js?id=a1".to_owned(), "/v/core-1.js".to_owned()],
                stylesheet: Some("/v/app.css?id=c3".to_owned()),
                font: Some("/v/l.woff2?id=d4".to_owned()),
            }
        );
    }
}
