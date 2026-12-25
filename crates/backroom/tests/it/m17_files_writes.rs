//! The write pipeline's stages that consume upload tokens and do the file
//! bookkeeping on the final row"), and the discards of hard and force deletes. Products (soft
//! deletes) come from `m17_files_fixtures`; suppliers here are hard-deleted, with hooks that
//! refuse, fail or clear the contract, and tags whose relation hook clears it too.

use std::future::IntoFuture;
use std::sync::Arc;

use backroom::ActorKind;
use backroom::prelude::*;
use backroom::testing::{WritePoint, WriteWork, at_write_point, at_write_points};
use laravel::db::{Values, col};
use laravel::model::{BelongsToMany, model};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common;
use crate::m17_files_fixtures::{self as fx, API, execute, pdf, png, products, set};

const LOST: &str = "This upload has expired or was already used. Upload the file again.";

#[model(table = "m17_suppliers")]
#[derive(Admin)]
pub struct Supplier {
    pub id: i64,
    pub name: String,
    pub contract: Option<String>,
    pub scan: Option<String>,
    #[belongs_to_many(table = "m17_supplier_tag")]
    pub tags: BelongsToMany<Tag>,
}

#[backroom::resource]
impl ModelResource for Supplier {
    fn fields(f: &mut Fields<Self>) {
        f.field(Supplier::id);
        f.field(Supplier::name);
        f.field(Supplier::contract).file(Accept::PDF).directory("contracts");
        f.field(Supplier::scan)
            .file(Accept::PDF)
            .directory("scans")
            .keep_files();
        f.many(Supplier::tags);
    }

    fn policy() -> Policy<Self> {
        // Clerks read and update suppliers not named "moved".
        Policy::admins().scope(["clerk"], Ops::READ | Ops::UPDATE, field(Supplier::name).ne("moved"))
    }

    async fn validate(_ctx: &AdminContext, write: &Write<'_, Self>) -> backroom::Result<()> {
        if write.get(Supplier::name).as_deref() == Some("refused") {
            return Err(Invalid::field(Supplier::name, "Not that name.").into());
        }
        Ok(())
    }

    async fn after_update(_ctx: &AdminContext, _before: &Self, after: &Self) -> backroom::Result<()> {
        match after.name.as_str() {
            "boom" => Err(BackroomError::Internal("boom".into())),
            "clear" => {
                laravel::db::table("m17_suppliers")
                    .filter(col("id").eq(after.id))
                    .update(Values::new().set("contract", None::<String>))
                    .await?;
                Ok(())
            }
            _ => Ok(()),
        }
    }

    async fn after_attach(_ctx: &AdminContext, parent: &Self, _relation: &str, keys: &[Value]) -> backroom::Result<()> {
        // Tag 14 also moves the supplier out of a clerk's `Update` scope.
        let mut values = Values::new().set("contract", None::<String>);
        if keys.iter().any(|key| key == &json!(14) || key == &json!("14")) {
            values = values.set("name", "moved");
        }
        laravel::db::table("m17_suppliers")
            .filter(col("id").eq(parent.id))
            .update(values)
            .await?;
        Ok(())
    }
}

/// Products again, as `showcases`, with a public image and a key only admins
/// read; editors write them.
#[model(table = "m17_products")]
#[derive(Admin)]
pub struct Showcase {
    pub id: i64,
    pub name: String,
    pub image: Option<String>,
}

#[backroom::resource]
impl ModelResource for Showcase {
    fn fields(f: &mut Fields<Self>) {
        f.field(Showcase::id).read_roles(["admin"]);
        f.field(Showcase::name);
        f.field(Showcase::image)
            .image()
            .disk("public")
            .public()
            .directory("showcase");
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["editor"], Ops::GET | Ops::UPDATE)
    }
}

