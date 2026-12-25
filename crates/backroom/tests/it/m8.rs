//! Field types, filter operators, relation labels, list options, abilities, global search,
//! typed MCP filters, and write-only passwords.

use crate::common;

use crate::common::{count, token};
use backroom::audit::AuditLog;
use backroom::prelude::*;
use laravel::hash::PasswordHash;
use laravel::model::{BelongsTo, model};
use laravel::numeric::Decimal;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, civil};
use serde_json::Value;

#[model]
#[derive(Admin)]
pub struct Author {
    pub id: i64,
    pub name: String,
    pub email: String,
    #[serde(skip)]
    pub password: PasswordHash,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Author {
    fn options(o: &mut Options<Self>) {
        o.group("People").subtitle(Author::email).per_page([10, 20]);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Author::id);
        f.field(Author::name).read_roles(["admin", "editor"]);
        f.field(Author::email).email().human_only();
        f.field(Author::password).password().rules(rules![min_length(8)]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .scope(["editor"], Ops::READ, field(Author::name).ne("Hidden"))
            .allow(["viewer"], Ops::READ)
            .allow(["clerk"], Ops::READ | Ops::CREATE)
    }
}

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema, laravel::Enum,
)]
#[serde(rename_all = "snake_case")]
pub enum BookStatus {
    Draft,
    Published,
}

#[model]
#[derive(Admin)]
pub struct Book {
    pub id: i64,
    pub title: String,
    pub price: Decimal,
    pub opens_at: Option<civil::Time>,
    pub launch_at: Option<civil::DateTime>,
    pub author_id: Option<i64>,
    pub status: BookStatus,
    pub published_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    #[belongs_to]
    pub author: BelongsTo<Option<Author>>,
}

#[backroom::resource]
impl ModelResource for Book {
    fn options(o: &mut Options<Self>) {
        o.default_sort(Book::price, Direction::Desc)
            .group("Content")
            .subtitle(Book::status);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Book::id);
        f.field(Book::title).filterable(true);
        f.field(Book::author_id);
        f.field(Book::price).currency("EUR").filterable(true).human_only();
        f.field(Book::status)
            .badge([(BookStatus::Published, Tone::Positive)])
            .human_only();
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["editor", "viewer"], Ops::READ)
    }
}

/// A store that ignores pagination and can't evaluate filters (like many custom stores).
struct FixedStore {
    rows: Vec<Value>,
}

impl ResourceStore for FixedStore {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default().read_only(true).searchable(true)
    }

    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        query: ListQuery,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
        Box::pin(async move {
            let term = query.search.map(|search| search.term).unwrap_or_default();
            Ok(ListPage::new(
                self.rows
                    .iter()
                    .filter(|row| row["title"].as_str().is_some_and(|title| title.contains(&term)))
                    .cloned()
                    .collect(),
                1,
                100,
                None,
            ))
        })
    }

    fn get<'a>(
        &'a self,
        _: &'a AdminContext,
        id: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        Box::pin(async move {
            Ok(self
                .rows
                .iter()
                .find(|row| id.parse::<i64>().ok() == row["id"].as_i64())
                .cloned())
        })
    }
}

struct Fixed {
    slug: &'static str,
    fields: Vec<FieldDef>,
    store: FixedStore,
}

impl Resource for Fixed {
    type Store = FixedStore;

    fn slug(&self) -> &'static str {
        self.slug
    }
    fn label(&self) -> &'static str {
        self.slug
    }
    fn plural_label(&self) -> &'static str {
        self.slug
    }
    fn title_field(&self) -> Option<&'static str> {
        Some("title")
    }
    fn fields(&self) -> Vec<FieldDef> {
        self.fields.clone()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn access<'a>(&'a self, ctx: &'a AdminContext, _: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        let allowed = ctx.actor.has_role("admin");
        Box::pin(async move { Ok(if allowed { Access::Allow } else { Access::Deny }) })
    }
}

