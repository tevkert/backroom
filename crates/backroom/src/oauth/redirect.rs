//! Which redirect URIs a client may register and use, compared parsed (never by
//! raw prefix), and the callback URLs built from them.

use url::{Host, Url};

/// Schemes a browser would run or open locally instead of navigating to an app.
const DANGEROUS_SCHEMES: [&str; 6] = ["javascript", "data", "vbscript", "blob", "file", "about"];

/// Query keys the authorization response writes; a redirect URI may not carry them already.
const RESPONSE_KEYS: [&str; 5] = ["code", "state", "error", "error_description", "iss"];

/// Whether `url`'s host is the literal loopback `127.0.0.1`, `[::1]` or `localhost`.
pub(crate) fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Ipv4(ip)) => ip == std::net::Ipv4Addr::LOCALHOST,
        Some(Host::Ipv6(ip)) => ip == std::net::Ipv6Addr::LOCALHOST,
        Some(Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        None => false,
    }
}

/// Why `uri` can't be a redirect URI at all: not absolute, a fragment or userinfo, a dangerous
/// scheme, plain `http` off loopback, or a query key the response writes.
fn base_problem(uri: &str) -> Result<Url, &'static str> {
    let url = Url::parse(uri).map_err(|_| "is not an absolute URI")?;
    let scheme = url.scheme().to_ascii_lowercase();
    if DANGEROUS_SCHEMES.contains(&scheme.as_str()) {
        return Err("uses a scheme a browser runs locally");
    }
    if url.fragment().is_some() {
        return Err("may not carry a fragment");
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("may not carry userinfo");
    }
    if scheme == "http" && !is_loopback(&url) {
        return Err("may use http only on a loopback host");
    }
    if url.query_pairs().any(|(key, _)| RESPONSE_KEYS.contains(&key.as_ref())) {
        return Err("may not carry code, state, error, error_description or iss");
    }
    Ok(url)
}

/// Why boot refuses a configured redirect URI.
pub(crate) fn configured_problem(uri: &str) -> Option<&'static str> {
    base_problem(uri).err()
}

/// Whether `uri` is a loopback redirect (`http`, a loopback host).
fn loopback(url: &Url) -> bool {
    url.scheme() == "http" && is_loopback(url)
}

/// Whether a client may register `uri`: a loopback URI, or one the panel configured (exactly).
pub(crate) fn registrable(uri: &str, configured: &[String]) -> bool {
    match base_problem(uri) {
        Ok(url) => loopback(&url) || configured.iter().any(|allowed| allowed == uri),
        Err(_) => false,
    }
}

/// Whether `requested` is valid for a client that registered `registered`: a loopback URI
/// equal to a registered one but for its port, or a configured URI registered byte for byte.
pub(crate) fn matches_registered(requested: &str, registered: &[String], configured: &[String]) -> bool {
    let Ok(url) = base_problem(requested) else {
        return false;
    };
    if loopback(&url) {
        return registered.iter().any(|entry| {
            Url::parse(entry).is_ok_and(|entry| {
                loopback(&entry)
                    && entry.host() == url.host()
                    && entry.path() == url.path()
                    && entry.query() == url.query()
            })
        });
    }
    configured.iter().any(|allowed| allowed == requested) && registered.iter().any(|entry| entry == requested)
}

/// Whether `requested` is valid for the built-in `backroom-cli` client:
/// `http://127.0.0.1:<port>/callback` or `http://[::1]:<port>/callback`, no query.
pub(crate) fn matches_cli(requested: &str) -> bool {
    let Ok(url) = base_problem(requested) else {
        return false;
    };
    let host = matches!(url.host(), Some(Host::Ipv4(ip)) if ip == std::net::Ipv4Addr::LOCALHOST)
        || matches!(url.host(), Some(Host::Ipv6(ip)) if ip == std::net::Ipv6Addr::LOCALHOST);
    url.scheme() == "http" && host && url.path() == "/callback" && url.query().is_none()
}