#[model(table = "m17_tags")]
#[derive(Admin)]
pub struct Tag {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Tag {
    fn fields(f: &mut Fields<Self>) {
        f.field(Tag::id);
        f.field(Tag::name);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk"], Ops::READ)
    }
}

fn app() -> Application {
    common::configure_with(fx::panel(|u| u).discover(module_path!())).create()
}

async fn admin(app: &Application) -> String {
    common::token(app, "user:1", ActorKind::Human, &["admin"]).await
}

/// Uploads `bytes` to `resource.field` as `token`: the upload token.
async fn upload(app: &Application, token: &str, resource: &str, field: &str, name: &str, bytes: &[u8]) -> String {
    let response = fx::post(app, token, fx::upload_form(resource, field, name, bytes)).await;
    response.assert_status(201);
    response.json()["upload"].as_str().unwrap_or_default().to_owned()
}

async fn patch(app: &Application, token: &str, path: &str, body: Value) -> TestResponse {
    app.patch(format!("{API}{path}")).token(token).json(body).await
}

/// The ledger row of `token`: `(status, object_key, record_key)`.
async fn row(app: &Application, token: &str) -> (String, String, Option<String>) {
    let hash = fx::token_hash(token);
    app.scope(async move || {
        laravel::db::table("backroom_uploads")
            .select([col("status"), col("object_key"), col("record_key")])
            .filter(col("token_hash").eq(hash))
            .first::<(String, String, Option<String>)>()
            .await
    })
    .await
    .expect("ledger")
    .expect("a row")
}

/// One column of `table` row `id`.
async fn cell(app: &Application, table: &'static str, id: i64, column: &'static str) -> Option<String> {
    app.scope(async move || {
        laravel::db::table(table)
            .filter(col("id").eq(id))
            .value::<Option<String>>(column)
            .await
    })
    .await
    .expect("cell")
    .flatten()
}

/// The `before` and `after` of the newest audit row with `event` for `record`.
async fn audit(app: &Application, event: &'static str, record: &'static str) -> (Value, Value) {
    app.scope(async move || {
        laravel::db::table("backroom_audit_logs")
            .select([col("before"), col("after")])
            .filter(col("event").eq(event) & col("record_id").eq(record) & col("outcome").eq("ok"))
            .order_by(col("created_at").desc())
            .order_by(col("id").desc())
            .first::<(Option<Value>, Option<Value>)>()
            .await
    })
    .await
    .expect("audit")
    .map(|(before, after)| (before.unwrap_or(Value::Null), after.unwrap_or(Value::Null)))
    .unwrap_or_default()
}

async fn ok_updates(app: &Application) -> i64 {
    common::count(
        app,
        "SELECT COUNT(*) FROM backroom_audit_logs WHERE event = 'resource.updated' AND outcome = 'ok'",
    )
    .await
}

/// The error body without its trace id.
fn error(response: &TestResponse) -> Value {
    let mut body = response.json();
    if let Some(error) = body["error"].as_object_mut() {
        error.remove("trace_id");
    }
    body
}

async fn supplier(app: &Application, id: i64, name: &str) {
    execute(
        app,
        format!("INSERT INTO m17_suppliers (id, name) VALUES ({id}, '{name}')"),
    )
    .await;
}

fn fail_at(point: WritePoint, error: fn() -> BackroomError) -> (WritePoint, WriteWork) {
    (point, Arc::new(move || Box::pin(async move { Err(error()) })))
}

// --- Consuming upload tokens -------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_token_writes_its_key_and_attaches_on_update_and_create(app: Application) {
    let _disk = fx::fake_local(&app).await;
    products(&app).await;
    let admin = admin(&app).await;
    let token = upload(&app, &admin, "products", "image", "Red mug.png", &png(300)).await;
    let response = patch(
        &app,
        &admin,
        "/resources/products/records/1",
        json!({ "image": { "upload": token } }),
    )
    .await;
    response.assert_ok();
    let image = &response.json()["data"]["image"];
    assert_eq!(image["name"], "Red mug.png", "{image}");
    assert_eq!(image["type"], "image/png");
    assert_eq!(image["size"], 300);
    assert_eq!(image["version"].as_str().map(str::len), Some(16));
    assert!(image.get("url").is_none(), "no url for a private image: {image}");
    let (status, key, record_key) = row(&app, &token).await;
    assert_eq!((status.as_str(), record_key.as_deref()), ("attached", Some("1")));
    assert_eq!(
        cell(&app, "m17_products", 1, "image").await.as_deref(),
        Some(key.as_str())
    );

    let sheet = upload(&app, &admin, "products", "sheet", "Sheet.pdf", &pdf()).await;
    let created = app
        .post(format!("{API}/resources/products"))
        .token(&admin)
        .json(json!({ "name": "New", "status": "active", "sheet": { "upload": sheet } }))
        .await;
    created.assert_status(201);
    let id = created.json()["data"]["id"].as_i64().expect("an id");
    assert_eq!(created.json()["data"]["sheet"]["name"], "Sheet.pdf");
    let (status, key, record_key) = row(&app, &sheet).await;
    assert_eq!(status, "attached");
    assert_eq!(record_key, Some(id.to_string()));
    assert_eq!(cell(&app, "m17_products", id, "sheet").await, Some(key));
}

#[laravel::test(app = app)]
async fn every_lost_token_is_one_identical_422(app: Application) {
    let _disk = fx::fake_local(&app).await;
    products(&app).await;
    let admin = admin(&app).await;
    let other = common::token(&app, "user:2", ActorKind::Human, &["admin"]).await;
    let cases = [
        (
            "another actor's",
            upload(&app, &other, "products", "manual", "a.pdf", &pdf()).await,
            "",
        ),
        (
            "another field's",
            upload(&app, &admin, "products", "sheet", "a.pdf", &pdf()).await,
            "",
        ),
        (
            "another resource's",
            upload(&app, &admin, "suppliers", "contract", "a.pdf", &pdf()).await,
            "",
        ),
        (
            "an expired",
            upload(&app, &admin, "products", "manual", "a.pdf", &pdf()).await,
            "deadline = '2000-01-01 00:00:00'",
        ),
        (
            "a stale-destination",
            upload(&app, &admin, "products", "manual", "a.pdf", &pdf()).await,
            "destination = 'gone'",
        ),
        (
            "another disk's",
            upload(&app, &admin, "products", "manual", "a.pdf", &pdf()).await,
            "disk = 'public'",
        ),
        (
            "a swept",
            upload(&app, &admin, "products", "manual", "a.pdf", &pdf()).await,
            "status = 'sweeping'",
        ),
        (
            "a used",
            upload(&app, &admin, "products", "manual", "a.pdf", &pdf()).await,
            "status = 'attached'",
        ),
        ("an unknown", format!("upl_{}", "A".repeat(43)), ""),
    ];
    let mut bodies = Vec::new();
    for (what, token, change) in &cases {
        if !change.is_empty() {
            let hash = fx::token_hash(token);
            execute(
                &app,
                format!("UPDATE backroom_uploads SET {change} WHERE token_hash = '{hash}'"),
            )
            .await;
        }
        let response = patch(
            &app,
            &admin,
            "/resources/products/records/1",
            json!({ "manual": { "upload": token } }),
        )
        .await;
        assert_eq!(response.status(), 422, "{what}: {}", response.text());
        bodies.push(error(&response));
    }
    assert_eq!(
        bodies[0]["error"]["fields"],
        json!({ "manual": [LOST] }),
        "{}",
        bodies[0]
    );
    for (body, (what, ..)) in bodies.iter().zip(&cases) {
        assert_eq!(body, &bodies[0], "{what}: byte-identical");
    }
    assert_eq!(
        cell(&app, "m17_products", 1, "manual").await,
        None,
        "the record is unchanged"
    );
    assert_eq!(ok_updates(&app).await, 0, "no ok row");
}

