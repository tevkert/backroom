//! DX polish over `dx_employees`: the default export columns (their order, `?fields=` over them,
//! each caller's readable cut, and a hand-written resource's), and the HR shape of conditional
//! fields, where a controller everyone reads and only admins write decides admin-only fields.

use crate::common;

use backroom::prelude::*;
use backroom::schema::{FieldDef, FieldType};
use laravel::db::{Values, col};
use laravel::model::model;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema, laravel::Enum)]
#[serde(rename_all = "snake_case")]
pub enum EmploymentType {
    Salaried,
    Hourly,
}

/// Everyone reads the employment type and only admins change it; the pay fields are the admins'.
#[model(table = "dx_employees")]
#[derive(Admin)]
pub struct Employee {
    pub id: i64,
    pub name: String,
    pub email: String,
    pub employment_type: Option<EmploymentType>,
    pub salary: Option<i64>,
    pub hourly_rate: Option<i64>,
}

#[backroom::resource]
impl ModelResource for Employee {
    fn fields(f: &mut Fields<Self>) {
        f.field(Employee::employment_type).write_roles(["admin"]);
        f.field(Employee::salary)
            .read_roles(["admin"])
            .write_roles(["admin"])
            .visible_when(field(Employee::employment_type).eq(EmploymentType::Salaried))
            .clear_when_hidden()
            .required(true);
        f.field(Employee::hourly_rate)
            .read_roles(["admin"])
            .write_roles(["admin"])
            .visible_when(field(Employee::employment_type).eq(EmploymentType::Hourly))
            .clear_when_hidden()
            .required(true);
        f.computed("handle", (Employee::email,), |(email,): (String,)| {
            email.split('@').next().unwrap_or_default().to_owned()
        });
        f.export((Employee::name, Employee::salary, "handle", Employee::email));
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["viewer"], Ops::READ | Ops::CREATE | Ops::UPDATE)
    }
}

/// A hand-written resource over `articles` whose default export columns are `columns`.
struct Articles {
    slug: &'static str,
    columns: Vec<String>,
    store: ModelStore<common::Article>,
}

impl Articles {
    fn new(slug: &'static str, columns: &[&str]) -> Self {
        Self {
            slug,
            columns: columns.iter().map(|name| (*name).to_owned()).collect(),
            store: ModelStore::read_only(Self::fields()),
        }
    }

    fn fields() -> Vec<FieldDef> {
        vec![
            FieldDef::new("id", FieldType::Integer).read_only(),
            FieldDef::new("title", FieldType::String),
            FieldDef::new(
                "status",
                FieldType::Enum(vec!["draft".into(), "in_review".into(), "published".into()]),
            ),
            FieldDef::new("internal_notes", FieldType::Text)
                .nullable()
                .read_roles(["admin"]),
        ]
    }
}

impl Resource for Articles {
    type Store = ModelStore<common::Article>;

    fn slug(&self) -> &'static str {
        self.slug
    }
    fn label(&self) -> &'static str {
        "Article"
    }
    fn plural_label(&self) -> &'static str {
        "Articles"
    }
    fn fields(&self) -> Vec<FieldDef> {
        Self::fields()
    }
    fn export_columns(&self) -> Option<Vec<String>> {
        Some(self.columns.clone())
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn access<'a>(&'a self, _ctx: &'a AdminContext, _op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async { Ok(Access::Allow) })
    }
}

fn app() -> Application {
    common::configure_with(
        common::panel()
            .discover(module_path!())
            .resource(Articles::new("article-exports", &["status", "title"]))
            .resource(Articles::new("note-exports", &["internal_notes"])),
    )
    .create()
}

const ANA: i64 = 1;
const BO: i64 = 2;

struct Tokens {
    admin: String,
    viewer: String,
}

/// Ana is salaried, Bo hourly; returns the tokens.
async fn setup(app: &Application) -> Tokens {
    app.scope(async || {
        common::insert_rows(
            "dx_employees",
            vec![
                Values::new()
                    .set("id", ANA)
                    .set("name", "Ana".to_owned())
                    .set("email", "ana@example.com".to_owned())
                    .set("employment_type", Some("salaried".to_owned()))
                    .set("salary", Some(90_000_i64))
                    .set("hourly_rate", None::<i64>),
                Values::new()
                    .set("id", BO)
                    .set("name", "Bo".to_owned())
                    .set("email", "bo@example.com".to_owned())
                    .set("employment_type", Some("hourly".to_owned()))
                    .set("salary", None::<i64>)
                    .set("hourly_rate", Some(40_i64)),
            ],
        )
        .await
    })
    .await
    .expect("seed");
    Tokens {
        admin: common::token(app, "user:admin", ActorKind::Human, &["admin"]).await,
        viewer: common::token(app, "user:viewer", ActorKind::Human, &["viewer"]).await,
    }
}

async fn get(app: &Application, token: &str, path: &str) -> TestResponse {
    app.get(format!("{API}{path}")).token(token).await
}

