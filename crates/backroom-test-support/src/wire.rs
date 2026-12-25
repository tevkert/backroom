//! Checks every JSON reply of the admin API against the wire contract (`backroom-contract`).
//!
//! [`with_wire_contract`] installs [`WireContract`], a global middleware that runs after method
//! spoofing (so it sees the method the router sees). For a request under one of the app's API
//! mounts it matches the route, looks up what the route may answer with the reply's status, and
//! validates a JSON body against the named `$def`s. A reply that breaks the contract becomes a
//! `599` whose plain-text body says why, so the test's own status assertion fails and prints it.
//! The violation is also kept in the app's [`ContractLog`] (for [`assert_contract_clean`]) and
//! appended to a file under the workspace's `target/wire-contract/violations/`, which the gate
//! checks after a run, so a test that never looks at a status can't hide one.
//!
//! The middleware never panics: a panic there would become laravel's own `500`.
//!
//! `BACKROOM_WIRE_CONTRACT=report` records violations without rewriting replies, and records every
//! `(route, status, def)` the suite exercises, as JSON lines under `target/wire-contract/report/`.
//! Any other value fails every API request, so a typo can't switch the check off.
//!
//! `BACKROOM_WIRE_SHAPES=1`, on top of either mode, also records each JSON reply's shape (its keys
//! in order and its values' JSON types, see [`skeleton`]) with the test and route that produced it,
//! under `target/wire-contract/shapes/`. Two runs' sorted shapes are equal when a change kept every
//! reply's keys, their order and their types: `scripts/wire-contract.sh shapes` prints them.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use backroom_contract::{Expect, Matched, Mount, Routes};
use http_body_util::BodyExt as _;
use jsonschema::error::ValidationErrorKind;
use laravel::foundation::{Application, ApplicationBuilder};
use laravel::http::{HeaderValue, Middleware, Next, Request, Response};
use serde::Serialize;
use serde_json::Value;

/// The header a rewritten reply carries.
pub const VIOLATION_HEADER: &str = "x-backroom-contract-violation";

/// The status a rewritten reply has: outside every range a route answers.
pub const VIOLATION_STATUS: u16 = 599;

/// The directory under [`output_dir`] that holds the standard contract's violations, which
/// `scripts/wire-contract.sh check` reads after a run.
pub const VIOLATIONS_DIR: &str = "violations";

/// The directory under [`output_dir`] where report mode records the standard contract's replies.
/// The gate fails when it holds a violation: that run didn't enforce the contract.
pub const REPORT_DIR: &str = "report";

/// The directory under [`output_dir`] where `BACKROOM_WIRE_SHAPES=1` records the standard
/// contract's reply shapes.
pub const SHAPES_DIR: &str = "shapes";

/// How much of the original body a diagnostic quotes.
const BODY_EXCERPT: usize = 2048;

/// One reply that broke the contract.
#[derive(Clone, Debug, Serialize)]
pub struct ContractViolation {
    /// The request's method.
    pub method: String,
    /// The request's path, with its mount prefix.
    pub path: String,
    /// `session` or `bearer`.
    pub mount: &'static str,
    /// The route's entry (`GET /resources/{slug}`), when one matched.
    pub route: Option<String>,
    /// The reply's status.
    pub status: u16,
    /// The `$def`s the reply was checked against.
    pub def: Option<String>,
    /// Where in the body (a JSON pointer).
    pub pointer: String,
    /// Where in the contract (a JSON pointer into the bundle).
    pub schema_path: String,
    /// What is wrong.
    pub message: String,
    /// The start of the original body.
    pub body: String,
}