fn fixed_resources(panel: BackroomPanel) -> BackroomPanel {
    let notes = (1..=20)
        .map(|id| json!({ "id": id, "title": format!("note {id}") }))
        .collect();
    let pins = vec![json!({ "id": 1, "title": "pin", "note_id": 3 })];
    panel
        .resource(Fixed {
            slug: "notes",
            fields: vec![
                FieldDef::new("id", FieldType::Integer),
                FieldDef::new("title", FieldType::String).searchable(),
            ],
            store: FixedStore { rows: notes },
        })
        .resource(Fixed {
            slug: "pins",
            fields: vec![
                FieldDef::new("id", FieldType::Integer),
                FieldDef::new("title", FieldType::String),
                FieldDef::new("note_id", FieldType::Relation(RelationDef::new("notes", "title"))),
            ],
            store: FixedStore { rows: pins },
        })
}

fn app() -> Application {
    common::configure_with(fixed_resources(
        BackroomPanel::new("m8").admin_roles(["admin"]).discover(module_path!()),
    ))
    .create()
}

const API: &str = "/api/admin/v2";

async fn admin(app: &Application) -> String {
    token(app, "user:admin", ActorKind::Human, &["admin"]).await
}

async fn created(app: &Application, token: &str, slug: &str, body: Value) -> Value {
    let response = app
        .post(format!("{API}/resources/{slug}"))
        .token(token)
        .json(body)
        .await;
    response.assert_status(201);
    response.json()["data"].clone()
}

async fn author(app: &Application, admin: &str, name: &str) -> Value {
    created(
        app,
        admin,
        "authors",
        json!({ "name": name, "email": format!("{}@example.com", name.to_lowercase()), "password": "long secret" }),
    )
    .await
}

async fn book(app: &Application, admin: &str, title: &str, price: &str, author: &Value) -> Value {
    created(
        app,
        admin,
        "books",
        json!({ "title": title, "price": price, "status": "draft", "author_id": author["id"] }),
    )
    .await
}

fn manifest_resource(schema: &Value, slug: &str) -> Value {
    schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == slug)
        .cloned()
        .unwrap_or(Value::Null)
}

async fn manifest(app: &Application, token: &str, slug: &str) -> Value {
    let schema = app.get(format!("{API}/schema")).token(token).await;
    schema.assert_ok();
    manifest_resource(&schema.json(), slug)
}

#[laravel::test(app = app)]
async fn filter_operators_follow_field_types_after_the_field_check(app: Application) {
    let admin = admin(&app).await;
    let jane = author(&app, &admin, "Jane").await;
    book(&app, &admin, "Rust", "12.50", &jane).await;
    for query in ["filter[title][gt]=a", "filter[published_at][eq]=2026-01-01T00:00:00Z"] {
        let response = app.get(format!("{API}/resources/books?{query}")).token(&admin).await;
        response.assert_status(422);
        assert!(response.text().contains("isn't available here"), "{}", response.text());
    }
    app.get(format!("{API}/resources/books?filter[price][gte]=10"))
        .token(&admin)
        .await
        .assert_ok();
    let agent = token(&app, "agent:root", ActorKind::Agent, &["admin"]).await;
    let hidden = app
        .get(format!("{API}/resources/books?filter[price][gt]=1"))
        .token(&agent)
        .await;
    hidden.assert_status(403);
    let unknown = app
        .get(format!("{API}/resources/books?filter[nothing][gt]=1"))
        .token(&agent)
        .await;
    unknown.assert_status(403);
    assert_eq!(
        hidden.json()["error"]["message"]
            .as_str()
            .map(|text| text.replace("price", "x")),
        unknown.json()["error"]["message"]
            .as_str()
            .map(|text| text.replace("nothing", "x")),
        "hidden and unknown fields answer alike"
    );
}

