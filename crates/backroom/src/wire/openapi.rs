//! One renderer for the repository document and the command in an installed app.
use super::routes::{Body, Kind, Media, Mount, Param, ROUTES, Reply, Route, Visibility};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

mod projection;
pub(crate) use projection::for_actor;

type Object = Map<String, Value>;
type Result<T> = std::result::Result<T, &'static str>;
const JSON: &str = "application/json";
const COMPONENTS: &str = "#/components/schemas/";
const DEFS: &str = "#/$defs/";

/// Renders only the advertised, current Bearer API using normalized reply definitions.
#[cfg(feature = "wire-contract")]
pub fn generic(defs: &Value) -> Result<Value> {
    render(crate::panels::MAIN_API, defs, None)
}

/// Only the reply definitions transitively reachable from the generic operations
/// need to travel with the installed command. Keep their original reference namespace.
#[cfg(feature = "wire-contract")]
pub fn packaged(defs: &Value) -> Result<Value> {
    let doc = generic(defs)?;
    let names = doc["components"]["schemas"].as_object().ok_or("missing components")?;
    Ok(Value::Object(
        defs.as_object()
            .ok_or("missing definitions")?
            .iter()
            .filter(|(k, _)| names.contains_key(*k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    ))
}

fn render(server: &str, defs: &Value, projection: Option<&projection::Projection>) -> Result<Value> {
    let mut paths = Object::new();
    let mut ids = BTreeSet::new();
    let mut templates = BTreeMap::new();
    for route in ROUTES {
        let Visibility::Advertised { does, .. } = route.visibility else {
            continue;
        };
        if route.mount != Mount::Both {
            return Err("unexpected session operation");
        }
        let mut op = operation(route, does)?;
        let operations = if let Some(view) = projection {
            view.expand(route, &op)?
        } else {
            vec![(route.path.to_owned(), op.take())]
        };
        for (path, mut op) in operations {
            let shape = path
                .split('/')
                .map(|s| if s.starts_with('{') { "{}" } else { s })
                .collect::<Vec<_>>()
                .join("/");
            if let Some(other) = templates.insert(shape, path.clone())
                && other != path
            {
                return Err("ambiguous path templates");
            }
            let method = route.method.to_ascii_lowercase();
            let id = format!(
                "{method}{}",
                path.replace('_', "_u")
                    .replace('/', "_s")
                    .replace('{', "_p")
                    .replace('}', "_e")
            );
            if !ids.insert(id.clone()) {
                return Err("duplicate operation");
            }
            op["operationId"] = json!(id);
            let parameters = op["parameters"].as_array_mut().unwrap();
            let mut seen = BTreeSet::new();
            for name in path.split('/').filter_map(|s| s.strip_prefix('{')?.strip_suffix('}')) {
                parameters
                    .push(json!({"name":name,"in":"path","required":true,"schema":{"type":"string","minLength":1}}));
            }
            for p in parameters.iter() {
                if !seen.insert((p["in"].as_str(), p["name"].as_str())) {
                    return Err("duplicate parameter");
                }
            }
            let item = paths.entry(path).or_insert_with(|| json!({})).as_object_mut().unwrap();
            if item.insert(method, op).is_some() {
                return Err("duplicate method");
            }
        }
    }
    let mut paths = Value::Object(paths);
    let mut pending = BTreeSet::new();
    references(&mut paths, &mut pending, defs)?;
    let mut schemas = Object::new();
    while let Some(name) = pending.pop_first() {
        if schemas.contains_key(&name) {
            continue;
        }
        let mut schema = defs.get(&name).ok_or("unknown reply definition")?.clone();
        references(&mut schema, &mut pending, defs)?;
        schemas.insert(name, schema);
    }
    let doc = json!({
        "openapi":"3.1.0","info":{"title":"Backroom Bearer API","version":env!("CARGO_PKG_VERSION")},
        "jsonSchemaDialect":"https://json-schema.org/draft/2020-12/schema",
        "servers":[{"url":server}],"security":[{"Bearer":[]}],
        "paths":paths,"components":{"securitySchemes":{"Bearer":{"type":"http","scheme":"bearer"}},"schemas":schemas}
    });
    Ok(doc)
}

// Property names and literal values are data, even when named "$ref" or "tsType".
fn references(node: &mut Value, pending: &mut BTreeSet<String>, defs: &Value) -> Result<()> {
    match node {
        Value::Array(values) => {
            for v in values {
                references(v, pending, defs)?;
            }
        }
        Value::Object(map) => {
            map.shift_remove("tsType");
            for (key, value) in map {
                match key.as_str() {
                    "$ref" => {
                        let tail = value
                            .as_str()
                            .and_then(|s| s.strip_prefix(DEFS))
                            .ok_or("non-local reference")?;
                        defs.pointer(&format!("/{tail}")).ok_or("unknown reply reference")?;
                        let name = tail.split('/').next().unwrap();
                        pending.insert(name.replace("~1", "/").replace("~0", "~"));
                        *value = json!(format!("{COMPONENTS}{tail}"));
                    }
                    "properties" | "patternProperties" | "$defs" => {
                        if let Some(children) = value.as_object_mut() {
                            for v in children.values_mut() {
                                references(v, pending, defs)?;
                            }
                        }
                    }
                    "const" | "enum" | "examples" | "default" => {}
                    _ => references(value, pending, defs)?,
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn operation(route: &Route, does: &str) -> Result<Value> {
    let sig = route.signature.ok_or("missing route signature")?;
    let mut op = json!({"description":does,"parameters":sig.parameters.iter().map(parameter).collect::<Vec<_>>()});
    if route.path.ends_with("/tabs/{tab}") {
        op["description"] = json!(format!(
            "{does} Child field conditions and named filters narrow the tab. Tabs never return next_cursor."
        ));
    } else if route.path.ends_with("/relations/{relation}") {
        op["description"] = json!(format!(
            "{does} Child field conditions and named filters can narrow the membership."
        ));
    }
    if sig.parameters.iter().any(|p| matches!(p.kind, Kind::Cursor)) {
        op["x-backroom-exclusive"] = json!([["page", "cursor"]]);
    }
    if sig.parameters.iter().any(|p| matches!(p.kind, Kind::Filters)) {
        op["x-backroom-query-templates"] =
            json!([{"name":"filter[field][op]","schema":{"type":"string"},"repeatable":true}]);
    }
    if let Some(body) = sig.body {
        op["requestBody"] = request(body);
    }
    let mut responses = Object::new();
    for &(status, reply) in sig.errors.iter().chain(route.replies) {
        let key = status.to_ascii_uppercase();
        let mut out = json!({"description":if key.starts_with('2'){"Success"}else if key=="304"{"Not modified"}else{"Request failed"}});
        let reference = |name: &str| json!({"$ref":format!("{DEFS}{name}")});
        match reply {
            Reply::Def(name) => out["content"][JSON]["schema"] = reference(name),
            Reply::AnyOf(names) => {
                out["content"][JSON]["schema"] =
                    json!({"anyOf":names.iter().map(|name|reference(name)).collect::<Vec<_>>()})
            }
            Reply::Empty => {}
            Reply::Star => {
                if !matches!(sig.success, Media::Image | Media::Binary | Media::Download | Media::Csv) {
                    return Err("missing response media");
                }
            }
        }
        if status == "200" {
            let media: &[&str] = match sig.success {
                Media::Json => &[],
                Media::Csv => &["text/csv"],
                Media::Download => &["text/csv", "application/x-ndjson"],
                Media::Binary => &["application/octet-stream"],
                Media::Image => &[
                    "application/octet-stream",
                    "image/png",
                    "image/jpeg",
                    "image/gif",
                    "image/webp",
                ],
            };
            for ty in media {
                out["content"][*ty] = json!({"schema":{}});
            }
        }
        let header = json!({"schema":{"type":"string"}});
        if matches!(status, "200" | "304")
            && (route.replies.iter().any(|(s, _)| *s == "304")
                || route.path.ends_with("/sections/{section}")
                || (route.method == "GET" && route.path.ends_with("/records/{id}")))
        {
            out["headers"]["ETag"] = header.clone();
        }
        if status == "202" && sig.body == Some(Body::Action) {
            out["headers"] = json!({"Location":header,"Retry-After":header});
        }
        if status == "201" && route.method == "POST" && route.path == "/resources/{slug}" {
            out["headers"]["Backroom-Replayed"] = json!({"schema":{"type":"string","enum":["true"]}});
        }
        if status == "204" && route.method == "DELETE" {
            out["headers"]["Backroom-Trashed-At"] = header.clone();
        }
        if status == "4xx" || (status == "200" && route.path == "/runs/{id}") {
            out["headers"]["Retry-After"] = header;
        }
        responses.insert(key, out);
    }
    op["responses"] = Value::Object(responses);
    Ok(op)
}

fn parameter(p: &Param) -> Value {
    let schema = match p.kind {
        Kind::Text => json!({"type":"string"}),
        Kind::Integer => json!({"type":"integer","minimum":1}),
        Kind::Flag => json!({"type":"string","enum":["true","false","0","1"]}),
        Kind::Cursor => json!({"type":"string","minLength":1,"maxLength":crate::security::enforce::cursor::MAX_CURSOR}),
        Kind::CsvList => json!({"type":"array","items":{"type":"string"}}),
        Kind::Map | Kind::Filters => json!({"type":"object","additionalProperties":{"type":"string"}}),
        Kind::Choices(values) => json!({"type":"string","enum":values}),
        Kind::Version => {
            json!({"type":"string","minLength":1,"pattern":r#"^(?:[^,"\s]+|"[^,"\s]+")$"#,"not":{"pattern":if p.required{r"^(W/|\*$)"}else{"^W/"}}})
        }
    };
    let mut param =
        json!({"name":p.name,"in":p.location,"description":p.description,"required":p.required,"schema":schema});
    match p.kind {
        Kind::Map | Kind::Filters => {
            param["style"] = json!("deepObject");
            param["explode"] = json!(true);
        }
        Kind::CsvList => {
            param["style"] = json!("form");
            param["explode"] = json!(false);
        }
        _ => {}
    }
    param
}

fn request(body: Body) -> Value {
    let key = json!({"type":["integer","string"]});
    let reason = json!({"type":["string","null"],"maxLength":crate::approvals::MAX_REASON_CHARS,
        "description":"Why you ask, shown to whoever approves. Not kept when the call runs at once."});
    let schema = match body {
        Body::Evaluate => {
            json!({"type":"object","required":["data"],"additionalProperties":false,"properties":{"data":{"type":"object"}}})
        }
        Body::Create | Body::Update | Body::Section => json!({"type":"object","additionalProperties":true}),
        Body::Reorder => json!({"type":"object","additionalProperties":false,"required":["id"],
            "properties":{"id":key,"before":{"type":["integer","string","null"]},"after":{"type":["integer","string","null"]}},
            "oneOf":[{"required":["before"]},{"required":["after"]}]}),
        Body::Action => {
            let keys = json!({"type":"array","items":key,"default":[]});
            json!({"type":"object","description":"Give target_ids or its alias ids, or target_query for all matching records. Versions apply only to selected targets. Omitted input is an empty object.",
                "not":{"required":["ids","target_ids"]},
                "if":{"required":["target_query"],"properties":{"target_query":{"type":"object"}}},
                "then":{"properties":{"ids":{"maxItems":0},"target_ids":{"maxItems":0},"expected_versions":{"maxProperties":0}}},
                "properties":{"target_ids":keys,"ids":keys,"input":{"type":"object"},"idempotency_key":{"type":["string","null"]},
                    "reason":reason,
                    "if_trashed_at":{"type":["string","null"]},"expected_versions":{"type":"object","additionalProperties":{"type":"string"}},
                    "target_query":{"type":["object","null"],"additionalProperties":false,"properties":{"q":{"type":["string","null"]},"view":{"type":["string","null"]},"filters":{"type":"object"},"inputs":{"type":"object"}}}}})
        }
        Body::Decision => json!({"type":"object","properties":{"reason":{"type":"string"}}}),
        Body::Delete => json!({"type":"object","properties":{"reason":reason}}),
        Body::Notification => json!({"type":"object","required":["to_roles","title"],"additionalProperties":false,
            "properties":{"to_roles":{"type":"array","items":{"type":"string"}},"title":{"type":"string"},"body":{"type":["string","null"]},
            "tone":{"enum":[null,"neutral","positive","info","warning","critical"]},
            "link":{"anyOf":[{"type":"null"},{"type":"object","required":["resource"],"oneOf":[{"required":["id"]},{"required":["filters"]}],
                "additionalProperties":false,"properties":{"resource":{"type":"string"},"id":{"type":["number","string"]},"filters":{"type":"object"}}}]}}}),
        Body::Upload => {
            return json!({"required":true,"description":"Send resource and field as text in order, then file with a filename.",
            "content":{"multipart/form-data":{"x-backroom-part-order":["resource","field","file"],
              "encoding":{"resource":{"contentType":"text/plain"},"field":{"contentType":"text/plain"},"file":{"contentType":"application/octet-stream"}},
              "schema":{"type":"object","additionalProperties":false,"required":["resource","field","file"],"properties":{
                "resource":{"type":"string"},"field":{"type":"string"},"file":{"type":"string","format":"binary"}}}}}});
        }
    };
    json!({"required":!matches!(body, Body::Decision | Body::Delete),"content":{"application/json":{"schema":schema}}})
}

use crate::{
    Actor, ActorKind, PanelRegistry, PanelRuntime,
    inspect::{self, InspectAs, Inspected},
};
use laravel::console::{Console, clap};
use laravel::container::Inject;

/// Export the Bearer API for a synthetic actor. Boot with a configured database
/// for actor names and human OAuth lookup. Agents are non-delegated and use Full
/// mode unless --read-only is supplied.
#[derive(clap::Parser)]
#[command(name = "backroom:openapi")]
pub(crate) struct Command {
    /// Required when the app has multiple panels.
    #[arg(long)]
    panel: Option<String>,
    /// The HTTP surface (api).
    #[arg(long)]
    surface: Option<String>,
    /// Synthetic actor kind (human, agent or service).
    #[arg(long)]
    kind: Option<String>,
    /// Grant one role. Repeat for more. Without this option the actor has none.
    #[arg(long = "role")]
    roles: Vec<String>,
    /// One claim as name=value (JSON or text). Repeat for more.
    #[arg(long = "claim")]
    claims: Vec<String>,
    /// Use ReadOnly mode.
    #[arg(long)]
    read_only: bool,
    /// Atomically replace this file instead of printing JSON.
    #[arg(long)]
    output: Option<std::path::PathBuf>,
}

impl Command {
    async fn actor(&self, rt: &PanelRuntime) -> Result<Actor> {
        if self.surface.as_deref() != Some("api") {
            return Err("Give --surface api.");
        }
        let kind = self
            .kind
            .as_deref()
            .and_then(ActorKind::parse)
            .ok_or("Give --kind human, agent or service.")?;
        let claims = crate::commands::parse_claims(&self.claims).map_err(|_| "Invalid --claim. Use name=value.")?;
        let spec = InspectAs::Hypothetical {
            kind,
            roles: self.roles.clone(),
            read_only: self.read_only,
            claims,
        };
        match inspect::resolve(rt, spec).await {
            Ok(Inspected::Actor(actor)) => Ok(actor),
            _ => Err("Cannot resolve the actor."),
        }
    }

    fn emit(&self, doc: &Value, console: &mut Console) -> Result<()> {
        use std::io::Write;
        let text = serde_json::to_string_pretty(doc).map_err(|_| "Cannot serialize OpenAPI.")?;
        if let Some(path) = &self.output {
            let parent = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(std::path::Path::new("."));
            let permissions = match std::fs::metadata(path) {
                Ok(metadata) if metadata.is_file() => Some(metadata.permissions()),
                Ok(_) => return Err("The output destination is not a regular file."),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound && !path.is_symlink() => None,
                Err(_) => return Err("Cannot read output permissions."),
            };
            let mut builder = tempfile::Builder::new();
            #[cfg(unix)]
            if permissions.is_none() {
                use std::os::unix::fs::PermissionsExt;
                // Let the umask restrict a new file. Keep replacements private until the write finishes.
                builder.permissions(std::fs::Permissions::from_mode(0o666));
            }
            let mut file = builder
                .tempfile_in(parent)
                .map_err(|_| "Cannot create the output file.")?;
            writeln!(file, "{text}").map_err(|_| "Cannot write the output file.")?;
            if let Some(permissions) = permissions {
                file.as_file()
                    .set_permissions(permissions)
                    .map_err(|_| "Cannot set output permissions.")?;
            }
            file.as_file().sync_all().map_err(|_| "Cannot sync the output file.")?;
            file.persist(path).map_err(|_| "Cannot replace the output file.")?;
        } else {
            console.line(text);
        }
        Ok(())
    }
}

#[laravel::console::command]
impl Command {
    async fn handle(self, console: &mut Console, registry: Inject<PanelRegistry>) -> laravel::Result<u8> {
        let Some(rt) = (match self.panel.as_deref() {
            Some(id) => registry.get(id),
            None if registry.ids().len() == 1 => Some(registry.default_panel()),
            _ => None,
        }) else {
            console.error("Choose a registered panel with --panel.");
            return Ok(2);
        };
        let Some(server) = rt.api_path() else {
            console.error("The panel has no Bearer API.");
            return Ok(2);
        };
        let actor = match self.actor(rt).await {
            Ok(actor) => actor,
            Err(error) => {
                console.error(error);
                return Ok(2);
            }
        };
        let ctx = rt.context(actor, crate::Surface::Api, "openapi");
        if matches!(rt.tenant_of(&ctx), crate::tenancy::ActorTenant::Bound(None)) {
            console.error("A tenant claim is required.");
            return Ok(2);
        }
        match for_actor(rt, &ctx, &server)
            .await
            .and_then(|doc| self.emit(&doc, console))
        {
            Ok(()) => Ok(0),
            Err(error) => {
                console.error(error);
                Ok(1)
            }
        }
    }
}
