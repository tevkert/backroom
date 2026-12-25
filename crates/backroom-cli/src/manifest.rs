//! What the panel holds for this caller: its index, one resource or page of it, or the whole
//! manifest. Each is cached by its route and revalidated with its `ETag`. A panel too old for the
//! index answers everything from its whole manifest.

use super::*;

const INDEX: &str = "/schema/index";

/// The whole manifest.
pub(crate) fn full(client: &Client, url: &str, token: &str, refresh: bool) -> Result<Value, Failure> {
    Ok(cached(client, url, token, cache::MANIFEST, refresh)?)
}

/// `GET route`, from the cache when the server answers `304`.
fn cached(client: &Client, url: &str, token: &str, route: &str, refresh: bool) -> Result<Value, ApiError> {
    // Keyed by the base too: two mounts on one URL answer different manifests.
    let base = client.base();
    let cached = if refresh {
        None
    } else {
        cache::load(client.brand(), url, &base, token, route)
    };
    let reply = client.get_conditional(route, cached.as_ref().map(|cached| cached.etag.as_str()))?;
    // The panel may have moved its API just now: the next call starts from the new base where a
    // profile keeps it, and from the old one where the environment names that.
    let now = client.base();
    match reply {
        Conditional::NotModified => {
            if let Some(kept) = cached.as_ref().filter(|_| now != base) {
                cache::store(client.brand(), url, &now, token, route, kept);
            }
            Ok(cached.map(|cached| cached.schema).unwrap_or(Value::Null))
        }
        Conditional::Fresh(schema, etag) => {
            if let Some(etag) = etag {
                let kept = CachedSchema {
                    etag,
                    schema: schema.clone(),
                };
                cache::store(client.brand(), url, &base, token, route, &kept);
                if now != base {
                    cache::store(client.brand(), url, &now, token, route, &kept);
                }
            }
            Ok(schema)
        }
    }
}

/// [`cached`], or `None` where the panel answers `404`: it is too old to have the route, or the
/// caller may not see what it names. A panel that moved its API is followed first.
fn offered(client: &Client, url: &str, token: &str, route: &str, refresh: bool) -> Result<Option<Value>, ApiError> {
    match cached(client, url, token, route, refresh) {
        Ok(found) => Ok(Some(found)),
        Err(error) if error.status == 404 => Ok(None),
        Err(error) => Err(error),
    }
}

/// The names of what the panel holds.
pub(crate) fn index(client: &Client, url: &str, token: &str, refresh: bool) -> Result<Value, Failure> {
    match offered(client, url, token, INDEX, refresh)? {
        Some(index) => Ok(index),
        None => Ok(index_of(&full(client, url, token, refresh)?)),
    }
}

/// One part of the manifest by its name, read alone where the panel can answer it alone. The names
/// are looked up in the order [`in_full`] looks them up.
pub(crate) fn part(client: &Client, url: &str, token: &str, name: &str, refresh: bool) -> Result<Value, Failure> {
    if let Some(index) = offered(client, url, token, INDEX, refresh)? {
        let holds = |list: &str, key: &str, name: &str| {
            index[list]
                .as_array()
                .is_some_and(|entries| entries.iter().any(|entry| entry[key] == name))
        };
        let page = name.strip_prefix("page.").unwrap_or(name);
        let route = if holds("resources", "slug", name) {
            Some(paths::resource_schema(name))
        } else if holds("pages", "id", page) {
            Some(paths::page_schema(page))
        } else {
            None
        };
        match route {
            Some(route) => {
                if let Some(found) = offered(client, url, token, &route, refresh)? {
                    return Ok(found);
                }
            }
            None => {
                if let Some(found) = index.get(name).filter(|_| !matches!(name, "resources" | "pages")) {
                    return Ok(found.clone());
                }
            }
        }
    }
    in_full(&full(client, url, token, refresh)?, name)
}