#[laravel::test(app = app)]
async fn labels_follow_the_target_scope(app: Application) {
    let admin = admin(&app).await;
    let jane = author(&app, &admin, "Jane").await;
    let hidden = author(&app, &admin, "Hidden").await;
    book(&app, &admin, "Rust", "12.50", &jane).await;
    let secret = book(&app, &admin, "Secrets", "5", &hidden).await;
    let (jane_id, hidden_id) = (jane["id"].to_string(), hidden["id"].to_string());

    let all = app.get(format!("{API}/resources/books")).token(&admin).await;
    all.assert_ok();
    assert_eq!(all.json()["labels"]["author_id"][&jane_id], "Jane");
    assert_eq!(all.json()["labels"]["author_id"][&hidden_id], "Hidden");

    let editor = token(&app, "user:editor", ActorKind::Human, &["editor"]).await;
    let scoped = app.get(format!("{API}/resources/books")).token(&editor).await;
    scoped.assert_ok();
    assert_eq!(scoped.json()["labels"]["author_id"][&jane_id], "Jane");
    assert!(
        scoped.json()["labels"]["author_id"].get(&hidden_id).is_none(),
        "out of the editor's author scope"
    );

    let one = app
        .get(format!("{API}/resources/books/records/{}", secret["id"]))
        .token(&admin)
        .await;
    assert_eq!(one.json()["labels"]["author_id"][&hidden_id], "Hidden");

    let csv = app
        .get(format!("{API}/resources/books/export?format=csv"))
        .token(&admin)
        .await;
    assert!(
        csv.text()
            .lines()
            .next()
            .is_some_and(|header| header.ends_with(",author_id_label")),
        "{}",
        csv.text()
    );
    assert!(csv.text().contains(",Jane"), "{}", csv.text());
}

#[laravel::test(app = app)]
async fn the_default_sort_applies_only_when_the_actor_may_sort_by_it(app: Application) {
    let admin = admin(&app).await;
    let jane = author(&app, &admin, "Jane").await;
    for (title, price) in [("Cheap", "5"), ("Dear", "20"), ("Middle", "10")] {
        book(&app, &admin, title, price, &jane).await;
    }
    let titles = |page: &Value| -> Vec<String> {
        page["data"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|row| row["title"].as_str().unwrap_or_default().to_owned())
            .collect()
    };
    let page = app.get(format!("{API}/resources/books")).token(&admin).await.json();
    assert_eq!(titles(&page), ["Dear", "Middle", "Cheap"]);
    assert_eq!(manifest(&app, &admin, "books").await["default_sort"], "-price");

    let agent = token(&app, "agent:root", ActorKind::Agent, &["admin"]).await;
    let page = app.get(format!("{API}/resources/books")).token(&agent).await.json();
    assert_eq!(
        titles(&page),
        ["Middle", "Dear", "Cheap"],
        "price is hidden: the key order"
    );
    assert!(manifest(&app, &agent, "books").await["default_sort"].is_null());
}

