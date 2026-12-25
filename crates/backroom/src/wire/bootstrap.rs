//! The SPA shell's bootstrap: the JSON in `<script id="backroom-bootstrap">` (not a route).

use serde::Serialize;

use super::inbox::BannerReply;

/// What the shell page tells the SPA before its first request.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Bootstrap {
    /// The panel's id.
    pub panel: String,
    /// The session API's base path.
    pub api_base: String,
    /// Where the bundle's assets are served.
    pub assets_base: &'static str,
    /// The panel's web path.
    pub web_path: String,
    /// The brand.
    pub brand: String,
    /// Where sign-out posts.
    pub logout_url: Option<String>,
    /// The logo: a path on this host or an `https` URL.
    pub logo: Option<String>,
    /// The accent colour (`#rgb` or `#rrggbb`).
    pub accent: Option<String>,
    /// The environment ribbon.
    pub environment: Option<Environment>,
    /// A truncated hash of the session: the session half of the caches' identity.
    #[serde(rename = "session_key")]
    pub session_key: Option<String>,
    /// The identity the page was rendered for (`null` without a signed-in viewer).
    pub identity: Option<String>,
    /// The `ETag` `GET /schema` answers this viewer with, as the page was built (`null` without a
    /// signed-in viewer). A tab whose stored schema carries the same tag uses it without asking.
    #[serde(rename = "schema_etag")]
    pub schema_etag: Option<String>,
    /// The resolved language.
    pub locale: String,
    /// The registered languages, English first.
    pub locales: Vec<LocaleChoice>,
    /// The catalog to fetch (`null` for English).
    pub catalog_url: Option<String>,
    /// The spinner's label, in the page's language.
    pub loading_label: String,
    /// The panels this person may enter, when more than one.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Vec<PanelChoice>"))]
    pub panels: Option<Vec<PanelChoice>>,
    /// The banner as `GET /banner` would answer it when the page was built, so the first frame
    /// has it (absent without a provider or a signed-in viewer).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "FirstBanner"))]
    pub banner: Option<FirstBanner>,
    /// The panel's extensions, when it has any.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Vec<ExtensionBoot>"))]
    pub extensions: Option<Vec<ExtensionBoot>>,
}

/// The bootstrap's banner: the `GET /banner` reply and its `ETag`, which the SPA revalidates with.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct FirstBanner {
    /// The reply.
    pub body: BannerReply,
    /// Its `ETag` (quoted).
    pub etag: String,
}

/// The environment ribbon: its label, and whether it warns.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct Environment {
    /// The label.
    pub label: String,
    /// It warns (production-like).
    pub warning: bool,
}

/// A panel of the switcher.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PanelChoice {
    /// The panel's id.
    pub id: String,
    /// Its brand, in this page's language.
    pub name: String,
    /// Its web path.
    pub web_path: String,
    /// It is this panel.
    pub current: bool,
}

/// An extension as the shell names it.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ExtensionBoot {
    /// Its id.
    pub id: String,
    /// The custom element tags it declares.
    pub elements: Vec<String>,
    /// Its stylesheets' URLs.
    pub stylesheets: Vec<String>,
    /// Its lazy entry modules: the SPA loads each when a form binds one of its elements. Absent
    /// for an extension without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(
            with = "Vec<LazyModuleBoot>",
            description = "Its lazy entry modules (present only when it has some)."
        )
    )]
    pub lazy: Option<Vec<LazyModuleBoot>>,
    /// It has no eager entry module, so its stylesheets wait for the first form that needs one of
    /// its elements. Present only when true.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(
            extend("const" = true),
            description = "It has no eager entry module (present only when true)."
        )
    )]
    pub lazy_only: bool,
}

/// A lazy entry module as the shell names it.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct LazyModuleBoot {
    /// Its versioned URL.
    pub url: String,
    /// The custom element tags it defines.
    pub elements: Vec<String>,
}

/// A language of the menu.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct LocaleChoice {
    /// The locale code.
    pub locale: String,
    /// Its name, in itself.
    pub name: String,
}
