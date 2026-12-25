//! Canonical JSON for hashing.
//!
//! `schemars/preserve_order` turns on `serde_json/preserve_order` for the whole workspace, so a
//! `serde_json::Map` keeps insertion order and two equal objects can serialize differently.
//! [`canonical_json`] sorts every object's keys recursively before serializing, so hashes such as
//! an approval's `request_hash` and `target_etag` depend only on content.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

/// A JSON value with every object's keys sorted, recursively.
#[derive(Serialize)]
#[serde(untagged)]
enum Sorted<'a> {
    Object(BTreeMap<&'a str, Sorted<'a>>),
    Array(Vec<Sorted<'a>>),
    Leaf(&'a Value),
}

fn sorted(value: &Value) -> Sorted<'_> {
    match value {
        Value::Object(object) => Sorted::Object(
            object
                .iter()
                .map(|(key, value)| (key.as_str(), sorted(value)))
                .collect(),
        ),
        Value::Array(items) => Sorted::Array(items.iter().map(sorted).collect()),
        leaf => Sorted::Leaf(leaf),
    }
}

/// The compact serialization of `value` with all object keys sorted.
pub fn canonical_json(value: &Value) -> String {
    serde_json::to_string(&sorted(value)).unwrap_or_default()
}

/// `hex(sha256(canonical_json(value)))`.
pub fn canonical_hash(value: &Value) -> String {
    hex::encode(Sha256::digest(canonical_json(value).as_bytes()))
}

/// `text` as a decimal in one spelling, whatever produced it: the significant digits without
/// leading or trailing zeros and a base-10 exponent, with `-` only for a negative non-zero value.
/// `"1.50"`, `"001.5"`, `"+15E-1"`, and `"0.150e1"` are all `"15e-1"`; every zero is `"0"`. `None`
/// for text that isn't a decimal.
///
/// Target hashes use it, so they don't depend on how a laravel-rust version prints a decimal
/// (`1E-8` or `0.00000001`).
pub fn canonical_decimal(text: &str) -> Option<String> {
    let (negative, unsigned) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let (mantissa, exponent) = match unsigned.split_once(['e', 'E']) {
        Some((mantissa, exponent)) => (mantissa, exponent.parse::<i64>().ok()?),
        None => (unsigned, 0),
    };
    let (integer, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    if (integer.is_empty() && fraction.is_empty())
        || !integer
            .bytes()
            .chain(fraction.bytes())
            .all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let digits = format!("{integer}{fraction}");
    let digits = digits.trim_start_matches('0');
    if digits.is_empty() {
        return Some("0".to_owned());
    }
    let significant = digits.trim_end_matches('0');
    let exponent = exponent
        .checked_sub(i64::try_from(fraction.len()).ok()?)?
        .checked_add(i64::try_from(digits.len() - significant.len()).ok()?)?;
    Some(format!("{}{significant}e{exponent}", if negative { "-" } else { "" }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Map, json};

    #[test]
    fn key_order_never_changes_the_hash() {
        let mut forward = Map::new();
        forward.insert("b".into(), json!(1));
        forward.insert("a".into(), json!({ "y": [1, { "d": 1, "c": 2 }], "x": null }));
        let mut backward = Map::new();
        backward.insert("a".into(), json!({ "x": null, "y": [1, { "c": 2, "d": 1 }] }));
        backward.insert("b".into(), json!(1));
        let (forward, backward) = (Value::Object(forward), Value::Object(backward));

        assert_ne!(forward.to_string(), backward.to_string(), "preserve_order is active");
        assert_eq!(
            canonical_json(&forward),
            r#"{"a":{"x":null,"y":[1,{"c":2,"d":1}]},"b":1}"#
        );
        assert_eq!(canonical_hash(&forward), canonical_hash(&backward));
        assert_ne!(canonical_hash(&forward), canonical_hash(&json!({ "b": 2 })));
    }

    #[test]
    fn decimals_have_one_spelling() {
        for (text, canonical) in [
            ("1.50", "15e-1"),
            ("001.5", "15e-1"),
            ("+15E-1", "15e-1"),
            ("0.150e1", "15e-1"),
            ("1E-8", "1e-8"),
            ("0.00000001", "1e-8"),
            ("100", "1e2"),
            ("-2.500", "-25e-1"),
            ("0", "0"),
            ("-0.000", "0"),
            ("0E+3", "0"),
            (".5", "5e-1"),
            ("5.", "5e0"),
        ] {
            assert_eq!(canonical_decimal(text).as_deref(), Some(canonical), "{text}");
        }
        for text in [
            "",
            ".",
            "-",
            "1e",
            "1.2.3",
            "1_000",
            " 1",
            "abc",
            "1e9999999999999999999",
        ] {
            assert_eq!(canonical_decimal(text), None, "{text}");
        }
    }
}
