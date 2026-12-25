//! The protocol directory (`protocol/` at the repository root): what backroom's clients rely on,
//! in one versioned place. Every file is generated from code, or copied byte for byte from a
//! committed source that backroom's tests check; [`files`] builds them all in memory, and the
//! `protocol` test compares them with the directory or writes it.
//!
//! The output depends only on committed files and code: no time, host, absolute path or
//! environment variable, so two runs give the same bytes.

use std::collections::BTreeMap;
use std::path::Path;

use backroom::__wire::protocol as wire;
use backroom::__wire::routes::{self as table, ROUTES, Visibility};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

/// The directory's own layout version.
pub const FORMAT: u64 = 1;

/// The directory, relative to the repository root.
pub const DIR: &str = "protocol";

/// The index's name.
pub const INDEX: &str = "protocol.json";

/// The distribution manifest's name and layout this directory pairs with.
pub const DISTRIBUTION_NAME: &str = "backroom-ui";
/// See [`DISTRIBUTION_NAME`].
pub const DISTRIBUTION_FORMAT: u64 = 1;

/// Where a file comes from, as the index says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// Built from code, or a golden that code writes.
    Generated,
    /// A hand-written or recorded fixture that tests check.
    Fixture,
}

impl Source {
    fn as_str(self) -> &'static str {
        match self {
            Self::Generated => "generated",
            Self::Fixture => "fixture",
        }
    }
}

/// The committed files copied as they are: (path here, path from the repository root, source).
pub const COPIES: &[(&str, &str, Source)] = &[
    (
        "README.md",
        "crates/backroom-contract/protocol/README.md",
        Source::Fixture,
    ),
    ("kit/abi.d.ts", "ui/test/fixtures/kit/abi.d.ts", Source::Generated),
    ("kit/kit.d.ts", "ui/test/fixtures/kit/kit.d.ts", Source::Generated),
    (
        "kit/testing.d.ts",
        "ui/test/fixtures/kit/testing.d.ts",
        Source::Generated,
    ),
    (
        "vectors/routes.json",
        "crates/backroom-contract/route_vectors.json",
        Source::Fixture,
    ),
    (
        "vectors/conditions.json",
        "ui/test/fixtures/conditions.json",
        Source::Fixture,
    ),
    (
        "vectors/formats.json",
        "ui/test/fixtures/format-cases.json",
        Source::Fixture,
    ),
    (
        "vectors/panel-urls.json",
        "ui/test/fixtures/panel-urls.json",
        Source::Fixture,
    ),
    (
        "vectors/patterns.json",
        "ui/test/fixtures/patterns.json",
        Source::Fixture,
    ),
    ("vectors/slugs.json", "ui/test/fixtures/slugs.json", Source::Fixture),
    (
        "vectors/facts.json",
        "crates/backroom-contract/facts.json",
        Source::Fixture,
    ),
    (
        "scenarios/downstream.json",
        "fixtures/downstream-app/tests/golden/scenario.json",
        Source::Generated,
    ),
    (
        "examples/schema.agent.json",
        "fixtures/downstream-app/tests/golden/schema.agent.json",
        Source::Generated,
    ),
    (
        "examples/tools.agent.json",
        "fixtures/downstream-app/tests/golden/tools.agent.json",
        Source::Generated,
    ),
];

/// The exchanges' directory, from the repository root: each `<name>.json` becomes
/// `exchanges/<name>.json`.
pub const EXCHANGES: &str = "crates/backroom-contract/exchanges";

/// The release these files describe: backroom's, not this crate's, so the two can't drift apart.
pub fn version() -> &'static str {
    wire::VERSION
}

/// The API major version: the `vN` the default bearer mount ends in.
///
/// # Panics
///
/// When the mount doesn't end in `/v<number>`.
pub fn http_major() -> u64 {
    major_of(wire::MAIN_API).unwrap_or_else(|| panic!("the bearer mount `{}` names no version", wire::MAIN_API))
}

/// `3` for `/api/admin/v3`.
pub fn major_of(mount: &str) -> Option<u64> {
    mount.rsplit('/').next()?.strip_prefix('v')?.parse().ok()
}

