use std::sync::OnceLock;
use std::time::Instant;

use backroom::prelude::*;
use serde_json::{Value, json};

static STARTED: OnceLock<Instant> = OnceLock::new();

/// Marks the process start, for the uptime check.
pub fn mark_started() {
    STARTED.get_or_init(Instant::now);
}

/// One health check: `{ id, check, value, status }`.
pub async fn checks() -> Vec<Value> {
    let started = Instant::now();
    let probe = async {
        laravel::db::default_connection()?
            .query("select 1")
            .scalar::<i64>()
            .await
    };
    let database = match probe.await {
        Ok(_) => json!({
            "id": "database",
            "check": "DB round trip",
            "value": format!("{:.2} ms", started.elapsed().as_secs_f64() * 1000.0),
            "status": "ok",
        }),
        Err(_) => {
            json!({ "id": "database", "check": "DB round trip", "value": "unreachable", "status": "critical" })
        }
    };
    let applied = async {
        laravel::db::default_connection()?
            .query("select count(*) from migrations")
            .scalar::<i64>()
            .await
    };
    let migrations = match applied.await {
        Ok(Some(count)) => {
            json!({ "id": "migrations", "check": "Applied migrations", "value": count.to_string(), "status": "ok" })
        }
        _ => json!({ "id": "migrations", "check": "Applied migrations", "value": "unknown", "status": "warning" }),
    };
    let uptime = STARTED.get().map_or(0, |started| started.elapsed().as_secs());
    vec![
        database,
        migrations,
        json!({ "id": "uptime", "check": "Uptime", "value": format!("{uptime} s"), "status": "ok" }),
        json!({ "id": "version", "check": "Demo version", "value": env!("CARGO_PKG_VERSION"), "status": "ok" }),
    ]
}

/// Whether `row` is inside `scope`, the policy's clause for the actor. Equality, membership and
/// their combinations translate; anything else refuses, because dropping a predicate this store
/// doesn't know would let rows through the scope.
pub fn in_scope(scope: &FilterExpr, row: &Value) -> Result<bool, BackroomError> {
    Ok(match scope {
        FilterExpr::Eq { col, val } => same(&row[col], val)?,
        // As SQL's `<>` (or `IS NOT NULL` against null): a row whose column is null is outside.
        FilterExpr::Ne { col, val } => !same(&row[col], val)? && !row[col].is_null(),
        FilterExpr::In { col, vals } => {
            for val in vals {
                if same(&row[col], val)? {
                    return Ok(true);
                }
            }
            false
        }
        FilterExpr::And(parts) => {
            for part in parts {
                if !in_scope(part, row)? {
                    return Ok(false);
                }
            }
            true
        }
        FilterExpr::Or(parts) => {
            for part in parts {
                if in_scope(part, row)? {
                    return Ok(true);
                }
            }
            false
        }
        // Ranges, SQL, relations, and whatever a later release adds: refuse, never allow.
        _ => return Err(BackroomError::Unsupported("this scope")),
    })
}

fn same(value: &Value, wanted: &FilterValue) -> Result<bool, BackroomError> {
    Ok(match wanted {
        FilterValue::Null => value.is_null(),
        FilterValue::Bool(wanted) => value.as_bool() == Some(*wanted),
        FilterValue::Int(wanted) => value.as_i64() == Some(*wanted),
        FilterValue::Str(wanted) => value.as_str() == Some(wanted.as_str()),
        _ => return Err(BackroomError::Unsupported("this scope")),
    })
}

/// Live runtime checks; nothing is stored, so the store can't filter, sort, or search.
pub struct HealthStore;

impl ResourceStore for HealthStore {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default().read_only(true)
    }
    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        query: ListQuery,
        scope: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
        Box::pin(async move {
            let mut data = Vec::new();
            for check in checks().await {
                if scope.as_ref().map_or(Ok(true), |scope| in_scope(scope, &check))? {
                    data.push(check);
                }
            }
            let total = Some(data.len() as u64);
            Ok(ListPage::new(data, query.page, query.per_page, total))
        })
    }
    fn get<'a>(
        &'a self,
        _: &'a AdminContext,
        id: String,
        scope: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        Box::pin(async move {
            let Some(check) = checks().await.into_iter().find(|check| check["id"] == id.as_str()) else {
                return Ok(None);
            };
            let inside = scope.as_ref().map_or(Ok(true), |scope| in_scope(scope, &check))?;
            Ok(inside.then_some(check))
        })
    }
}

pub struct SystemHealthResource;

impl Resource for SystemHealthResource {
    type Store = HealthStore;

    fn group(&self) -> Option<&'static str> {
        Some("System")
    }
    fn slug(&self) -> &'static str {
        "system-health"
    }
    fn label(&self) -> &'static str {
        "Health check"
    }
    fn plural_label(&self) -> &'static str {
        "System health"
    }
    fn icon(&self) -> Option<&'static str> {
        Some("activity")
    }
    fn title_field(&self) -> Option<&'static str> {
        Some("check")
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::new("id", FieldType::String),
            FieldDef::new("check", FieldType::String),
            FieldDef::new("value", FieldType::String),
            FieldDef::new(
                "status",
                FieldType::Enum(vec!["ok".into(), "warning".into(), "critical".into()]),
            ),
        ]
    }
    fn store(&self) -> &Self::Store {
        &HealthStore
    }
    fn access<'a>(&'a self, ctx: &'a AdminContext, op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async move {
            let reads = matches!(op, Op::List | Op::Get | Op::Export);
            Ok(if reads && ctx.actor.has_any_role(&["admin", "ops"]) {
                Access::Allow
            } else {
                Access::Deny
            })
        })
    }
}
