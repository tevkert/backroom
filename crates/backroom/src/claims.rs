//! Claims, a small validated set of named values on an [`Actor`](crate::Actor)
//! (`team_id = 7`, `regions = ["eu", "us"]`). People's come from the actor resolver on each
//! request; agents' and services' are fixed on their tokens at mint. Policy rules read them
//! (`Policy::tenant`, `Policy::scope_with`).

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

/// The most claims one actor carries.
pub const MAX_CLAIMS: usize = 16;
/// The longest claim string, in characters.
pub const MAX_STRING: usize = 128;
/// The most values in one list claim.
pub const MAX_LIST: usize = 100;
/// The longest canonical JSON of one actor's claims, in bytes.
pub const MAX_BYTES: usize = 4096;

/// One claim's value: a string, an integer, a bool, or a list of scalars of one kind.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub enum ClaimValue {
    /// A string of 1–128 characters with no control characters.
    Str(String),
    /// An integer.
    Int(i64),
    /// A bool.
    Bool(bool),
    /// 0–100 scalars of one kind.
    List(Vec<ClaimValue>),
}

impl ClaimValue {
    /// The value as JSON.
    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    /// The value from JSON, if it is a valid claim value.
    ///
    /// # Errors
    ///
    /// Why it isn't: a float, a null, an object, a nested list, a list mixing kinds, or a string
    /// or list over its limit.
    pub fn from_json(value: &Value) -> Result<Self, String> {
        match value {
            Value::Array(items) => {
                if items.len() > MAX_LIST {
                    return Err(format!("a list holds at most {MAX_LIST} values"));
                }
                let values = items.iter().map(scalar).collect::<Result<Vec<_>, _>>()?;
                let kinds: std::collections::BTreeSet<u8> = values.iter().map(ClaimValue::kind).collect();
                if kinds.len() > 1 {
                    return Err("a list holds values of one kind".to_owned());
                }
                Ok(Self::List(values))
            }
            other => scalar(other),
        }
    }

    const fn kind(&self) -> u8 {
        match self {
            Self::Str(_) => 0,
            Self::Int(_) => 1,
            Self::Bool(_) => 2,
            Self::List(_) => 3,
        }
    }
}

fn scalar(value: &Value) -> Result<ClaimValue, String> {
    match value {
        Value::String(text) => {
            let count = text.chars().count();
            if count == 0 || count > MAX_STRING {
                return Err(format!("a string is 1–{MAX_STRING} characters"));
            }
            if text.chars().any(char::is_control) {
                return Err("a string has no control characters".to_owned());
            }
            Ok(ClaimValue::Str(text.clone()))
        }
        Value::Number(number) => number
            .as_i64()
            .map(ClaimValue::Int)
            .ok_or_else(|| "a number is an integer".to_owned()),
        Value::Bool(flag) => Ok(ClaimValue::Bool(*flag)),
        Value::Null => Err("a value can't be null".to_owned()),
        Value::Array(_) => Err("a list holds scalars, not lists".to_owned()),
        Value::Object(_) => Err("a value can't be an object".to_owned()),
    }
}

impl<'de> Deserialize<'de> for ClaimValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Self::from_json(&value).map_err(serde::de::Error::custom)
    }
}

impl From<&str> for ClaimValue {
    fn from(value: &str) -> Self {
        Self::Str(value.to_owned())
    }
}

impl From<String> for ClaimValue {
    fn from(value: String) -> Self {
        Self::Str(value)
    }
}

impl From<i64> for ClaimValue {
    fn from(value: i64) -> Self {
        Self::Int(value)
    }
}

impl From<i32> for ClaimValue {
    fn from(value: i32) -> Self {
        Self::Int(value.into())
    }
}

impl From<u32> for ClaimValue {
    fn from(value: u32) -> Self {
        Self::Int(value.into())
    }
}

impl From<bool> for ClaimValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl<T: Into<Self>> From<Vec<T>> for ClaimValue {
    fn from(values: Vec<T>) -> Self {
        Self::List(values.into_iter().map(Into::into).collect())
    }
}