impl std::fmt::Display for ContractViolation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "backroom wire contract violation")?;
        writeln!(f, "  request:  {} {} ({} mount)", self.method, self.path, self.mount)?;
        writeln!(f, "  route:    {}", self.route.as_deref().unwrap_or("(none)"))?;
        writeln!(
            f,
            "  status:   {} → {}",
            self.status,
            self.def.as_deref().unwrap_or("(nothing)")
        )?;
        if !self.pointer.is_empty() || !self.schema_path.is_empty() {
            writeln!(
                f,
                "  at:       {} (schema #{})",
                display_pointer(&self.pointer),
                self.schema_path
            )?;
        }
        writeln!(f, "  error:    {}", self.message)?;
        write!(f, "  body:     {}", self.body)
    }
}

fn display_pointer(pointer: &str) -> &str {
    if pointer.is_empty() { "/" } else { pointer }
}

/// The violations an app's replies collected, in order, and how many replies were checked.
#[derive(Debug, Default)]
pub struct ContractLog {
    violations: Mutex<Vec<ContractViolation>>,
    checked: AtomicUsize,
}

impl ContractLog {
    /// How many replies under an API mount the check has seen: proof that it runs.
    pub fn checked(&self) -> usize {
        self.checked.load(Ordering::Relaxed)
    }

    fn push(&self, violation: ContractViolation) {
        if let Ok(mut violations) = self.violations.lock() {
            violations.push(violation);
        }
    }

    /// Takes every violation collected so far.
    pub fn drain(&self) -> Vec<ContractViolation> {
        self.violations
            .lock()
            .map(|mut violations| std::mem::take(&mut *violations))
            .unwrap_or_default()
    }
}

/// A contract: its bundle, a hash naming it in the validator cache, and its route table.
struct Contract {
    bundle: Value,
    hash: u64,
    routes: Routes,
    /// Where its violations are appended: [`VIOLATIONS_DIR`] for the standard contract, which the
    /// gate checks, and `self-test` for a test's overridden one, whose violations are deliberate.
    file: &'static str,
    /// Where report mode records: [`REPORT_DIR`] for the standard contract, `self-test-report`
    /// for an overridden one.
    report: &'static str,
    /// Where shapes are recorded: [`SHAPES_DIR`] for the standard contract, `self-test-shapes` for
    /// an overridden one.
    shapes: &'static str,
}

impl Contract {
    fn new(bundle: Value, file: &'static str) -> Self {
        let routes = Routes::from_bundle(&bundle).unwrap_or_else(|error| panic!("the wire contract's table: {error}"));
        let mut hasher = DefaultHasher::new();
        bundle.to_string().hash(&mut hasher);
        Self {
            hash: hasher.finish(),
            bundle,
            routes,
            file,
            report: if file == VIOLATIONS_DIR {
                REPORT_DIR
            } else {
                "self-test-report"
            },
            shapes: if file == VIOLATIONS_DIR {
                SHAPES_DIR
            } else {
                "self-test-shapes"
            },
        }
    }
}

/// The contract `backroom-contract` builds, once per process.
fn standard() -> Arc<Contract> {
    static STANDARD: OnceLock<Arc<Contract>> = OnceLock::new();
    Arc::clone(STANDARD.get_or_init(|| Arc::new(Contract::new(backroom_contract::bundle(), VIOLATIONS_DIR))))
}

/// A compiled validator for `target` (a JSON pointer into the bundle), shared by every app in the
/// process that uses the same bundle.
fn validator(contract: &Contract, target: &str) -> Result<Arc<jsonschema::Validator>, String> {
    type Cache = Mutex<HashMap<(u64, String), Arc<jsonschema::Validator>>>;
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let key = (contract.hash, target.to_owned());
    if let Some(found) = cache.lock().ok().and_then(|cache| cache.get(&key).cloned()) {
        return Ok(found);
    }
    let mut schema = contract.bundle.clone();
    if let Some(map) = schema.as_object_mut() {
        map.remove("x-routes");
        map.remove("x-errors");
        map.insert("$ref".to_owned(), Value::from(format!("#{target}")));
    }
    let compiled = jsonschema::draft202012::options()
        .should_validate_formats(true)
        .build(&schema)
        .map(Arc::new)
        .map_err(|error| format!("the contract doesn't compile at {target}: {error}"))?;
    if let Ok(mut cache) = cache.lock() {
        cache.insert(key, Arc::clone(&compiled));
    }
    Ok(compiled)
}

