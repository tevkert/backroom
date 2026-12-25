//! Streamed exports for people (inside the request's laravel context, audited at the
//! end, `error` with a partial count on failure or disconnect) and bounded exports for agents.

use crate::common;

use crate::common::token;
use backroom::BackroomResult;
use backroom::prelude::*;
use backroom::security::enforce::{self, Export, ExportFormat, ListRequest};
use futures::StreamExt;
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

#[model]
#[derive(Admin)]
pub struct Entry {
    pub id: i64,
    pub path: String,
    pub status: i64,
    pub note: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Entry {
    fn options(o: &mut Options<Self>) {
        o.agent_export_limit(Some(600));
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Entry::id);
        f.field(Entry::path);
        f.field(Entry::status).filterable(true).sortable(true);
        f.field(Entry::note).read_roles(["admin"]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["bot"], Ops::READ)
    }
}

/// Pages through `rows` numbers without keysets; fails on the page `fail_on`, if any.
struct NumberStore {
    rows: u64,
    fail_on: Option<u64>,
}

impl ResourceStore for NumberStore {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default().read_only(true).paginate(true)
    }

    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        q: ListQuery,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
        Box::pin(async move {
            if Some(q.page) == self.fail_on {
                return Err(BackroomError::Internal("the disk is gone".into()));
            }
            let start = (q.page - 1) * q.per_page;
            let data = (start..self.rows.min(start + q.per_page))
                .map(|n| json!({ "id": n + 1 }))
                .collect();
            Ok(ListPage::new(data, q.page, q.per_page, None))
        })
    }

    fn get<'a>(
        &'a self,
        _: &'a AdminContext,
        _: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        Box::pin(async { Ok(None) })
    }
}

struct Numbers {
    slug: &'static str,
    limit: Option<u64>,
    store: NumberStore,
}

impl Resource for Numbers {
    type Store = NumberStore;

    fn slug(&self) -> &'static str {
        self.slug
    }
    fn label(&self) -> &'static str {
        "Number"
    }
    fn plural_label(&self) -> &'static str {
        "Numbers"
    }
    fn agent_export_limit(&self) -> Option<u64> {
        self.limit
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![FieldDef::new("id", FieldType::Integer)]
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn access<'a>(&'a self, _: &'a AdminContext, _: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async { Ok(Access::Allow) })
    }
}

fn app() -> Application {
    common::configure_with(
        BackroomPanel::new("m12-export")
            .admin_roles(["admin"])
            .resource(Numbers {
                slug: "capped",
                limit: Some(600),
                store: NumberStore {
                    rows: 750,
                    fail_on: None,
                },
            })
            .resource(Numbers {
                slug: "roomy",
                limit: Some(800),
                store: NumberStore {
                    rows: 750,
                    fail_on: None,
                },
            })
            .resource(Numbers {
                slug: "flaky",
                limit: None,
                store: NumberStore {
                    rows: 2000,
                    fail_on: Some(2),
                },
            })
            .discover(module_path!()),
    )
    .create()
}

const API: &str = "/api/admin/v2";

async fn entries(app: &Application, count: u64) {
    // Typed, batched inserts: portable to every database, with timestamps as laravel
    // writes them, so keyset bounds compare like real rows.
    app.scope(async move || {
        let at: Timestamp = "2026-01-01T00:00:00Z".parse().expect("timestamp");
        let mut start = 1;
        while start <= count {
            let end = count.min(start + 499);
            let rows: Vec<laravel::db::Values> = (start..=end)
                .map(|i| {
                    laravel::db::Values::new()
                        .set("path", format!("/p/{i}"))
                        .set("status", i64::try_from(i % 3).expect("status"))
                        .set("note", "private".to_owned())
                        .set("created_at", at)
                        .set("updated_at", at)
                })
                .collect();
            laravel::db::table("entries").insert(rows).await?;
            start = end + 1;
        }
        Ok::<_, laravel::Error>(())
    })
    .await
    .expect("entries inserted");
}

async fn exported(app: &Application, admin: &str) -> Vec<Value> {
    let response = app
        .get(format!("{API}/audit?event=resource.exported"))
        .token(admin)
        .await;
    response.assert_ok();
    response.json()["data"].as_array().cloned().unwrap_or_default()
}