/// An actor's claims, by name. Built with [`Claims::insert`] or from JSON; [`Claims::validate`]
/// checks the limits (deserialization checks them too).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "wire-contract", schemars(description = "An actor's claims, by name."))]
pub struct Claims(BTreeMap<String, ClaimValue>);

impl Claims {
    /// No claims.
    pub const fn new() -> Self {
        Self(BTreeMap::new())
    }

    /// Adds (or replaces) `name`.
    pub fn insert(&mut self, name: impl Into<String>, value: impl Into<ClaimValue>) {
        self.0.insert(name.into(), value.into());
    }

    /// The value of `name`.
    pub fn get(&self, name: &str) -> Option<&ClaimValue> {
        self.0.get(name)
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The claims, by name.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &ClaimValue)> {
        self.0.iter()
    }

    /// The canonical JSON (names sorted), as stored and hashed.
    pub fn canonical_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// Checks the limits: at most 16 claims, names `^[a-z][a-z0-9_]{0,63}$`, and each value
    /// a valid [`ClaimValue`].
    ///
    /// # Errors
    ///
    /// The first problem, naming the claim.
    pub fn validate(&self) -> Result<(), String> {
        if self.0.len() > MAX_CLAIMS {
            return Err(format!("at most {MAX_CLAIMS} claims"));
        }
        if self.canonical_json().len() > MAX_BYTES {
            return Err(format!("claims take at most {MAX_BYTES} bytes as JSON"));
        }
        for (name, value) in &self.0 {
            if !valid_name(name) {
                return Err(format!(
                    "`{name}`: a claim name is a lowercase letter, then up to 63 of a–z, 0–9 and _"
                ));
            }
            ClaimValue::from_json(&value.to_json()).map_err(|error| format!("`{name}`: {error}"))?;
        }
        Ok(())
    }

    /// Claims from a JSON object, validated.
    ///
    /// # Errors
    ///
    /// Why the JSON isn't a valid claim set.
    pub fn from_json(value: &Value) -> Result<Self, String> {
        let Value::Object(object) = value else {
            return Err("claims are a JSON object".to_owned());
        };
        let mut claims = Self::new();
        for (name, value) in object {
            let value = ClaimValue::from_json(value).map_err(|error| format!("`{name}`: {error}"))?;
            claims.0.insert(name.clone(), value);
        }
        claims.validate()?;
        Ok(claims)
    }
}

impl<'de> Deserialize<'de> for Claims {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Self::from_json(&value).map_err(serde::de::Error::custom)
    }
}

impl<N: Into<String>, V: Into<ClaimValue>> FromIterator<(N, V)> for Claims {
    fn from_iter<I: IntoIterator<Item = (N, V)>>(iter: I) -> Self {
        let mut claims = Self::new();
        for (name, value) in iter {
            claims.insert(name, value);
        }
        claims
    }
}

/// Whether `name` is a valid claim name: `^[a-z][a-z0-9_]{0,63}$`.
pub fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|first| first.is_ascii_lowercase())
        && name.len() <= 64
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// A CLI `--claim name=value`: split at the first `=`; a value that parses as JSON must
/// be a valid claim value (a string, an integer, a bool, or a list of those); anything else
/// that isn't JSON is the plain string.
///
/// # Errors
///
/// No `=`, a bad name, JSON that isn't a claim value, or a value over the limits.
pub fn parse_cli(flag: &str) -> Result<(String, ClaimValue), String> {
    let (name, raw) = flag
        .split_once('=')
        .ok_or_else(|| format!("`{flag}`: a claim is `name=value`"))?;
    if !valid_name(name) {
        return Err(format!(
            "`{name}`: a claim name is a lowercase letter, then up to 63 of a–z, 0–9 and _"
        ));
    }
    let json = match serde_json::from_str::<Value>(raw) {
        Ok(json) => json,
        Err(_) => Value::String(raw.to_owned()),
    };
    let value = ClaimValue::from_json(&json).map_err(|error| format!("`{name}`: {error}"))?;
    Ok((name.to_owned(), value))
}