/// Why a value doesn't match a `$def`.
#[derive(Debug)]
struct Failure {
    pointer: String,
    schema_path: String,
    message: String,
}

fn truncate(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    let mut end = limit;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

/// Validates `value` against `def`; `None` when it matches.
fn check_def(contract: &Contract, def: &str, value: &Value) -> Result<Option<Failure>, String> {
    let validator = validator(contract, &format!("/$defs/{def}"))?;
    Ok(validator.iter_errors(value).next().map(|error| explain(&error)))
}

/// The diagnostic for `error`. For a failed `oneOf` / `anyOf`, the branch the value was meant for
/// (the one whose tags match, or the only one whose required keys are all there) explains it
/// better than the union does, so its first error is reported instead.
fn explain(error: &jsonschema::ValidationError<'_>) -> Failure {
    if let ValidationErrorKind::AnyOf { context } | ValidationErrorKind::OneOfNotValid { context } = error.kind()
        && let Some(branch) = intended_branch(error.instance_path().as_str(), context)
        && let Some(first) = context[branch].first()
    {
        return explain(first);
    }
    Failure {
        pointer: error.instance_path().as_str().to_owned(),
        schema_path: error.schema_path().as_str().to_owned(),
        message: truncate(&error.to_string(), 600),
    }
}

/// Which branch of a failed union the value was meant for, judged from each branch's errors.
fn intended_branch(at: &str, branches: &[Vec<jsonschema::ValidationError<'static>>]) -> Option<usize> {
    let child = |path: &str| {
        path.strip_prefix(at)
            .is_some_and(|rest| rest.len() > 1 && rest[1..].find('/').is_none())
    };
    // A branch for another type (`null` beside an object) isn't the one.
    let typed: Vec<usize> = (0..branches.len())
        .filter(|&index| {
            !branches[index].iter().any(|error| {
                matches!(error.kind(), ValidationErrorKind::Type { .. }) && error.instance_path().as_str() == at
            })
        })
        .collect();
    if typed.len() == 1 {
        return typed.first().copied();
    }
    // A branch whose tag (a `const` on one of the value's own keys) differs isn't the one.
    let tagged: Vec<usize> = typed
        .iter()
        .copied()
        .filter(|&index| {
            !branches[index].iter().any(|error| {
                matches!(
                    error.kind(),
                    ValidationErrorKind::Constant { .. } | ValidationErrorKind::Enum { .. }
                ) && child(error.instance_path().as_str())
            })
        })
        .collect();
    if tagged.len() == 1 {
        return tagged.first().copied();
    }
    // Among the rest, the only one with all its required keys.
    let complete: Vec<usize> = tagged
        .iter()
        .copied()
        .filter(|&index| {
            !branches[index].iter().any(|error| {
                matches!(error.kind(), ValidationErrorKind::Required { .. }) && error.instance_path().as_str() == at
            })
        })
        .collect();
    (complete.len() == 1).then(|| complete[0])
}

/// Whether the content type is JSON (`application/json` or `…+json`).
fn is_json(content_type: &str) -> bool {
    let media = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    media == "application/json" || (media.starts_with("application/") && media.ends_with("+json"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Enforce,
    Report,
}

/// The mode `BACKROOM_WIRE_CONTRACT` (or a test's override of it) asks for.
fn mode(value: Option<&str>) -> Result<Mode, String> {
    match value {
        None => Ok(Mode::Enforce),
        Some("report") => Ok(Mode::Report),
        Some(value) => Err(format!(
            "BACKROOM_WIRE_CONTRACT is `{value}`: leave it unset to enforce the wire contract, or set it to `report`"
        )),
    }
}

/// `target/wire-contract/` in the workspace, or `BACKROOM_WIRE_CONTRACT_ROOT`, which
/// `scripts/wire-contract.sh` reads too: two suites running side by side each keep their own.
pub fn output_dir() -> PathBuf {
    let workspace = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let root = std::env::var_os("BACKROOM_WIRE_CONTRACT_ROOT");
    Path::new(workspace).join(root.unwrap_or_else(|| "target/wire-contract".into()))
}

/// Appends one JSON line to `<output_dir>/<kind>/<test binary>-<pid>.jsonl`. Best effort: a test
/// must not fail because the file can't be written.
fn append_line(kind: &str, line: &impl Serialize) {
    let dir = output_dir().join(kind);
    let binary = std::env::current_exe()
        .ok()
        .and_then(|path| path.file_stem().map(|stem| stem.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "test".to_owned());
    let path = dir.join(format!("{binary}-{}.jsonl", std::process::id()));
    let Ok(mut text) = serde_json::to_string(line) else {
        return;
    };
    text.push('\n');
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = file.write_all(text.as_bytes());
    }
}

/// A JSON value's shape: an object keeps its keys, in order, each with its value's shape; an array
/// becomes its elements' distinct shapes in first-seen order; a string is `"s"`, an integer `"i"`,
/// any other number `"f"`, a boolean `"b"` and `null` stays `null`. Values that differ between runs
/// (ids, times) drop out, and key order, key presence and JSON types stay.
pub fn skeleton(value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(map.iter().map(|(key, value)| (key.clone(), skeleton(value))).collect()),
        Value::Array(items) => {
            // Compared as text: `Value`'s equality ignores the order of an object's keys.
            let mut seen: Vec<(String, Value)> = Vec::new();
            for item in items {
                let shape = skeleton(item);
                let text = shape.to_string();
                if !seen.iter().any(|(known, _)| *known == text) {
                    seen.push((text, shape));
                }
            }
            Value::Array(seen.into_iter().map(|(_, shape)| shape).collect())
        }
        Value::String(_) => Value::from("s"),
        Value::Number(number) if number.is_i64() || number.is_u64() => Value::from("i"),
        Value::Number(_) => Value::from("f"),
        Value::Bool(_) => Value::from("b"),
        Value::Null => Value::Null,
    }
}

/// Whether `BACKROOM_WIRE_SHAPES` asks for shapes. Any value but `1` (or unset) is an error, so a
/// typo can't leave a capture silently empty.
fn shapes_from_env() -> Result<bool, String> {
    match std::env::var("BACKROOM_WIRE_SHAPES").ok().as_deref() {
        None | Some("") => Ok(false),
        Some("1") => Ok(true),
        Some(value) => Err(format!(
            "BACKROOM_WIRE_SHAPES is `{value}`: leave it unset, or set it to `1` to record reply shapes"
        )),
    }
}

/// The running test: nextest's binary and test name (one test per process), else the test
/// thread's name, which `cargo test` sets to the test's path.
fn test_name() -> String {
    match (std::env::var("NEXTEST_BINARY_ID"), std::env::var("NEXTEST_TEST_NAME")) {
        (Ok(binary), Ok(test)) => format!("{binary} {test}"),
        _ => std::thread::current().name().unwrap_or("(unnamed)").to_owned(),
    }
}

/// What `BACKROOM_WIRE_SHAPES=1` records for every JSON reply.
#[derive(Serialize)]
struct Shape<'a> {
    test: &'a str,
    route: &'a str,
    status: u16,
    shape: String,
}

/// Records `value`'s shape under `kind`, as `route` with `status`.
fn record_shape(kind: &str, route: &str, status: u16, value: &Value) {
    let test = test_name();
    let shape = Shape {
        test: &test,
        route,
        status,
        shape: skeleton(value).to_string(),
    };
    append_line(kind, &shape);
}

/// What report mode records for every checked reply.
#[derive(Serialize)]
struct Seen<'a> {
    route: &'a str,
    mount: &'static str,
    status: u16,
    def: Option<String>,
    valid: bool,
}

/// The global middleware. See the module docs.
pub struct WireContract {
    log: Arc<ContractLog>,
    contract: Arc<Contract>,
    prefixes: OnceLock<Vec<(String, Mount)>>,
    /// The mode's value in place of the environment's, for the harness's own tests.
    mode: Option<Option<String>>,
    /// Whether to record shapes in place of `BACKROOM_WIRE_SHAPES`, for the harness's own tests.
    shapes: Option<bool>,
}

impl WireContract {
    fn new(log: Arc<ContractLog>, contract: Arc<Contract>, mode: Option<Option<String>>, shapes: Option<bool>) -> Self {
        Self {
            log,
            contract,
            prefixes: OnceLock::new(),
            mode,
            shapes,
        }
    }

    /// The app's API mounts, longest first, read from its panels on the first request. An app
    /// without a panel registry has no admin API to check, so it is an error rather than a silent
    /// pass: the check would otherwise let every reply through. (A registry always holds a panel.)
    async fn prefixes(&self) -> Result<&[(String, Mount)], String> {
        if let Some(prefixes) = self.prefixes.get() {
            return Ok(prefixes);
        }
        let registry = laravel::container::resolve::<backroom::panels::PanelRegistry>()
            .await
            .map_err(|error| {
                format!("the wire contract can't find the app's panels ({error}), so it can't tell which replies are the admin API's")
            })?;
        let mut prefixes = Vec::new();
        for panel in registry.iter() {
            if let Some(web) = panel.web_path() {
                prefixes.push((backroom::http::session_api_path(web), Mount::Session));
            }
            if let Some(api) = panel.api_path() {
                prefixes.push((api.trim_end_matches('/').to_owned(), Mount::Bearer));
            }
        }
        prefixes.sort_by_key(|(prefix, _)| std::cmp::Reverse(prefix.len()));
        Ok(self.prefixes.get_or_init(|| prefixes))
    }

    /// Records `violation` and, when enforcing, the reply that replaces the original.
    fn violated(&self, mode: Mode, violation: ContractViolation) -> Option<Response> {
        if mode == Mode::Report {
            append_line(self.contract.report, &serde_json::json!({ "violation": &violation }));
            return None;
        }
        append_line(self.contract.file, &violation);
        let text = violation.to_string();
        self.log.push(violation);
        let mut response = Response::new(text).with_status(VIOLATION_STATUS);
        response.headers_mut().insert(
            laravel::http::header::CONTENT_TYPE,
            HeaderValue::from_static("text/plain; charset=utf-8"),
        );
        response
            .headers_mut()
            .insert(VIOLATION_HEADER, HeaderValue::from_static("1"));
        Some(response)
    }
}

impl Middleware for WireContract {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        let method = request.method().as_str().to_owned();
        let full_path = request.uri().path().to_owned();
        let response = next.run(request).await;
        if method == "HEAD" {
            return Ok(response);
        }
        let status = response.status().as_u16();
        let prefixes = match self.prefixes().await {
            Ok(prefixes) => prefixes,
            Err(message) => {
                let violation = self.violation(&method, &full_path, Mount::Session, None, status, None, message, "");
                return Ok(self.violated(Mode::Enforce, violation).unwrap_or(response));
            }
        };
        let Some((path, mount)) = prefixes.iter().find_map(|(prefix, mount)| {
            let rest = full_path.strip_prefix(prefix.as_str())?;
            (rest.is_empty() || rest.starts_with('/')).then(|| (rest.to_owned(), *mount))
        }) else {
            return Ok(response);
        };
        self.log.checked.fetch_add(1, Ordering::Relaxed);
        let content_type = response
            .headers()
            .get(laravel::http::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        let from_env = || std::env::var("BACKROOM_WIRE_CONTRACT").ok();
        let value = self.mode.clone().unwrap_or_else(from_env);
        let mode = match mode(value.as_deref()) {
            Ok(mode) => mode,
            Err(message) => {
                let violation = self.violation(&method, &full_path, mount, None, status, None, message, "");
                return Ok(self.violated(Mode::Enforce, violation).unwrap_or(response));
            }
        };
        let shapes = match self.shapes.map_or_else(shapes_from_env, Ok) {
            Ok(shapes) => shapes,
            Err(message) => {
                let violation = self.violation(&method, &full_path, mount, None, status, None, message, "");
                return Ok(self.violated(Mode::Enforce, violation).unwrap_or(response));
            }
        };

        // What the route may answer with this status. A broken table entry is its own failure.
        let mut broken_entry = None;
        let (route, expect) = match self.contract.routes.find(&method, &path, mount) {
            Matched::Skip => return Ok(response),
            Matched::Route(entry) => match self.contract.routes.expect(entry, status, mount) {
                Ok(expect) => (Some(entry.label()), expect),
                Err(message) => {
                    broken_entry = Some(message);
                    (Some(entry.label()), None)
                }
            },
            Matched::MethodNotAllowed => (
                Some(format!("{method} (no such method)")),
                (status == 405).then(|| Expect::Defs(vec!["LaravelError".to_owned()])),
            ),
            Matched::NotFound => (None, None),
        };
        if broken_entry.is_none() && matches!(expect, Some(Expect::Any | Expect::Unchecked)) {
            if mode == Mode::Report {
                let seen = Seen {
                    route: route.as_deref().unwrap_or_default(),
                    mount: mount.as_str(),
                    status,
                    def: None,
                    valid: true,
                };
                append_line(self.contract.report, &serde_json::json!({ "seen": seen }));
            }
            return Ok(response);
        }
        // A bodiless status is checked whatever its content type says; the rest only as JSON.
        if expect != Some(Expect::Empty) && !is_json(&content_type) {
            return Ok(response);
        }

        let (parts, body) = response.into_http().into_parts();
        let bytes = match body.collect().await {
            Ok(collected) => collected.to_bytes(),
            Err(error) => {
                let message = format!("the body couldn't be read: {error}");
                let violation = self.violation(&method, &full_path, mount, route, status, None, message, "");
                let empty =
                    move || Response::from_http(axum::http::Response::from_parts(parts, axum::body::Body::empty()));
                return Ok(self.violated(mode, violation).unwrap_or_else(empty));
            }
        };
        let excerpt = truncate(&String::from_utf8_lossy(&bytes), BODY_EXCERPT);
        if shapes && is_json(&content_type) {
            let shape_route = route.clone().unwrap_or_else(|| format!("{method} {path} (no route)"));
            let value = serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::from("(not JSON)"));
            record_shape(
                self.contract.shapes,
                &format!("{shape_route} [{}]", mount.as_str()),
                status,
                &value,
            );
        }

        let problem: Option<(Option<String>, Failure)> = match (&route, &expect, broken_entry) {
            (_, _, Some(message)) => Some((None, failure(&message))),
            (None, _, None) => Some((None, failure("route not in the contract"))),
            (Some(route), None, None) => Some((
                None,
                failure(&format!("status {status} not in the contract for {route}")),
            )),
            (_, Some(Expect::Empty), None) => {
                (!bytes.is_empty()).then(|| (None, failure("this status has no body, and the reply has one")))
            }
            (_, Some(Expect::Defs(defs)), None) => self.check_defs(defs, &bytes),
            (_, Some(Expect::Any | Expect::Unchecked), None) => None,
        };
        if mode == Mode::Report {
            let def = match &expect {
                Some(Expect::Defs(defs)) => Some(defs.join(" | ")),
                _ => None,
            };
            let seen = Seen {
                route: route.as_deref().unwrap_or_default(),
                mount: mount.as_str(),
                status,
                def,
                valid: problem.is_none(),
            };
            append_line(self.contract.report, &serde_json::json!({ "seen": seen }));
        }
        let rebuild =
            move || Response::from_http(axum::http::Response::from_parts(parts, axum::body::Body::from(bytes)));
        let Some((def, failure)) = problem else {
            return Ok(rebuild());
        };
        let def = def.or_else(|| match &expect {
            Some(Expect::Defs(defs)) => Some(defs.join(" | ")),
            Some(Expect::Empty) => Some("(no body)".to_owned()),
            _ => None,
        });
        let mut violation = self.violation(
            &method,
            &full_path,
            mount,
            route,
            status,
            def,
            failure.message,
            &excerpt,
        );
        violation.pointer = failure.pointer;
        violation.schema_path = failure.schema_path;
        Ok(self.violated(mode, violation).unwrap_or_else(rebuild))
    }
}