#[laravel::test(app = app)]
async fn list_options_reach_the_manifest_and_the_kernel(app: Application) {
    let admin = admin(&app).await;
    let authors = manifest(&app, &admin, "authors").await;
    assert_eq!(authors["per_page_options"], json!([10, 20]));
    assert_eq!(authors["group"], "People");
    assert_eq!(authors["subtitle_field"], "email");
    assert_eq!(authors["in_navigation"], true);
    let page = app.get(format!("{API}/resources/authors")).token(&admin).await.json();
    assert_eq!(page["per_page"], 10);
    let books = manifest(&app, &admin, "books").await;
    let price = books["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["x-admin"]["name"] == "price")
        .cloned()
        .expect("price");
    assert_eq!(
        price["x-admin"]["display"],
        json!({ "type": "currency", "code": "EUR", "minor_units": false })
    );
    assert_eq!(price["description"], "Amount in EUR.");
}

#[laravel::test(app = app)]
async fn abilities_follow_policy_and_writable_fields(app: Application) {
    // The record abilities, with Explore's (a person may explore books) checked apart.
    async fn abilities(app: &Application, token: &str) -> Value {
        let mut abilities = manifest(app, token, "books").await["abilities"].take();
        let explore = abilities.as_object_mut().expect("abilities").remove("explore");
        assert!(explore.is_some_and(|explore| explore["measures"][0] == "count"));
        abilities
    }
    let admin = admin(&app).await;
    assert_eq!(
        abilities(&app, &admin).await,
        json!({ "get": true, "create": true, "update": true, "delete": true, "soft_delete": false, "duplicate": false })
    );
    let editor = token(&app, "user:editor", ActorKind::Human, &["editor"]).await;
    assert_eq!(
        abilities(&app, &editor).await,
        json!({ "get": true, "create": false, "update": false, "delete": false, "soft_delete": false, "duplicate": false })
    );
    let agent = token(&app, "agent:root", ActorKind::Agent, &["admin"]).await;
    assert_eq!(manifest(&app, &agent, "books").await["abilities"]["create"], false);
    app.post(format!("{API}/resources/books"))
        .token(&agent)
        .json(json!({}))
        .await
        .assert_status(403);
}

#[laravel::test(app = app)]
async fn decimals_times_and_datetimes_round_trip(app: Application) {
    let admin = admin(&app).await;
    let jane = author(&app, &admin, "Jane").await;
    let row = created(
        &app,
        &admin,
        "books",
        json!({
            "title": "Timed",
            "price": "12.50",
            "opens_at": "09:30:15.5",
            "launch_at": "2026-12-02T10:00:00",
            "status": "draft",
            "author_id": jane["id"],
        }),
    )
    .await;
    assert_eq!(
        row["price"].as_str().and_then(|text| text.parse::<f64>().ok()),
        Some(12.5)
    );
    assert_eq!(row["opens_at"], "09:30:15.5");
    assert_eq!(row["launch_at"], "2026-12-02T10:00:00");
    for (field, value) in [
        ("launch_at", "2026-12-02T10:00:00Z"),
        ("opens_at", "9:30"),
        ("price", "lots"),
    ] {
        let response = app
            .patch(format!("{API}/resources/books/records/{}", row["id"]))
            .token(&admin)
            .json(json!({ field: value }))
            .await;
        response.assert_status(422);
    }
    let filtered = app
        .get(format!(
            "{API}/resources/books?filter[price][gte]=12&filter[launch_at][lt]=2026-12-03T00:00:00"
        ))
        .token(&admin)
        .await;
    filtered.assert_ok();
    assert_eq!(filtered.json()["total"], 1);
}

#[laravel::test(app = app)]
async fn search_spans_resources_under_permissions(app: Application) {
    let admin = admin(&app).await;
    let jane = author(&app, &admin, "Jane").await;
    author(&app, &admin, "Hidden").await;
    book(&app, &admin, "Janet's Rust", "10", &jane).await;

    let hits = |response: TestResponse| -> Vec<(String, Value, Value)> {
        response.assert_ok();
        response.json()["data"]
            .as_array()
            .expect("hits")
            .iter()
            .map(|hit| {
                (
                    hit["resource"].as_str().unwrap_or_default().to_owned(),
                    hit["title"].clone(),
                    hit["subtitle"].clone(),
                )
            })
            .collect()
    };
    let found = hits(app.get(format!("{API}/search?q=Jan")).token(&admin).await);
    assert_eq!(
        found,
        vec![
            ("authors".to_owned(), json!("Jane"), json!("jane@example.com")),
            ("books".to_owned(), json!("Janet's Rust"), json!("draft")),
        ]
    );
    assert!(hits(app.get(format!("{API}/search?q=J")).token(&admin).await).is_empty());

    let editor = token(&app, "user:editor", ActorKind::Human, &["editor"]).await;
    assert!(hits(app.get(format!("{API}/search?q=Hid")).token(&editor).await).is_empty());

    let agent = token(&app, "agent:root", ActorKind::Agent, &["admin"]).await;
    let agent_hits = hits(app.get(format!("{API}/search?q=Jan")).token(&agent).await);
    assert_eq!(
        agent_hits[0],
        ("authors".to_owned(), json!("Jane"), Value::Null),
        "`email` is human-only"
    );
}

async fn mcp(app: &Application, raw: &str, method: &str, params: Value) -> Value {
    let response = app
        .post("/api/admin/mcp")
        .token(raw)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }))
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    response.json()["result"].clone()
}

