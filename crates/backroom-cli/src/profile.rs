//! `profile` and `logout`.

use super::*;

pub(crate) fn profile(command: ProfileCommand, config: &mut Config) -> Result<Option<Value>, Failure> {
    match command {
        ProfileCommand::List => {
            let rows: Vec<Value> = config
                .profiles
                .iter()
                .map(|(name, profile)| {
                    json!({ "name": name, "url": profile.url, "current": config.current.as_deref() == Some(name.as_str()) })
                })
                .collect();
            Ok(Some(Value::Array(rows)))
        }
        ProfileCommand::Use { name } => {
            if !config.profiles.contains_key(&name) {
                return Err(format!("no profile `{name}`").into());
            }
            config.current = Some(name);
            config.save()?;
            Ok(None)
        }
        ProfileCommand::Remove { name } => {
            config
                .profiles
                .remove(&name)
                .ok_or_else(|| format!("no profile `{name}`"))?;
            if config.current.as_deref() == Some(name.as_str()) {
                config.current = config.profiles.keys().next().cloned();
            }
            config.save()?;
            Ok(None)
        }
    }
}

/// `profile`'s saved API base, when it has one. A base off the profile's own panel (a hand-edited
/// profile, or one an older release saved) is refused before any request: the profile's token
/// goes only to its panel. The refusal names origins only, as a URL's userinfo or query may hold
/// a secret.
pub(crate) fn stored_base<'p>(brand: &Brand, name: &str, profile: &'p Profile) -> Result<Option<&'p str>, String> {
    match profile.api_base.as_deref() {
        Some(base) if !client::base_on_origin(base, &profile.url) => Err(format!(
            "profile `{name}`'s saved API base (on {}) isn't a plain URL on its panel's origin {} (no \
             userinfo, query or fragment), so its token isn't sent there; log in to the panel again \
             with `{} login --url <panel url>`",
            client::shown_origin(base),
            client::shown_origin(&profile.url),
            brand.bin()
        )),
        base => Ok(base),
    }
}

/// `logout`.
pub(crate) fn logout(
    brand: &Brand,
    config: &mut Config,
    name: Option<String>,
    force: bool,
) -> Result<Option<Value>, Failure> {
    let (name, profile) = config
        .profile(name.as_deref())
        .map(|(name, profile)| (name.to_owned(), profile.clone()))
        .ok_or_else(|| "no profile to log out of".to_owned())?;
    // Discovery starts from the stored API, never the URL (a profile saved by an older release may hold a
    // bare origin for a panel at `/ops`).
    let revoked = if let (true, Some(_)) = (profile.oauth, profile.api_base.as_deref()) {
        let revoked = stored_base(brand, &name, &profile).and_then(|base| {
            let base = base.unwrap_or_default();
            oauth::revoke(brand, &client::followed(brand, base, &profile.token), &profile.token)
        });
        match revoked {
            Ok(()) => true,
            Err(error) if force => {
                eprintln!("warning: {error}; the token may still be active");
                false
            }
            Err(error) => {
                return Err(format!(
                    "{error}; couldn't revoke the token, so the profile is kept (retry, or `--force` to forget the token here)"
                )
                .into());
            }
        }
    } else {
        eprintln!("note: the token is still active; revoke it on the Tokens page");
        false
    };
    config.profiles.remove(&name);
    if config.current.as_deref() == Some(name.as_str()) {
        config.current = None;
    }
    config.save()?;
    Ok(Some(json!({ "profile": name, "revoked": revoked })))
}