fn failure(message: &str) -> Failure {
    Failure {
        pointer: String::new(),
        schema_path: String::new(),
        message: message.to_owned(),
    }
}

impl WireContract {
    #[allow(clippy::too_many_arguments)]
    fn violation(
        &self,
        method: &str,
        path: &str,
        mount: Mount,
        route: Option<String>,
        status: u16,
        def: Option<String>,
        message: String,
        body: &str,
    ) -> ContractViolation {
        ContractViolation {
            method: method.to_owned(),
            path: path.to_owned(),
            mount: mount.as_str(),
            route,
            status,
            def,
            pointer: String::new(),
            schema_path: String::new(),
            message,
            body: body.to_owned(),
        }
    }

    /// Checks `bytes` against each of `defs`; `None` when one matches. Otherwise the failure
    /// names the `$def` it is about: the only one, or the one whose failure is deepest in the
    /// body (it got furthest).
    fn check_defs(&self, defs: &[String], bytes: &[u8]) -> Option<(Option<String>, Failure)> {
        let value: Value = match serde_json::from_slice(bytes) {
            Ok(value) => value,
            Err(error) => return Some((None, failure(&format!("the body isn't JSON: {error}")))),
        };
        let mut failures = Vec::new();
        for def in defs {
            match check_def(&self.contract, def, &value) {
                Ok(None) => return None,
                Ok(Some(failure)) => failures.push((def.clone(), failure)),
                Err(message) => failures.push((def.clone(), failure_of(message))),
            }
        }
        failures
            .into_iter()
            .max_by_key(|(_, failure)| failure.pointer.matches('/').count())
            .map(|(def, failure)| (Some(def), failure))
    }
}