#[laravel::test(app = app)]
async fn mcp_lists_take_typed_filters_and_search_is_a_tool(app: Application) {
    let admin = admin(&app).await;
    let jane = author(&app, &admin, "Jane").await;
    book(&app, &admin, "Rust", "10", &jane).await;
    book(&app, &admin, "Go", "10", &jane).await;
    let agent = token(&app, "agent:root", ActorKind::Agent, &["admin"]).await;

    let tools = mcp(&app, &agent, "tools/list", json!({})).await;
    let tool = |name: &str| {
        tools["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .find(|tool| tool["name"] == name)
            .cloned()
            .unwrap_or(Value::Null)
    };
    assert!(!tool("search").is_null());
    let filters = &tool("books_list")["inputSchema"]["properties"]["filters"]["properties"];
    let names: Vec<&String> = filters.as_object().expect("filters").keys().collect();
    assert_eq!(
        names,
        [
            "title",
            "author_id",
            "opens_at",
            "launch_at",
            "published_at",
            "created_at",
            "updated_at"
        ],
        "only readable filterable fields"
    );

    let call = |arguments: Value| {
        mcp(
            &app,
            &agent,
            "tools/call",
            json!({ "name": "books_list", "arguments": arguments }),
        )
    };
    let rust = call(json!({ "filters": { "title": { "contains": "Ru" } } })).await;
    assert_eq!(rust["isError"], false, "{rust}");
    assert_eq!(rust["structuredContent"]["total"], 1);
    assert_eq!(
        rust["structuredContent"]["labels"]["author_id"][jane["id"].to_string()],
        "Jane"
    );
    let hidden = call(json!({ "filters": { "price": { "gte": 1 } } })).await;
    let unknown = call(json!({ "filters": { "nothing": { "gte": 1 } } })).await;
    assert_eq!(hidden["isError"], true);
    assert_eq!(unknown["isError"], true);

    let found = mcp(
        &app,
        &agent,
        "tools/call",
        json!({ "name": "search", "arguments": { "q": "Rus" } }),
    )
    .await;
    assert_eq!(found["structuredContent"]["data"][0]["title"], "Rust", "{found}");
}

#[laravel::test(app = app)]
async fn passwords_are_write_only(app: Application) {
    let admin = admin(&app).await;
    let jane = author(&app, &admin, "Jane").await;
    assert!(jane.get("password").is_none(), "{jane}");
    assert_eq!(
        count(&app, "SELECT COUNT(*) FROM authors WHERE password LIKE '$2%'").await,
        1
    );
    let id = jane["id"].to_string();

    let authors = manifest(&app, &admin, "authors").await;
    let password = authors["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["x-admin"]["name"] == "password")
        .cloned()
        .expect("admins may set the password");
    assert_eq!(password["x-admin"]["write_only"], true);
    let shown = app
        .get(format!("{API}/resources/authors/records/{id}"))
        .token(&admin)
        .await
        .json();
    assert!(shown["data"].get("password").is_none());
    let csv = app
        .get(format!("{API}/resources/authors/export?format=csv"))
        .token(&admin)
        .await
        .text();
    assert!(!csv.contains("password") && !csv.contains("$2"), "{csv}");

    for bad in [json!(""), json!("x".repeat(73)), json!(42)] {
        app.patch(format!("{API}/resources/authors/records/{id}"))
            .token(&admin)
            .json(json!({ "password": bad }))
            .await
            .assert_status(422);
    }
    app.patch(format!("{API}/resources/authors/records/{id}"))
        .token(&admin)
        .json(json!({ "password": "new secret" }))
        .await
        .assert_ok();
    let audits = app
        .scope(async || {
            AuditLog::query()
                .filter(AuditLog::resource_slug.eq("authors") & AuditLog::event.ne("resource.exported"))
                .get()
                .await
        })
        .await
        .expect("audit rows");
    assert!(!audits.is_empty());
    for entry in &audits {
        let text = serde_json::to_string(&(&entry.before, &entry.after)).expect("json");
        assert!(!text.contains("secret") && !text.contains("$2"), "{text}");
        if let Some(after) = &entry.after {
            assert_eq!(after["password"], "[changed]", "{after}");
        }
    }

    let agent = token(&app, "agent:root", ActorKind::Agent, &["admin"]).await;
    assert!(
        manifest(&app, &agent, "authors").await["fields"]
            .as_array()
            .expect("fields")
            .iter()
            .all(|field| field["x-admin"]["name"] != "password")
    );
    let refused = app
        .patch(format!("{API}/resources/authors/records/{id}"))
        .token(&agent)
        .json(json!({ "password": "agent secret" }))
        .await;
    refused.assert_status(422);
    assert!(refused.text().contains("Unknown field"), "{}", refused.text());
}

#[laravel::test]
async fn invalid_list_options_fail_boot() {
    struct NoPages {
        store: ModelStore<Author>,
    }

    impl Resource for NoPages {
        type Store = ModelStore<Author>;

        fn slug(&self) -> &'static str {
            "no-pages"
        }
        fn label(&self) -> &'static str {
            "No pages"
        }
        fn plural_label(&self) -> &'static str {
            "No pages"
        }
        fn per_page_options(&self) -> &'static [u64] {
            &[]
        }
        fn fields(&self) -> Vec<FieldDef> {
            vec![FieldDef::new("id", FieldType::Integer)]
        }
        fn store(&self) -> &Self::Store {
            &self.store
        }
    }

    let error = crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(BackroomPanel::new("bad").resource(NoPages {
                store: ModelStore::read_only(vec![FieldDef::new("id", FieldType::Integer)]),
            }));
        })
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string();
    assert!(error.contains("per-page options"), "{error}");
}