#[laravel::test(app = app)]
async fn a_token_from_before_a_narrowing_deploy_is_the_same_422(app: Application) {
    let _disk = fx::fake_local(&app).await;
    products(&app).await;
    let admin = admin(&app).await;
    // The deploy is simulated on the ledger row: a size above today's `max_size`, a text
    // extension no longer accepted, and a directory that changed.
    let cases = [
        (
            "image",
            upload(&app, &admin, "products", "image", "a.png", &png(64)).await,
            "size = 26214401",
        ),
        (
            "manual",
            upload(&app, &admin, "products", "manual", "a.csv", b"a,b\n1,2\n").await,
            "object_key = replace(object_key, '.csv', '.tsv')",
        ),
        (
            "image",
            upload(&app, &admin, "products", "image", "b.png", &png(64)).await,
            "object_key = replace(object_key, 'backroom/products/', 'backroom/old/'), parent = 'backroom/old'",
        ),
    ];
    for (field, token, change) in &cases {
        let hash = fx::token_hash(token);
        execute(
            &app,
            format!("UPDATE backroom_uploads SET {change} WHERE token_hash = '{hash}'"),
        )
        .await;
        let response = patch(
            &app,
            &admin,
            "/resources/products/records/1",
            json!({ *field: { "upload": token } }),
        )
        .await;
        assert_eq!(response.status(), 422, "{change}: {}", response.text());
        assert_eq!(
            response.json()["error"]["fields"],
            json!({ *field: [LOST] }),
            "{change}"
        );
        assert_eq!(row(&app, token).await.0, "ready", "rolled back: {change}");
    }
    assert_eq!(ok_updates(&app).await, 0);
}

// --- Precedence and retries --------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn precedence_follows_the_pipeline(app: Application) {
    let _disk = fx::fake_local(&app).await;
    products(&app).await;
    let admin = admin(&app).await;
    let lost = format!("upl_{}", "B".repeat(43));
    // A stale version with a lost token: the version check's `409` (tokens are consumed after it).
    let stale = app
        .patch(format!("{API}/resources/products/records/1"))
        .token(&admin)
        .header("if-match", "\"stale\"")
        .json(json!({ "image": { "upload": lost } }))
        .await;
    assert_eq!(stale.status(), 409, "{}", stale.text());
    // A held value error with a stale version: the value error's `422`.
    let held = app
        .patch(format!("{API}/resources/products/records/1"))
        .token(&admin)
        .header("if-match", "\"stale\"")
        .json(json!({ "name": 7, "image": { "upload": lost } }))
        .await;
    assert_eq!(held.status(), 422, "{}", held.text());
    assert!(held.json()["error"]["fields"]["name"].is_array(), "{}", held.text());
}

#[laravel::test(app = app)]
async fn a_write_that_fails_after_w6_leaves_the_token_ready(app: Application) {
    let _disk = fx::fake_local(&app).await;
    supplier(&app, 1, "Acme").await;
    let admin = admin(&app).await;
    let token = upload(&app, &admin, "suppliers", "contract", "Deal.pdf", &pdf()).await;
    // The resource's validator, then a hook's error: each rolls the consumption back.
    for name in ["refused", "boom"] {
        let response = patch(
            &app,
            &admin,
            "/resources/suppliers/records/1",
            json!({ "name": name, "contract": { "upload": token } }),
        )
        .await;
        assert!(
            response.status() == 422 || response.status() == 500,
            "{name}: {}",
            response.text()
        );
        assert_eq!(row(&app, &token).await.0, "ready", "{name}");
        assert_eq!(cell(&app, "m17_suppliers", 1, "contract").await, None, "{name}");
    }
    let response = patch(
        &app,
        &admin,
        "/resources/suppliers/records/1",
        json!({ "name": "Acme", "contract": { "upload": token } }),
    )
    .await;
    response.assert_ok();
    assert_eq!(row(&app, &token).await.0, "attached");
}

#[laravel::test(app = app)]
async fn a_busy_retry_consumes_the_token_once(app: Application) {
    let _disk = fx::fake_local(&app).await;
    products(&app).await;
    let admin = admin(&app).await;
    let token = upload(&app, &admin, "products", "image", "a.png", &png(64)).await;
    let response = at_write_point(
        WritePoint::AfterMutations,
        fail_at(WritePoint::AfterMutations, || BackroomError::Busy).1,
        patch(
            &app,
            &admin,
            "/resources/products/records/1",
            json!({ "image": { "upload": token } }),
        ),
    )
    .await;
    response.assert_ok();
    let (status, key, record_key) = row(&app, &token).await;
    assert_eq!((status.as_str(), record_key.as_deref()), ("attached", Some("1")));
    assert_eq!(cell(&app, "m17_products", 1, "image").await, Some(key));
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM backroom_uploads WHERE status = 'attached'").await,
        1
    );
}

