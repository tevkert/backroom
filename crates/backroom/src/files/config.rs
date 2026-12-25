//! File fields' definitions: what a field accepts ([`Accept`]), the resolved
//! field ([`FileDef`]), and the panel's upload settings ([`Uploads`]).

#![allow(non_upper_case_globals)]

use std::time::Duration;

use serde::{Deserialize, Serialize};

/// One kibibyte (1,024 bytes).
pub const KiB: u64 = 1024;
/// One mebibyte (1,024 KiB).
pub const MiB: u64 = 1024 * KiB;
/// One gibibyte (1,024 MiB).
pub const GiB: u64 = 1024 * MiB;

/// The default `max_size` of a file field.
pub const DEFAULT_MAX_SIZE: u64 = 10 * MiB;
/// The largest `max_size` a file field may declare.
pub const LARGEST_MAX_SIZE: u64 = 2 * GiB;
/// What a multipart form adds to its file: the text parts and the part headers.
pub const FORM_OVERHEAD: u64 = 64 * KiB;

/// Text extensions that are never accepted, whatever a field declares.
const REFUSED_TEXT: &[&str] = &["html", "htm", "xhtml", "svg", "xml", "js", "mjs", "css"];

/// The four raster images every surface may show inline.
pub(crate) const INLINE_TYPES: &[&str] = &["image/png", "image/jpeg", "image/gif", "image/webp"];

/// The recorded type of an accepted text file.
pub(crate) const TEXT_TYPE: &str = "text/plain; charset=utf-8";

/// The recorded type of a ZIP archive.
pub(crate) const ZIP_TYPE: &str = "application/zip";

/// The content type of an Excel workbook (`.xlsx`): what an upload of one is recorded as, and
/// what an action passes to `stage_artifact` for a workbook it made.
pub const XLSX_TYPE: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";

/// What a file field accepts: a closed, typed set. Each entry names the type backroom
/// records and the extension of the stored key; the upload's first 8 KiB are classified by
/// signature, never trusted from the client.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Accept(Kind);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "extensions", rename_all = "snake_case")]
enum Kind {
    Images,
    Pdf,
    Text(Vec<String>),
    Zip,
    Xlsx,
}

impl Accept {
    /// PNG, JPEG, GIF or WebP, by signature.
    pub const IMAGES: Self = Self(Kind::Images);
    /// PDF (`%PDF-` at offset 0).
    pub const PDF: Self = Self(Kind::Pdf);
    /// A ZIP archive: `PK\x03\x04` (or an empty archive's `PK\x05\x06`) at offset 0
    /// and the client's extension `.zip`. backroom never unpacks it.
    pub const ZIP: Self = Self(Kind::Zip);
    /// An Excel workbook: a ZIP with the client's extension `.xlsx` whose central
    /// directory names `[Content_Types].xml` and an `xl/` entry. backroom never inflates it.
    pub const XLSX: Self = Self(Kind::Xlsx);

    /// UTF-8 text with one of `extensions` (case-folded, `[a-z0-9]{1,8}`, never a markup or script
    /// extension): no signature may match, and the whole file must be valid UTF-8 without a NUL.
    pub fn text<S: Into<String>>(extensions: impl IntoIterator<Item = S>) -> Self {
        Self(Kind::Text(
            extensions
                .into_iter()
                .map(|ext| ext.into().to_ascii_lowercase())
                .collect(),
        ))
    }

    /// Why this entry can't be declared, if it can't.
    pub(crate) fn problem(&self) -> Option<String> {
        let Kind::Text(extensions) = &self.0 else {
            return None;
        };
        if extensions.is_empty() {
            return Some("`Accept::text` needs at least one extension".to_owned());
        }
        extensions.iter().find_map(|ext| {
            if !valid_extension(ext) {
                Some(format!("`Accept::text` extension `{ext}` must match [a-z0-9]{{1,8}}"))
            } else if REFUSED_TEXT.contains(&ext.as_str()) {
                Some(format!(
                    "`Accept::text` can't accept `{ext}`: markup and script files are never accepted"
                ))
            } else {
                None
            }
        })
    }