#[laravel::test(app = app)]
async fn review_round_one_cases(app: Application) {
    let admin = admin(&app).await;
    let jane = author(&app, &admin, "Jane").await;
    book(&app, &admin, "Rust", "10", &jane).await;
    let id = jane["id"].to_string();

    // Password rules run after the length check.
    let short = app
        .patch(format!("{API}/resources/authors/records/{id}"))
        .token(&admin)
        .json(json!({ "password": "short" }))
        .await;
    short.assert_status(422);
    assert!(short.text().contains("at least 8"), "{}", short.text());

    // Services never write passwords, and the refusal reads like an unknown field.
    let service = token(&app, "agent:root", ActorKind::Agent, &["admin"]).await;
    let refused = app
        .patch(format!("{API}/resources/authors/records/{id}"))
        .token(&service)
        .json(json!({ "password": "service secret" }))
        .await;
    refused.assert_status(422);
    assert!(refused.text().contains("Unknown field"), "{}", refused.text());

    // A human who can't create or update doesn't see the password field.
    let editor = token(&app, "user:editor", ActorKind::Human, &["editor"]).await;
    let authors = manifest(&app, &editor, "authors").await;
    assert!(
        authors["fields"]
            .as_array()
            .expect("fields")
            .iter()
            .all(|field| field["x-admin"]["name"] != "password"),
        "{authors}"
    );

    // Hidden fields fail the field check before any operator or operand check, on every surface.
    let agent = token(&app, "agent:root", ActorKind::Agent, &["admin"]).await;
    let bogus = app
        .get(format!("{API}/resources/books?filter[price][containsx]=1"))
        .token(&agent)
        .await;
    bogus.assert_status(403);
    let call = |arguments: Value| {
        let app = &app;
        let agent = agent.clone();
        async move {
            let response = app
                .post("/api/admin/mcp")
                .token(&agent)
                .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "books_list", "arguments": arguments } }))
                .header("accept", "application/json, text/event-stream")
                .await;
            let text = response.json()["result"]["content"][0]["text"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            serde_json::from_str::<Value>(&text).map_or(text, |body| body["error"]["message"].to_string())
        }
    };
    let hidden = call(json!({ "filters": { "price": { "contains": 42 } } })).await;
    let empty = call(json!({ "filters": { "price": {} } })).await;
    let unknown = call(json!({ "filters": { "nothing": { "contains": 42 } } })).await;
    assert_eq!(
        hidden.replace("price", "x"),
        unknown.replace("nothing", "x"),
        "{hidden} / {unknown}"
    );
    assert_eq!(
        empty.replace("price", "x"),
        unknown.replace("nothing", "x"),
        "{empty} / {unknown}"
    );

    // A clerk may create by policy but can't set the required name, so it never sees the password.
    let clerk = token(&app, "user:clerk", ActorKind::Human, &["clerk"]).await;
    let authors = manifest(&app, &clerk, "authors").await;
    assert_eq!(authors["abilities"]["create"], false, "{authors}");
    assert!(
        authors["fields"]
            .as_array()
            .expect("fields")
            .iter()
            .all(|field| field["x-admin"]["name"] != "password"),
        "{authors}"
    );

    // MCP: an empty operator object is no condition; `null` takes only a boolean.
    let open = call(json!({ "filters": { "title": {} } })).await;
    assert_eq!(open, "null", "no error");
    let stringly = call(json!({ "filters": { "title": { "null": "true" } } })).await;
    assert_eq!(stringly, "\"The given data was invalid.\"", "a string isn't a flag");
    let api_null = app
        .get(format!("{API}/resources/books?filter[title][null]=0"))
        .token(&agent)
        .await;
    api_null.assert_ok();
    assert_eq!(
        api_null.json()["data"].as_array().map(Vec::len),
        Some(1),
        "{}",
        api_null.text()
    );

    // Labels need a readable display field and a store that can filter.
    let viewer = token(&app, "user:viewer", ActorKind::Human, &["viewer"]).await;
    let page = app.get(format!("{API}/resources/books")).token(&viewer).await;
    page.assert_ok();
    assert!(
        page.json()["labels"]["author_id"]
            .as_object()
            .is_none_or(serde_json::Map::is_empty),
        "{}",
        page.text()
    );
    let pins = app.get(format!("{API}/resources/pins")).token(&admin).await;
    pins.assert_ok();
    assert!(
        pins.json()["labels"]["note_id"]
            .as_object()
            .is_none_or(serde_json::Map::is_empty),
        "{}",
        pins.text()
    );

    // Search caps a store that ignores pagination.
    let hits = app
        .get(format!("{API}/search?q=note&limit=3"))
        .token(&admin)
        .await
        .json();
    let notes = hits["data"]
        .as_array()
        .expect("hits")
        .iter()
        .filter(|hit| hit["resource"] == "notes")
        .count();
    assert_eq!(notes, 3, "{hits}");

    // MCP offers create only when the kernel would accept it.
    let tools = mcp(&app, &agent, "tools/list", json!({})).await;
    assert!(
        tools["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .all(|tool| tool["name"] != "authors_create"),
        "the password is required and human-only"
    );
}

#[test]
fn audit_redaction_drops_write_only_fields() {
    let fields = [
        FieldDef::new("password", FieldType::Password),
        FieldDef::new("name", FieldType::String),
    ];
    let redacted = backroom::audit::redact(&fields, &json!({ "password": "hash", "name": "Jane" }));
    assert_eq!(redacted, json!({ "name": "Jane" }));
}

#[laravel::test(app=app)]
async fn openapi_keeps_a_password_out_of_reads(app: Application) {
    let run = app
        .command("backroom:openapi --surface api --kind human --role admin")
        .await;
    run.assert_successful();
    let doc: Value = serde_json::from_str(run.output()).unwrap();
    let authors = &doc["paths"]["/resources/authors"];
    assert!(!authors["get"].to_string().contains("password"));
    assert!(
        authors["post"]["requestBody"]["content"]["application/json"]["schema"]["properties"]["password"].is_object()
    );
}