#[laravel::test(app = app)]
async fn two_writes_with_one_token_commit_once(app: Application) {
    let _disk = fx::fake_local(&app).await;
    products(&app).await;
    let admin = admin(&app).await;
    let token = upload(&app, &admin, "products", "image", "a.png", &png(64)).await;
    let body = json!({ "image": { "upload": token } });
    let (first, second) = tokio::join!(
        patch(&app, &admin, "/resources/products/records/1", body.clone()),
        patch(&app, &admin, "/resources/products/records/2", body.clone()),
    );
    let mut statuses = [first.status(), second.status()];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 422], "{} / {}", first.text(), second.text());
    let held = [
        cell(&app, "m17_products", 1, "image").await,
        cell(&app, "m17_products", 2, "image").await,
    ];
    assert_eq!(held.iter().filter(|key| key.is_some()).count(), 1, "{held:?}");
}

// --- File bookkeeping and deletes ---------------------------------------------------------------------

#[laravel::test(app = app)]
async fn the_record_key_is_canonical(app: Application) {
    let _disk = fx::fake_local(&app).await;
    execute(
        &app,
        "INSERT INTO m17_products (id, name, status, sheet) VALUES (7, 'Seven', 'active', '')".to_owned(),
    )
    .await;
    let admin = admin(&app).await;
    let token = upload(&app, &admin, "products", "image", "a.png", &png(64)).await;
    // `ModelStore` reads an integer key only in its canonical form: `007` is no record, so the
    // token stays unconsumed.
    let odd = patch(
        &app,
        &admin,
        "/resources/products/records/007",
        json!({ "image": { "upload": token } }),
    )
    .await;
    assert_eq!(odd.status(), 404);
    assert_eq!(row(&app, &token).await.0, "ready");
    patch(
        &app,
        &admin,
        "/resources/products/records/7",
        json!({ "image": { "upload": token } }),
    )
    .await
    .assert_ok();
    assert_eq!(
        row(&app, &token).await.2.as_deref(),
        Some("7"),
        "key_text of the final row"
    );
}

#[laravel::test(app = app)]
async fn replacing_and_clearing_let_go_of_the_old_file_in_the_same_attempt(app: Application) {
    let _disk = fx::fake_local(&app).await;
    products(&app).await;
    let admin = admin(&app).await;
    let first = upload(&app, &admin, "products", "image", "First.png", &png(64)).await;
    patch(
        &app,
        &admin,
        "/resources/products/records/1",
        json!({ "image": { "upload": first } }),
    )
    .await
    .assert_ok();
    // A write that fails after the file bookkeeping marks nothing and binds nothing.
    let second = upload(&app, &admin, "products", "image", "Second.png", &png(80)).await;
    let failed = at_write_point(
        WritePoint::BeforeCommit,
        fail_at(WritePoint::BeforeCommit, || BackroomError::Internal("forced".into())).1,
        patch(
            &app,
            &admin,
            "/resources/products/records/1",
            json!({ "image": { "upload": second } }),
        ),
    )
    .await;
    assert_eq!(failed.status(), 500);
    assert_eq!(row(&app, &first).await.0, "attached");
    let (status, _, bound) = row(&app, &second).await;
    assert_eq!((status.as_str(), bound), ("ready", None), "nothing bound");

    // Replacing: the old row is discarding, the new one attached; the audit diff projects both.
    patch(
        &app,
        &admin,
        "/resources/products/records/1",
        json!({ "image": { "upload": second } }),
    )
    .await
    .assert_ok();
    assert_eq!(row(&app, &first).await.0, "discarding");
    assert_eq!(row(&app, &second).await.0, "attached");
    let (before, after) = audit(&app, "resource.updated", "1").await;
    assert_eq!(
        before["image"],
        json!({ "name": "First.png", "type": "image/png", "size": 64 }),
        "{before}"
    );
    assert_eq!(
        after["image"],
        json!({ "name": "Second.png", "type": "image/png", "size": 80 }),
        "{after}"
    );

    // Clearing.
    patch(&app, &admin, "/resources/products/records/1", json!({ "image": null }))
        .await
        .assert_ok();
    assert_eq!(row(&app, &second).await.0, "discarding");
    let (before, after) = audit(&app, "resource.updated", "1").await;
    assert_eq!(before["image"]["name"], "Second.png", "{before}");
    assert_eq!(after["image"], Value::Null);
}