/// A manifest that holds the resource `owner`, or the page of a `page.{id}` one, when the caller
/// may see it: that entry alone, or the whole manifest where the panel can't answer it alone.
pub(crate) fn holding(client: &Client, url: &str, token: &str, owner: &str) -> Result<Value, Failure> {
    let (list, route) = match owner.strip_prefix("page.") {
        Some(page) => ("pages", paths::page_schema(page)),
        None => ("resources", paths::resource_schema(owner)),
    };
    match offered(client, url, token, &route, false)? {
        Some(entry) => Ok(json!({ list: [entry] })),
        None => full(client, url, token, false),
    }
}

/// The index of a whole manifest, as a panel that has the route answers it. `schema_paths` names
/// only the route an older panel has.
fn index_of(manifest: &Value) -> Value {
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let names = |value: &Value| -> Vec<Value> { list(value).iter().map(|entry| entry["name"].clone()).collect() };
    let resources: Vec<Value> = list(&manifest["resources"])
        .iter()
        .map(|entry| {
            let actions = names(&entry["actions"]);
            let offers = |name: &str| actions.iter().any(|action| action == name);
            let may = &entry["abilities"];
            json!({
                "slug": entry["slug"],
                "label": entry["label"],
                "plural_label": entry["plural_label"],
                "group": entry["group"],
                "abilities": {
                    "get": may["get"] == true,
                    "create": may["create"] == true,
                    "update": may["update"] == true,
                    "delete": may["delete"] == true,
                    "soft_delete": may["soft_delete"] == true,
                    "duplicate": may["duplicate"] == true,
                    "reorder": !entry["reorder"].is_null(),
                    "explore": !may["explore"].is_null(),
                    "import": offers("@import_check"),
                    "restore": offers("@restore"),
                    "force_delete": offers("@force_delete"),
                },
                "actions": actions,
                "views": names(&entry["views"]),
                "metrics": names(&entry["metrics"]),
            })
        })
        .collect();
    let pages: Vec<Value> = list(&manifest["pages"])
        .iter()
        .map(|page| {
            let tabs = list(&page["tabs"]);
            let mut blocks = list(&page["sections"]);
            blocks.extend(tabs.iter().flat_map(|tab| list(&tab["sections"])));
            let mut headers = list(&page["actions"]);
            headers.extend(blocks.iter().flat_map(|block| list(&block["actions"])));
            let mut actions: Vec<Value> = Vec::new();
            for header in &headers {
                let action = json!({ "resource": header["resource"], "action": header["action"] });
                if !actions.contains(&action) {
                    actions.push(action);
                }
            }
            let sections: Vec<&Value> = blocks
                .iter()
                .filter(|block| block["kind"] == "record")
                .map(|block| &block["section"])
                .collect();
            json!({
                "id": page["id"],
                "title": page["title"],
                "group": page["group"],
                "tabs": tabs.iter().map(|tab| tab["id"].clone()).collect::<Vec<_>>(),
                "actions": actions,
                "sections": sections,
            })
        })
        .collect();
    json!({
        "panel": manifest["panel"],
        "actor": manifest["actor"],
        "identity": manifest["identity"],
        "tenancy": manifest["tenancy"],
        "resources": resources,
        "pages": pages,
        "widgets": manifest["widgets"],
        "schema_paths": { "full": cache::MANIFEST },
    })
}

