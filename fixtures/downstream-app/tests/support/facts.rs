//! Facts: plain checks on one value of a reply each, written as JSON so a recording, an exchange
//! and another implementation's client all hold the same check. Also the lint that keeps a fact
//! from becoming a snapshot of something a second server would legitimately answer differently.
//!
//! This file depends on `serde_json` alone: backroom's own tests include it by path, so there is
//! one checker, and the fixture app's standalone copy still compiles without backroom's sources.

#![allow(dead_code)]

use std::collections::BTreeMap;

use serde_json::{Map, Value};

/// What a fact is checked against: the reply's JSON (`Null` when it wasn't JSON), its headers with
/// lower-cased names, and its body as text.
pub struct Observed<'a> {
    pub json: &'a Value,
    pub headers: &'a BTreeMap<String, String>,
    pub text: &'a str,
}

/// The captured values, by name: ids, versions and the like, each with its JSON type.
pub type Known = BTreeMap<String, Value>;

/// The checks a fact may name, besides its place (`at`, `header` or `text`).
const CHECKS: &[&str] = &[
    "is",
    "not",
    "present",
    "absent",
    "type",
    "contains",
    "ids",
    "ordered_ids",
    "len",
    "every_lacks",
    "has",
    "lacks",
    "count",
];

/// The fact, as one short line: `/data ids [{p1}]`.
pub fn describe(fact: &Value) -> String {
    let place = if let Some(at) = fact.get("at").and_then(Value::as_str) {
        if at.is_empty() { "/".to_owned() } else { at.to_owned() }
    } else if let Some(header) = fact.get("header").and_then(Value::as_str) {
        format!("header {}", header.to_ascii_lowercase())
    } else {
        "body".to_owned()
    };
    let mut parts = vec![place];
    for key in CHECKS {
        match fact.get(*key) {
            Some(Value::Bool(true)) if ["present", "absent"].contains(key) => parts.push((*key).to_owned()),
            Some(value) => parts.push(format!("{key} {}", short(value))),
            None => {}
        }
    }
    if let Some(by) = fact.get("by").and_then(Value::as_str) {
        parts.push(format!("by {by}"));
    }
    parts.join(" ")
}

fn short(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(items) => format!("[{}]", items.iter().map(short).collect::<Vec<_>>().join(", ")),
        other => other.to_string(),
    }
}

/// Replaces each `{name}` in `text` with the captured value (a string as itself, anything else as
/// its JSON); `Err` names the first name nothing captured. Braces around anything but a plausible
/// name are left alone.
pub fn fill_text(text: &str, known: &Known) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        let Some(len) = rest[start..].find('}') else { break };
        let name = &rest[start + 1..start + len];
        out.push_str(&rest[..start]);
        if plausible(name) {
            match known.get(name) {
                Some(Value::String(value)) => out.push_str(value),
                Some(value) => out.push_str(&value.to_string()),
                None => return Err(name.to_owned()),
            }
        } else {
            out.push_str(&rest[start..=start + len]);
        }
        rest = &rest[start + len + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

fn plausible(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || "_:.-".contains(c))
}

/// The name in a string that is one template and nothing else (`"{tag}"`).
fn whole_template(text: &str) -> Option<&str> {
    let name = text.strip_prefix('{')?.strip_suffix('}')?;
    plausible(name).then_some(name)
}

/// An operand with its templates filled: a string that is one template becomes the captured value
/// with its type, so a captured integer id compares as an integer; a template inside a longer
/// string is interpolated as text.
pub fn fill_value(value: &Value, known: &Known) -> Result<Value, String> {
    Ok(match value {
        Value::String(text) => match whole_template(text) {
            Some(name) => known.get(name).cloned().ok_or_else(|| name.to_owned())?,
            None => Value::String(fill_text(text, known)?),
        },
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| fill_value(item, known))
                .collect::<Result<_, _>>()?,
        ),
        Value::Object(map) => {
            let mut out = Map::new();
            for (key, item) in map {
                out.insert(key.clone(), fill_value(item, known)?);
            }
            Value::Object(out)
        }
        other => other.clone(),
    })
}