    /// The `(recorded type, key extension)` pairs this entry accepts.
    pub(crate) fn types(&self) -> Vec<(&'static str, String)> {
        match &self.0 {
            Kind::Images => vec![
                ("image/png", "png".to_owned()),
                ("image/jpeg", "jpg".to_owned()),
                ("image/gif", "gif".to_owned()),
                ("image/webp", "webp".to_owned()),
            ],
            Kind::Pdf => vec![("application/pdf", "pdf".to_owned())],
            Kind::Text(extensions) => extensions.iter().map(|ext| (TEXT_TYPE, ext.clone())).collect(),
            Kind::Zip => vec![(ZIP_TYPE, "zip".to_owned())],
            Kind::Xlsx => vec![(XLSX_TYPE, "xlsx".to_owned())],
        }
    }

    /// The text extensions, for a `text` entry.
    pub(crate) fn text_extensions(&self) -> &[String] {
        match &self.0 {
            Kind::Text(extensions) => extensions,
            _ => &[],
        }
    }

    /// A short human name, for error messages.
    fn describe(&self) -> String {
        match &self.0 {
            Kind::Images => "a PNG, JPEG, GIF or WebP image".to_owned(),
            Kind::Pdf => "a PDF".to_owned(),
            Kind::Text(extensions) => {
                let list: Vec<String> = extensions.iter().map(|ext| format!(".{ext}")).collect();
                format!("a UTF-8 text file ({})", list.join(", "))
            }
            Kind::Zip => "a ZIP archive (.zip)".to_owned(),
            Kind::Xlsx => "an Excel workbook (.xlsx)".to_owned(),
        }
    }
}

/// `[a-z0-9]{1,8}`.
pub(crate) fn valid_extension(ext: &str) -> bool {
    (1..=8).contains(&ext.len()) && ext.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// One `Accept` or a list of them, for `.file(..)`.
pub trait IntoAccepts {
    /// The entries.
    fn into_accepts(self) -> Vec<Accept>;
}

impl IntoAccepts for Accept {
    fn into_accepts(self) -> Vec<Accept> {
        vec![self]
    }
}

impl<const N: usize> IntoAccepts for [Accept; N] {
    fn into_accepts(self) -> Vec<Accept> {
        self.into()
    }
}

impl IntoAccepts for Vec<Accept> {
    fn into_accepts(self) -> Vec<Accept> {
        self
    }
}

/// A file field's definition (`FieldType::File`), from `.file(..)` / `.image()` and their
/// settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct FileDef {
    /// Shown as a picture (`.image()`).
    pub image: bool,
    /// What it accepts.
    pub accept: Vec<Accept>,
    /// The disk's name; `None` is the panel's upload disk (`uploads(|u| u.disk(..))`, else laravel's
    /// default disk), resolved by the runtime.
    pub disk: Option<String>,
    /// The key's directory under the managed namespace (`""`: none).
    pub directory: String,
    /// The largest file, in bytes.
    pub max_size: u64,
    /// Replies carry the store's own URL (images on a disk with a public origin only).
    pub public: bool,
    /// `.public_across_tenants()`, a public field on a tenant-bound resource.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub public_across_tenants: bool,
    /// backroom never deletes this field's replaced or cleared files.
    pub keep: bool,
}

impl FileDef {
    /// A file field accepting `accept`.
    pub fn new(accept: impl IntoAccepts) -> Self {
        Self {
            image: false,
            accept: accept.into_accepts(),
            disk: None,
            directory: String::new(),
            max_size: DEFAULT_MAX_SIZE,
            public: false,
            public_across_tenants: false,
            keep: false,
        }
    }