fn failure_of(message: String) -> Failure {
    Failure {
        pointer: String::new(),
        schema_path: String::new(),
        message,
    }
}

/// Installs the wire contract check on an app built from `Application::configure()`. Every
/// `common::configure*` app has it already.
pub fn with_wire_contract(builder: ApplicationBuilder) -> ApplicationBuilder {
    install(builder, standard(), None, None)
}

/// An app whose contract is `edit`ed from the standard one, for the harness's own tests.
pub fn wire_override(builder: ApplicationBuilder, edit: impl FnOnce(&mut Value)) -> ApplicationBuilder {
    let mut bundle = standard().bundle.clone();
    edit(&mut bundle);
    install(builder, Arc::new(Contract::new(bundle, "self-test")), None, None)
}

/// An app that reads `value` as if `BACKROOM_WIRE_CONTRACT` were set to it, for the harness's own
/// tests (the environment is shared by every test in the process).
#[doc(hidden)]
pub fn wire_with_mode(builder: ApplicationBuilder, value: &str, edit: impl FnOnce(&mut Value)) -> ApplicationBuilder {
    let mut bundle = standard().bundle.clone();
    edit(&mut bundle);
    install(
        builder,
        Arc::new(Contract::new(bundle, "self-test")),
        Some(Some(value.to_owned())),
        None,
    )
}

