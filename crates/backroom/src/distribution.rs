//! The browser distribution's manifest, `distribution.json`: what one UI build produced, file by
//! file, with the hashes that prove a copy of it.
//!
//! `ui/scripts/dist.mjs` writes it beside the files (`ui/dist/`) and into the crate
//! (`dist/distribution.json`). Its JSON Schema (`ui/distribution.schema.json`) is generated from
//! these types by `backroom-contract`, and the writer validates against it, so the Rust types define
//! the format and Rust reads exactly what Node wrote. The generator reads it to find the kit's
//! authoring files.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The format this backroom reads and writes.
pub const FORMAT: u32 = 1;

/// The manifest's path in the crate's `dist/`.
pub const MANIFEST_PATH: &str = "distribution.json";

/// `distribution.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    /// The manifest's own format.
    #[cfg_attr(feature = "wire-contract", schemars(range(min = 1, max = 1)))]
    pub format: u32,
    /// Always `backroom-ui`.
    pub name: String,
    /// The backroom crate version the build belongs to.
    pub version: String,
    /// `sha256:` over the canonical manifest without this key (sorted keys, no whitespace).
    #[cfg_attr(feature = "wire-contract", schemars(pattern(r"^sha256:[0-9a-f]{64}$")))]
    pub digest: String,
    /// Where `public/` is served (`/vendor/backroom`). Fixed: the built files name it.
    pub asset_prefix: String,
    /// What the files expect of the server and of extensions.
    pub protocol: Protocol,
    /// The files with a purpose, by manifest path.
    pub entries: Entries,
    /// Every file under `public/`, `authoring/` and `embed/`, sorted by path.
    pub files: Vec<FileEntry>,
}

/// What the files expect of the server and of extensions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Protocol {
    /// `sha256:` over the wire contract bundle the SPA was built against.
    #[cfg_attr(feature = "wire-contract", schemars(pattern(r"^sha256:[0-9a-f]{64}$")))]
    pub contract: String,
    /// The id of the `<script type="application/json">` the SPA reads its bootstrap from.
    pub bootstrap_element: String,
    /// The extension ABI the kit speaks.
    pub kit_abi: u32,
    /// Each kit module's value exports, by manifest path.
    pub modules: BTreeMap<String, Vec<String>>,
}

/// The files with a purpose, by manifest path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Entries {
    /// The SPA's module.
    pub script: String,
    /// The chunks `script` loads up front (its static imports, and theirs), by manifest path: a
    /// shell may `modulepreload` them so they download beside it rather than after it.
    pub preload: Vec<String>,
    /// The SPA's stylesheet.
    pub stylesheet: String,
    /// The webfonts the shell preloads.
    pub fonts: Vec<Font>,
    /// The extension kit extensions import.
    pub kit: String,
    /// The kit's jsdom harness for extension tests.
    pub harness: String,
    /// The kit's TypeScript declarations.
    pub declarations: Vec<String>,
    /// The shell's inline scripts and the example shell.
    pub snippets: Snippets,
    /// The English catalog, the key set a translation covers.
    pub catalog: String,
    /// The distribution checker.
    pub checker: String,
    /// The licenses of the third-party code, styles and fonts the files carry.
    pub notices: Notices,
}

/// The third-party notices: one public text file with a section per component.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Notices {
    /// The file's manifest path.
    pub path: String,
    /// The components it covers, in its order: each has a section headed
    /// `<name> <version> (<license>)`.
    pub components: Vec<NoticeComponent>,
}

/// A third-party component of the distribution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NoticeComponent {
    /// Its package name (`react`, `@tanstack/react-table`) or, for a font, its family (`Inter`).
    pub name: String,
    /// Its version.
    pub version: String,
    /// Its license, as an SPDX expression.
    pub license: String,
    /// The SHA-256, in hex, of its license text as its section holds it.
    #[cfg_attr(feature = "wire-contract", schemars(pattern(r"^[0-9a-f]{64}$")))]
    pub sha256: String,
}

/// A webfont the shell preloads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Font {
    /// Its manifest path.
    pub path: String,
    /// The script it covers.
    pub script: FontScript,
}

/// The script a webfont covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub enum FontScript {
    /// Preloaded on every page.
    Latin,
    /// Preloaded on pages in a Cyrillic language.
    Cyrillic,
}

/// The shell's inline scripts and the example shell.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Snippets {
    /// Applies the saved theme before the first paint.
    pub theme: String,
    /// Starts the first schema request while `app.js` loads.
    pub schema_prefetch: String,
    /// A complete shell with placeholders for the ids and the nonce.
    pub shell_example: String,
}

