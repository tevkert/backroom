//! The `x-routes` table, generated from backroom's route table, and the matcher both test suites
//! use to find a request's entry.
//!
//! Each entry is a route as registered (method, path relative to its mount), which mounts it is
//! on, and the replies it may answer, by status:
//! - a `$def` name, or a list of names (the reply matches one of them);
//! - `null`: no body;
//! - `"*"`: any body and any content type (files, artifacts, exports);
//! - `"unchecked"`: not described yet.
//!
//! A status class (`"4xx"`) is the route's default for that class. The bundle's `x-errors` is the
//! default for every route. On the session mount an entry's `session` replies come first: the
//! session's authentication can answer `409 identity_changed` on any route, so each entry's `409`
//! there is generated as its own `409` plus [`IDENTITY_CHANGED`].

use backroom::__wire::routes::{self as table, ERRORS, ROUTES, Reply};
use serde_json::{Map, Value, json};

use crate::UNCHECKED;

/// The `$def` of the session mount's `409 identity_changed`.
pub const IDENTITY_CHANGED: &str = "IdentityChangedEnvelope";

fn reply_json(reply: Reply) -> Value {
    match reply {
        Reply::Def(name) => Value::from(name),
        Reply::AnyOf(names) => json!(names),
        Reply::Empty => Value::Null,
        Reply::Star => Value::from("*"),
    }
}

const BOTH: &str = "both";
const SESSION: &str = "session";

fn replies_json(replies: &[(&str, Reply)]) -> Map<String, Value> {
    replies
        .iter()
        .map(|(status, reply)| ((*status).to_owned(), reply_json(*reply)))
        .collect()
}

/// `x-errors`.
pub(crate) fn default_errors() -> Value {
    Value::Object(replies_json(ERRORS))
}

/// `x-routes`.
pub(crate) fn table() -> Value {
    let errors = replies_json(ERRORS);
    let mut entries = Vec::new();
    for route in ROUTES {
        let mut replies = replies_json(route.replies);
        // The session's `409`: what the route answers anyway, plus `identity_changed`.
        let conflict = match replies
            .get("409")
            .or_else(|| replies.get("4xx"))
            .or_else(|| errors.get("4xx"))
        {
            Some(Value::String(text)) if text == UNCHECKED => Value::from(UNCHECKED),
            Some(own) => {
                let mut names: Vec<Value> = match own {
                    Value::Array(names) => names.clone(),
                    other => vec![other.clone()],
                };
                names.push(Value::from(IDENTITY_CHANGED));
                Value::Array(names)
            }
            None => Value::from(IDENTITY_CHANGED),
        };
        let mount = match route.mount {
            table::Mount::Both => BOTH,
            table::Mount::Session => SESSION,
        };
        let mut entry = json!({ "method": route.method, "path": route.path, "mount": mount });
        if mount == SESSION {
            replies.insert("409".to_owned(), conflict);
            entry["replies"] = Value::Object(replies);
        } else {
            entry["replies"] = Value::Object(replies);
            entry["session"] = json!({ "409": conflict });
        }
        entries.push(entry);
    }
    Value::Array(entries)
}

/// Which mount a request came in on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mount {
    /// `{web_path}/api/v2`, the SPA's.
    Session,
    /// The panel's `api_path()`, for tokens.
    Bearer,
}

impl Mount {
    /// `session` or `bearer`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::Bearer => "bearer",
        }
    }
}

/// Which mounts an entry is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MountRule {
    /// Both mounts.
    Both,
    /// The session mount only.
    Session,
}

impl MountRule {
    /// Whether a request on `mount` can reach the entry.
    pub fn allows(self, mount: Mount) -> bool {
        self == Self::Both || mount == Mount::Session
    }
}

/// One `x-routes` entry.
#[derive(Clone, Debug)]
pub struct RouteEntry {
    /// `GET`, `POST`, .., or `ANY`.
    pub method: String,
    /// The path as registered, relative to the mount.
    pub path: String,
    /// Which mounts it is on.
    pub mount: MountRule,
    /// Its replies, by status or status class.
    pub replies: Map<String, Value>,
    /// The replies that come first on the session mount.
    pub session: Map<String, Value>,
}

impl RouteEntry {
    /// `"GET /resources/{slug}"`.
    pub fn label(&self) -> String {
        format!("{} {}", self.method, self.path)
    }
}

/// What a status's reply must be.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Expect {
    /// One of these `$def`s.
    Defs(Vec<String>),
    /// No body.
    Empty,
    /// Anything.
    Any,
    /// Not described yet.
    Unchecked,
}

impl Expect {
    fn of(value: &Value) -> Result<Self, String> {
        match value {
            Value::Null => Ok(Self::Empty),
            Value::String(text) if text == "*" => Ok(Self::Any),
            Value::String(text) if text == UNCHECKED => Ok(Self::Unchecked),
            Value::String(name) => Ok(Self::Defs(vec![name.clone()])),
            Value::Array(names) => names
                .iter()
                .map(|name| {
                    name.as_str()
                        .map(str::to_owned)
                        .ok_or_else(|| format!("not a $def name: {name}"))
                })
                .collect::<Result<_, _>>()
                .map(Self::Defs),
            other => Err(format!("not a reply value: {other}")),
        }
    }
}

