//! What a client of this release does, one request at a time, with the outcome each request must
//! have and the facts its reply must hold. The recording (`generate`) writes it down for a later
//! release to replay; the semantics test runs it against this one.
//!
//! Every request has a label, unique within the script, and declares its status (or its MCP
//! outcome). A "read" is a separate authorized request, usually by the admin, whose reply shows
//! the state an earlier request should have left; it is independent of the reply under test.

use serde_json::{Value, json};

use super::{API, Body, Client, Part};

/// The facts' JSON form, built from Rust.
pub mod fact {
    use serde_json::{Value, json};

    pub fn is(at: &str, value: impl Into<Value>) -> Value {
        json!({ "at": at, "is": value.into() })
    }

    pub fn present(at: &str) -> Value {
        json!({ "at": at, "present": true })
    }

    pub fn absent(at: &str) -> Value {
        json!({ "at": at, "absent": true })
    }

    pub fn kind(at: &str, kind: &str) -> Value {
        json!({ "at": at, "type": kind })
    }

    pub fn ids<const N: usize>(at: &str, ids: [&str; N]) -> Value {
        json!({ "at": at, "ids": ids.to_vec() })
    }

    pub fn ordered_ids<const N: usize>(at: &str, ids: [&str; N]) -> Value {
        json!({ "at": at, "ordered_ids": ids.to_vec() })
    }

    pub fn len(at: &str, n: u64) -> Value {
        json!({ "at": at, "len": n })
    }

    pub fn every_lacks(at: &str, key: &str) -> Value {
        json!({ "at": at, "every_lacks": key })
    }

    pub fn has<const N: usize>(at: &str, values: [Value; N]) -> Value {
        json!({ "at": at, "has": values.to_vec() })
    }

    pub fn has_by<const N: usize>(at: &str, by: &str, values: [&str; N]) -> Value {
        json!({ "at": at, "has": values.to_vec(), "by": by })
    }

    pub fn lacks_by<const N: usize>(at: &str, by: &str, values: [&str; N]) -> Value {
        json!({ "at": at, "lacks": values.to_vec(), "by": by })
    }

    pub fn count(at: &str, filter: Value, n: u64) -> Value {
        json!({ "at": at, "count": { "where": filter, "is": n } })
    }

    pub fn header_present(name: &str) -> Value {
        json!({ "header": name, "present": true })
    }
}

use fact::*;

/// A CSV of shipments `prefix-01` to `prefix-n`.
pub fn csv(prefix: &str, n: usize) -> Vec<u8> {
    let mut text = String::from("reference,status\n");
    for i in 1..=n {
        text.push_str(&format!("{prefix}-{i:02},pending\n"));
    }
    text.into_bytes()
}

/// An MCP `tools/call` of `name` with `arguments`.
fn call(id: u64, name: &str, arguments: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": name, "arguments": arguments } })
}