/// An app that records reply shapes as if `BACKROOM_WIRE_SHAPES=1` were set, under
/// `target/wire-contract/self-test-shapes/`, for the harness's own tests.
#[doc(hidden)]
pub fn wire_with_shapes(builder: ApplicationBuilder, edit: impl FnOnce(&mut Value)) -> ApplicationBuilder {
    let mut bundle = standard().bundle.clone();
    edit(&mut bundle);
    install(builder, Arc::new(Contract::new(bundle, "self-test")), None, Some(true))
}

fn install(
    builder: ApplicationBuilder,
    contract: Arc<Contract>,
    mode: Option<Option<String>>,
    shapes: Option<bool>,
) -> ApplicationBuilder {
    let log = Arc::new(ContractLog::default());
    let registered = Arc::clone(&log);
    builder
        .with_services(move |app| {
            app.instance_as(registered);
        })
        .with_middleware(move |middleware, _| {
            middleware.append(WireContract::new(log, contract, mode, shapes));
        })
}

/// Panics with every violation `app`'s replies collected, and empties its log. For a test that
/// doesn't look at a reply's status.
///
/// # Panics
///
/// When the log isn't empty, or the app has no wire contract installed.
pub async fn assert_contract_clean(app: &Application) {
    let log = app.resolve::<ContractLog>().await;
    let violations = log.drain();
    assert!(
        violations.is_empty(),
        "{} repl{} broke the wire contract:\n{}",
        violations.len(),
        if violations.len() == 1 { "y" } else { "ies" },
        violations
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n\n")
    );
}