    /// An image field: PNG, JPEG, GIF or WebP, shown as a picture.
    pub fn image() -> Self {
        Self {
            image: true,
            ..Self::new(Accept::IMAGES)
        }
    }

    /// Every `(recorded type, extension)` pair the field accepts, without duplicates.
    pub(crate) fn types(&self) -> Vec<(&'static str, String)> {
        let mut types: Vec<(&'static str, String)> = Vec::new();
        for pair in self.accept.iter().flat_map(Accept::types) {
            if !types.contains(&pair) {
                types.push(pair);
            }
        }
        types
    }

    /// The accepted text extensions.
    pub(crate) fn text_extensions(&self) -> Vec<&str> {
        self.accept
            .iter()
            .flat_map(Accept::text_extensions)
            .map(String::as_str)
            .collect()
    }

    /// What the field accepts, for an error message ("a PNG, JPEG, GIF or WebP image").
    pub(crate) fn describe(&self) -> String {
        let parts: Vec<String> = self.accept.iter().map(Accept::describe).collect();
        parts.join(" or ")
    }

    /// `x-admin.file`: `{ image, accept: [MIME], extensions: [ext], max_size, public }`.
    pub(crate) fn admin_json(&self) -> serde_json::Value {
        serde_json::to_value(self.admin_hints()).unwrap()
    }
    pub(crate) fn admin_hints(&self) -> crate::wire::manifest::FileHints {
        let types = self.types();
        let mut mimes: Vec<&str> = Vec::new();
        for (mime, _) in &types {
            let mime = if *mime == TEXT_TYPE { "text/plain" } else { mime };
            if !mimes.contains(&mime) {
                mimes.push(mime);
            }
        }
        crate::wire::manifest::FileHints {
            image: self.image,
            accept: mimes.into_iter().map(str::to_owned).collect(),
            extensions: types.into_iter().map(|(_, ext)| ext).collect(),
            max_size: self.max_size,
            public: self.public,
        }
    }

    /// The field's read schema: `null` for an empty column whatever the column's nullability.
    pub(crate) fn read_schema() -> serde_json::Value {
        serde_json::json!({
            "type": ["object", "null"],
            "properties": {
                "name": { "type": "string" },
                "type": { "type": "string" },
                "size": { "type": ["integer", "null"] },
                "version": { "type": "string" },
                "url": { "type": "string" },
            },
            "required": ["name", "type", "version"],
        })
    }

    /// The field's write schema: `{ upload }` only (`null` is added for nullable fields).
    pub(crate) fn write_schema() -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "upload": { "type": "string", "pattern": super::TOKEN_PATTERN },
            },
            "required": ["upload"],
            "additionalProperties": false,
        })
    }

    /// Why this definition can't boot, apart from destinations, if it can't.
    pub(crate) fn problem(&self) -> Option<String> {
        if self.accept.is_empty() {
            return Some(
                "`.file(..)` needs at least one `Accept`: say what it accepts; there is no 'anything' default"
                    .to_owned(),
            );
        }
        if let Some(problem) = self.accept.iter().find_map(Accept::problem) {
            return Some(problem);
        }
        if self.image && self.accept != [Accept::IMAGES] {
            return Some("`.image()` and `.file(..)` contradict each other; keep one".to_owned());
        }
        if self.public && !self.image {
            return Some("`.public()` is for `.image()` fields only".to_owned());
        }
        if self.max_size == 0 || self.max_size > LARGEST_MAX_SIZE {
            return Some(format!(
                "`max_size` must be 1 byte to 2 GiB, not {} bytes",
                self.max_size
            ));
        }
        if let Some(problem) = super::directory_problem(&self.directory) {
            return Some(problem);
        }
        None
    }
}