async fn export(app: &Application, token: &str, path: &str) -> String {
    let response = get(app, token, path).await;
    response.assert_ok();
    response.text()
}

/// The keys of each JSONL line, in order.
fn jsonl_keys(text: &str) -> Vec<Vec<String>> {
    text.lines()
        .map(|line| {
            serde_json::from_str::<serde_json::Map<String, Value>>(line)
                .expect("a JSON object")
                .keys()
                .cloned()
                .collect()
        })
        .collect()
}

/// One employee as stored: employment type, salary, hourly rate.
async fn stored(app: &Application, id: i64) -> Value {
    app.scope(async move || {
        let rows = laravel::db::table("dx_employees")
            .select(["employment_type", "salary", "hourly_rate"])
            .filter(col("id").eq(id))
            .into_query()
            .select()
            .await?;
        let Some(row) = rows.first() else {
            return Ok::<_, laravel::Error>(Value::Null);
        };
        Ok(json!({
            "employment_type": row.try_get::<Option<String>>(0)?,
            "salary": row.try_get::<Option<i64>>(1)?,
            "hourly_rate": row.try_get::<Option<i64>>(2)?,
        }))
    })
    .await
    .expect("stored row")
}

// --- default export columns ---------------------------------------------------------------------

/// Without `?fields=`, the CSV and JSONL write the resource's columns in its order; `?fields=`
/// still names any readable column.
#[laravel::test(app = app)]
async fn exports_default_to_the_resources_columns_in_order(app: Application) {
    let t = setup(&app).await;
    let csv = export(&app, &t.admin, "/resources/employees/export").await;
    let mut lines = csv.lines();
    assert_eq!(lines.next(), Some("name,salary,handle,email"), "{csv}");
    assert!(csv.contains("Ana,90000,ana,ana@example.com"), "{csv}");
    let jsonl = export(&app, &t.admin, "/resources/employees/export?format=jsonl").await;
    let keys = jsonl_keys(&jsonl);
    assert_eq!(keys.len(), 2, "{jsonl}");
    assert!(
        keys.iter().all(|keys| keys == &["name", "salary", "handle", "email"]),
        "{jsonl}"
    );
    // A default, not a restriction.
    let named = export(&app, &t.admin, "/resources/employees/export?fields=employment_type,id").await;
    assert_eq!(named.lines().next(), Some("employment_type,id"), "{named}");
}

/// Each caller gets the default columns it reads, in the resource's order.
#[laravel::test(app = app)]
async fn default_export_columns_are_cut_to_what_the_caller_reads(app: Application) {
    let t = setup(&app).await;
    let csv = export(&app, &t.viewer, "/resources/employees/export").await;
    assert_eq!(csv.lines().next(), Some("name,handle,email"), "{csv}");
    assert!(!csv.contains("90000"), "{csv}");
    let jsonl = export(&app, &t.viewer, "/resources/employees/export?format=jsonl").await;
    assert!(
        jsonl_keys(&jsonl)
            .iter()
            .all(|keys| keys == &["name", "handle", "email"]),
        "{jsonl}"
    );
    // The viewer can't name the admin's column either.
    let response = get(&app, &t.viewer, "/resources/employees/export?fields=name,salary").await;
    assert!(response.status().is_client_error(), "{}", response.text());
}

/// A hand-written resource's `Resource::export_columns`; a caller that reads none of them gets an
/// export with no columns (never every column).
#[laravel::test(app = app)]
async fn hand_written_resources_name_their_export_columns(app: Application) {
    let t = setup(&app).await;
    common::article(&app, "First", "draft").await;
    common::article(&app, "Second", "published").await;
    let csv = export(&app, &t.admin, "/resources/article-exports/export").await;
    assert_eq!(csv.lines().next(), Some("status,title"), "{csv}");
    assert!(csv.contains("draft,First"), "{csv}");
    let admin = export(&app, &t.admin, "/resources/note-exports/export").await;
    assert_eq!(admin.lines().next(), Some("internal_notes"), "{admin}");
    let csv = export(&app, &t.viewer, "/resources/note-exports/export").await;
    assert!(csv.lines().all(str::is_empty), "{csv:?}");
    assert!(!csv.contains("First"), "{csv:?}");
    let jsonl = export(&app, &t.viewer, "/resources/note-exports/export?format=jsonl").await;
    assert_eq!(jsonl.lines().count(), 2, "{jsonl:?}");
    assert!(jsonl_keys(&jsonl).iter().all(Vec::is_empty), "{jsonl:?}");
}

