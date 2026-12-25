//! The record lifecycle: model hooks that cancel a restore or a purge, a
//! target changed while trashed, a service's purge, the restore / purge race, the trash marker
//! on lists, `unique` counting trashed rows, and export scopes.

use crate::common;

use crate::common::token;
use backroom::prelude::*;
use laravel::model::{Changes, Hooks, model};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

#[model(table = "m13_orders", hooks)]
#[derive(Admin)]
pub struct Order {
    pub id: i64,
    pub number: String,
    pub status: String,
    pub vendor_id: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub deleted_at: Option<Timestamp>,
}

impl Hooks for Order {
    async fn updating(&mut self, changes: &Changes<Self>) -> laravel::Result<()> {
        // A "sticky" order puts itself back in trash: the update writes nothing.
        if self.number == "sticky" && changes.has(Order::deleted_at) && self.deleted_at.is_none() {
            self.deleted_at = *changes.old(Order::deleted_at);
        }
        // An "untrashable" order stays live: moving it to trash writes nothing.
        if self.number == "untrashable" && changes.has(Order::deleted_at) && self.deleted_at.is_some() {
            self.deleted_at = None;
        }
        Ok(())
    }

    async fn deleting(&self) -> laravel::Result<()> {
        if self.number == "keeper" {
            return Err(laravel::Error::msg("keepers are never deleted"));
        }
        Ok(())
    }
}

#[backroom::resource]
impl ModelResource for Order {
    fn fields(f: &mut Fields<Self>) {
        f.only((Order::id, Order::number, Order::status));
        f.field(Order::id);
        f.field(Order::number).rules(rules![unique]);
        f.field(Order::status)
            .rules(rules![max_length(12), pattern(r"^[a-z]+$", "Lowercase letters.")]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["cleanup"], Ops::LIST | Ops::GET)
            .allow(["viewer"], Ops::READ)
            .scope(
                ["cleanup"],
                Ops::DELETE | Ops::FORCE_DELETE,
                field(Order::status).eq("pending"),
            )
            .scope(["auditor"], Ops::LIST, field(Order::status).eq("a"))
            .scope(["auditor"], Ops::GET, field(Order::status).eq("b"))
            .scope(["auditor"], Ops::EXPORT, field(Order::status).ne("c"))
            .scope(["auditor"], Ops::FORCE_DELETE, field(Order::status).ne("d"))
            .allow(["sorter"], Ops::READ)
            .scope(["sorter"], Ops::RESTORE, field(Order::status).eq("r"))
            .scope(["sorter"], Ops::FORCE_DELETE, field(Order::status).eq("f"))
    }
}

fn app() -> Application {
    common::configure_with(
        BackroomPanel::new("m13l")
            .admin_roles(["admin"])
            .discover(module_path!()),
    )
    .create()
}

const API: &str = "/api/admin/v2";

async fn admin(app: &Application) -> String {
    token(app, "user:1", ActorKind::Human, &["admin"]).await
}

async fn order(app: &Application, admin: &str, number: &str, status: &str) -> String {
    let response = app
        .post(format!("{API}/resources/orders"))
        .token(admin)
        .json(json!({ "number": number, "status": status }))
        .await;
    response.assert_status(201);
    response.json()["data"]["id"].to_string()
}

async fn trash(app: &Application, raw: &str, id: &str) {
    app.delete(format!("{API}/resources/orders/records/{id}"))
        .token(raw)
        .await
        .assert_status(204);
}

async fn run(app: &Application, raw: &str, action: &str, ids: &[&str]) -> TestResponse {
    app.post(format!("{API}/resources/orders/actions/{action}"))
        .token(raw)
        .json(json!({ "target_ids": ids }))
        .await
}

async fn audit_events(app: &Application, admin: &str, event: &str) -> Vec<Value> {
    let response = app.get(format!("{API}/audit?event={event}")).token(admin).await;
    response.assert_ok();
    response.json()["data"].as_array().cloned().unwrap_or_default()
}