#[laravel::test(app = app)]
async fn a_trigger_that_substitutes_the_key_lets_go_of_the_consumed_row(app: Application) {
    let _disk = fx::fake_local(&app).await;
    supplier(&app, 1, "Acme").await;
    crate::skip_on!(
        MySql,
        "a MySQL trigger commits the test's transaction and can't update its own table"
    );
    if crate::common::driver() == laravel::db::Driver::Postgres {
        execute(
            &app,
            "CREATE FUNCTION m17_swap() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN \
             IF NEW.name = 'swap' THEN NEW.contract := 'legacy/trigger.pdf'; END IF; RETURN NEW; END $$"
                .to_owned(),
        )
        .await;
        execute(
            &app,
            "CREATE TRIGGER m17_swap BEFORE UPDATE ON m17_suppliers FOR EACH ROW EXECUTE FUNCTION m17_swap()"
                .to_owned(),
        )
        .await;
    } else {
        execute(
            &app,
            "CREATE TRIGGER m17_swap AFTER UPDATE ON m17_suppliers WHEN NEW.name = 'swap' \
             AND (NEW.contract IS NULL OR NEW.contract <> 'legacy/trigger.pdf') BEGIN \
             UPDATE m17_suppliers SET contract = 'legacy/trigger.pdf' WHERE id = NEW.id; END"
                .to_owned(),
        )
        .await;
    }
    let admin = admin(&app).await;
    let token = upload(&app, &admin, "suppliers", "contract", "Deal.pdf", &pdf()).await;
    patch(
        &app,
        &admin,
        "/resources/suppliers/records/1",
        json!({ "name": "swap", "contract": { "upload": token } }),
    )
    .await
    .assert_ok();
    assert_eq!(row(&app, &token).await.0, "discarding");
    assert_eq!(
        cell(&app, "m17_suppliers", 1, "contract").await.as_deref(),
        Some("legacy/trigger.pdf")
    );
    let (_, after) = audit(&app, "resource.updated", "1").await;
    assert_eq!(
        after["contract"],
        json!({ "name": "Contract.pdf", "type": "application/octet-stream", "size": null }),
        "{after}"
    );
}

#[laravel::test(app = app)]
async fn an_after_hook_that_clears_the_file_lets_go_of_both(app: Application) {
    let _disk = fx::fake_local(&app).await;
    supplier(&app, 1, "Acme").await;
    let admin = admin(&app).await;
    let old = upload(&app, &admin, "suppliers", "contract", "Old.pdf", &pdf()).await;
    patch(
        &app,
        &admin,
        "/resources/suppliers/records/1",
        json!({ "contract": { "upload": old } }),
    )
    .await
    .assert_ok();
    let new = upload(&app, &admin, "suppliers", "contract", "New.pdf", &pdf()).await;
    patch(
        &app,
        &admin,
        "/resources/suppliers/records/1",
        json!({ "name": "clear", "contract": { "upload": new } }),
    )
    .await
    .assert_ok();
    assert_eq!(row(&app, &new).await.0, "discarding");
    assert_eq!(row(&app, &old).await.0, "discarding");
    assert_eq!(cell(&app, "m17_suppliers", 1, "contract").await, None);
    let (before, after) = audit(&app, "resource.updated", "1").await;
    assert_eq!(before["contract"]["name"], "Old.pdf", "{before}");
    assert_eq!(after["contract"], Value::Null, "{after}");
}

#[laravel::test(app = app)]
async fn a_delta_only_write_whose_hook_clears_the_file_lets_go_of_it(app: Application) {
    let _disk = fx::fake_local(&app).await;
    supplier(&app, 1, "Acme").await;
    execute(&app, "INSERT INTO m17_tags (id, name) VALUES (13, 'Gold')".to_owned()).await;
    let admin = admin(&app).await;
    let token = upload(&app, &admin, "suppliers", "contract", "Deal.pdf", &pdf()).await;
    patch(
        &app,
        &admin,
        "/resources/suppliers/records/1",
        json!({ "contract": { "upload": token } }),
    )
    .await
    .assert_ok();
    let response = patch(
        &app,
        &admin,
        "/resources/suppliers/records/1",
        json!({ "tags": { "add": [13] } }),
    )
    .await;
    response.assert_ok();
    assert_eq!(cell(&app, "m17_suppliers", 1, "contract").await, None);
    assert_eq!(row(&app, &token).await.0, "discarding");
}

#[laravel::test(app = app)]
async fn a_final_row_w10_refuses_binds_and_marks_nothing(app: Application) {
    let _disk = fx::fake_local(&app).await;
    supplier(&app, 1, "Acme").await;
    crate::skip_on!(
        MySql,
        "a MySQL trigger commits the test's transaction and can't delete from its own table"
    );
    if crate::common::driver() == laravel::db::Driver::Postgres {
        execute(
            &app,
            "CREATE FUNCTION m17_poof() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN \
             IF NEW.name = 'poof' THEN DELETE FROM m17_suppliers WHERE id = NEW.id; END IF; RETURN NULL; END $$"
                .to_owned(),
        )
        .await;
        execute(
            &app,
            "CREATE TRIGGER m17_poof AFTER UPDATE ON m17_suppliers FOR EACH ROW EXECUTE FUNCTION m17_poof()".to_owned(),
        )
        .await;
    } else {
        execute(
            &app,
            "CREATE TRIGGER m17_poof AFTER UPDATE ON m17_suppliers WHEN NEW.name = 'poof' BEGIN \
             DELETE FROM m17_suppliers WHERE id = NEW.id; END"
                .to_owned(),
        )
        .await;
    }
    let admin = admin(&app).await;
    let token = upload(&app, &admin, "suppliers", "contract", "Deal.pdf", &pdf()).await;
    let response = patch(
        &app,
        &admin,
        "/resources/suppliers/records/1",
        json!({ "name": "poof", "contract": { "upload": token } }),
    )
    .await;
    assert_eq!(response.status(), 500, "{}", response.text());
    let (status, _, bound) = row(&app, &token).await;
    assert_eq!((status.as_str(), bound), ("ready", None));
    assert_eq!(cell(&app, "m17_suppliers", 1, "name").await.as_deref(), Some("Acme"));
}