/// One file of the distribution, by what it is for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(
    tag = "role",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum FileEntry {
    /// Served under the asset prefix.
    Public {
        /// Its manifest path, under `public/`.
        path: String,
        /// Where it is served: the prefix and its path below `public/`.
        url: String,
        /// The `Content-Type` it is served with.
        content_type: String,
        /// How it is cached.
        cache: CacheRule,
        /// Its size in bytes.
        size: u64,
        /// Its SHA-256, in hex.
        #[cfg_attr(feature = "wire-contract", schemars(pattern(r"^[0-9a-f]{64}$")))]
        sha256: String,
        /// `?id=` and its identity ETag: the first 16 hex digits of `sha256`.
        #[cfg_attr(feature = "wire-contract", schemars(pattern(r"^[0-9a-f]{16}$")))]
        id: String,
        /// Its precompressed representations.
        encodings: Vec<EncodingEntry>,
    },
    /// For extension authors' tooling; never served.
    Authoring {
        /// Its manifest path, under `authoring/`.
        path: String,
        /// Its size in bytes.
        size: u64,
        /// Its SHA-256, in hex.
        #[cfg_attr(feature = "wire-contract", schemars(pattern(r"^[0-9a-f]{64}$")))]
        sha256: String,
        /// The first 16 hex digits of `sha256`.
        #[cfg_attr(feature = "wire-contract", schemars(pattern(r"^[0-9a-f]{16}$")))]
        id: String,
    },
    /// For a server that renders the shell itself; never served as a file.
    Embedding {
        /// Its manifest path, under `embed/`.
        path: String,
        /// Its size in bytes.
        size: u64,
        /// Its SHA-256, in hex.
        #[cfg_attr(feature = "wire-contract", schemars(pattern(r"^[0-9a-f]{64}$")))]
        sha256: String,
        /// The first 16 hex digits of `sha256`.
        #[cfg_attr(feature = "wire-contract", schemars(pattern(r"^[0-9a-f]{16}$")))]
        id: String,
        /// For an inline script: the CSP source that allows exactly its bytes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(
            feature = "wire-contract",
            schemars(with = "String", pattern(r"^sha256-[A-Za-z0-9+/]{43}=$"))
        )]
        csp_hash: Option<String>,
    },
}

/// How a public file is cached.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub enum CacheRule {
    /// `immutable` for a year when `?id=` is the file's, revalidated otherwise.
    Versioned,
    /// Always revalidated (`public, no-cache`); never versioned.
    Revalidate,
    /// `immutable` for a year whatever the query: a chunk the SPA imports by a name that holds a
    /// hash of its content, so a changed file always has another name.
    Immutable,
}

/// A precompressed representation of a public file, its sibling on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EncodingEntry {
    /// The `Content-Encoding` it is served with.
    pub coding: Coding,
    /// Its manifest path: the file's path and `.br` or `.gz`.
    pub path: String,
    /// Its size in bytes.
    pub size: u64,
    /// Its SHA-256, in hex.
    #[cfg_attr(feature = "wire-contract", schemars(pattern(r"^[0-9a-f]{64}$")))]
    pub sha256: String,
    /// Its ETag: the first 16 hex digits of `sha256`.
    #[cfg_attr(feature = "wire-contract", schemars(pattern(r"^[0-9a-f]{16}$")))]
    pub id: String,
}

/// A `Content-Encoding`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub enum Coding {
    /// Brotli.
    #[serde(rename = "br")]
    Br,
    /// Gzip.
    #[serde(rename = "gzip")]
    Gzip,
}

/// Where a `public/` or `authoring/` file sits in the crate's `dist/`: its path below that
/// directory. Embedding files aren't in `dist/`.
pub fn crate_path(path: &str) -> Option<&str> {
    path.strip_prefix("public/").or_else(|| path.strip_prefix("authoring/"))
}

/// The embedded manifest's public files under `app/` whose cache rule is [`CacheRule::Immutable`],
/// by their name there. Read once.
pub(crate) fn immutable_app_files() -> &'static std::collections::HashSet<String> {
    static FILES: std::sync::OnceLock<std::collections::HashSet<String>> = std::sync::OnceLock::new();
    FILES.get_or_init(|| {
        embedded()
            .map(|manifest| {
                manifest
                    .files
                    .into_iter()
                    .filter_map(|file| match file {
                        FileEntry::Public {
                            path,
                            cache: CacheRule::Immutable,
                            ..
                        } => path.strip_prefix("public/app/").map(str::to_owned),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default()
    })
}

/// The embedded manifest's `entries.preload`, by name under `app/`. Read once.
pub(crate) fn preload_app_files() -> &'static [String] {
    static FILES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    FILES.get_or_init(|| {
        embedded()
            .map(|manifest| {
                manifest
                    .entries
                    .preload
                    .iter()
                    .filter_map(|path| path.strip_prefix("public/app/").map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    })
}

/// The manifest embedded in the crate, if the bundle is built and its format is one this backroom
/// reads.
pub fn embedded() -> Option<Manifest> {
    let dist = crate::http::spa::dist();
    let bytes = dist.get(MANIFEST_PATH)?;
    let manifest: Manifest = serde_json::from_slice(bytes).ok()?;
    (manifest.format == FORMAT).then_some(manifest)
}
