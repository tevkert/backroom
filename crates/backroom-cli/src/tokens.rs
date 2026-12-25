//! `backroom tokens`.

use super::*;

/// `backroom tokens …`. A minted token prints alone on stdout unless `--json` was given: the one
/// verb that overrides the automatic JSON when piped.
pub(crate) fn tokens(
    command: TokensCommand,
    client: &Client,
    json: bool,
    explicit_json: bool,
) -> Result<Reply, Failure> {
    match command {
        TokensCommand::List => {
            let page = client.get("/tokens", &[])?;
            Ok(Some(if json { page } else { token_rows(page) }).into())
        }
        TokensCommand::Create {
            actor_id,
            kind,
            roles,
            read_only,
            mode,
            on_behalf_of,
            label,
            expires_in_days,
            name,
            claims,
        } => {
            let name = name
                .or_else(|| actor_id.clone())
                .or_else(|| label.clone())
                .unwrap_or_else(|| "agent".to_owned());
            let mut body = json!({
                "actor_id": actor_id.unwrap_or_default(),
                "actor_kind": kind,
                "name": name,
                "roles": roles,
                "read_only": read_only,
            });
            if let Some(mode) = mode {
                body["access_mode"] = mode.into();
            }
            if let Some(owner) = on_behalf_of {
                body["on_behalf_of"] = owner.into();
            }
            if let Some(label) = label {
                body["label"] = label.into();
            }
            if !claims.is_empty() {
                body["claims"] = claim_flags(&claims)?;
            }
            if let Some(days) = expires_in_days {
                body["expires_at"] = expires_in(days)?.into();
            }
            let reply = client.post("/tokens", &body)?;
            if explicit_json {
                return Ok(Some(reply).into());
            }
            let secret = reply["reveal"]["value"]
                .as_str()
                .ok_or_else(|| "the server's reply has no token to show".to_owned())?;
            outln!("{secret}");
            let token = &reply["data"]["token"];
            let label = reply["reveal"]["label"].as_str().unwrap_or("API token");
            eprintln!(
                "{label} {} for {}: shown once; it can't be shown again.",
                token["id"].as_str().unwrap_or_default(),
                token["actor_id"].as_str().unwrap_or_default()
            );
            if let Some(note) = reply["reveal"]["note"].as_str() {
                eprintln!("{note}");
            }
            Ok(None.into())
        }
        TokensCommand::Revoke { id } => Ok(Some(client.delete(&format!("/tokens/{}", segment(&id)), None)?).into()),
    }
}

/// `--claim name=value` flags as the `claims` object: split at the first `=`, a value that parses
/// as JSON is that value, any other is the plain string. A duplicate name is an error; the
/// server refuses a value that isn't a claim (a float, an object, `null`, a mixed list).
fn claim_flags(flags: &[String]) -> Result<Value, String> {
    let mut claims = serde_json::Map::new();
    for flag in flags {
        let (name, raw) = flag
            .split_once('=')
            .ok_or_else(|| format!("`--claim {flag}`: expected `name=value`"))?;
        let value = serde_json::from_str(raw).unwrap_or_else(|_| Value::String(raw.to_owned()));
        if claims.insert(name.to_owned(), value).is_some() {
            return Err(format!("`--claim {name}` is given twice"));
        }
    }
    Ok(Value::Object(claims))
}

/// An RFC 3339 time `days` days from now.
fn expires_in(days: u32) -> Result<String, String> {
    jiff::Timestamp::now()
        .checked_add(jiff::SignedDuration::from_secs(i64::from(days) * 86_400))
        .map(|at| at.to_string())
        .map_err(|_| format!("`--expires-in-days {days}` is too far ahead"))
}

/// A page of tokens with the columns a terminal table can hold.
fn token_rows(mut page: Value) -> Value {
    if let Some(rows) = page.get_mut("data").and_then(Value::as_array_mut) {
        for row in rows.iter_mut() {
            let roles: Vec<&str> = row["roles"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            *row = json!({
                "id": row["id"],
                "name": row["name"],
                "actor": row["actor_id"],
                "kind": row["actor_kind"],
                "roles": roles.join(", "),
                "mode": row["access_mode"],
                "for": row["on_behalf_of"],
                "claims": if row["claims_invalid"] == true { json!("(invalid)") } else { row["claims"].clone() },
                "prefix": row["token_prefix"],
                "expires_at": row["expires_at"],
                "last_used_at": row["last_used_at"],
                "revoked_at": row["revoked_at"],
            });
        }
    }
    if let Some(object) = page.as_object_mut() {
        object.remove("actors");
    }
    page
}

#[cfg(test)]
mod claim_flag_tests {
    use super::*;

    fn flags(items: &[&str]) -> Result<Value, String> {
        claim_flags(&items.iter().map(|item| (*item).to_owned()).collect::<Vec<_>>())
    }

    /// JSON when it parses, else the plain string; split at the first `=`.
    #[test]
    fn claim_values_parse_as_json_or_plain_strings() {
        let parsed = flags(&[
            "team_id=7",
            "code=\"0042\"",
            "on=true",
            "regions=[\"eu\",\"us\"]",
            "none=[]",
            "email=a@b.c",
            "q=a=b",
        ])
        .expect("parsed");
        assert_eq!(
            parsed,
            json!({
                "team_id": 7, "code": "0042", "on": true, "regions": ["eu", "us"],
                "none": [], "email": "a@b.c", "q": "a=b",
            })
        );
        assert!(flags(&["team_id"]).is_err(), "no `=`");
        assert!(flags(&["a=1", "a=2"]).is_err(), "a duplicate");
    }
}