/// What the matcher found for a request.
#[derive(Clone, Copy, Debug)]
pub enum Matched<'a> {
    /// A `HEAD` request: never checked (it has no body).
    Skip,
    /// The entry that answers it.
    Route(&'a RouteEntry),
    /// A route has the path but not the method: laravel answers `405`.
    MethodNotAllowed,
    /// No entry has the path.
    NotFound,
}

/// The parsed `x-routes` and `x-errors` of a bundle.
#[derive(Clone, Debug)]
pub struct Routes {
    entries: Vec<RouteEntry>,
    errors: Map<String, Value>,
}

impl Routes {
    /// Reads the table from a bundle.
    ///
    /// # Errors
    ///
    /// When `x-routes` or `x-errors` isn't shaped as [`bundle`](crate::bundle) writes it.
    pub fn from_bundle(bundle: &Value) -> Result<Self, String> {
        let errors = bundle["x-errors"].as_object().cloned().ok_or("no x-errors object")?;
        let entries = bundle["x-routes"]
            .as_array()
            .ok_or("no x-routes array")?
            .iter()
            .map(|entry| {
                let text = |key: &str| {
                    entry[key]
                        .as_str()
                        .map(str::to_owned)
                        .ok_or_else(|| format!("an x-routes entry without `{key}`: {entry}"))
                };
                let mount = match text("mount")?.as_str() {
                    BOTH => MountRule::Both,
                    SESSION => MountRule::Session,
                    other => return Err(format!("an unknown mount `{other}`")),
                };
                Ok(RouteEntry {
                    method: text("method")?,
                    path: text("path")?,
                    mount,
                    replies: entry["replies"].as_object().cloned().unwrap_or_default(),
                    session: entry["session"].as_object().cloned().unwrap_or_default(),
                })
            })
            .collect::<Result<_, String>>()?;
        Ok(Self { entries, errors })
    }

    /// Every entry, in table order.
    pub fn entries(&self) -> &[RouteEntry] {
        &self.entries
    }

    /// Finds the entry for `method` on `path`, the request path with its mount prefix removed
    /// (the query string, if any, is ignored).
    ///
    /// Like the router: the path is matched first, over every method. Among the paths that match,
    /// the one with a literal segment where the others have a parameter wins, then a parameter
    /// over a catch-all. Then the method: the path's own entry for it, or its `ANY` entry, or
    /// [`Matched::MethodNotAllowed`].
    pub fn find(&self, method: &str, path: &str, mount: Mount) -> Matched<'_> {
        if method.eq_ignore_ascii_case("HEAD") {
            return Matched::Skip;
        }
        let path = path.split(['?', '#']).next().unwrap_or_default();
        let path = path.strip_prefix('/').unwrap_or(path);
        let segments: Vec<&str> = path.split('/').collect();
        let mut best: Option<(Vec<u8>, &str)> = None;
        for entry in self.entries.iter().filter(|entry| entry.mount.allows(mount)) {
            let Some(rank) = rank(&entry.path, &segments) else {
                continue;
            };
            if best.as_ref().is_none_or(|(best, _)| rank < *best) {
                best = Some((rank, &entry.path));
            }
        }
        let Some((_, pattern)) = best else {
            return Matched::NotFound;
        };
        let at_path = || {
            self.entries
                .iter()
                .filter(move |entry| entry.mount.allows(mount) && entry.path == pattern)
        };
        at_path()
            .find(|entry| entry.method.eq_ignore_ascii_case(method))
            .or_else(|| at_path().find(|entry| entry.method == "ANY"))
            .map_or(Matched::MethodNotAllowed, Matched::Route)
    }

    /// What `entry` may answer with `status` on `mount`, or `None` when the status isn't in the
    /// contract.
    ///
    /// # Errors
    ///
    /// When the table holds something other than a reply value.
    pub fn expect(&self, entry: &RouteEntry, status: u16, mount: Mount) -> Result<Option<Expect>, String> {
        let exact = status.to_string();
        let class = format!("{}xx", status / 100);
        let session = (mount == Mount::Session).then_some(&entry.session);
        let found = session
            .and_then(|session| session.get(&exact))
            .or_else(|| entry.replies.get(&exact))
            .or_else(|| session.and_then(|session| session.get(&class)))
            .or_else(|| entry.replies.get(&class))
            .or_else(|| self.errors.get(&class));
        found.map(Expect::of).transpose()
    }
}

/// How `pattern` matches `segments`: one rank per segment (literal 0, parameter 1, catch-all 2),
/// so the lowest rank is the most specific match. `None` when it doesn't match.
fn rank(pattern: &str, segments: &[&str]) -> Option<Vec<u8>> {
    let pattern = pattern.strip_prefix('/').unwrap_or(pattern);
    let parts: Vec<&str> = pattern.split('/').collect();
    let mut rank = Vec::with_capacity(parts.len());
    for (index, part) in parts.iter().enumerate() {
        if part.starts_with("{*") {
            let rest = &segments[index.min(segments.len())..];
            if rest.is_empty() || rest.join("/").is_empty() {
                return None;
            }
            rank.push(2);
            return Some(rank);
        }
        let segment = segments.get(index)?;
        if part.starts_with('{') {
            if segment.is_empty() {
                return None;
            }
            rank.push(1);
        } else if part == segment {
            rank.push(0);
        } else {
            return None;
        }
    }
    (parts.len() == segments.len()).then_some(rank)
}