async fn trashed_count(app: &Application, number: &'static str) -> (i64, i64) {
    let all = common::count_sql(
        app,
        format!("select count(*) from m13_orders where number = '{number}'"),
    )
    .await;
    let trashed = common::count_sql(
        app,
        format!("select count(*) from m13_orders where number = '{number}' and deleted_at is not null"),
    )
    .await;
    (all, trashed)
}

async fn approval_status(app: &Application, raw: &str, approval: &str) -> Value {
    app.get(format!("{API}/approvals/{approval}")).token(raw).await.json()["data"]["status"].clone()
}

#[laravel::test(app = app)]
async fn a_hook_that_keeps_the_row_in_trash_fails_the_restore(app: Application) {
    let admin = admin(&app).await;
    let id = order(&app, &admin, "sticky", "pending").await;
    trash(&app, &admin, &id).await;
    let first = order(&app, &admin, "first", "pending").await;
    trash(&app, &admin, &first).await;
    let restored = run(&app, &admin, "@restore", &[&first, &id]).await;
    restored.assert_status(500);
    assert_eq!(trashed_count(&app, "sticky").await, (1, 1), "still in trash");
    assert_eq!(
        trashed_count(&app, "first").await,
        (1, 1),
        "the batch rolls back the restore that had already run"
    );
    let restored = audit_events(&app, &admin, "resource.restored").await;
    assert!(restored.iter().all(|row| row["outcome"] != "ok"), "{restored:?}");
}

#[laravel::test(app = app)]
async fn a_hook_that_cancels_an_approved_purge_fails_the_approval(app: Application) {
    let admin = admin(&app).await;
    let id = order(&app, &admin, "keeper", "pending").await;
    let (owner, cleanup) = common::standard_agent(&app, 5, "cleanup", &["cleanup"]).await;
    trash(&app, &cleanup, &id).await;
    let receipt = run(&app, &cleanup, "@force_delete", &[&id]).await;
    receipt.assert_status(202);
    let approval = receipt.json()["approval_id"].as_str().unwrap().to_owned();
    let approved = common::confirm(&app, &owner, &approval).await;
    assert!(approved.status().is_server_error(), "{}", approved.json());
    assert_eq!(approval_status(&app, &cleanup, &approval).await, "failed");
    assert_eq!(trashed_count(&app, "keeper").await, (1, 1), "the row is unchanged");
    assert!(audit_events(&app, &admin, "resource.force_deleted").await.is_empty());
    let executed = audit_events(&app, &admin, "approval.executed").await;
    assert!(
        executed.iter().all(|row| row["outcome"] != "ok"),
        "no successful execution: {executed:?}"
    );
}

#[laravel::test(app = app)]
async fn a_target_changed_while_trashed_makes_the_approval_stale(app: Application) {
    let admin = admin(&app).await;
    let id = order(&app, &admin, "P-1", "pending").await;
    let (owner, cleanup) = common::standard_agent(&app, 5, "cleanup", &["cleanup"]).await;
    trash(&app, &cleanup, &id).await;
    let receipt = run(&app, &cleanup, "@force_delete", &[&id]).await;
    let approval = receipt.json()["approval_id"].as_str().unwrap().to_owned();
    app.scope(async || {
        laravel::db::default_connection()?
            .query("update m13_orders set status = 'pending', number = 'P-1b' where number = 'P-1'")
            .statement()
            .await
    })
    .await
    .expect("update");
    common::confirm(&app, &owner, &approval).await.assert_status(409);
    assert_eq!(approval_status(&app, &cleanup, &approval).await, "stale");
    assert_eq!(trashed_count(&app, "P-1b").await, (1, 1));
    assert!(audit_events(&app, &admin, "resource.force_deleted").await.is_empty());
}

#[laravel::test(app = app)]
async fn a_services_permanent_delete_runs_at_once(app: Application) {
    let admin = admin(&app).await;
    let id = order(&app, &admin, "S-1", "pending").await;
    trash(&app, &admin, &id).await;
    let service = token(&app, "service:sweeper", ActorKind::Service, &["cleanup"]).await;
    let receipt = run(&app, &service, "@force_delete", &[&id]).await;
    receipt.assert_ok();
    assert_eq!(trashed_count(&app, "S-1").await, (0, 0));
}