/// The panel's upload settings: `BackroomPanel::uploads(|u| ..)`. Every knob is optional.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub struct Uploads {
    pub(crate) disk: Option<String>,
    pub(crate) namespace: String,
    pub(crate) ttl: Duration,
    pub(crate) discard_after: Duration,
    pub(crate) per_hour: u64,
    pub(crate) agents_per_hour: u64,
    pub(crate) concurrent: u32,
    pub(crate) per_actor: u32,
    pub(crate) timeout: Duration,
    pub(crate) horizon: Duration,
    pub(crate) mcp_inline: u64,
    pub(crate) private_remote: Vec<String>,
    pub(crate) allow_stale: bool,
    pub(crate) max_artifact_size: u64,
    pub(crate) artifact_ttl: Duration,
    pub(crate) artifact_disk: Option<String>,
}

const HOUR: u64 = 3600;
const DAY: u64 = 24 * HOUR;

impl Default for Uploads {
    fn default() -> Self {
        Self {
            disk: None,
            namespace: "backroom".to_owned(),
            ttl: Duration::from_secs(DAY),
            discard_after: Duration::from_secs(DAY),
            per_hour: GiB,
            agents_per_hour: 100 * MiB,
            concurrent: 16,
            per_actor: 4,
            timeout: Duration::from_secs(10 * 60),
            horizon: Duration::from_secs(DAY),
            mcp_inline: MiB,
            private_remote: Vec::new(),
            allow_stale: false,
            max_artifact_size: 50 * MiB,
            artifact_ttl: Duration::from_secs(7 * DAY),
            artifact_disk: None,
        }
    }
}

impl Uploads {
    /// The upload disk of fields without `.disk(..)` (default: laravel's default disk).
    pub fn disk(mut self, name: impl Into<String>) -> Self {
        self.disk = Some(name.into());
        self
    }

    /// The managed key prefix on every disk (default `backroom`; one `[a-z0-9-]{1,32}` segment).
    pub fn namespace(mut self, namespace: impl Into<String>) -> Self {
        self.namespace = namespace.into();
        self
    }

    /// How long an unused upload lives (1 h – 7 d, default 24 h).
    pub const fn ttl(mut self, ttl: Duration) -> Self {
        self.ttl = ttl;
        self
    }

    /// How long a replaced, cleared or deleted file lives (0 – 30 d, default 24 h).
    pub const fn discard_after(mut self, after: Duration) -> Self {
        self.discard_after = after;
        self
    }

    /// Bytes a person may store per clock hour (default 1 GiB).
    pub const fn per_hour(mut self, bytes: u64) -> Self {
        self.per_hour = bytes;
        self
    }

    /// Bytes an agent or service may store per clock hour (default 100 MiB).
    pub const fn agents_per_hour(mut self, bytes: u64) -> Self {
        self.agents_per_hour = bytes;
        self
    }

    /// Uploads in flight in this process (1–256, default 16).
    pub const fn concurrent(mut self, n: u32) -> Self {
        self.concurrent = n;
        self
    }

    /// Uploads in flight per person (1–256, default 4); agents and services get half, at least 1.
    pub const fn per_actor(mut self, n: u32) -> Self {
        self.per_actor = n;
        self
    }

    /// The bound on one upload's storage write (1 min – 2 h, default 10 min); the route's
    /// timeout adds 1 minute.
    pub const fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// How long an abandoned write's tombstone lives (at least 1 h and 2 × `timeout`, default
    /// 24 h).
    pub const fn horizon(mut self, horizon: Duration) -> Self {
        self.horizon = horizon;
        self
    }

    /// The largest file MCP carries inline, both ways (1 B – 8 MiB, default 1 MiB).
    pub const fn mcp_inline(mut self, bytes: u64) -> Self {
        self.mcp_inline = bytes;
        self
    }

    /// Declares the S3 or Laravel Cloud disk `name` private: its bucket isn't publicly readable
    /// and no CDN serves it (a deployment contract).
    pub fn private_remote(mut self, name: impl Into<String>) -> Self {
        self.private_remote.push(name.into());
        self
    }