/// `sha256:<hex>` of `bytes`.
pub fn sha256(bytes: &[u8]) -> String {
    format!("sha256:{}", hex(&Sha256::digest(bytes)))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The reply bundle's hash: the same value the browser distribution records as
/// `protocol.contract`.
pub fn contract_hash() -> String {
    sha256(crate::bundle_text().as_bytes())
}

/// Pretty JSON with a final newline.
fn pretty(value: &Value) -> Vec<u8> {
    let mut text = serde_json::to_string_pretty(value).expect("a JSON value always serializes");
    text.push('\n');
    text.into_bytes()
}

/// `value` with every object's keys sorted, at every depth.
fn sorted(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            Value::Object(keys.into_iter().map(|key| (key.clone(), sorted(&map[key]))).collect())
        }
        Value::Array(items) => Value::Array(items.iter().map(sorted).collect()),
        other => other.clone(),
    }
}

/// The index's `digest`: the SHA-256 of the index without its `digest`, keys sorted, no
/// whitespace.
pub fn digest_of(index: &Value) -> String {
    let mut without = index.clone();
    if let Some(map) = without.as_object_mut() {
        map.shift_remove("digest");
    }
    let canonical = serde_json::to_string(&sorted(&without)).expect("a JSON value always serializes");
    sha256(canonical.as_bytes())
}

/// The clients a route is promised to: the SPA for every route the session mount serves, the CLI
/// and agents for every route the bearer mount serves and `/schema` advertises.
pub fn clients_of(route: &table::Route) -> Vec<&'static str> {
    let session = matches!(route.mount, table::Mount::Session | table::Mount::Both);
    let bearer = matches!(route.mount, table::Mount::Both);
    let advertised = matches!(route.visibility, Visibility::Advertised { .. });
    let mut clients = Vec::new();
    if session {
        clients.push("spa");
    }
    if bearer && advertised {
        clients.extend(["cli", "agents"]);
    }
    clients
}

/// `routes.json`: `x-routes`' entries, each with its visibility and its clients.
pub fn routes() -> Value {
    let entries = crate::routes::table();
    let entries = entries.as_array().expect("x-routes is a list");
    assert_eq!(entries.len(), ROUTES.len(), "one x-routes entry per route");
    let routes: Vec<Value> = entries
        .iter()
        .zip(ROUTES)
        .map(|(entry, route)| {
            let mut entry = entry.clone();
            entry["visibility"] = match route.visibility {
                Visibility::Advertised { does, query } => json!({ "advertised": { "does": does, "query": query } }),
                Visibility::Internal { why } => json!({ "internal": { "why": why } }),
            };
            entry["clients"] = json!(clients_of(route));
            entry
        })
        .collect();
    json!({
        "about": "Every route of the admin API, relative to its mount. `mount` is `both` (the session mount and the bearer mount) or `session`. `replies` maps a status or status class to its reply types (as `contract.schema.json`'s `x-routes`), and `session` holds what the session mount answers besides. `visibility` says whether `/schema` advertises the route to API clients. `clients` are the supported clients the route is promised to.",
        "routes": routes,
    })
}

/// The values a reply type's `status` (or its error's `code`) may take, from the bundle.
fn outcome_values(bundle: &Value, def: &str) -> Vec<Value> {
    let defs = &bundle["$defs"];
    let resolve = |schema: &Value| -> Value {
        match schema["$ref"].as_str().and_then(|path| path.strip_prefix("#/$defs/")) {
            Some(name) => defs[name].clone(),
            None => schema.clone(),
        }
    };
    let values = |schema: &Value| -> Vec<Value> {
        let schema = resolve(schema);
        if let Some(value) = schema.get("const") {
            return vec![value.clone()];
        }
        schema["oneOf"]
            .as_array()
            .or_else(|| schema["anyOf"].as_array())
            .into_iter()
            .flatten()
            .filter_map(|option| option.get("const").cloned())
            .chain(schema["enum"].as_array().into_iter().flatten().cloned())
            .collect()
    };
    let schema = &defs[def];
    let status = values(&schema["properties"]["status"]);
    if !status.is_empty() {
        return status;
    }
    let error = resolve(&schema["properties"]["error"]);
    values(&error["properties"]["code"])
}