#[laravel::test(app = app)]
async fn deletes_let_go_of_every_file_with_projections_in_the_audit_row(app: Application) {
    let _disk = fx::fake_local(&app).await;
    supplier(&app, 1, "Acme").await;
    products(&app).await;
    let admin = admin(&app).await;
    // A hard delete; `scan` keeps its files.
    let contract = upload(&app, &admin, "suppliers", "contract", "Deal.pdf", &pdf()).await;
    let scan = upload(&app, &admin, "suppliers", "scan", "Scan.pdf", &pdf()).await;
    patch(
        &app,
        &admin,
        "/resources/suppliers/records/1",
        json!({ "contract": { "upload": contract }, "scan": { "upload": scan } }),
    )
    .await
    .assert_ok();
    app.delete(format!("{API}/resources/suppliers/records/1"))
        .token(&admin)
        .await
        .assert_status(204);
    assert_eq!(row(&app, &contract).await.0, "discarding");
    assert_eq!(row(&app, &scan).await.0, "attached", "keep_files");
    let (before, _) = audit(&app, "resource.deleted", "1").await;
    assert_eq!(before["contract"]["name"], "Deal.pdf", "{before}");
    assert!(!before.to_string().contains("backroom/"), "no key: {before}");

    // Trash and restore change nothing; a direct force delete lets go.
    let image = upload(&app, &admin, "products", "image", "a.png", &png(64)).await;
    patch(
        &app,
        &admin,
        "/resources/products/records/1",
        json!({ "image": { "upload": image } }),
    )
    .await
    .assert_ok();
    app.delete(format!("{API}/resources/products/records/1"))
        .token(&admin)
        .await
        .assert_status(204);
    assert_eq!(row(&app, &image).await.0, "attached", "trash keeps the file");
    let (before, after) = audit(&app, "resource.deleted", "1").await;
    assert_eq!(before["image"]["name"], "a.png", "{before}");
    assert_eq!(after["image"]["name"], "a.png", "{after}");
    app.post(format!("{API}/resources/products/actions/@force_delete"))
        .token(&admin)
        .json(json!({ "target_ids": ["1"] }))
        .await
        .assert_ok();
    assert_eq!(row(&app, &image).await.0, "discarding");
    let (before, _) = audit(&app, "resource.force_deleted", "1").await;
    assert_eq!(before["image"]["name"], "a.png", "{before}");

    // An agent's force delete lets go too.
    let manual = upload(&app, &admin, "products", "manual", "m.pdf", &pdf()).await;
    patch(
        &app,
        &admin,
        "/resources/products/records/2",
        json!({ "manual": { "upload": manual } }),
    )
    .await
    .assert_ok();
    app.delete(format!("{API}/resources/products/records/2"))
        .token(&admin)
        .await
        .assert_status(204);
    let bot = common::token(&app, "agent:bot", ActorKind::Agent, &["admin"]).await;
    app.post(format!("{API}/resources/products/actions/@force_delete"))
        .token(&bot)
        .json(json!({ "target_ids": ["2"] }))
        .await
        .assert_ok();
    assert_eq!(row(&app, &manual).await.0, "discarding");
}

#[laravel::test(app = app)]
async fn an_application_written_key_is_never_let_go_of(app: Application) {
    let disk = fx::fake_local(&app).await;
    products(&app).await;
    let admin = admin(&app).await;
    let (writer, bytes) = (disk.clone(), png(64));
    app.scope(async move || writer.put("backroom/products/app-written.png", bytes).await)
        .await
        .expect("written");
    set(&app, 1, "image", "backroom/products/app-written.png").await;
    let token = upload(&app, &admin, "products", "image", "a.png", &png(64)).await;
    patch(
        &app,
        &admin,
        "/resources/products/records/1",
        json!({ "image": { "upload": token } }),
    )
    .await
    .assert_ok();
    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM backroom_uploads WHERE status = 'discarding'"
        )
        .await,
        0
    );
    disk.assert_exists("backroom/products/app-written.png").await;
}

// --- Concurrent replacements ------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn concurrent_replacements_leave_one_key_attached(app: Application) {
    let _disk = fx::fake_local(&app).await;
    products(&app).await;
    let admin = admin(&app).await;
    let original = upload(&app, &admin, "products", "image", "o.png", &png(64)).await;
    patch(
        &app,
        &admin,
        "/resources/products/records/1",
        json!({ "image": { "upload": original } }),
    )
    .await
    .assert_ok();
    let (a, b) = (
        upload(&app, &admin, "products", "image", "a.png", &png(64)).await,
        upload(&app, &admin, "products", "image", "b.png", &png(64)).await,
    );
    let (first, second) = tokio::join!(
        patch(
            &app,
            &admin,
            "/resources/products/records/1",
            json!({ "image": { "upload": a } })
        ),
        patch(
            &app,
            &admin,
            "/resources/products/records/1",
            json!({ "image": { "upload": b } })
        ),
    );
    first.assert_ok();
    second.assert_ok();
    let held = cell(&app, "m17_products", 1, "image").await.expect("a key");
    let mut attached = 0;
    for token in [&original, &a, &b] {
        let (status, key, _) = row(&app, token).await;
        if key == held {
            assert_eq!(status, "attached", "the held key is never marked");
            attached += 1;
        } else {
            assert_eq!(status, "discarding", "every key let go of");
        }
    }
    assert_eq!(attached, 1);
}

