//! Independent OpenAPI consumer used by the static scenarios and live handler tests.
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};
use std::sync::Mutex;

pub struct Document {
    pub doc: Value,
    validators: Mutex<HashMap<String, jsonschema::Validator>>,
}

impl Document {
    pub fn new(doc: Value) -> Self {
        Self {
            doc,
            validators: Mutex::default(),
        }
    }

    pub fn structure(&self) {
        let structural: Value = serde_json::from_str(include_str!("../openapi/schema-2022-10-07.json")).unwrap();
        let validator = jsonschema::draft202012::new(&structural).expect("offline OpenAPI schema");
        if let Err(e) = validator.validate(&self.doc) {
            panic!("OpenAPI {}: {e}", e.instance_path());
        }
        assert_eq!(self.doc["openapi"], "3.1.0");
        assert_eq!(self.doc["security"], json!([{"Bearer":[]}]));
        assert_eq!(self.doc["components"]["securitySchemes"]["Bearer"]["scheme"], "bearer");
        let mut ids = BTreeSet::new();
        let mut reachable = BTreeSet::new();
        fn walk<'a>(doc: &'a Value, node: &'a Value, seen: &mut BTreeSet<&'a str>) {
            match node {
                Value::Object(map) => {
                    for (k, v) in map {
                        if matches!(k.as_str(), "properties" | "patternProperties" | "$defs") {
                            for child in v.as_object().unwrap().values() {
                                walk(doc, child, seen);
                            }
                        } else if k == "$ref" {
                            let pointer = v.as_str().unwrap().strip_prefix('#').unwrap();
                            let name = pointer
                                .strip_prefix("/components/schemas/")
                                .unwrap()
                                .split('/')
                                .next()
                                .unwrap();
                            doc.pointer(pointer)
                                .unwrap_or_else(|| panic!("missing reference {pointer}"));
                            if seen.insert(name) {
                                walk(doc, &doc["components"]["schemas"][name], seen);
                            }
                        } else if k == "schema" && v.is_object() {
                            jsonschema::draft202012::meta::validate(v).unwrap();
                            walk(doc, v, seen);
                        } else if !matches!(k.as_str(), "enum" | "const" | "default" | "examples") {
                            walk(doc, v, seen);
                        }
                    }
                }
                Value::Array(values) => {
                    for v in values {
                        walk(doc, v, seen);
                    }
                }
                _ => {}
            }
        }
        walk(&self.doc, &self.doc["paths"], &mut reachable);
        for (name, schema) in self.doc["components"]["schemas"].as_object().unwrap() {
            assert!(reachable.contains(name.as_str()), "unused {name}");
            jsonschema::draft202012::meta::validate(schema).unwrap();
        }
        for (path, item) in self.doc["paths"].as_object().unwrap() {
            let vars: BTreeSet<_> = path
                .split('/')
                .filter_map(|s| s.strip_prefix('{')?.strip_suffix('}'))
                .collect();
            for op in item.as_object().unwrap().values() {
                assert!(ids.insert(op["operationId"].as_str().unwrap()), "repeated operation id");
                let params: BTreeSet<_> = op["parameters"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|v| v["in"] == "path")
                    .map(|v| {
                        assert_eq!(v["required"], true);
                        v["name"].as_str().unwrap()
                    })
                    .collect();
                assert_eq!(vars, params, "{path}");
            }
        }
    }

    pub fn validate(&self, schema: &Value, data: &Value) {
        let mut cache = self.validators.lock().unwrap();
        let validator = cache.entry(schema.to_string()).or_insert_with(|| {
            let root = json!({"components":self.doc["components"],"allOf":[schema]});
            jsonschema::draft202012::new(&root).expect("compile with local references")
        });
        if let Err(e) = validator.validate(data) {
            panic!("schema mismatch at {}: {e}", e.instance_path());
        }
    }

    pub fn operation(&self, method: &str, uri: &str) -> &Value {
        let base = self.doc["servers"][0]["url"].as_str().unwrap();
        let path = uri
            .strip_prefix(base)
            .expect("document server")
            .split('?')
            .next()
            .unwrap();
        let parts = path.split('/').collect::<Vec<_>>();
        let mut found = vec![];
        for (template, item) in self.doc["paths"].as_object().unwrap() {
            let segments = template.split('/').collect::<Vec<_>>();
            if segments.len() != parts.len() {
                continue;
            }
            if segments
                .iter()
                .zip(&parts)
                .all(|(t, p)| t == p || (t.starts_with('{') && !p.is_empty()))
            {
                found.push((segments.iter().filter(|s| s.starts_with('{')).count(), item));
            }
        }
        found.sort_by_key(|(rank, _)| *rank);
        let (rank, item) = found.first().unwrap_or_else(|| panic!("no path {path}"));
        assert!(!found.iter().skip(1).any(|(r, _)| r == rank), "ambiguous path {path}");
        item.get(method.to_ascii_lowercase())
            .unwrap_or_else(|| panic!("missing {method} {path}"))
    }

    pub fn request(
        &self,
        method: &str,
        uri: &str,
        headers: &[(String, String)],
        body: Option<(&str, &Value)>,
        weak: bool,
    ) -> &Value {
        let op = self.operation(method, uri);
        let params = op["parameters"].as_array().unwrap();
        let query = uri.split_once('?').map_or("", |(_, q)| q);
        for (key, value) in form_urlencoded::parse(query.as_bytes()) {
            let base = key.split('[').next().unwrap();
            let p = params
                .iter()
                .find(|p| p["in"] == "query" && p["name"] == base)
                .unwrap_or_else(|| panic!("undeclared query {key}"));
            let schema = &p["schema"];
            if p["style"] == "deepObject" {
                assert!(key.ends_with(']') && key.matches('[').count() == key.matches(']').count());
                if key.matches('[').count() == 2 {
                    assert_eq!(op["x-backroom-query-templates"][0]["name"], "filter[field][op]");
                    self.validate(&op["x-backroom-query-templates"][0]["schema"], &json!(value));
                } else {
                    assert_eq!(key.matches('[').count(), 1);
                    self.validate(&schema["additionalProperties"], &json!(value));
                }
            } else {
                assert_eq!(base, key);
                let value = match schema["type"].as_str() {
                    Some("integer") => json!(value.parse::<u64>().expect("integer query")),
                    Some("array") => json!(value.split(',').collect::<Vec<_>>()),
                    _ => json!(value),
                };
                self.validate(schema, &value);
            }
        }
        for param in params {
            let name = param["name"].as_str().unwrap();
            if param["in"] == "header" {
                if let Some((_, value)) = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)) {
                    if weak && name == "If-Match" {
                        assert!(value.starts_with("W/"));
                        continue;
                    }
                    self.validate(&param["schema"], &json!(value));
                } else {
                    assert_ne!(param["required"], true, "missing header {name}");
                }
            } else if param["in"] == "query" && param["required"] == true {
                assert!(
                    form_urlencoded::parse(query.as_bytes()).any(|(key, _)| key == name),
                    "missing query {name}"
                );
            }
        }
        if let Some((media, data)) = body {
            let input = op["requestBody"]["content"].get(media).expect("request media");
            self.validate(&input["schema"], data);
        } else {
            assert_ne!(op["requestBody"]["required"], true, "missing body");
        }
        op
    }

    pub fn response<'a>(&self, op: &'a Value, status: u16) -> &'a Value {
        let responses = &op["responses"];
        responses
            .get(status.to_string())
            .or_else(|| responses.get(format!("{}XX", status / 100)))
            .unwrap_or_else(|| panic!("undeclared status {status}"))
    }

    pub fn reply(&self, op: &Value, status: u16, media: &str, bytes: &[u8]) {
        let reply = self.response(op, status);
        let Some(content) = reply.get("content") else {
            assert!(bytes.is_empty(), "expected empty response");
            return;
        };
        let ty = media.split(';').next().unwrap().trim();
        let schema = &content
            .get(ty)
            .unwrap_or_else(|| panic!("undeclared media {ty} for {status}"))["schema"];
        if ty == "application/json" {
            self.validate(schema, &serde_json::from_slice(bytes).expect("real JSON reply"));
        }
    }
}