/// `inspect` shows the default export columns each actor gets, and nothing for a resource without.
#[laravel::test(app = app)]
async fn inspect_shows_each_actors_export_columns(app: Application) {
    let rt = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    app.scope(async move || {
        let actor = |role: &str| Actor::human(format!("user:{role}")).roles([role]);
        let admin = backroom::inspect::inspect(&rt, "employees", actor("admin"))
            .await
            .expect("inspect");
        assert_eq!(
            admin["lists"]["export_columns"],
            json!(["name", "salary", "handle", "email"])
        );
        assert!(
            backroom::inspect::render(&admin).contains("export        name, salary, handle, email"),
            "{}",
            backroom::inspect::render(&admin)
        );
        let viewer = backroom::inspect::inspect(&rt, "employees", actor("viewer"))
            .await
            .expect("inspect");
        assert_eq!(viewer["lists"]["export_columns"], json!(["name", "handle", "email"]));
        let articles = backroom::inspect::inspect(&rt, "articles", actor("admin"))
            .await
            .expect("inspect");
        assert!(articles["lists"].get("export_columns").is_none(), "{articles}");
        Ok::<_, laravel::Error>(())
    })
    .await
    .expect("inspect");
}

// --- conditional fields with admin-only dependents ------------------------------------------------

/// The viewer reads the employment type but never the pay fields: not in the schema, a record or
/// a list.
#[laravel::test(app = app)]
async fn viewers_never_see_the_admin_only_dependents(app: Application) {
    let t = setup(&app).await;
    let schema = get(&app, &t.viewer, "/schema").await.json();
    let employees = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == "employees")
        .expect("employees")
        .clone();
    let text = employees.to_string();
    assert!(text.contains("employment_type"), "{text}");
    assert!(!text.contains("salary") && !text.contains("hourly_rate"), "{text}");
    for path in [
        format!("/resources/employees/records/{ANA}"),
        "/resources/employees".to_owned(),
    ] {
        let response = get(&app, &t.viewer, &path).await;
        response.assert_ok();
        let text = response.text();
        assert!(text.contains("salaried"), "{path}: {text}");
        assert!(
            !text.contains("salary") && !text.contains("hourly_rate") && !text.contains("90000"),
            "{path}: {text}"
        );
    }
    // The admin sees them.
    let admin = get(&app, &t.admin, &format!("/resources/employees/records/{ANA}"))
        .await
        .text();
    assert!(admin.contains("90000"), "{admin}");
}

/// The viewer can't move the controller, so nothing it does clears or requires a pay field.
#[laravel::test(app = app)]
async fn viewers_cant_move_the_controller(app: Application) {
    let t = setup(&app).await;
    let response = app
        .patch(format!("{API}/resources/employees/records/{ANA}"))
        .token(&t.viewer)
        .json(json!({ "employment_type": "hourly" }))
        .await;
    response.assert_status(403);
    assert!(!response.text().contains("salary"), "{}", response.text());
    app.patch(format!("{API}/resources/employees/records/{ANA}"))
        .token(&t.viewer)
        .json(json!({ "name": "Ana B." }))
        .await
        .assert_ok();
    assert_eq!(
        stored(&app, ANA).await,
        json!({ "employment_type": "salaried", "salary": 90_000, "hourly_rate": null })
    );
    // A viewer's new employee starts with no employment type, so no pay field is required.
    app.post(format!("{API}/resources/employees"))
        .token(&t.viewer)
        .json(json!({ "name": "Cy", "email": "cy@example.com" }))
        .await
        .assert_status(201);
    let response = app
        .post(format!("{API}/resources/employees"))
        .token(&t.viewer)
        .json(json!({ "name": "Di", "email": "di@example.com", "employment_type": "salaried" }))
        .await;
    response.assert_status(403);
}

/// The admin's writes still require a shown pay field and clear a hidden one.
#[laravel::test(app = app)]
async fn admins_writes_require_and_clear_the_dependents(app: Application) {
    let t = setup(&app).await;
    let response = app
        .post(format!("{API}/resources/employees"))
        .token(&t.admin)
        .json(json!({ "name": "Cy", "email": "cy@example.com", "employment_type": "salaried" }))
        .await;
    response.assert_status(422);
    assert_eq!(
        response.json()["error"]["fields"],
        json!({ "salary": ["This field is required."] })
    );
    app.post(format!("{API}/resources/employees"))
        .token(&t.admin)
        .json(json!({
            "name": "Cy",
            "email": "cy@example.com",
            "employment_type": "salaried",
            "salary": 70_000,
        }))
        .await
        .assert_status(201);
    let response = app
        .patch(format!("{API}/resources/employees/records/{ANA}"))
        .token(&t.admin)
        .json(json!({ "employment_type": "hourly" }))
        .await;
    response.assert_status(422);
    assert_eq!(
        response.json()["error"]["fields"],
        json!({ "hourly_rate": ["This field is required."] })
    );
    app.patch(format!("{API}/resources/employees/records/{ANA}"))
        .token(&t.admin)
        .json(json!({ "employment_type": "hourly", "hourly_rate": 45 }))
        .await
        .assert_ok();
    assert_eq!(
        stored(&app, ANA).await,
        json!({ "employment_type": "hourly", "salary": null, "hourly_rate": 45 })
    );
}