/// `transport.json`.
pub fn transport(bundle: &Value) -> Value {
    let action_route = |path: &str| {
        bundle["x-routes"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|entry| entry["method"] == "POST" && entry["path"] == path)
            .unwrap_or_else(|| panic!("the route table has `POST {path}`"))
            .clone()
    };
    let mut outcomes = Vec::new();
    for path in [
        "/resources/{slug}/actions/{action}",
        "/resources/{slug}/actions/{action}/dry-run",
    ] {
        let entry = action_route(path);
        for (status, defs) in entry["replies"].as_object().into_iter().flatten() {
            if !status.starts_with('2') && status != "409" {
                continue;
            }
            let defs: Vec<&str> = match defs {
                Value::Array(names) => names.iter().filter_map(Value::as_str).collect(),
                Value::String(name) => vec![name.as_str()],
                _ => Vec::new(),
            };
            for def in defs {
                let mut values = outcome_values(bundle, def);
                // The envelope's code isn't typed per error in the bundle: name it by its variant.
                if def == "AlreadyRanEnvelope" {
                    values = vec![json!(
                        backroom::BackroomError::AlreadyRan {
                            reveal: None,
                            outcome: None
                        }
                        .code()
                    )];
                }
                if values.is_empty() {
                    continue;
                }
                outcomes
                    .push(json!({ "route": format!("POST {path}"), "status": status, "reply": def, "values": values }));
            }
        }
    }
    let run_states = outcome_values(bundle, "RunReceipt");
    json!({
        "about": "How requests reach the API and what comes back besides the reply types: mounts, headers, limits, error bodies and action outcomes.",
        "mounts": {
            "bearer": {
                "default": wire::MAIN_API,
                "previous": wire::PREVIOUS_MAIN_API,
                "about": "Tokens. The default panel's previous mount answers `404 api_version` on every path; a panel with its own mount has no previous one."
            },
            "mcp": { "default": wire::MAIN_MCP, "about": "MCP over HTTP, with the same tokens." },
            "session": {
                "path": format!("{{web}}{}", wire::SESSION_API),
                "previous": format!("{{web}}{}", wire::PREVIOUS_SESSION_API),
                "about": "The SPA's, below the panel's web path, with the session cookie. The previous path answers `404 api_version`."
            },
            "schema": "{base}/schema",
            "perPanel": "Each panel may move its own mounts; these are the defaults."
        },
        "headers": [
            { "name": "Authorization", "on": "bearer, mcp", "about": "`Bearer bkrm_…`." },
            { "name": "X-Backroom-Identity", "on": "session", "about": "The identity the screen was built for; `?identity=` on a GET a browser loads. Another identity is `409 identity_changed`." },
            { "name": "X-XSRF-TOKEN", "on": "session writes", "about": "The `XSRF-TOKEN` cookie's value; or `X-CSRF-TOKEN`. A mismatch on a cross-site write is the framework's `403` with `X-CSRF-Error: token-mismatch`." },
            { "name": "If-Match", "on": "record and page section writes", "about": "One version, quoted or bare; `*` means no check. A stale one is `409 record_changed`; a list, a weak tag or an empty value is `422`." },
            { "name": "If-None-Match", "on": "reads", "about": "A tag the client holds; `304` when it still holds." },
            { "name": "ETag", "on": "records, sections, `/schema` and cached reads", "about": "A record's is its `version`, quoted." },
            { "name": "Location", "on": "a queued action's `202`", "about": "The run to poll." },
            { "name": "Retry-After", "on": "a queued action's `202`", "about": "When to poll." }
        ],
        "limits": {
            "jsonValues": backroom::MAX_JSON_VALUES,
            "perPage": wire::MAX_PER_PAGE,
            "bytes": "Body byte limits are the host's configuration; past one, the framework answers `413` with its own body."
        },
        "errors": {
            "envelope": { "$ref": "contract.schema.json#/$defs/ErrorEnvelope" },
            "framework": { "$ref": "contract.schema.json#/$defs/LaravelError" },
            "defaults": bundle["x-errors"].clone()
        },
        "outcomes": outcomes,
        "runStates": run_states
    })
}

/// `mcp.json`.
pub fn mcp() -> Value {
    json!({
        "about": "The MCP server every panel offers next to its bearer API.",
        "server": wire::MCP_SERVER,
        "endpoint": wire::MAIN_MCP,
        "instructions": wire::MCP_INSTRUCTIONS,
        "builtinTools": wire::BUILTIN_TOOLS,
        "resourceTools": "Each resource adds tools named after its slug (`{slug}_list`, `{slug}_get`, …, `{slug}_action_{name}`) and each page its own (`page_{page}_action_{name}`), as its capabilities and the caller's access allow; `tools/list` names the caller's. `examples/tools.agent.json` shows one app's.",
        "toolError": {
            "transportStatus": 200,
            "about": "A refused or failed call is a JSON-RPC result with `isError: true` and the error envelope's `error` in `structuredContent.error`.",
            "error": { "$ref": "contract.schema.json#/$defs/ErrorEnvelope/properties/error" }
        },
        "rpcError": "A call the server can't take is a JSON-RPC `error` with its `code`: `-32601` for an unknown method, `-32602` for a `tools/call` whose params don't parse (one without a name); see `exchanges/mcp-errors.json`."
    })
}