// --- WriteBuilder::file ------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn write_builder_file_consumes_an_acting_upload(app: Application) {
    let _disk = fx::fake_local(&app).await;
    products(&app).await;
    let admin = Actor::human("user:1").roles(["admin"]);
    let written = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let acting = panel.acting_as(admin);
            let receipt = acting.upload("products", "image", "Typed.png", png(64)).await?;
            let product = fx::Product::find(1).await?.ok_or(BackroomError::NotFound)?;
            acting
                .update::<fx::Product>(&product)
                .file(fx::Product::image, &receipt)
                .send()
                .await
        })
        .await
        .expect("written");
    assert_eq!(written.data["image"]["name"], "Typed.png", "{}", written.data);
    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM backroom_uploads WHERE status = 'attached' AND record_key = '1'"
        )
        .await,
        1
    );
}

// --- The delta-only branch keeps the dependent checks' write scope -----------------------------------

#[laravel::test(app = app)]
async fn a_relation_hook_that_leaves_the_update_scope_rolls_back_the_file_change(app: Application) {
    let _disk = fx::fake_local(&app).await;
    supplier(&app, 1, "Acme").await;
    execute(&app, "INSERT INTO m17_tags (id, name) VALUES (14, 'Move')".to_owned()).await;
    let admin = admin(&app).await;
    let clerk = common::token(&app, "user:7", ActorKind::Human, &["clerk"]).await;
    let token = upload(&app, &admin, "suppliers", "contract", "Deal.pdf", &pdf()).await;
    patch(
        &app,
        &admin,
        "/resources/suppliers/records/1",
        json!({ "contract": { "upload": token } }),
    )
    .await
    .assert_ok();
    let key = cell(&app, "m17_suppliers", 1, "contract").await.expect("attached");
    let response = patch(
        &app,
        &clerk,
        "/resources/suppliers/records/1",
        json!({ "tags": { "add": [14] } }),
    )
    .await;
    assert_eq!(response.status(), 403, "{}", response.text());
    assert_eq!(
        cell(&app, "m17_suppliers", 1, "name").await.as_deref(),
        Some("Acme"),
        "rolled back"
    );
    assert_eq!(
        cell(&app, "m17_suppliers", 1, "contract").await,
        Some(key),
        "the file stays"
    );
    assert_eq!(row(&app, &token).await.0, "attached", "nothing let go of");
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM m17_supplier_tag").await,
        0,
        "the tag rolled back too"
    );
}

// --- Write replies bind file values on the unprojected row ---------------------------------------

#[laravel::test(app = app)]
async fn a_writer_who_cant_read_the_key_gets_the_complete_file_value(app: Application) {
    let _local = fx::fake_local(&app).await;
    let _public = app
        .scope(async || laravel::storage::fake("public"))
        .await
        .expect("the public disk is faked");
    products(&app).await;
    let editor = common::token(&app, "user:5", ActorKind::Human, &["editor"]).await;
    let token = upload(&app, &editor, "showcases", "image", "a.png", &png(64)).await;
    let response = patch(
        &app,
        &editor,
        "/resources/showcases/records/1",
        json!({ "image": { "upload": token } }),
    )
    .await;
    response.assert_ok();
    let body = response.json();
    assert!(body["data"].get("id").is_none(), "the key stays hidden: {body}");
    let image = &body["data"]["image"];
    assert_eq!(image["name"], "a.png", "{body}");
    assert_eq!(image["type"], "image/png", "{body}");
    assert_eq!(image["size"], 64, "{body}");
    assert!(
        image["version"].as_str().is_some_and(|version| !version.is_empty()),
        "{body}"
    );
    assert!(
        image["url"].as_str().is_some_and(|url| url.contains("/storage/")),
        "{body}"
    );
}

// --- An unversioned hard delete against an update that attaches a file --------------------------

/// The app on a scratch database, so two requests hold two connections.
async fn file_app() -> Application {
    let app = common::configure_scratch(fx::panel(|u| u).discover(module_path!())).create();
    app.command("migrate").await.assert_successful();
    app
}