/// One part of the manifest: a resource by slug, a page by `page.<id>` or id, or a top-level key
/// (`dashboard`, `endpoints`, `conventions`, …). An unknown name lists the ones there are.
pub(crate) fn in_full(schema: &Value, part: &str) -> Result<Value, Failure> {
    let named = |list: &str, key: &str, name: &str| {
        schema[list]
            .as_array()
            .and_then(|items| items.iter().find(|item| item[key] == name))
            .cloned()
    };
    if let Some(found) = named("resources", "slug", part) {
        return Ok(found);
    }
    let page = part.strip_prefix("page.").unwrap_or(part);
    if let Some(found) = named("pages", "id", page) {
        return Ok(found);
    }
    if let Some(found) = schema.get(part).filter(|_| !matches!(part, "resources" | "pages")) {
        return Ok(found.clone());
    }
    let names = |list: &str, key: &str, prefix: &str| -> Vec<String> {
        schema[list]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| item[key].as_str().map(|name| format!("{prefix}{name}")))
            .collect()
    };
    let mut known = names("resources", "slug", "");
    known.extend(names("pages", "id", "page."));
    known.extend(schema.as_object().into_iter().flat_map(|object| object.keys().cloned()));
    Err(Failure {
        message: format!(
            "no part `{part}` in the schema you may see; try one of: {}",
            known.join(", ")
        ),
        body: Some(json!({ "error": {
            "code": "not_found",
            "message": format!("No part `{part}` in the schema you may see."),
            "known": known,
        } })),
        hint: None,
        code: 1,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    /// What an older panel's index is made of names the same things as a current panel's own.
    #[test]
    fn the_index_of_a_whole_manifest_is_shaped_as_the_panels_own() {
        let index = index_of(&json!({
            "panel": {}, "actor": {}, "identity": "agent:1", "tenancy": null,
            "widgets": [{ "id": "sales", "title": "Sales" }],
            "resources": [
                {
                    "slug": "orders", "label": "Order", "plural_label": "Orders", "group": "Shop",
                    "abilities": { "get": true, "create": false, "update": true, "delete": true, "soft_delete": true,
                                   "duplicate": false, "explore": { "measures": [] } },
                    "reorder": { "column": "position" },
                    "actions": [{ "name": "hold" }, { "name": "@restore" }, { "name": "@import_check" }],
                    "views": [{ "name": "open" }],
                    "metrics": [{ "name": "count" }],
                },
                { "slug": "notes", "label": "Note", "plural_label": "Notes", "group": null, "abilities": { "get": true },
                  "actions": [{ "name": "@force_delete" }], "views": [], "metrics": [] },
            ],
            "pages": [{
                "id": "ops", "title": "Ops", "group": null,
                "actions": [{ "resource": "page.ops", "action": "sync" }],
                "sections": [
                    { "kind": "board", "items": [] },
                    { "kind": "actions", "actions": [{ "resource": "page.ops", "action": "sync" },
                                                     { "resource": "orders", "action": "hold" }] },
                ],
                "tabs": [{ "id": "more", "sections": [{ "kind": "record", "section": "settings" }] }],
            }],
        }));
        let orders = &index["resources"][0];
        assert_eq!(
            orders["abilities"],
            json!({
                "get": true, "create": false, "update": true, "delete": true, "soft_delete": true, "duplicate": false,
                "reorder": true, "explore": true, "import": true, "restore": true, "force_delete": false,
            })
        );
        assert_eq!(orders["actions"], json!(["hold", "@restore", "@import_check"]));
        assert_eq!(
            (&orders["views"], &orders["metrics"]),
            (&json!(["open"]), &json!(["count"]))
        );
        let may = &index["resources"][1]["abilities"];
        assert!(
            may["force_delete"] == true && may["explore"] == false && may["reorder"] == false,
            "{may}"
        );
        let page = &index["pages"][0];
        assert_eq!(
            page["actions"],
            json!([{ "resource": "page.ops", "action": "sync" }, { "resource": "orders", "action": "hold" }])
        );
        assert_eq!(
            (&page["tabs"], &page["sections"]),
            (&json!(["more"]), &json!(["settings"]))
        );

        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../protocol/contract.schema.json");
        let contract: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let keys = |value: &Value| value.as_object().unwrap().keys().cloned().collect::<BTreeSet<_>>();
        for (def, made) in [
            ("SchemaIndex", &index),
            ("ResourceIndexEntry", orders),
            ("IndexAbilities", &orders["abilities"]),
            ("PageIndexEntry", page),
            ("PageIndexAction", &page["actions"][0]),
        ] {
            let said = keys(&contract["$defs"][def]["properties"]);
            assert_eq!(keys(made), said, "{def}");
        }
    }
}