/// `redirect_uri` with the response's parameters appended (`query_pairs_mut`, keeping any query
/// the URI already has). `redirect_uri` was validated, so it parses.
pub(crate) fn with_params(redirect_uri: &str, params: &[(&str, &str)]) -> String {
    let Ok(mut url) = Url::parse(redirect_uri) else {
        return redirect_uri.to_owned();
    };
    {
        let mut pairs = url.query_pairs_mut();
        for (key, value) in params {
            pairs.append_pair(key, value);
        }
    }
    url.to_string()
}

/// The host a redirect sends answers to, as the consent page names it (`localhost` for any
/// loopback address; the scheme for a custom-scheme URI).
pub(crate) fn display_host(redirect_uri: &str) -> String {
    match Url::parse(redirect_uri) {
        Ok(url) if loopback(&url) => "localhost".to_owned(),
        Ok(url) => url
            .host_str()
            .map_or_else(|| format!("{}:", url.scheme()), str::to_owned),
        Err(_) => String::new(),
    }
}

/// Whether `redirect_uri` is a loopback redirect.
pub(crate) fn is_loopback_redirect(redirect_uri: &str) -> bool {
    Url::parse(redirect_uri).is_ok_and(|url| loopback(&url))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configured_uris_refuse_what_a_browser_would_run() {
        assert!(configured_problem("https://claude.ai/api/mcp/auth_callback").is_none());
        assert!(configured_problem("cursor://anysphere.cursor-mcp/oauth/callback").is_none());
        assert!(configured_problem("javascript:alert(1)").is_some());
        assert!(configured_problem("DATA:text/html,x").is_some());
        assert!(configured_problem("http://example.com/cb").is_some());
        assert!(configured_problem("https://a.test/cb#frag").is_some());
        assert!(configured_problem("https://user@a.test/cb").is_some());
        assert!(configured_problem("https://a.test/cb?code=1").is_some());
        assert!(configured_problem("relative/path").is_some());
    }

    #[test]
    fn loopback_matches_ignore_only_the_port() {
        let registered = vec!["http://127.0.0.1/callback".to_owned()];
        assert!(matches_registered("http://127.0.0.1:5123/callback", &registered, &[]));
        assert!(!matches_registered("http://127.0.0.1:5123/other", &registered, &[]));
        assert!(!matches_registered("http://localhost:5123/callback", &registered, &[]));
        assert!(!matches_registered(
            "http://127.0.0.1:5123/callback?x=1",
            &registered,
            &[]
        ));
    }

    #[test]
    fn configured_uris_match_exactly_and_must_be_registered() {
        let configured = vec!["https://claude.ai/api/mcp/auth_callback".to_owned()];
        let registered = configured.clone();
        assert!(matches_registered(
            "https://claude.ai/api/mcp/auth_callback",
            &registered,
            &configured
        ));
        assert!(!matches_registered(
            "https://claude.ai/api/mcp/auth_callback/",
            &registered,
            &configured
        ));
        assert!(!matches_registered(
            "https://claude.ai/api/mcp/auth_callback",
            &[],
            &configured
        ));
        assert!(!registrable("https://evil.test/cb", &configured));
        assert!(registrable("http://[::1]:9/cb", &configured));
    }

    #[test]
    fn the_cli_redirect_is_fixed_but_its_port() {
        assert!(matches_cli("http://127.0.0.1:61000/callback"));
        assert!(matches_cli("http://[::1]:61000/callback"));
        assert!(!matches_cli("http://localhost:61000/callback"));
        assert!(!matches_cli("http://127.0.0.1:61000/other"));
        assert!(!matches_cli("http://127.0.0.1:61000/callback?x=1"));
    }

    #[test]
    fn responses_append_to_an_existing_query() {
        let built = with_params("https://a.test/cb?app=1", &[("code", "c d"), ("state", "s")]);
        assert_eq!(built, "https://a.test/cb?app=1&code=c+d&state=s");
    }
}