/// The value at `pointer` in `json`, for a capture: anything but `null`.
pub fn capture(json: &Value, pointer: &str) -> Option<Value> {
    json.pointer(pointer).filter(|value| !value.is_null()).cloned()
}

/// Why a fact failed: what it says, and what the reply held.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub fact: String,
    pub found: String,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: found {}", self.fact, self.found)
    }
}

/// Checks `fact` against `observed`. `Err` carries the fact and what was found; a template naming
/// nothing captured fails too.
pub fn check(fact: &Value, observed: &Observed<'_>, known: &Known) -> Result<(), Failure> {
    let failure = |found: String| Failure {
        fact: describe(fact),
        found,
    };
    // A malformed operand would otherwise hold against anything.
    if let Err(rule) = shape(fact) {
        return Err(failure(format!("a malformed fact ({rule})")));
    }
    let filled = fill_value(fact, known).map_err(|name| failure(format!("no captured value `{name}`")))?;
    let header = fact.get("header").and_then(Value::as_str);
    // A pointer may name a field the host fills in (`/data/{field}`).
    let at = filled.get("at").and_then(Value::as_str);
    let found: Option<Value> = if let Some(at) = at {
        observed.json.pointer(at).cloned()
    } else if let Some(name) = header {
        observed
            .headers
            .get(&name.to_ascii_lowercase())
            .map(|value| Value::String(value.clone()))
    } else if fact.get("text").and_then(Value::as_bool) == Some(true) {
        Some(Value::String(observed.text.to_owned()))
    } else {
        return Err(failure("a fact without `at`, `header` or `text`".to_owned()));
    };
    let shown = || found.as_ref().map_or_else(|| "nothing".to_owned(), short);
    let fail = |found: String| Err(failure(found));
    // An identity compares as text: a server may send a key as a string or a number.
    let last = at.and_then(|at| at.rsplit('/').next()).unwrap_or("");
    let same = |a: Option<&Value>, b: &Value| match a {
        Some(a) if is_identity(last) => same_identity(a, b),
        Some(a) => a == b,
        None => false,
    };
    if let Some(expected) = filled.get("is")
        && !same(found.as_ref(), expected)
    {
        return fail(shown());
    }
    if let Some(unwanted) = filled.get("not")
        && same(found.as_ref(), unwanted)
    {
        return fail(shown());
    }
    if filled.get("present") == Some(&Value::Bool(true)) && found.is_none() {
        return fail("nothing".to_owned());
    }
    if filled.get("absent") == Some(&Value::Bool(true)) && found.is_some() {
        return fail(shown());
    }
    if let Some(kind) = filled.get("type").and_then(Value::as_str)
        && found.as_ref().map(type_of) != Some(kind)
    {
        return fail(found.as_ref().map_or("nothing", type_of).to_owned());
    }
    if let Some(text) = filled.get("contains").and_then(Value::as_str)
        && !found
            .as_ref()
            .and_then(Value::as_str)
            .is_some_and(|body| body.contains(text))
    {
        return fail(shown());
    }
    let rows = || found.as_ref().and_then(Value::as_array);
    for (key, ordered) in [("ids", false), ("ordered_ids", true)] {
        if let Some(expected) = filled.get(key).and_then(Value::as_array) {
            let Some(rows) = rows() else { return fail(shown()) };
            let Some(mut now) = rows
                .iter()
                .map(|row| id_text(&row["id"]))
                .collect::<Option<Vec<String>>>()
            else {
                return fail("a row without a string or integer `id`".to_owned());
            };
            let Some(mut want) = expected.iter().map(id_text).collect::<Option<Vec<String>>>() else {
                return fail(format!("`{key}` names something that isn't a key"));
            };
            if !ordered {
                now.sort();
                want.sort();
            }
            if now != want {
                return fail(format!("[{}]", now.join(", ")));
            }
        }
    }
    if let Some(n) = filled.get("len").and_then(Value::as_u64) {
        match rows() {
            Some(rows) if rows.len() as u64 == n => {}
            Some(rows) => return fail(format!("{} items", rows.len())),
            None => return fail(shown()),
        }
    }
    if let Some(key) = filled.get("every_lacks").and_then(Value::as_str) {
        let Some(rows) = rows() else { return fail(shown()) };
        if let Some(row) = rows.iter().find(|row| row.get(key).is_some()) {
            return fail(format!(
                "a row with `{key}`: {}",
                row.get("id").and_then(id_text).unwrap_or_else(|| "?".to_owned())
            ));
        }
    }
    let by = filled.get("by").and_then(Value::as_str);
    let element = |item: &Value| match by {
        Some(key) => item.get(key).cloned().unwrap_or(Value::Null),
        None => item.clone(),
    };
    let by_identity = by.is_some_and(is_identity);
    for (key, wanted) in [("has", true), ("lacks", false)] {
        if let Some(values) = filled.get(key).and_then(Value::as_array) {
            let Some(rows) = rows() else { return fail(shown()) };
            let held: Vec<Value> = rows.iter().map(element).collect();
            for value in values {
                let holds = held.iter().any(|item| {
                    if by_identity {
                        same_identity(item, value)
                    } else {
                        item == value
                    }
                });
                if holds != wanted {
                    let shown: Vec<String> = held.iter().map(short).collect();
                    return fail(format!("[{}]", shown.join(", ")));
                }
            }
        }
    }
    if let Some(count) = filled.get("count") {
        let Some(rows) = rows() else { return fail(shown()) };
        let wanted = count.get("is").and_then(Value::as_u64).unwrap_or(0);
        let empty = Map::new();
        let filter = count.get("where").and_then(Value::as_object).unwrap_or(&empty);
        let n = rows
            .iter()
            .filter(|row| {
                filter.iter().all(|(key, value)| match row.get(key) {
                    Some(held) if is_identity(key) => same_identity(held, value),
                    held => held == Some(value),
                })
            })
            .count() as u64;
        if n != wanted {
            return fail(format!("{n} matching"));
        }
    }
    Ok(())
}