/// Panics unless `value` matches the contract's `def`.
///
/// # Panics
///
/// When it doesn't, with the reason.
pub fn assert_wire_value(def: &str, value: &Value) {
    // A value checked outside the API's mounts (the shell's bootstrap) is a reply too.
    if shapes_from_env().unwrap_or(false) {
        record_shape(SHAPES_DIR, &format!("value {def}"), 0, value);
    }
    match check_def(&standard(), def, value) {
        Ok(None) => {}
        Ok(Some(failure)) => panic!(
            "the value doesn't match `{def}` at {} (schema #{}): {}\nvalue: {}",
            display_pointer(&failure.pointer),
            failure.schema_path,
            failure.message,
            truncate(&value.to_string(), BODY_EXCERPT)
        ),
        Err(message) => panic!("{message}"),
    }
}

/// Panics unless `text`, a reply's body, is JSON that matches the contract's `def`: for replies
/// the middleware can't see, such as laravel's own `405` (rendered after it runs).
///
/// # Panics
///
/// When it isn't.
pub fn assert_wire(text: &str, def: &str) {
    let value: Value = serde_json::from_str(text).unwrap_or_else(|error| panic!("not JSON ({error}): {text}"));
    assert_wire_value(def, &value);
}

/// The `<script id="backroom-bootstrap">` JSON of an SPA shell page, checked against the
/// contract's `Bootstrap`.
///
/// # Panics
///
/// When the page has no bootstrap, or it doesn't match.
pub fn bootstrap_of(html: &str) -> Value {
    let start = html
        .find(r#"id="backroom-bootstrap""#)
        .and_then(|at| html[at..].find('>').map(|end| at + end + 1))
        .unwrap_or_else(|| panic!("no backroom-bootstrap script in the page"));
    let end = html[start..]
        .find("</script>")
        .map(|end| start + end)
        .unwrap_or_else(|| panic!("the bootstrap script isn't closed"));
    let value: Value = serde_json::from_str(&html[start..end]).expect("the bootstrap is JSON");
    assert_wire_value("Bootstrap", &value);
    value
}

/// Why `value` isn't what the contract calls `def`, for a value the middleware doesn't read (one
/// event of a stream).
///
/// # Panics
///
/// When the contract has no such type.
pub fn breaks_contract(def: &str, value: &Value) -> Option<String> {
    let mut schema = backroom_contract::bundle();
    schema["$ref"] = Value::from(format!("#/$defs/{def}"));
    let validator = jsonschema::validator_for(&schema).expect("a type of the contract");
    validator.validate(value).err().map(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The standard contract writes where the gate reads; only an overridden one writes elsewhere.
    #[test]
    fn the_standard_contract_writes_where_the_gate_reads() {
        let contract = standard();
        assert_eq!(contract.file, VIOLATIONS_DIR);
        assert_eq!(contract.report, REPORT_DIR);
    }
}