/// The client script.
pub async fn requests(c: &mut Client<'_>) {
    let s = format!("{API}/resources/shipments");
    let p = format!("{API}/resources/parcels");
    let record = |id: &str| format!("{s}/records/{{{id}}}");

    c.http("GET", &format!("{API}/schema"), "agent", &[], Body::None, &[])
        .label("schema")
        .status(200)
        .facts([has_by("/resources", "slug", ["shipments", "notes", "tags", "parcels"])])
        .await;
    c.http(
        "POST",
        &format!("{API}/resources/tags"),
        "admin",
        &[],
        Body::Json(json!({ "name": "fragile" })),
        &[("tag", "/data/id")],
    )
    .label("tags.create")
    .status(201)
    .facts([is("/data/name", "fragile")])
    .await;
    c.http("GET", &format!("{API}/resources/tags"), "agent", &[], Body::None, &[])
        .label("tags.agent")
        .status(200)
        .facts([has_by("/data", "id", ["{tag}"])])
        .await;

    // Three parcels: the agent's scope holds the north depot's two.
    for (n, depot, status, barcode, note) in [
        (1, "north", "pending", json!(9_007_199_254_740_993_i64), "Glass"),
        (2, "north", "delivered", Value::Null, "Paper"),
        (3, "south", "pending", Value::Null, "Steel"),
    ] {
        c.http(
            "POST",
            &p,
            "admin",
            &[],
            Body::Json(json!({ "code": format!("P-{n}"), "status": status, "depot": depot, "barcode": barcode, "cost_note": note })),
            &[(&format!("p{n}"), "/data/id")],
        )
        .label(&format!("parcels.seed.{n}"))
        .status(201)
        .facts([is("/data/code", format!("P-{n}"))])
        .await;
    }

    c.http(
        "POST",
        &s,
        "admin",
        &[],
        Body::Json(json!({ "reference": "R-1", "status": "pending" })),
        &[("s1", "/data/id")],
    )
    .label("shipments.create.r1")
    .status(201)
    .facts([
        is("/data/reference", "R-1"),
        is("/data/status", "pending"),
        is("/data/deliveries", 0),
    ])
    .await;
    c.http(
        "POST",
        &s,
        "agent",
        &[],
        Body::Json(json!({ "reference": "R-2", "status": "pending" })),
        &[("s2", "/data/id")],
    )
    .label("shipments.create.r2")
    .status(201)
    .facts([
        is("/data/reference", "R-2"),
        is("/data/status", "pending"),
        is("/data/deliveries", 0),
    ])
    .await;
    c.http("GET", &record("s1"), "agent", &[], Body::None, &[("v1", "/version")])
        .label("shipments.read")
        .status(200)
        .facts([is("/data/reference", "R-1"), header_present("etag")])
        .await;
    c.http(
        "PATCH",
        &record("s1"),
        "agent",
        &[("If-Match", "{v1}")],
        Body::Json(json!({ "status": "delivered" })),
        &[("v2", "/version")],
    )
    .label("shipments.patch")
    .status(200)
    .facts([
        is("/data/status", "delivered"),
        json!({ "at": "/version", "not": "{v1}" }),
    ])
    .await;
    // Versions are per viewer: the same agent, right after.
    c.http(
        "PATCH",
        &record("s1"),
        "agent",
        &[("If-Match", "{v1}")],
        Body::Json(json!({ "status": "pending" })),
        &[],
    )
    .label("shipments.stale")
    .status(409)
    .code("record_changed")
    .facts([is("/error/current_version", "{v2}")])
    .await;
    c.http("GET", &record("s1"), "admin", &[], Body::None, &[])
        .label("shipments.stale.read")
        .status(200)
        .facts([is("/data/status", "delivered")])
        .await;
    c.http("GET", &format!("{s}?sort=-id"), "agent", &[], Body::None, &[])
        .label("shipments.sorted")
        .status(200)
        .facts([ordered_ids("/data", ["{s2}", "{s1}"])])
        .await;
    c.http(
        "POST",
        &format!("{API}/resources/notes"),
        "agent",
        &[],
        Body::Json(json!({ "body": "Call first." })),
        &[("note", "/data/id")],
    )
    .label("notes.create")
    .status(201)
    .facts([kind("/data/id", "string")])
    .await;
    c.http(
        "PATCH",
        &format!("{API}/resources/notes/records/{{note}}"),
        "agent",
        &[],
        Body::Json(json!({ "body": "Call twice." })),
        &[],
    )
    .label("notes.update")
    .status(200)
    .facts([is("/data/body", "Call twice.")])
    .await;
    c.http(
        "GET",
        &format!("{API}/resources/notes/records/{{note}}"),
        "agent",
        &[],
        Body::None,
        &[],
    )
    .label("notes.read")
    .status(200)
    .facts([is("/data/id", "{note}")])
    .await;
    c.http(
        "GET",
        &format!("{API}/resources/notes/records/{{note}}"),
        "admin",
        &[],
        Body::None,
        &[],
    )
    .label("notes.read.admin")
    .status(200)
    .facts([is("/data/body", "Call twice.")])
    .await;
    c.http(
        "POST",
        &format!("{s}/actions/export_manifest"),
        "agent",
        &[],
        Body::Json(json!({})),
        &[],
    )
    .label("manifest.export")
    .status(200)
    .facts([is("/status", "completed"), absent("/run_id")])
    .await;
    c.http(
        "POST",
        &format!("{s}/actions/rebuild_routes"),
        "agent",
        &[],
        Body::Json(json!({ "target_ids": ["{s1}"] })),
        &[("run:routes", "/run_id")],
    )
    .label("routes.rebuild")
    .status(202)
    .facts([
        is("/status", "queued"),
        kind("/run_id", "string"),
        absent("/approval_id"),
    ])
    .await;
    c.deliver("run:routes").await;
    c.http(
        "GET",
        &format!("{API}/runs/{{run:routes}}"),
        "agent",
        &[],
        Body::None,
        &[],
    )
    .label("routes.run")
    .status(200)
    .facts([is("/data/status", "succeeded")])
    .await;
    c.http("GET", &record("s1"), "admin", &[], Body::None, &[])
        .label("routes.read")
        .status(200)
        .facts([is("/data/route_version", 1)])
        .await;

    // A dry run writes nothing and reserves no approval.
    c.http(
        "PATCH",
        &format!("{s}/records/{{s1}}/dry-run"),
        "agent",
        &[],
        Body::Json(json!({ "status": "pending" })),
        &[],
    )
    .label("shipments.dry")
    .status(200)
    .facts([is("/status", "dry_run")])
    .await;
    c.http(
        "POST",
        &format!("{s}/actions/mark_delivered/dry-run"),
        "agent",
        &[],
        Body::Json(json!({ "target_ids": ["{s1}"] })),
        &[],
    )
    .label("actions.dry")
    .status(200)
    .facts([is("/status", "dry_run")])
    .await;
    c.http("GET", &record("s1"), "admin", &[], Body::None, &[])
        .label("dry.read")
        .status(200)
        .facts([is("/data/status", "delivered"), is("/data/deliveries", 0)])
        .await;
    c.http(
        "GET",
        &format!("{API}/approvals?status=pending"),
        "admin",
        &[],
        Body::None,
        &[],
    )
    .label("dry.approvals")
    .status(200)
    .facts([count("/data", json!({ "action_name": "mark_delivered" }), 0)])
    .await;

    // An approval, then its execution, once.
    c.http(
        "POST",
        &format!("{s}/actions/mark_delivered"),
        "agent",
        &[],
        Body::Json(json!({ "target_ids": ["{s2}"] })),
        &[("approval", "/approval_id")],
    )
    .label("deliver.request")
    .status(202)
    .facts([
        is("/status", "pending_approval"),
        has("/approver_roles", [json!("admin")]),
        absent("/run_id"),
    ])
    .await;
    c.http("GET", &record("s2"), "admin", &[], Body::None, &[])
        .label("deliver.pending.read")
        .status(200)
        .facts([is("/data/status", "pending"), is("/data/deliveries", 0)])
        .await;
    c.http(
        "POST",
        &format!("{API}/approvals/{{approval}}/approve"),
        "admin",
        &[],
        Body::Json(json!({})),
        &[],
    )
    .label("deliver.approve")
    .status(200)
    .facts([is("/data/status", "executed")])
    .await;
    c.http("GET", &record("s2"), "admin", &[], Body::None, &[])
        .label("deliver.read")
        .status(200)
        .facts([is("/data/status", "delivered"), is("/data/deliveries", 1)])
        .await;
    c.http(
        "POST",
        &format!("{API}/approvals/{{approval}}/approve"),
        "admin",
        &[],
        Body::Json(json!({})),
        &[],
    )
    .label("deliver.approve.again")
    .status(409)
    .code("conflict")
    .facts([is("/error/key", "error.approval_decided")])
    .await;
    c.http("GET", &record("s2"), "admin", &[], Body::None, &[])
        .label("deliver.again.read")
        .status(200)
        .facts([is("/data/deliveries", 1)])
        .await;

    // A relation change needs an admin's approval, even when an admin asks; another admin gives it.
    c.http(
        "POST",
        &format!("{s}/actions/@attach.tags"),
        "admin",
        &[],
        Body::Json(json!({ "target_ids": ["{s1}"], "input": { "ids": ["{tag}"] } })),
        &[("approval:tags", "/approval_id")],
    )
    .label("tags.attach")
    .status(202)
    .facts([is("/status", "pending_approval")])
    .await;
    c.http("GET", &record("s1"), "admin", &[], Body::None, &[])
        .label("tags.pending.read")
        .status(200)
        .facts([len("/data/tags", 0)])
        .await;
    c.http(
        "POST",
        &format!("{API}/approvals/{{approval:tags}}/approve"),
        "approver",
        &[],
        Body::Json(json!({})),
        &[],
    )
    .label("tags.approve")
    .status(200)
    .facts([is("/data/status", "executed")])
    .await;
    c.http("GET", &record("s1"), "admin", &[], Body::None, &[])
        .label("tags.read")
        .status(200)
        .facts([has("/data/tags", [json!("{tag}")])])
        .await;
    // The audit trail names the approved action once, on R-2 alone.
    c.http(
        "GET",
        &format!("{API}/audit?event=approval.executed&resource=shipments&record={{s2}}&per_page=100"),
        "admin",
        &[],
        Body::None,
        &[],
    )
    .label("audit.approved")
    .status(200)
    .facts([
        len("/data", 1),
        count(
            "/data",
            json!({ "action_name": "mark_delivered", "record_id": "{approval}", "subject_id": "{s2}" }),
            1,
        ),
    ])
    .await;

    // An import: upload, check, commit.
    c.http(
        "POST",
        &format!("{API}/uploads"),
        "admin",
        &[],
        Body::Multipart(vec![
            Part::text("resource", "shipments"),
            Part::text("field", "@import_check.file"),
            Part::file("file", "more.csv", "text/csv", &csv("M", 2)),
        ]),
        &[("upload", "/upload")],
    )
    .label("import.upload")
    .status(201)
    .await;
    c.http(
        "POST",
        &format!("{s}/actions/@import_check"),
        "admin",
        &[],
        Body::Json(json!({ "input": { "file": { "upload": "{upload}" }, "mode": "create" } })),
        &[("run:check", "/run_id")],
    )
    .label("import.check")
    .status(202)
    .facts([is("/status", "queued")])
    .await;
    c.deliver("run:check").await;
    c.http(
        "POST",
        &format!("{s}/actions/@import"),
        "admin",
        &[],
        Body::Json(json!({ "input": { "check": "{run:check}" } })),
        &[("run:commit", "/run_id")],
    )
    .label("import.commit")
    .status(202)
    .facts([is("/status", "queued")])
    .await;
    c.deliver("run:commit").await;
    c.http(
        "GET",
        &format!("{API}/runs/{{run:commit}}"),
        "admin",
        &[],
        Body::None,
        &[],
    )
    .label("import.run")
    .status(200)
    .facts([is("/data/status", "succeeded")])
    .await;
    c.http("GET", &format!("{s}?q=M-"), "admin", &[], Body::None, &[])
        .label("import.read")
        .status(200)
        .facts([
            count("/data", json!({ "reference": "M-01" }), 1),
            count("/data", json!({ "reference": "M-02" }), 1),
        ])
        .await;

    // A queued action and one client retry with the same key: one run, one effect.
    let keyed = json!({ "target_ids": ["{s2}"], "idempotency_key": "routes-r2" });
    c.http(
        "POST",
        &format!("{s}/actions/rebuild_routes"),
        "agent",
        &[],
        Body::Json(keyed.clone()),
        &[("run:keyed", "/run_id")],
    )
    .label("routes.keyed")
    .status(202)
    .facts([
        is("/status", "queued"),
        kind("/run_id", "string"),
        header_present("location"),
        header_present("retry-after"),
    ])
    .await;
    c.http(
        "POST",
        &format!("{s}/actions/rebuild_routes"),
        "agent",
        &[],
        Body::Json(keyed.clone()),
        &[("run:retry", "/run_id")],
    )
    .label("routes.retry")
    .status(202)
    .facts([is("/run_id", "{run:keyed}")])
    .await;
    c.deliver("run:keyed").await;
    // A redelivery of a finished run leaves it alone.
    c.deliver("run:retry").await;
    c.http("GET", &record("s2"), "admin", &[], Body::None, &[])
        .label("routes.keyed.read")
        .status(200)
        .facts([is("/data/route_version", 1)])
        .await;
    c.http(
        "GET",
        &format!("{API}/runs/{{run:keyed}}"),
        "admin",
        &[],
        Body::None,
        &[],
    )
    .label("routes.keyed.run")
    .status(200)
    .facts([is("/data/status", "succeeded")])
    .await;
    c.http(
        "POST",
        &format!("{s}/actions/rebuild_routes"),
        "agent",
        &[],
        Body::Json(keyed),
        &[],
    )
    .label("routes.late")
    .status(202)
    .facts([is("/status", "succeeded"), is("/run_id", "{run:keyed}")])
    .await;

    // Parcels: a scoped and filtered list, hidden fields, an exact large integer.
    c.http("GET", &p, "agent", &[], Body::None, &[])
        .label("parcels.all")
        .status(200)
        .facts([ids("/data", ["{p1}", "{p2}"]), every_lacks("/data", "cost_note")])
        .await;
    c.http(
        "GET",
        &format!("{p}?filter[status]=pending"),
        "agent",
        &[],
        Body::None,
        &[],
    )
    .label("parcels.pending")
    .status(200)
    .facts([ids("/data", ["{p1}"])])
    .await;
    c.http(
        "GET",
        &format!("{p}?filter[status]=pending"),
        "admin",
        &[],
        Body::None,
        &[],
    )
    .label("parcels.admin.pending")
    .status(200)
    .facts([ids("/data", ["{p1}", "{p3}"])])
    .await;
    c.http("GET", &format!("{p}/records/{{p1}}"), "agent", &[], Body::None, &[])
        .label("parcels.get")
        .status(200)
        .facts([
            absent("/data/cost_note"),
            is("/data/barcode", 9_007_199_254_740_993_i64),
        ])
        .await;
    c.http(
        "GET",
        &format!("{p}?filter[cost_note]=Glass"),
        "agent",
        &[],
        Body::None,
        &[],
    )
    .label("parcels.filter.hidden")
    .status(403)
    .code("forbidden")
    .await;
    c.http("GET", &format!("{p}/records/{{p1}}"), "admin", &[], Body::None, &[])
        .label("parcels.cost")
        .status(200)
        .facts([is("/data/cost_note", "Glass")])
        .await;
    c.http("GET", &format!("{p}/records/{{p3}}"), "agent", &[], Body::None, &[])
        .label("parcels.get.hidden")
        .status(404)
        .code("not_found")
        .await;
    c.http(
        "PATCH",
        &format!("{p}/records/{{p1}}"),
        "agent",
        &[],
        Body::Json(json!({ "barcode": 9_007_199_254_740_995_i64 })),
        &[],
    )
    .label("parcels.barcode")
    .status(200)
    .facts([is("/data/barcode", 9_007_199_254_740_995_i64)])
    .await;
    c.http("GET", &format!("{p}/records/{{p1}}"), "admin", &[], Body::None, &[])
        .label("parcels.barcode.read")
        .status(200)
        .facts([is("/data/barcode", 9_007_199_254_740_995_i64)])
        .await;

    // MCP: discovery, the same reads and the same denials as HTTP.
    c.mcp(
        "agent",
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }),
        &[],
    )
    .label("mcp.tools")
    .ok()
    .facts([
        has_by(
            "/result/tools",
            "name",
            [
                "parcels_list",
                "parcels_get",
                "shipments_list",
                "shipments_get",
                "shipments_action_export_manifest",
                "notes_get",
            ],
        ),
        lacks_by("/result/tools", "name", ["tags_create"]),
    ])
    .await;
    c.mcp("agent", call(2, "shipments_list", json!({})), &[])
        .label("mcp.shipments.list")
        .ok()
        .facts([has_by("/result/structuredContent/data", "id", ["{s1}", "{s2}"])])
        .await;
    c.mcp("agent", call(3, "shipments_get", json!({ "id": "{s1}" })), &[])
        .label("mcp.shipments.get")
        .ok()
        .facts([is("/result/structuredContent/data/reference", "R-1")])
        .await;
    c.mcp("agent", call(4, "shipments_action_export_manifest", json!({})), &[])
        .label("mcp.manifest")
        .ok()
        .facts([is("/result/structuredContent/status", "completed")])
        .await;
    // Refused on purpose: a record that doesn't exist answers as HTTP's 404 does.
    c.mcp("agent", call(5, "shipments_get", json!({ "id": "999999" })), &[])
        .label("mcp.missing")
        .tool_error("not_found")
        .await;
    c.mcp(
        "agent",
        call(
            6,
            "parcels_list",
            json!({ "filters": { "status": { "eq": "pending" } } }),
        ),
        &[],
    )
    .label("parcels.mcp.pending")
    .ok()
    .facts([ids("/result/structuredContent/data", ["{p1}"])])
    .await;
    c.mcp("agent", call(7, "parcels_get", json!({ "id": "{p3}" })), &[])
        .label("parcels.mcp.hidden")
        .tool_error("not_found")
        .await;
    // A misspelled argument is refused, never ignored.
    c.mcp(
        "agent",
        call(
            8,
            "parcels_list",
            json!({ "filter": { "status": { "eq": "pending" } } }),
        ),
        &[],
    )
    .label("parcels.mcp.misspelled")
    .tool_error("validation_failed")
    .facts([present("/result/structuredContent/error/fields/filter")])
    .await;
    c.mcp("agent", call(9, "notes_get", json!({ "id": "{note}" })), &[])
        .label("notes.mcp.get")
        .ok()
        .facts([is("/result/structuredContent/data/body", "Call twice.")])
        .await;
}