/// A key as text: a string, or an integer as its digits. Anything else (`null`, a boolean, a
/// fraction) isn't a key, so it doesn't equal one spelled the same way.
fn id_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) if number.is_i64() || number.is_u64() => Some(number.to_string()),
        _ => None,
    }
}

/// Two identities: equal as text when both are keys (`"7"` and `7`), and as JSON otherwise (so
/// `null` is still `null`, and never `"null"`).
fn same_identity(a: &Value, b: &Value) -> bool {
    match (id_text(a), id_text(b)) {
        (Some(a), Some(b)) => a == b,
        _ => a == b,
    }
}

/// The JSON type names `type` takes.
const TYPES: &[&str] = &["null", "boolean", "integer", "number", "string", "array", "object"];

/// The operands' own shapes: a check given the wrong kind of operand would hold against anything
/// (`len "3"`, `type 5`, `present "yes"`). `Err` names what's wrong.
pub fn shape(fact: &Value) -> Result<(), String> {
    let Some(map) = fact.as_object() else {
        return Err("shape: a fact is an object".to_owned());
    };
    for key in ["present", "absent"] {
        if map.get(key).is_some_and(|value| value != &Value::Bool(true)) {
            return Err(format!("shape: `{key}` takes `true`"));
        }
    }
    if let Some(kind) = map.get("type")
        && !kind.as_str().is_some_and(|kind| TYPES.contains(&kind))
    {
        return Err(format!("shape: `type` takes one of {}", TYPES.join(", ")));
    }
    for key in ["contains", "every_lacks", "by"] {
        if map.get(key).is_some_and(|value| !value.is_string()) {
            return Err(format!("shape: `{key}` takes a string"));
        }
    }
    if map.get("len").is_some_and(|value| value.as_u64().is_none()) {
        return Err("shape: `len` takes a count".to_owned());
    }
    if map.contains_key("by") && !map.contains_key("has") && !map.contains_key("lacks") {
        return Err("shape: `by` goes with `has` or `lacks`".to_owned());
    }
    for key in ["has", "lacks", "ids", "ordered_ids"] {
        if map.get(key).is_some_and(|items| !items.is_array()) {
            return Err(format!("shape: `{key}` takes an array"));
        }
    }
    if let Some(count) = map.get("count")
        && (!count.get("where").is_some_and(Value::is_object) || count.get("is").and_then(Value::as_u64).is_none())
    {
        return Err("shape: `count` takes `where` and `is`".to_owned());
    }
    Ok(())
}