#[laravel::test(app = app)]
async fn people_stream_every_row_inside_the_request_context(app: Application) {
    entries(&app, 10_050).await;
    let admin = token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let response = app
        .get(format!("{API}/resources/entries/export?format=jsonl"))
        .token(&admin)
        .await;
    response.assert_ok();
    assert_eq!(response.header("cache-control"), Some("no-store"));
    assert_eq!(response.header("x-accel-buffering"), Some("no"));
    let text = response.text();
    let ids: Vec<i64> = text
        .lines()
        .map(|line| {
            serde_json::from_str::<Value>(line).expect("json")["id"]
                .as_i64()
                .expect("id")
        })
        .collect();
    assert_eq!(ids.len(), 10_050);
    let mut unique = ids.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), 10_050, "no row twice");
    assert!(
        ids.windows(2).all(|pair| pair[0] > pair[1]),
        "newest first, by keyset chunks"
    );
    let rows = exported(&app, &admin).await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["outcome"], "ok");
    assert_eq!(rows[0]["after"], json!({ "format": "jsonl", "rows": 10_050 }));
}

#[laravel::test(app = app)]
async fn keyset_chunks_keep_a_tied_sort_in_key_order(app: Application) {
    entries(&app, 1_200).await;
    let admin = token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let text = app
        .get(format!("{API}/resources/entries/export?format=jsonl&sort=status"))
        .token(&admin)
        .await
        .text();
    let rows: Vec<(i64, i64)> = text
        .lines()
        .map(|line| {
            let row: Value = serde_json::from_str(line).expect("json");
            (row["status"].as_i64().expect("status"), row["id"].as_i64().expect("id"))
        })
        .collect();
    let mut expected = rows.clone();
    expected.sort_unstable();
    assert_eq!(rows.len(), 1_200);
    assert_eq!(rows, expected, "status, then id, across chunk boundaries");
}

#[laravel::test(app = app)]
async fn exports_write_exactly_the_named_fields_and_never_a_hidden_one(app: Application) {
    entries(&app, 3).await;
    let admin = token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let csv = app
        .get(format!("{API}/resources/entries/export?fields=status,path"))
        .token(&admin)
        .await
        .text();
    assert_eq!(csv.lines().next(), Some("status,path"));
    assert_eq!(csv.lines().count(), 4);
    let bot = token(&app, "agent:bot", ActorKind::Agent, &["bot"]).await;
    let response = app
        .get(format!("{API}/resources/entries/export?format=jsonl"))
        .token(&bot)
        .await;
    response.assert_ok();
    assert!(!response.text().contains("private"), "{}", response.text());
}

#[laravel::test(app = app)]
async fn capped_callers_get_a_bounded_result_or_a_422(app: Application) {
    entries(&app, 750).await;
    let admin = token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let bot = token(&app, "agent:bot", ActorKind::Agent, &["bot"]).await;
    let over = app
        .get(format!("{API}/resources/entries/export?format=jsonl"))
        .token(&bot)
        .await;
    over.assert_status(422);
    assert_eq!(
        over.json()["error"]["fields"]["filter"][0],
        "This export has more than 600 rows; narrow the filter."
    );
    assert!(exported(&app, &admin).await.is_empty(), "a refused read isn't audited");
    let under = app
        .get(format!(
            "{API}/resources/entries/export?format=jsonl&filter[status][eq]=1"
        ))
        .token(&bot)
        .await;
    under.assert_ok();
    assert_eq!(under.text().lines().count(), 250);
    let rows = exported(&app, &admin).await;
    assert_eq!(rows[0]["after"], json!({ "format": "jsonl", "rows": 250 }));

    let schema = app.get(format!("{API}/schema")).token(&bot).await.json();
    let entries = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == "entries")
        .expect("entries")
        .clone();
    assert_eq!(entries["export_limit"], 600);
    let schema = app.get(format!("{API}/schema")).token(&admin).await.json();
    let entries = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == "entries")
        .expect("entries")
        .clone();
    assert_eq!(entries["export_limit"], Value::Null, "people stream");
}

#[laravel::test(app = app)]
async fn offset_chunks_at_a_fixed_stride_neither_skip_nor_repeat(app: Application) {
    let bot = token(&app, "agent:bot", ActorKind::Agent, &["bot"]).await;
    let over = app
        .get(format!("{API}/resources/capped/export?format=jsonl"))
        .token(&bot)
        .await;
    over.assert_status(422);
    let fits = app
        .get(format!("{API}/resources/roomy/export?format=jsonl"))
        .token(&bot)
        .await;
    fits.assert_ok();
    let ids: Vec<i64> = fits
        .text()
        .lines()
        .map(|line| {
            serde_json::from_str::<Value>(line).expect("json")["id"]
                .as_i64()
                .expect("id")
        })
        .collect();
    assert_eq!(ids, (1..=750).collect::<Vec<_>>());
}