/// `protocol.json`'s client matrix.
pub fn clients() -> Value {
    json!({
        "spa": {
            "mount": format!("{{web}}{}", wire::SESSION_API),
            "needs": ["http", "contract (exact: it ships with its server)", "the bootstrap", "kitAbi for extensions"],
            "reads": ["contract.schema.json", "exchanges", "vectors/panel-urls.json", "vectors/conditions.json", "vectors/formats.json", "vectors/patterns.json", "vectors/slugs.json"]
        },
        "kit": {
            "mount": null,
            "needs": ["kitAbi"],
            "reads": ["kit/abi.d.ts", "kit/kit.d.ts", "kit/testing.d.ts"]
        },
        "cli": {
            "mount": wire::MAIN_API,
            "needs": ["http", "/schema's endpoints and conventions", "bkrm_ tokens"],
            "reads": ["contract.schema.json (unknown keys ignored)", "exchanges with a cli half", "vectors/panel-urls.json"]
        },
        "agents": {
            "mount": format!("{} and {}", wire::MAIN_API, wire::MAIN_MCP),
            "needs": ["http", "tools/list and tools/call", "bkrm_ tokens"],
            "reads": ["conventions.json", "mcp.json", "contract.schema.json"]
        }
    })
}

/// Every file of the directory, by its path there, built from the sources under `root` (the
/// repository root).
///
/// # Panics
///
/// When a source is missing.
pub fn files(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out: BTreeMap<String, (Vec<u8>, Source)> = BTreeMap::new();
    let bundle_text = crate::bundle_text();
    let bundle: Value = serde_json::from_str(&bundle_text).expect("the bundle is JSON");
    out.insert(
        "contract.schema.json".to_owned(),
        (bundle_text.into_bytes(), Source::Generated),
    );
    out.insert("routes.json".to_owned(), (pretty(&routes()), Source::Generated));
    let openapi = backroom::__wire::openapi::generic(&bundle["$defs"]).expect("valid route signatures");
    out.insert("openapi.json".to_owned(), (pretty(&openapi), Source::Generated));
    let conventions = serde_json::to_value(wire::conventions()).expect("the conventions serialize");
    out.insert("conventions.json".to_owned(), (pretty(&conventions), Source::Generated));
    out.insert(
        "transport.json".to_owned(),
        (pretty(&transport(&bundle)), Source::Generated),
    );
    out.insert("mcp.json".to_owned(), (pretty(&mcp()), Source::Generated));
    let read = |path: &str| std::fs::read(root.join(path)).unwrap_or_else(|error| panic!("{path}: {error}"));
    for (to, from, source) in COPIES {
        out.insert((*to).to_owned(), (read(from), *source));
    }
    let mut exchanges: Vec<String> = std::fs::read_dir(root.join(EXCHANGES))
        .unwrap_or_else(|error| panic!("{EXCHANGES}: {error}"))
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.ends_with(".json"))
        .collect();
    exchanges.sort();
    for name in exchanges {
        out.insert(
            format!("exchanges/{name}"),
            (read(&format!("{EXCHANGES}/{name}")), Source::Fixture),
        );
    }

    let listed: Vec<Value> = out
        .iter()
        .map(|(path, (bytes, source))| {
            json!({ "path": path, "sha256": sha256(bytes).trim_start_matches("sha256:"), "source": source.as_str() })
        })
        .collect();
    let contract = contract_hash();
    let mut index = Map::new();
    index.insert("format".to_owned(), json!(FORMAT));
    index.insert("name".to_owned(), json!("backroom-protocol"));
    index.insert("version".to_owned(), json!(version()));
    index.insert("http".to_owned(), json!(http_major()));
    index.insert("kitAbi".to_owned(), json!(wire::KIT_ABI));
    index.insert("contract".to_owned(), json!(contract));
    index.insert(
        "distribution".to_owned(),
        json!({ "name": DISTRIBUTION_NAME, "format": DISTRIBUTION_FORMAT, "version": version(), "contract": contract, "kitAbi": wire::KIT_ABI }),
    );
    index.insert("clients".to_owned(), clients());
    index.insert("files".to_owned(), Value::Array(listed));
    let mut index = sorted(&Value::Object(index));
    let digest = digest_of(&index);
    index
        .as_object_mut()
        .expect("the index is an object")
        .insert("digest".to_owned(), json!(digest));
    let index = sorted(&index);

    let mut files: BTreeMap<String, Vec<u8>> = out.into_iter().map(|(path, (bytes, _))| (path, bytes)).collect();
    files.insert(INDEX.to_owned(), pretty(&index));
    files
}