/// The JSON type's name, with integers apart from other numbers.
pub fn type_of(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(number) if number.is_i64() || number.is_u64() => "integer",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// Refuses a fact that would hold only for this server's run: `path` is the request's path, for
/// the order rule. `Err` names the rule.
pub fn lint(fact: &Value, path: &str) -> Result<(), String> {
    let Some(map) = fact.as_object() else {
        return Err("shape: a fact is an object".to_owned());
    };
    let places = ["at", "header", "text"]
        .iter()
        .filter(|key| map.contains_key(**key))
        .count();
    if places != 1 {
        return Err("shape: a fact names one place: `at`, `header` or `text`".to_owned());
    }
    for key in map.keys() {
        if !CHECKS.contains(&key.as_str()) && !["at", "header", "text", "by"].contains(&key.as_str()) {
            return Err(format!("shape: unknown key `{key}`"));
        }
    }
    if !CHECKS.iter().any(|key| map.contains_key(*key)) {
        return Err("shape: a fact names a check".to_owned());
    }
    if map.contains_key("contains") && map.get("text") != Some(&Value::Bool(true)) {
        return Err("shape: `contains` checks a text body".to_owned());
    }
    shape(fact)?;
    let pointer = map.get("at").and_then(Value::as_str);
    let header = map.get("header").and_then(Value::as_str).map(str::to_ascii_lowercase);
    let segments: Vec<&str> = pointer.map(|at| at.split('/').skip(1).collect()).unwrap_or_default();
    let last = pointer
        .and_then(|_| segments.last().copied())
        .or(header.as_deref())
        .unwrap_or("");
    let value_checks = ["is", "not"];

    // 1. A snapshot: an object or an array to equal.
    for key in value_checks {
        if map.get(key).is_some_and(|value| value.is_object() || value.is_array()) {
            return Err(format!(
                "1 snapshot: `{key}` takes one scalar, not an object or an array"
            ));
        }
    }
    // 6. Prose: translated text, whatever the value.
    let prose = segments.contains(&"message") || segments.windows(3).any(|w| w[0] == "error" && w[1] == "fields");
    if prose
        && let Some(key) = CHECKS
            .iter()
            .find(|key| map.contains_key(**key) && !["present", "absent", "type"].contains(*key))
    {
        return Err(format!(
            "6 prose: `{key}` on translated text; check its code or key instead"
        ));
    }
    // 2. Opaque or per-run values: only through a capture.
    let opaque =
        ["trace_id", "etag", "version", "current_version", "expected_version"].contains(&last) || last.ends_with("_at");
    if opaque {
        for key in value_checks {
            if map.get(key).is_some_and(|value| !holds_template(value)) {
                return Err(format!("2 opaque: `{key}` on `{last}` needs a {{capture}}"));
            }
        }
    }
    // 5. An identity written literally.
    let identity = last == "id" || last.ends_with("_id");
    if identity && pointer.is_some() {
        for key in value_checks {
            if map.get(key).is_some_and(|value| !holds_template(value)) {
                return Err(format!("5 identity: `{key}` on `{last}` needs a {{capture}}"));
            }
        }
    }
    for key in ["ids", "ordered_ids"] {
        if let Some(items) = map.get(key) {
            let Some(items) = items.as_array() else {
                return Err(format!("shape: `{key}` takes an array"));
            };
            if items
                .iter()
                .any(|item| !item.is_array() && !item.is_object() && !holds_template(item))
            {
                return Err(format!("5 identity: `{key}` elements are {{captures}}"));
            }
        }
    }
    if map.get("by").and_then(Value::as_str).is_some_and(is_identity) {
        for key in ["has", "lacks"] {
            if map
                .get(key)
                .and_then(Value::as_array)
                .is_some_and(|items| items.iter().any(|item| is_scalar(item) && !holds_template(item)))
            {
                return Err(format!("5 identity: `{key}` by a key takes {{captures}}"));
            }
        }
    }
    if let Some(filter) = map
        .get("count")
        .and_then(|count| count.get("where"))
        .and_then(Value::as_object)
    {
        for (key, value) in filter {
            let is_identity = key == "id" || key.ends_with("_id");
            if is_identity && is_scalar(value) && !holds_template(value) {
                return Err(format!("5 identity: `count.where.{key}` needs a {{capture}}"));
            }
        }
    }
    // 7. Membership operands are scalars.
    for key in ["has", "lacks", "ids", "ordered_ids"] {
        if let Some(items) = map.get(key) {
            let Some(items) = items.as_array() else {
                return Err(format!("shape: `{key}` takes an array"));
            };
            if items.iter().any(|item| !is_scalar(item)) {
                return Err(format!("7 operand: `{key}` takes scalars"));
            }
        }
    }
    if let Some(count) = map.get("count") {
        let Some(filter) = count.get("where").and_then(Value::as_object) else {
            return Err("shape: `count` takes `where` and `is`".to_owned());
        };
        if filter.values().any(|value| !is_scalar(value)) {
            return Err("7 operand: `count.where` takes scalars".to_owned());
        }
        if count.get("is").and_then(Value::as_u64).is_none() {
            return Err("shape: `count` takes `where` and `is`".to_owned());
        }
    }
    // 3. A generated value written literally.
    let mut generated = None;
    walk_strings(fact, &mut |text| {
        if generated.is_none() {
            generated = generated_in(text);
        }
    });
    if let Some(text) = generated {
        return Err(format!("3 generated: `{text}` looks generated; capture it"));
    }
    // 4. An order the request didn't ask for.
    if map.contains_key("ordered_ids") && !path.contains("sort=") {
        return Err("4 order: `ordered_ids` needs a `sort=` in the request".to_owned());
    }
    // A row by its place in a list: only in an order the request asked for.
    let positional = segments
        .windows(2)
        .any(|pair| pair[0] == "data" && !pair[1].is_empty() && pair[1].chars().all(|c| c.is_ascii_digit()));
    if positional && !path.contains("sort=") {
        return Err("4 order: a row by its place needs a `sort=` in the request; use `has` or `count`".to_owned());
    }
    Ok(())
}

/// `id` and `…_id`: an identity, compared as text.
fn is_identity(key: &str) -> bool {
    key == "id" || key.ends_with("_id")
}

fn is_scalar(value: &Value) -> bool {
    !value.is_array() && !value.is_object()
}

fn holds_template(value: &Value) -> bool {
    value.as_str().is_some_and(|text| {
        let mut rest = text;
        while let Some(start) = rest.find('{') {
            let Some(len) = rest[start..].find('}') else {
                return false;
            };
            if plausible(&rest[start + 1..start + len]) {
                return true;
            }
            rest = &rest[start + len + 1..];
        }
        false
    })
}

fn walk_strings(value: &Value, visit: &mut impl FnMut(&str)) {
    match value {
        Value::String(text) => visit(text),
        Value::Array(items) => items.iter().for_each(|item| walk_strings(item, visit)),
        Value::Object(map) => map.values().for_each(|item| walk_strings(item, visit)),
        _ => {}
    }
}

/// The first generated value in `text`, alone or as a part of it (a run id in a `Location` path,
/// a time in a sentence).
pub fn generated_in(text: &str) -> Option<String> {
    if looks_generated(text) {
        return Some(text.to_owned());
    }
    text.split(|c: char| "/?&=,; \"'()<>#[]".contains(c))
        .find(|part| looks_generated(part))
        .map(str::to_owned)
}

/// A UUID, a ULID, an upload or token id, or an RFC 3339 time.
pub fn looks_generated(text: &str) -> bool {
    let hex = |part: &str, n: usize| part.len() == n && part.chars().all(|c| c.is_ascii_hexdigit());
    let uuid = {
        let parts: Vec<&str> = text.split('-').collect();
        parts.len() == 5
            && hex(parts[0], 8)
            && hex(parts[1], 4)
            && hex(parts[2], 4)
            && hex(parts[3], 4)
            && hex(parts[4], 12)
    };
    let ulid = text.len() == 26
        && text
            .chars()
            .all(|c| c.is_ascii_digit() || (c.is_ascii_uppercase() && !"ILOU".contains(c)));
    let prefixed = ["upl_", "bkrm_", "brs_"].iter().any(|prefix| {
        text.strip_prefix(prefix)
            .is_some_and(|rest| rest.len() >= 8 && rest.chars().all(|c| c.is_ascii_alphanumeric() || "_-".contains(c)))
    });
    let bytes = text.as_bytes();
    let time = bytes.len() >= 20
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[10] == b'T'
        && bytes[13] == b':'
        && bytes[..4].iter().all(u8::is_ascii_digit);
    uuid || ulid || prefixed || time
}

/// Runs the shared fact vectors (`facts.json`): each case's fact against its reply, and the lint's
/// refused and accepted cases. Returns one line per case that disagreed.
pub fn run_cases(cases: &Value) -> Vec<String> {
    let mut wrong = Vec::new();
    let empty = BTreeMap::new();
    for case in cases["checks"].as_array().into_iter().flatten() {
        let name = case["name"].as_str().unwrap_or("?");
        let known: Known = case["known"]
            .as_object()
            .map(|map| map.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default();
        let headers: BTreeMap<String, String> = case["headers"]
            .as_object()
            .map(|map| {
                map.iter()
                    .map(|(k, v)| (k.to_ascii_lowercase(), v.as_str().unwrap_or_default().to_owned()))
                    .collect()
            })
            .unwrap_or_default();
        let text = case["text"].as_str().unwrap_or_default().to_owned();
        let json = case.get("json").cloned().unwrap_or(Value::Null);
        let observed = Observed {
            json: &json,
            headers: if headers.is_empty() { &empty } else { &headers },
            text: &text,
        };
        let held = check(&case["fact"], &observed, &known).is_ok();
        if held != case["holds"].as_bool().unwrap_or(false) {
            wrong.push(format!("check {name}: held = {held}"));
        }
    }
    for case in cases["lint"].as_array().into_iter().flatten() {
        let name = case["name"].as_str().unwrap_or("?");
        let path = case["path"].as_str().unwrap_or("/");
        let verdict = lint(&case["fact"], path);
        match (case.get("refused").and_then(Value::as_str), verdict) {
            (Some(rule), Err(why)) if why.starts_with(rule) => {}
            (None, Ok(())) => {}
            (want, got) => wrong.push(format!("lint {name}: wanted {want:?}, got {got:?}")),
        }
    }
    wrong
}