#[laravel::test(app = common::create)]
async fn a_store_that_cannot_page_refuses_capped_callers_before_any_query(app: Application) {
    let agent = token(&app, "agent:ops", ActorKind::Agent, &["admin"]).await;
    let refused = app
        .get(format!("{API}/resources/system-health/export?format=jsonl"))
        .token(&agent)
        .await;
    refused.assert_status(422);
    assert_eq!(
        refused.json()["error"]["fields"]["filter"][0],
        "This resource can't bound an export; ask an admin to raise your export limit."
    );
    let person = token(&app, "user:ops", ActorKind::Human, &["admin"]).await;
    let rows = app
        .get(format!("{API}/resources/system-health/export?format=jsonl"))
        .token(&person)
        .await;
    rows.assert_ok();
    assert_eq!(rows.text().lines().count(), 1, "one call's rows");
}

#[laravel::test(app = app)]
async fn failed_and_interrupted_streams_are_audited_with_partial_counts(app: Application) {
    entries(&app, 1_200).await;
    let admin = token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let actor = Actor::human("user:admin").roles(["admin"]);
    let ctx = runtime.context(actor, Surface::Api, "export-test");

    // A store error on the second chunk ends the stream and records `error` with 500 rows.
    let flaky = app
        .scope(async || {
            let Export::Streamed { mut body, .. } =
                enforce::export(&runtime, &ctx, "flaky", ListRequest::default(), ExportFormat::Jsonl).await?
            else {
                panic!("people stream");
            };
            let mut chunks = Vec::new();
            while let Some(chunk) = body.next().await {
                chunks.push(chunk.is_ok());
            }
            BackroomResult::Ok(chunks)
        })
        .await
        .expect("export");
    assert_eq!(flaky, [true, false]);

    // A client that leaves after the first chunk: the guard records `error` with what was sent.
    app.scope(async || {
        let Export::Streamed { mut body, .. } =
            enforce::export(&runtime, &ctx, "entries", ListRequest::default(), ExportFormat::Csv).await?
        else {
            panic!("people stream");
        };
        let header = body.next().await;
        assert!(header.is_some_and(|chunk| chunk.is_ok()));
        let first = body.next().await;
        assert!(first.is_some_and(|chunk| chunk.is_ok()));
        drop(body);
        BackroomResult::Ok(())
    })
    .await
    .expect("export");
    let mut rows = Vec::new();
    for _ in 0..50 {
        rows = exported(&app, &admin).await;
        if rows.len() == 2 {
            break;
        }
        tokio::task::yield_now().await;
    }
    let outcomes: Vec<(Value, Value, Value)> = rows
        .iter()
        .map(|row| {
            (
                row["resource_slug"].clone(),
                row["outcome"].clone(),
                row["after"]["rows"].clone(),
            )
        })
        .collect();
    assert!(
        outcomes.contains(&(json!("flaky"), json!("error"), json!(500))),
        "{outcomes:?}"
    );
    assert!(
        outcomes.contains(&(json!("entries"), json!("error"), json!(500))),
        "{outcomes:?}"
    );
}

#[laravel::test(app = app)]
async fn projected_versions_follow_the_actor_across_export_chunks(app: Application) {
    entries(&app, 510).await;
    let admin = token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let bot = token(&app, "agent:bot", ActorKind::Agent, &["bot"]).await;
    for caller in [&admin, &bot] {
        let mut versions = Vec::new();
        for projection in ["&fields=path", ""] {
            let response = app
                .get(format!(
                    "{API}/resources/entries/export?format=jsonl&with_version=1{projection}"
                ))
                .token(caller)
                .await;
            response.assert_ok();
            let rows = response
                .text()
                .lines()
                .map(|line| serde_json::from_str::<Value>(line).unwrap())
                .collect::<Vec<_>>();
            assert_eq!(rows.len(), 510);
            if !projection.is_empty() {
                assert!(
                    rows.iter()
                        .all(|row| row.as_object().unwrap().len() == 2 && row["path"].is_string())
                );
            }
            versions.push(
                rows.iter()
                    .map(|row| row["_version"].as_str().unwrap().to_owned())
                    .collect::<Vec<_>>(),
            );
        }
        assert_eq!(versions[0], versions[1]);
        assert_ne!(versions[0][0], versions[0][509]);
    }
    assert_eq!(exported(&app, &admin).await.len(), 4);
}