    /// Boots even when live ledger rows sit on a destination no configured disk matches, or under
    /// a renamed prefix; those rows are then never consumed, swept or served.
    pub const fn allow_stale_destinations(mut self) -> Self {
        self.allow_stale = true;
        self
    }

    /// The largest file an action may stage as an artifact (1 B – 1 GiB, default 50 MiB).
    pub const fn max_artifact_size(mut self, bytes: u64) -> Self {
        self.max_artifact_size = bytes;
        self
    }

    /// How long an artifact can be downloaded (5 min – 30 d, default 7 d).
    pub const fn artifact_ttl(mut self, ttl: Duration) -> Self {
        self.artifact_ttl = ttl;
        self
    }

    /// The disk artifacts are stored on (default: the upload disk). It must be private; boot
    /// checks it.
    pub fn artifact_disk(mut self, name: impl Into<String>) -> Self {
        self.artifact_disk = Some(name.into());
        self
    }

    /// The disk artifacts are stored on, as a private file definition under `<namespace>/artifacts`.
    pub(crate) fn artifact_def(&self) -> FileDef {
        FileDef {
            disk: self.artifact_disk.clone(),
            directory: "artifacts".to_owned(),
            max_size: self.max_artifact_size,
            ..FileDef::new(Accept::PDF)
        }
    }

    /// The per-actor ingress slots for a person or a non-human (half, at least 1).
    pub(crate) const fn slots(&self, human: bool) -> u32 {
        if human {
            self.per_actor
        } else {
            let half = self.per_actor / 2;
            if half == 0 { 1 } else { half }
        }
    }

    /// The hourly byte limit for a person or a non-human.
    pub(crate) const fn hourly(&self, human: bool) -> u64 {
        if human { self.per_hour } else { self.agents_per_hour }
    }

    /// Why these settings can't boot, if they can't.
    pub(crate) fn problem(&self) -> Option<String> {
        let ns = &self.namespace;
        if !(1..=32).contains(&ns.len())
            || !ns
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Some(format!(
                "uploads: the namespace `{ns}` must be one [a-z0-9-]{{1,32}} segment"
            ));
        }
        if self.ttl < Duration::from_secs(HOUR) || self.ttl > Duration::from_secs(7 * DAY) {
            return Some("uploads: `ttl` must be 1 hour to 7 days".to_owned());
        }
        if self.discard_after > Duration::from_secs(30 * DAY) {
            return Some("uploads: `discard_after` must be 0 to 30 days".to_owned());
        }
        let max = u64::try_from(i64::MAX).unwrap_or(u64::MAX);
        if !(1..=max).contains(&self.per_hour) || !(1..=max).contains(&self.agents_per_hour) {
            return Some("uploads: `per_hour` and `agents_per_hour` must be 1 byte to i64::MAX".to_owned());
        }
        if !(1..=256).contains(&self.concurrent) || !(1..=256).contains(&self.per_actor) {
            return Some("uploads: `concurrent` and `per_actor` must be 1 to 256".to_owned());
        }
        if self.timeout < Duration::from_secs(60) || self.timeout > Duration::from_secs(2 * HOUR) {
            return Some("uploads: `timeout` must be 1 minute to 2 hours".to_owned());
        }
        if self.horizon < Duration::from_secs(HOUR) || self.horizon < self.timeout * 2 {
            return Some("uploads: `horizon` must be at least 1 hour and at least twice `timeout`".to_owned());
        }
        if !(1..=8 * MiB).contains(&self.mcp_inline) {
            return Some("uploads: `mcp_inline` must be 1 byte to 8 MiB".to_owned());
        }
        if !(1..=GiB).contains(&self.max_artifact_size) {
            return Some("uploads: `max_artifact_size` must be 1 byte to 1 GiB".to_owned());
        }
        if self.artifact_ttl < Duration::from_secs(5 * 60) || self.artifact_ttl > Duration::from_secs(30 * DAY) {
            return Some("uploads: `artifact_ttl` must be 5 minutes to 30 days".to_owned());
        }
        None
    }
}