/// Every `--claim` flag as one claim set: a repeated name is an error.
///
/// # Errors
///
/// The first flag that doesn't parse, a repeated name, or a set over the limits.
pub fn parse_cli_all<S: AsRef<str>>(flags: &[S]) -> Result<Claims, String> {
    let mut claims = Claims::new();
    for flag in flags {
        let (name, value) = parse_cli(flag.as_ref())?;
        if claims.get(&name).is_some() {
            return Err(format!("`{name}`: a claim is given once"));
        }
        claims.insert(name, value);
    }
    claims.validate()?;
    Ok(claims)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn limits() {
        assert!(Claims::from_json(&json!({ "team_id": 7, "regions": ["eu", "us"], "on": true })).is_ok());
        assert!(Claims::from_json(&json!({ "regions": [] })).is_ok());
        for bad in [
            json!({ "Team": 1 }),
            json!({ "_x": 1 }),
            json!({ "x": 1.5 }),
            json!({ "x": null }),
            json!({ "x": {} }),
            json!({ "x": [[1]] }),
            json!({ "x": [1, "a"] }),
            json!({ "x": "" }),
            json!({ "x": "a\u{7}b" }),
            json!({ "x": "y".repeat(129) }),
            json!({ "x": vec![1; 101] }),
            json!({ format!("a{}", "b".repeat(64)): 1 }),
            json!([1]),
        ] {
            assert!(Claims::from_json(&bad).is_err(), "{bad}");
        }
        assert!(Claims::from_json(&json!({ "x": "y".repeat(128) })).is_ok());
        let many: serde_json::Map<String, Value> = (0..17).map(|n| (format!("c{n}"), json!(n))).collect();
        assert!(Claims::from_json(&Value::Object(many)).is_err());
        // The JSON size cap holds at exactly MAX_BYTES, one byte past it refuses.
        let sized = |last: usize| {
            let mut items: Vec<String> = (0..39).map(|n| format!("{n:02}{}", "y".repeat(98))).collect();
            items.push("z".repeat(last));
            json!({ "x": items })
        };
        for (last, fits) in [(69, true), (70, false)] {
            let value = sized(last);
            assert_eq!(value.to_string().len(), MAX_BYTES + usize::from(!fits));
            assert_eq!(
                Claims::from_json(&value).is_ok(),
                fits,
                "{} bytes",
                value.to_string().len()
            );
        }
    }

    #[test]
    fn serde_round_trips_and_refuses_bad_sets() {
        let claims: Claims = [("team_id", ClaimValue::from(7)), ("code", "0042".into())]
            .into_iter()
            .collect();
        let text = claims.canonical_json();
        assert_eq!(text, r#"{"code":"0042","team_id":7}"#);
        assert_eq!(serde_json::from_str::<Claims>(&text).expect("claims"), claims);
        assert!(serde_json::from_str::<Claims>(r#"{"x":1.5}"#).is_err());
    }

    #[test]
    fn cli_values() {
        assert_eq!(parse_cli("team_id=7").unwrap().1, ClaimValue::Int(7));
        assert_eq!(parse_cli("code=\"0042\"").unwrap().1, ClaimValue::Str("0042".into()));
        assert_eq!(parse_cli("on=true").unwrap().1, ClaimValue::Bool(true));
        assert_eq!(
            parse_cli("regions=[\"eu\",\"us\"]").unwrap().1,
            ClaimValue::from(vec!["eu", "us"])
        );
        assert_eq!(parse_cli("regions=[]").unwrap().1, ClaimValue::List(Vec::new()));
        assert_eq!(parse_cli("email=a@b.c").unwrap().1, ClaimValue::Str("a@b.c".into()));
        assert_eq!(parse_cli("q=a=b").unwrap().1, ClaimValue::Str("a=b".into()));
        for bad in [
            "x=1.5",
            "x=[1,\"a\"]",
            "x=99999999999999999999",
            "x={}",
            "x=null",
            "noequals",
            "Bad=1",
        ] {
            assert!(parse_cli(bad).is_err(), "{bad}");
        }
        assert!(parse_cli_all(&["a=1", "a=2"]).is_err());
        assert_eq!(
            parse_cli_all(&["a=1", "b=x"]).unwrap().canonical_json(),
            r#"{"a":1,"b":"x"}"#
        );
    }
}