#[laravel::test(app = app)]
async fn restore_and_purge_race_one_wins_the_other_is_404(app: Application) {
    let admin = admin(&app).await;
    let id = order(&app, &admin, "R-1", "pending").await;
    trash(&app, &admin, &id).await;
    let ids = [id.as_str()];
    let (restored, purged) = tokio::join!(
        run(&app, &admin, "@restore", &ids),
        run(&app, &admin, "@force_delete", &ids),
    );
    let mut statuses = [restored.status().as_u16(), purged.status().as_u16()];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 404], "{} / {}", restored.json(), purged.json());
}

#[laravel::test(app = app)]
async fn lists_mark_trashed_rows_without_the_soft_delete_column(app: Application) {
    let admin = admin(&app).await;
    let live = order(&app, &admin, "L-1", "pending").await;
    let gone = order(&app, &admin, "G-1", "pending").await;
    trash(&app, &admin, &gone).await;
    let cleanup = token(&app, "agent:cleanup", ActorKind::Agent, &["cleanup"]).await;
    let with = app
        .get(format!("{API}/resources/orders?trashed=with"))
        .token(&cleanup)
        .await;
    with.assert_ok();
    let body = with.json();
    assert_eq!(body["data"].as_array().map(Vec::len), Some(2), "{body}");
    assert_eq!(body["trashed"], json!([gone.parse::<i64>().unwrap()]), "{body}");
    assert!(
        body["data"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row.get("deleted_at").is_none()),
        "{body}"
    );
    let plain = app.get(format!("{API}/resources/orders")).token(&cleanup).await;
    assert!(plain.json().get("trashed").is_none(), "{}", plain.json());
    let one = app
        .get(format!("{API}/resources/orders/records/{gone}?trashed=with"))
        .token(&cleanup)
        .await;
    assert_eq!(one.json()["trashed"], true);
    assert!(one.json()["data"].get("deleted_at").is_none(), "{}", one.json());
    let live_one = app
        .get(format!("{API}/resources/orders/records/{live}?trashed=with"))
        .token(&cleanup)
        .await;
    assert!(live_one.json().get("trashed").is_none(), "{}", live_one.json());
    assert!(live_one.json()["actions"].get("@force_delete").is_none());

    let listed = common::mcp_call(&app, &cleanup, "orders_list", json!({ "trashed": "with" })).await;
    assert_eq!(listed["trashed"], json!([gone.parse::<i64>().unwrap()]), "{listed}");
}

#[laravel::test(app = app)]
async fn unique_counts_trashed_rows(app: Application) {
    let admin = admin(&app).await;
    let id = order(&app, &admin, "U-1", "pending").await;
    trash(&app, &admin, &id).await;
    let again = app
        .post(format!("{API}/resources/orders"))
        .token(&admin)
        .json(json!({ "number": "U-1", "status": "pending" }))
        .await;
    again.assert_status(422);
    assert_eq!(again.json()["error"]["fields"], json!({ "number": ["Already taken."] }));
}

