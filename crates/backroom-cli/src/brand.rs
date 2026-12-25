//! [`Brand`]: what a CLI built on this crate is called, and every name derived from it.

use std::process::ExitCode;

/// A command-line interface for backroom panels under its own name.
///
/// `backroom` itself is [`Brand::backroom()`]. A team shipping the CLI to its customers can build
/// its own executable instead, with its own name, help text, environment variables and config
/// directory:
///
/// ```no_run
/// fn main() -> std::process::ExitCode {
///     backroom_cli::Brand::new("acme")
///         .display_name("Acme")
///         .version("1.2.0")
///         .default_url("https://portal.example.com/admin")
///         .run()
/// }
/// ```
///
/// Every namespace derives from the name, so two CLIs never share credentials: `acme` reads
/// `ACME_PROFILE`, `ACME_URL`, `ACME_TOKEN` and `ACME_API_BASE` (never `BACKROOM_*`), keeps its
/// profiles in `$XDG_CONFIG_HOME/acme` (or `~/.config/acme`) and its schema cache in
/// `$XDG_CACHE_HOME/acme` (or `~/.cache/acme`). Its help, its error hints and the commands it
/// prints say `acme`. The protocol stays backroom's: the OAuth client id `backroom-cli`, `bkrm_`
/// tokens and the panel's metadata keys are what every panel expects.
#[must_use]
#[derive(Clone, Debug)]
pub struct Brand {
    name: String,
    display_name: Option<String>,
    about: Option<String>,
    version: Option<String>,
    default_url: Option<String>,
    stock: bool,
}

/// The longest name [`Brand::new`] takes.
const MAX_NAME: usize = 32;

/// Why `name` can't name a CLI, if it can't.
fn name_problem(name: &str) -> Option<&'static str> {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_NAME {
        return Some("must be 1 to 32 characters long");
    }
    if !bytes[0].is_ascii_lowercase() {
        return Some("must start with a lowercase ASCII letter");
    }
    if !bytes
        .iter()
        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
    {
        return Some("may hold only lowercase ASCII letters, digits and `-`");
    }
    if name.ends_with('-') || name.contains("--") {
        return Some("may not end with `-` or hold `--`");
    }
    None
}

/// Why `url` can't be a default panel URL, if it can't.
fn url_problem(url: &str) -> Option<String> {
    if let Err(problem) = crate::client::origin_of(url) {
        return Some(problem);
    }
    let parsed = url::Url::parse(url).ok()?;
    let clean = parsed.username().is_empty()
        && parsed.password().is_none()
        && parsed.query().is_none()
        && parsed.fragment().is_none();
    (!clean).then(|| format!("`{url}` may not carry userinfo, a query or a fragment"))
}

impl Brand {
    /// A CLI named `name`: the executable's name, from which its environment variables, config
    /// and cache directories derive.
    ///
    /// `name` is 1 to 32 lowercase ASCII letters, digits and `-`, starting with a letter, with no
    /// trailing `-` and no `--`. Its environment prefix is the name in upper case with `-` as `_`
    /// (`acme-ops` reads `ACME_OPS_TOKEN`). Avoid a name whose `*_TOKEN` variable another tool
    /// already reads, such as `github`, `cargo` or `npm`.
    ///
    /// # Panics
    ///
    /// When `name` isn't such a name: it is fixed when the CLI is built, so a bad one is a bug.
    pub fn new(name: impl Into<String>) -> Self {
        let name = name.into();
        if let Some(problem) = name_problem(&name) {
            panic!("`Brand::new({name:?})`: a CLI name {problem}");
        }
        Self {
            name,
            display_name: None,
            about: None,
            version: None,
            default_url: None,
            stock: false,
        }
    }

    /// The stock `backroom` CLI, exactly as the `backroom` executable runs it.
    pub fn backroom() -> Self {
        Self {
            stock: true,
            ..Self::new("backroom")
        }
    }

    /// The name people read: the browser login's page title and the default `--help` summary
    /// (default: the CLI's name).
    pub fn display_name(self, name: impl Into<String>) -> Self {
        Self {
            display_name: Some(name.into()),
            ..self
        }
    }

    /// The summary at the top of `--help` (default: "Remote CLI for {display name}.";
    /// [`Brand::backroom()`] keeps backroom's own).
    pub fn about(self, text: impl Into<String>) -> Self {
        Self {
            about: Some(text.into()),
            ..self
        }
    }

    /// The version `--version` prints (default: this crate's version).
    ///
    /// A branded CLI also sends it first in its `User-Agent`, as `acme/<version>`. Every
    /// `User-Agent` ends with `backroom-cli/<this crate's version>`, the protocol client's version
    /// the panel's operators recognize, and [`Brand::backroom()`]'s is that alone, whatever
    /// version it prints.
    pub fn version(self, version: impl Into<String>) -> Self {
        Self {
            version: Some(version.into()),
            ..self
        }
    }

    /// The panel URL `login` uses when given no `--url`, and a call with a token but no URL or
    /// profile goes to. A saved profile's URL and API base always win over it.
    ///
    /// # Panics
    ///
    /// When `url` isn't `https` (or plain `http` on this computer: `localhost`, `127.0.0.1` or
    /// `[::1]`), or carries userinfo, a query or a fragment.
    pub fn default_url(self, url: impl Into<String>) -> Self {
        let url = url.into();
        if let Some(problem) = url_problem(&url) {
            panic!("`Brand::default_url`: {problem}");
        }
        Self {
            default_url: Some(url),
            ..self
        }
    }

