//! The browser distribution's tests share: the built manifest, the app shapes, and a base path
//! with the app's own files under `public/vendor/backroom/`.

use std::path::Path;

use backroom::__wire::distribution::{FileEntry, Manifest};
use backroom::prelude::*;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;
use sha2::Digest;

use crate::common;

pub const PREFIX: &str = "/vendor/backroom";

/// The crate's directory, where `dist/` and `dist-compressed/` are.
pub fn crate_dir() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// The built distribution's manifest, as the crate embeds it.
pub fn manifest() -> Manifest {
    let path = crate_dir().join("dist/distribution.json");
    let bytes = std::fs::read(&path).unwrap_or_else(|_| {
        panic!(
            "{} is missing: run `cd ui && npm ci && npm run build` before these tests",
            path.display()
        )
    });
    serde_json::from_slice(&bytes).expect("dist/distribution.json parses into the manifest type")
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(sha2::Sha256::digest(bytes))
}

/// The public files: `(url, file)`.
pub fn public_files(manifest: &Manifest) -> Vec<(String, FileEntry)> {
    manifest
        .files
        .iter()
        .filter_map(|file| match file {
            FileEntry::Public { url, .. } => Some((url.clone(), file.clone())),
            _ => None,
        })
        .collect()
}

/// The app's own kit, in its `public/vendor/backroom/kit/v1/`.
pub const OVERRIDE_KIT: &str = "/* the app's own kit */ export const own = 1\n";
/// The app's own file in `public/vendor/backroom/`.
pub const OVERRIDE_TXT: &str = "the app's own file\n";

/// A base path whose `public/vendor/backroom/` holds `x.txt` and a kit, under the test target's
/// temporary directory. Written once per process, and safely while other test processes write it.
pub fn override_base() -> String {
    static BASE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    BASE.get_or_init(|| {
        let base = Path::new(env!("CARGO_TARGET_TMPDIR")).join("m52-overrides");
        common::files::shared_files(
            &base,
            &[
                ("public/vendor/backroom/x.txt", OVERRIDE_TXT),
                ("public/vendor/backroom/kit/v1/kit.js", OVERRIDE_KIT),
            ],
        );
        base.to_str().expect("a UTF-8 path").to_owned()
    })
    .clone()
}

/// `builder` as production runs it (`APP_DEBUG=false`: embedded bytes, precompressed siblings),
/// with the override directory or without it.
pub fn production(builder: ApplicationBuilder, overrides: bool) -> Application {
    if overrides {
        let base = override_base();
        builder
            .with_envs([("APP_DEBUG", "false"), ("APP_BASE_PATH", base.as_str())])
            .create()
    } else {
        builder.with_envs([("APP_DEBUG", "false")]).create()
    }
}

/// A headless panel with the id `ops`.
pub fn ops() -> BackroomPanel {
    BackroomPanel::new("Ops").id("ops").no_web().admin_roles(["admin"])
}

/// The app shapes whose public paths differ.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// One panel at `/admin`.
    Web,
    /// One panel at `/`: its shell is the root fallback.
    Root,
    /// `/admin` beside a headless panel.
    Mixed,
    /// Only headless panels: no browser route at all.
    Headless,
}

impl Shape {
    pub fn serves_the_browser(self) -> bool {
        self != Self::Headless
    }
}

pub fn web() -> ApplicationBuilder {
    common::configure()
}

pub fn root() -> ApplicationBuilder {
    common::configure_panels(vec![common::panel().web_path("/")])
}

pub fn mixed_web_first() -> ApplicationBuilder {
    common::configure_panels(vec![common::panel(), ops()])
}

pub fn mixed_ops_first() -> ApplicationBuilder {
    common::configure_panels(vec![ops(), common::panel()])
}

pub fn headless() -> ApplicationBuilder {
    common::configure_panels(vec![BackroomPanel::new("Main").no_web().admin_roles(["admin"])])
}