#[laravel::test(app = app)]
async fn export_of_trash_uses_the_export_scope_not_list_or_get(app: Application) {
    let admin = admin(&app).await;
    for status in ["a", "b", "c", "d", "e"] {
        let id = order(&app, &admin, &format!("X-{status}"), status).await;
        trash(&app, &admin, &id).await;
    }
    let auditor = token(&app, "user:4", ActorKind::Human, &["auditor"]).await;
    let export = app
        .get(format!("{API}/resources/orders/export?format=jsonl&trashed=only"))
        .token(&auditor)
        .await;
    export.assert_ok();
    let mut numbers: Vec<String> = export
        .text()
        .lines()
        .map(|line| {
            serde_json::from_str::<Value>(line).unwrap()["number"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    numbers.sort();
    assert_eq!(numbers, ["X-a", "X-b", "X-e"], "Export ∩ ForceDelete, not List or Get");
    let listed = app
        .get(format!("{API}/resources/orders?trashed=only"))
        .token(&auditor)
        .await;
    let rows = listed.json()["data"].as_array().cloned().unwrap_or_default();
    assert_eq!(rows.len(), 1, "{}", listed.json());
    assert_eq!(rows[0]["number"], "X-a");
}

/// Whether `value` has the shape `schema` describes: `type`, `required`, `properties`, `items`,
/// and `anyOf` / `oneOf` (the keywords the published output schemas use for structure).
fn conforms(schema: &Value, value: &Value, path: &str, errors: &mut Vec<String>) {
    for key in ["anyOf", "oneOf"] {
        if let Some(options) = schema[key].as_array() {
            let fits = options.iter().any(|option| {
                let mut inner = Vec::new();
                conforms(option, value, path, &mut inner);
                inner.is_empty()
            });
            if !fits {
                errors.push(format!("{path}: matches no `{key}` option"));
            }
        }
    }
    let types: Vec<&str> = match &schema["type"] {
        Value::String(one) => vec![one.as_str()],
        Value::Array(many) => many.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    let type_of = match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(number) if number.is_i64() || number.is_u64() => "integer",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    };
    if !types.is_empty()
        && !types
            .iter()
            .any(|ty| *ty == type_of || (*ty == "number" && type_of == "integer"))
    {
        errors.push(format!("{path}: a {type_of}, not {types:?}"));
        return;
    }
    if let Some(allowed) = schema["enum"].as_array()
        && !allowed.contains(value)
    {
        errors.push(format!("{path}: {value} isn't one of {allowed:?}"));
    }
    if let Value::String(text) = value {
        let length = text.chars().count() as u64;
        if schema["maxLength"].as_u64().is_some_and(|max| length > max) {
            errors.push(format!("{path}: longer than maxLength"));
        }
        if schema["minLength"].as_u64().is_some_and(|min| length < min) {
            errors.push(format!("{path}: shorter than minLength"));
        }
        if let Some(pattern) = schema["pattern"].as_str()
            && !regex::Regex::new(pattern).is_ok_and(|pattern| pattern.is_match(text))
        {
            errors.push(format!("{path}: doesn't match {pattern}"));
        }
    }
    if let Some(number) = value.as_f64() {
        if schema["maximum"].as_f64().is_some_and(|max| number > max) {
            errors.push(format!("{path}: above maximum"));
        }
        if schema["minimum"].as_f64().is_some_and(|min| number < min) {
            errors.push(format!("{path}: below minimum"));
        }
    }
    if let Value::Object(object) = value {
        for key in schema["required"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if !object.contains_key(key) {
                errors.push(format!("{path}: `{key}` is required"));
            }
        }
        if let Some(properties) = schema["properties"].as_object() {
            for (key, sub) in properties {
                if let Some(inner) = object.get(key) {
                    conforms(sub, inner, &format!("{path}.{key}"), errors);
                }
            }
        }
    }
    if let (Value::Array(items), Some(item)) = (value, schema.get("items").filter(|item| item.is_object())) {
        for (index, inner) in items.iter().enumerate() {
            conforms(item, inner, &format!("{path}[{index}]"), errors);
        }
    }
}

#[laravel::test(app = app)]
async fn tool_outputs_match_their_published_output_schemas(app: Application) {
    let admin = admin(&app).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let tools = common::mcp_tools(&app, &admin_agent).await;
    let schema = |name: &str| {
        tools
            .iter()
            .find(|tool| tool["name"] == name)
            .unwrap_or_else(|| panic!("{name} is listed"))["outputSchema"]
            .clone()
    };
    let created = common::mcp_call(
        &app,
        &admin_agent,
        "orders_create",
        json!({ "number": "O-1", "status": "pending" }),
    )
    .await;
    let id = created["data"]["id"].clone();
    let updated = common::mcp_call(
        &app,
        &admin_agent,
        "orders_update",
        json!({ "id": id, "status": "shipped" }),
    )
    .await;
    let got = common::mcp_call(&app, &admin_agent, "orders_get", json!({ "id": id })).await;
    let listed = common::mcp_call(&app, &admin_agent, "orders_list", json!({ "trashed": "with" })).await;
    // A legacy row from before the status rule: the database holds it, and `get` returns it.
    app.scope(async || {
        laravel::db::default_connection()?
            .query(
                "insert into m13_orders (number, status, created_at, updated_at) \
                 values ('OLD-1', 'Legacy Status, Before The Rule', '2025-01-01 00:00:00', '2025-01-01 00:00:00')",
            )
            .statement()
            .await
    })
    .await
    .expect("legacy row");
    let all = common::mcp_call(&app, &admin_agent, "orders_list", json!({})).await;
    let legacy_id = all["data"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["number"] == "OLD-1"))
        .map(|row| row["id"].clone())
        .unwrap_or_else(|| panic!("listed: {all}"));
    let legacy = common::mcp_call(&app, &admin_agent, "orders_get", json!({ "id": legacy_id })).await;
    assert_eq!(legacy["data"]["status"], "Legacy Status, Before The Rule", "{legacy}");
    for (tool, output) in [
        ("orders_create", &created),
        ("orders_update", &updated),
        ("orders_get", &got),
        ("orders_get", &legacy),
    ] {
        let schema = schema(tool);
        assert!(schema.is_object(), "{tool} publishes an output schema");
        let mut errors = Vec::new();
        conforms(&schema, output, tool, &mut errors);
        assert!(errors.is_empty(), "{errors:?}\n{output}\n{schema}");
    }
    assert_eq!(listed["data"].as_array().map(Vec::len), Some(1), "{listed}");
}

#[laravel::test(app = app)]
async fn mcp_checks_authorization_before_arguments(app: Application) {
    let admin = admin(&app).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let id = order(&app, &admin, "M-1", "pending").await;
    trash(&app, &admin, &id).await;
    let viewer = token(&app, "agent:viewer", ActorKind::Agent, &["viewer"]).await;
    let bad_args = json!({ "target_ids": [id], "input": {}, "extra": true });
    let purge = common::mcp_call(&app, &viewer, "orders_force_delete", bad_args.clone()).await;
    // Unlisted for the viewer: refused as a nonexistent tool, whatever is wrong with the arguments.
    assert_eq!(purge["error"]["code"], "not_found", "{purge}");
    let restore = common::mcp_call(&app, &viewer, "orders_restore", bad_args).await;
    assert_eq!(restore["error"]["code"], "not_found", "{restore}");
    let audit = common::mcp_call(&app, &viewer, "audit_list", json!({ "nope": 1 })).await;
    assert_eq!(audit["error"]["code"], "not_found", "{audit}");
    let by_admin = common::mcp_call(&app, &admin_agent, "orders_restore", json!({ "nope": 1 })).await;
    assert_eq!(by_admin["error"]["code"], "validation_failed", "{by_admin}");
    for event in ["resource.force_deleted", "resource.restored"] {
        let rows = audit_events(&app, &admin, event).await;
        assert!(
            rows.iter().any(|row| row["outcome"] == "denied"
                && row["actor_id"] == "agent:viewer"
                && row["subject_id"] == id.as_str()),
            "the MCP denial is audited like the API's: {rows:?}"
        );
    }
}

#[laravel::test(app = app)]
async fn a_hook_that_keeps_a_live_row_out_of_trash_fails_the_delete(app: Application) {
    let admin = admin(&app).await;
    let id = order(&app, &admin, "untrashable", "pending").await;
    let deleted = app
        .delete(format!("{API}/resources/orders/records/{id}"))
        .token(&admin)
        .await;
    deleted.assert_status(500);
    assert_eq!(trashed_count(&app, "untrashable").await, (1, 0), "still live");
    let rows = audit_events(&app, &admin, "resource.deleted").await;
    assert!(rows.iter().all(|row| row["outcome"] != "ok"), "{rows:?}");
}

#[laravel::test(app = app)]
async fn a_purge_that_leaves_the_row_in_place_fails(app: Application) {
    // MySQL has no trigger that skips a delete quietly (and `CREATE TRIGGER` commits there).
    crate::skip_on!(MySql, "no MySQL trigger skips a delete quietly");
    let admin = admin(&app).await;
    let id = order(&app, &admin, "immortal", "pending").await;
    trash(&app, &admin, &id).await;
    // The delete reports success, but the database keeps the row.
    let statements: &[&str] = if crate::common::driver() == laravel::db::Driver::Postgres {
        &[
            "create function m13_immortal() returns trigger language plpgsql as $$ begin \
             if old.number = 'immortal' then return null; end if; return old; end $$",
            "create trigger m13_immortal before delete on m13_orders for each row execute function m13_immortal()",
        ]
    } else {
        &[
            "create trigger m13_immortal before delete on m13_orders when old.number = 'immortal' \
           begin select raise(ignore); end",
        ]
    };
    let created: laravel::Result<()> = app
        .scope(async || {
            for sql in statements {
                laravel::db::default_connection()?.query(*sql).statement().await?;
            }
            Ok(())
        })
        .await;
    created.expect("trigger");
    let purged = run(&app, &admin, "@force_delete", &[&id]).await;
    purged.assert_status(500);
    assert_eq!(trashed_count(&app, "immortal").await, (1, 1));
    let rows = audit_events(&app, &admin, "resource.force_deleted").await;
    assert!(rows.iter().all(|row| row["outcome"] != "ok"), "{rows:?}");
}

#[laravel::test(app = app)]
async fn an_approved_purge_that_fails_after_its_first_write_rolls_back(app: Application) {
    let admin = admin(&app).await;
    let first = order(&app, &admin, "first", "pending").await;
    let keeper = order(&app, &admin, "keeper", "pending").await;
    let (owner, cleanup) = common::standard_agent(&app, 5, "cleanup", &["cleanup"]).await;
    trash(&app, &cleanup, &first).await;
    trash(&app, &cleanup, &keeper).await;
    let receipt = run(&app, &cleanup, "@force_delete", &[&first, &keeper]).await;
    receipt.assert_status(202);
    let approval = receipt.json()["approval_id"].as_str().unwrap().to_owned();
    let approved = common::confirm(&app, &owner, &approval).await;
    assert!(approved.status().is_server_error(), "{}", approved.json());
    assert_eq!(approval_status(&app, &cleanup, &approval).await, "failed");
    assert_eq!(
        trashed_count(&app, "first").await,
        (1, 1),
        "the purge that had already run is rolled back"
    );
    assert_eq!(trashed_count(&app, "keeper").await, (1, 1));
    let rows = audit_events(&app, &admin, "resource.force_deleted").await;
    assert!(rows.iter().all(|row| row["outcome"] != "ok"), "{rows:?}");
}

#[laravel::test(app = app)]
async fn deleted_lists_publish_each_rows_built_ins(app: Application) {
    let admin = admin(&app).await;
    let restorable = order(&app, &admin, "R-1", "r").await;
    let purgeable = order(&app, &admin, "F-1", "f").await;
    let live = order(&app, &admin, "L-1", "r").await;
    trash(&app, &admin, &restorable).await;
    trash(&app, &admin, &purgeable).await;
    let sorter = token(&app, "user:6", ActorKind::Human, &["sorter"]).await;
    let sorter_agent = common::agent_of(&app, &sorter).await;
    let only = app
        .get(format!("{API}/resources/orders?trashed=only"))
        .token(&sorter)
        .await;
    only.assert_ok();
    let body = only.json();
    assert_eq!(
        body["row_actions"],
        json!({ restorable.clone(): { "@restore": null }, purgeable.clone(): { "@force_delete": null } }),
        "{body}"
    );
    let with = app
        .get(format!("{API}/resources/orders?trashed=with"))
        .token(&sorter)
        .await
        .json();
    assert!(
        with["row_actions"].get(&live).is_none(),
        "live rows get no built-ins: {with}"
    );
    let plain = app.get(format!("{API}/resources/orders")).token(&sorter).await.json();
    assert!(plain.get("row_actions").is_none(), "{plain}");
    let listed = common::mcp_call(&app, &sorter_agent, "orders_list", json!({ "trashed": "only" })).await;
    assert_eq!(listed["row_actions"], body["row_actions"], "{listed}");
}