#[laravel::test]
async fn an_unversioned_delete_waits_for_the_attaching_update_and_lets_go_of_its_file() {
    let app = file_app().await;
    let _disk = fx::fake_local(&app).await;
    supplier(&app, 1, "Acme").await;
    let admin = admin(&app).await;
    let token = upload(&app, &admin, "suppliers", "contract", "Deal.pdf", &pdf()).await;

    let released = Arc::new(std::sync::Mutex::new(None::<std::time::Instant>));
    let locked = Arc::new(std::sync::Mutex::new(None::<std::time::Instant>));
    let delete = Arc::new(std::sync::Mutex::new(None::<tokio::task::JoinHandle<u16>>));
    // The update lets go only after the delete's retry has reached its lock, so
    // the two always overlap (a fixed sleep alone could let the delete arrive after the commit).
    let retrying = Arc::new(tokio::sync::Notify::new());
    let (app2, admin2) = (app.clone(), admin.clone());
    let (released2, locked2, delete2) = (Arc::clone(&released), Arc::clone(&locked), Arc::clone(&delete));
    let retrying2 = Arc::clone(&retrying);
    let hold: WriteWork = Arc::new(move || {
        let (app, admin) = (app2.clone(), admin2.clone());
        let (released, locked, delete) = (Arc::clone(&released2), Arc::clone(&locked2), Arc::clone(&delete2));
        let retrying = Arc::clone(&retrying2);
        Box::pin(async move {
            // The delete starts while this update holds the row: its first attempt is busy, its
            // retry waits on the row lock until this update commits.
            let busy: WriteWork = Arc::new(|| Box::pin(async { Err(BackroomError::Busy) }));
            let reached = Arc::clone(&retrying);
            let at_retry: WriteWork = Arc::new(move || {
                let reached = Arc::clone(&reached);
                Box::pin(async move {
                    reached.notify_one();
                    Ok(())
                })
            });
            let mark: WriteWork = Arc::new(move || {
                let locked = Arc::clone(&locked);
                Box::pin(async move {
                    *locked.lock().expect("lock") = Some(std::time::Instant::now());
                    Ok(())
                })
            });
            let handle = tokio::spawn(async move {
                at_write_points(
                    vec![
                        (WritePoint::BeforeLock, busy),
                        (WritePoint::BeforeLock, at_retry),
                        (WritePoint::AfterLock, mark),
                    ],
                    app.delete(format!("{API}/resources/suppliers/records/1"))
                        .token(&admin)
                        .into_future(),
                )
                .await
                .status()
                .as_u16()
            });
            *delete.lock().expect("lock") = Some(handle);
            tokio::time::timeout(std::time::Duration::from_secs(10), retrying.notified())
                .await
                .expect("the delete's retry reached its lock while the update held the row");
            // Its next step is `lock_row`, which waits on this transaction.
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            *released.lock().expect("lock") = Some(std::time::Instant::now());
            Ok(())
        })
    });
    let response = at_write_point(
        WritePoint::AfterLock,
        hold,
        patch(
            &app,
            &admin,
            "/resources/suppliers/records/1",
            json!({ "contract": { "upload": token } }),
        ),
    )
    .await;
    response.assert_ok();
    let handle = delete.lock().expect("lock").take().expect("the delete started");
    assert_eq!(
        handle.await.expect("the delete ran"),
        204,
        "the busy attempt was retried"
    );
    let released = released.lock().expect("lock").expect("released");
    let locked = locked.lock().expect("lock").expect("the delete took the lock");
    assert!(
        locked > released,
        "the delete took the row only after the update let it go"
    );
    assert_eq!(
        row(&app, &token).await.0,
        "discarding",
        "the delete let go of the new file"
    );
    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM backroom_uploads WHERE resource = 'suppliers' AND record_key = '1' AND status = 'attached'"
        )
        .await,
        0
    );
}

/// A dry run checks an upload token without consuming it, and shows the file's metadata,
/// never its storage key.
#[laravel::test(app = app)]
async fn a_dry_run_reads_a_token_and_leaves_it_ready(app: Application) {
    let _disk = fx::fake_local(&app).await;
    products(&app).await;
    let admin = admin(&app).await;
    let token = upload(&app, &admin, "products", "image", "Red mug.png", &png(300)).await;
    let dry = patch(
        &app,
        &admin,
        "/resources/products/records/1/dry-run",
        json!({ "image": { "upload": token } }),
    )
    .await;
    dry.assert_ok();
    let change = &dry.json()["changes"][0];
    assert_eq!(change["field"], "image", "{}", dry.text());
    assert_eq!(
        change["after"],
        json!({ "name": "Red mug.png", "type": "image/png", "size": 300 })
    );
    let (status, key, _) = row(&app, &token).await;
    assert_eq!(status, "ready");
    assert!(!dry.text().contains(&key), "{}", dry.text());
    // The real call still takes it.
    patch(
        &app,
        &admin,
        "/resources/products/records/1",
        json!({ "image": { "upload": token } }),
    )
    .await
    .assert_ok();
    assert_eq!(row(&app, &token).await.0, "attached");
    // A lost token is the real call's `422`.
    let lost = patch(
        &app,
        &admin,
        "/resources/products/records/1/dry-run",
        json!({ "image": { "upload": token } }),
    )
    .await;
    lost.assert_status(422);
    assert!(lost.text().contains(LOST), "{}", lost.text());
}

#[path = "../../../backroom-contract/tests/support/openapi.rs"]
mod openapi;

#[laravel::test(app=app)]
async fn openapi_covers_an_ordered_upload(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let admin = admin(&app).await;
    let run = app
        .command("backroom:openapi --surface api --kind human --role admin")
        .await;
    run.assert_successful();
    let doc = openapi::Document::new(serde_json::from_str(run.output()).unwrap());
    doc.structure();
    let form = fx::upload_form("products", "image", "Red mug.png", &png(300));
    let media = form.0.split(';').next().unwrap();
    let input = json!({"resource":"products","field":"image","file":"Red mug.png"});
    let op = doc.request("POST", &format!("{API}/uploads"), &[], Some((media, &input)), false);
    let body = String::from_utf8_lossy(&form.1);
    let names = body
        .lines()
        .filter_map(|s| {
            s.strip_prefix("Content-Disposition: form-data; name=\"")?
                .split('"')
                .next()
        })
        .collect::<Vec<_>>();
    assert_eq!(
        op["requestBody"]["content"][media]["x-backroom-part-order"],
        json!(names)
    );
    let reply = fx::post(&app, &admin, form).await;
    reply.assert_status(201);
    doc.reply(op, 201, reply.header("content-type").unwrap(), reply.text().as_bytes());
}