    /// Runs the CLI on this process's arguments and returns its exit code. A command line clap
    /// can't parse, `--help` and `--version` exit the process directly, as does a closed stdout
    /// (`acme schema | head`).
    pub fn run(self) -> ExitCode {
        crate::main_with(&self)
    }

    /// The executable's name: `backroom`, `acme`.
    pub(crate) fn bin(&self) -> &str {
        &self.name
    }

    /// Whether this is [`Brand::backroom()`].
    pub(crate) fn is_stock(&self) -> bool {
        self.stock
    }

    /// The name people read.
    pub(crate) fn shown_name(&self) -> &str {
        self.display_name.as_deref().unwrap_or(&self.name)
    }

    /// The `--help` summary to set, when not backroom's own.
    pub(crate) fn summary(&self) -> Option<String> {
        if self.stock && self.about.is_none() {
            return None;
        }
        Some(
            self.about
                .clone()
                .unwrap_or_else(|| format!("Remote CLI for {}.", self.shown_name())),
        )
    }

    /// The version to print, when not this crate's own.
    pub(crate) fn version_text(&self) -> Option<&str> {
        self.version.as_deref()
    }

    /// The default panel URL, if any.
    pub(crate) fn default_panel(&self) -> Option<&str> {
        self.default_url.as_deref()
    }

    /// The environment variables' prefix: `BACKROOM_`, `ACME_OPS_`.
    pub(crate) fn env_prefix(&self) -> String {
        format!("{}_", self.name.to_ascii_uppercase().replace('-', "_"))
    }

    /// The environment variable `{prefix}{suffix}`: `env("TOKEN")` is `BACKROOM_TOKEN`.
    pub(crate) fn env(&self, suffix: &str) -> String {
        format!("{}{suffix}", self.env_prefix())
    }

    /// The `User-Agent`: `backroom-cli/<version>` for backroom; a branded CLI's name and
    /// version first, then this crate's, which the panel's operators can still recognize.
    pub(crate) fn user_agent(&self) -> String {
        let own = concat!("backroom-cli/", env!("CARGO_PKG_VERSION"));
        if self.stock {
            own.to_owned()
        } else {
            let version = self.version.as_deref().unwrap_or(env!("CARGO_PKG_VERSION"));
            format!("{}/{version} {own}", self.name)
        }
    }

    /// Fills `{bin}` and `{env_prefix}` in help text.
    pub(crate) fn fill(&self, text: &str) -> String {
        text.replace("{bin}", &self.name)
            .replace("{env_prefix}", &self.env_prefix())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_lowercase_slugs() {
        for good in ["a", "acme", "acme-ops", "a1", "x-2-y", &"a".repeat(32)] {
            assert_eq!(name_problem(good), None, "{good}");
        }
        for bad in [
            "",
            "Acme",
            "../x",
            "-a",
            "a-",
            "a--b",
            "1a",
            "a_b",
            "a b",
            "é",
            &"a".repeat(33),
        ] {
            assert!(name_problem(bad).is_some(), "{bad:?}");
        }
    }

    #[test]
    #[should_panic(expected = "a CLI name may not end with `-` or hold `--`")]
    fn a_bad_name_panics() {
        let _ = Brand::new("a--b");
    }

    #[test]
    fn default_urls_are_https_or_loopback_and_clean() {
        for good in [
            "https://portal.example.com/admin",
            "http://127.0.0.1:8000",
            "http://localhost:3000/admin",
            "http://[::1]:8080",
        ] {
            assert_eq!(url_problem(good), None, "{good}");
        }
        for bad in [
            "http://portal.example.com",
            "https://user:pw@portal.example.com",
            "https://user@portal.example.com",
            "https://portal.example.com/?panel=1",
            "https://portal.example.com/#admin",
            "ftp://portal.example.com",
            "portal.example.com",
        ] {
            assert!(url_problem(bad).is_some(), "{bad}");
        }
    }

    #[test]
    #[should_panic(expected = "`Brand::default_url`")]
    fn a_bad_default_url_panics() {
        let _ = Brand::new("acme").default_url("http://portal.example.com");
    }

    #[test]
    fn names_derive_from_the_slug() {
        let ops = Brand::new("acme-ops").display_name("Acme Ops").version("2.0.1");
        assert_eq!(ops.env("TOKEN"), "ACME_OPS_TOKEN");
        assert_eq!(ops.summary().as_deref(), Some("Remote CLI for Acme Ops."));
        assert_eq!(
            ops.user_agent(),
            concat!("acme-ops/2.0.1 backroom-cli/", env!("CARGO_PKG_VERSION"))
        );
        assert_eq!(
            ops.fill("`{bin} login`, `{env_prefix}URL`"),
            "`acme-ops login`, `ACME_OPS_URL`"
        );

        let stock = Brand::backroom();
        assert_eq!(stock.env("URL"), "BACKROOM_URL");
        assert_eq!(stock.summary(), None);
        assert_eq!(stock.user_agent(), concat!("backroom-cli/", env!("CARGO_PKG_VERSION")));
        // The stock User-Agent names the protocol client only, whatever `--version` prints.
        let renumbered = Brand::backroom().version("2.0");
        assert_eq!(renumbered.version_text(), Some("2.0"));
        assert_eq!(renumbered.user_agent(), stock.user_agent());
        // A brand that happens to be called `backroom` is still a brand.
        let named = Brand::new("backroom");
        assert_eq!(named.summary().as_deref(), Some("Remote CLI for backroom."));
        assert_ne!(named.user_agent(), stock.user_agent());
    }
}
