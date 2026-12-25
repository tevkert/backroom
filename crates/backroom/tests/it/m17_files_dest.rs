//! Destination fingerprints, stale destinations and renamed
//! prefixes. Local roots resolve through their deepest existing ancestor; a disk name remapped to
//! another root, or a field whose directory changed, fails the next boot while live rows point
//! at the old place, unless `allow_stale_destinations()`.

use std::path::PathBuf;

use backroom::prelude::*;
use laravel::config::filesystems::{DiskConfig, LocalDisk};
use laravel::foundation::ApplicationBuilder;
use laravel::model::model;
use laravel::testing::prelude::*;

use crate::common;

#[model(table = "m17_products")]
#[derive(Admin)]
pub struct Product {
    pub id: i64,
    pub name: String,
    pub status: String,
    pub image: Option<String>,
    pub manual: Option<String>,
    pub sheet: String,
}

thread_local! {
    static DIRECTORY: std::cell::RefCell<&'static str> = const { std::cell::RefCell::new("manuals") };
}

#[backroom::resource]
impl ModelResource for Product {
    fn fields(f: &mut Fields<Self>) {
        f.remove(Product::image);
        f.remove(Product::sheet);
        f.field(Product::manual)
            .file(Accept::PDF)
            .disk("media")
            .directory(DIRECTORY.with_borrow(|directory| *directory));
    }
}

fn panel(allow_stale: bool) -> BackroomPanel {
    BackroomPanel::new("m17")
        .admin_roles(["admin"])
        .discover(module_path!())
        .uploads(move |u| if allow_stale { u.allow_stale_destinations() } else { u })
}

/// The app on `database` with the disk `media` at `root`.
fn application(database: &str, root: PathBuf, allow_stale: bool) -> ApplicationBuilder {
    common::configure_on(panel(allow_stale), database).with_config(move |config, _| {
        config
            .filesystems
            .disks
            .insert("media".to_owned(), DiskConfig::Local(LocalDisk::new(root)));
    })
}

async fn destination(app: &Application) -> String {
    app.resolve::<backroom::PanelRegistry>()
        .await
        .default_panel()
        .clone()
        .file_destination("media")
        .expect("media has a fingerprint")
}

/// Seeds a live ledger row of `products.manual`.
async fn seed(app: &Application, n: u32, destination: &str, status: &str, parent: &str) {
    let sql = format!(
        "INSERT INTO backroom_uploads (id, token_hash, actor_kind, actor_id, resource, target, disk, destination, \
         object_key, parent, object_hash, client_name, content_type, size, status, tombstone, claim, record_key, \
         created_at, deadline) VALUES ('row-{n}', 'token-{n}', 'human', 'user:1', 'products', 'manual', 'media', \
         '{destination}', '{parent}/object-{n}.pdf', '{parent}', 'hash-{n}', 'manual.pdf', 'application/pdf', 10, \
         '{status}', false, 0, NULL, '2026-12-05 10:00:00', '2026-12-06 10:00:00')"
    );
    app.scope(async move || {
        laravel::db::default_connection()?
            .query(laravel::db::AssertSqlSafe(sql))
            .statement()
            .await
    })
    .await
    .expect("seeded");
}

#[laravel::test]
async fn local_fingerprints_resolve_symlinks_and_roots_that_dont_exist_yet() {
    let dir = tempfile::tempdir().expect("tempdir");
    let real = dir.path().join("real");
    std::fs::create_dir(&real).expect("real dir");
    std::os::unix::fs::symlink(&real, dir.path().join("link")).expect("symlink");
    let canonical = real.canonicalize().expect("canonical");

    let db = common::scratch().leave();
    let app = application(&db, dir.path().join("link/files"), false).create();
    app.boot().await.expect("boots");
    let expected = backroom::files::fingerprint(&format!("local\n{}", canonical.join("files").display()));
    assert_eq!(
        destination(&app).await,
        expected,
        "a symlinked root has the target's fingerprint"
    );

    let fresh = application(&db, dir.path().join("nowhere/./deeper"), false).create();
    fresh.boot().await.expect("a root that doesn't exist yet boots");
    let root = dir.path().canonicalize().expect("canonical").join("nowhere/deeper");
    assert_eq!(
        destination(&fresh).await,
        backroom::files::fingerprint(&format!("local\n{}", root.display()))
    );
}

#[laravel::test]
async fn a_disk_remapped_to_another_root_fails_the_next_boot_unless_stale_is_allowed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = common::scratch().leave();
    let first = application(&db, dir.path().join("a"), false).create();
    first.command("migrate").await.assert_successful();
    let old = destination(&first).await;
    seed(&first, 1, &old, "attached", "backroom/manuals").await;
    seed(&first, 2, &old, "attached", "backroom/manuals").await;
    seed(&first, 3, &old, "ready", "backroom/manuals").await;
    // Rows that are no longer live never count.
    seed(&first, 4, &old, "discarding", "backroom/manuals").await;

    let error = application(&db, dir.path().join("b"), false)
        .create()
        .boot()
        .await
        .expect_err("the second boot fails")
        .to_string();
    assert!(
        error.contains(&format!(
            "disk `media` was bound to fingerprint {old}; 2 attached, 1 ready files point there"
        )),
        "{error}"
    );
    assert!(error.contains("allow_stale_destinations()"), "{error}");

    application(&db, dir.path().join("b"), true)
        .create()
        .boot()
        .await
        .expect("allow_stale_destinations() boots");
}

#[laravel::test]
async fn a_renamed_directory_fails_boot_with_its_old_prefix() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = common::scratch().leave();
    let root = dir.path().join("a");
    let first = application(&db, root.clone(), false).create();
    first.command("migrate").await.assert_successful();
    let current = destination(&first).await;
    seed(&first, 1, &current, "attached", "backroom/manuals").await;
    seed(&first, 2, &current, "writing", "backroom/manuals").await;

    DIRECTORY.with_borrow_mut(|directory| *directory = "docs");
    let error = application(&db, root.clone(), false)
        .create()
        .boot()
        .await
        .expect_err("a renamed prefix fails boot")
        .to_string();
    assert!(
        error.contains("file field `products.manual` has 2 live files under the old prefix `backroom/manuals/`"),
        "{error}"
    );
    application(&db, root, true)
        .create()
        .boot()
        .await
        .expect("allow_stale_destinations() covers renamed prefixes");
}

// --- A renamed namespace stays managed -------------------------------------------------------------

/// The app on `database` with the namespace renamed to `files`, stale rows allowed, and the
/// product 1 as the record section `mug` of the page `desk`.
fn renamed(database: &str, root: PathBuf) -> ApplicationBuilder {
    let panel = BackroomPanel::new("m17")
        .admin_roles(["admin"])
        .discover(module_path!())
        .uploads(|u| u.namespace("files").allow_stale_destinations())
        .page(Page::new("desk", "Desk").record::<Product>(1).section_id("mug"));
    common::configure_on(panel, database).with_config(move |config, _| {
        config
            .filesystems
            .disks
            .insert("media".to_owned(), DiskConfig::Local(LocalDisk::new(root)));
    })
}

async fn statement(app: &Application, sql: String) {
    app.scope(async move || {
        laravel::db::default_connection()?
            .query(laravel::db::AssertSqlSafe(sql))
            .statement()
            .await
    })
    .await
    .expect("statement");
}

#[laravel::test]
async fn a_key_under_a_renamed_namespace_stays_managed_and_is_404() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = common::scratch().leave();
    let root = dir.path().join("media");
    let first = application(&db, root.clone(), false).create();
    first.command("migrate").await.assert_successful();
    let current = destination(&first).await;
    seed(&first, 1, &current, "attached", "backroom/manuals").await;
    let key = "backroom/manuals/object-1.pdf";
    std::fs::create_dir_all(root.join("backroom/manuals")).expect("dirs");
    std::fs::write(root.join(key), b"%PDF-1.7 secret").expect("object");
    statement(&first, "UPDATE backroom_uploads SET record_key = '1'".to_owned()).await;
    statement(
        &first,
        format!(
            "INSERT INTO m17_products (id, name, status, manual) VALUES (1, 'Mug', 'active', '{key}'), \
             (2, 'Copy', 'active', '{key}')"
        ),
    )
    .await;

    let app = renamed(&db, root).create();
    app.boot().await.expect("allow_stale_destinations() boots");
    let admin = common::token(&app, "user:1", backroom::ActorKind::Human, &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    for id in [1, 2] {
        let response = app
            .get(format!("/api/admin/v2/resources/products/records/{id}/files/manual"))
            .token(&admin)
            .await;
        assert_eq!(response.status(), 404, "record {id}: {}", response.text());
        let read = app
            .get(format!("/api/admin/v2/resources/products/records/{id}"))
            .token(&admin)
            .await;
        read.assert_ok();
        assert_eq!(
            read.json()["data"]["manual"]["name"],
            "Manual",
            "record {id}: the placeholder, not an unmanaged name: {}",
            read.text()
        );
        let result = common::mcp_call(
            &app,
            &admin_agent,
            "products_file",
            serde_json::json!({ "id": id, "field": "manual" }),
        )
        .await;
        assert_eq!(result["error"]["code"], "not_found", "record {id}: {result}");
    }
    let response = app
        .get("/api/admin/v2/pages/desk/sections/mug/files/manual")
        .token(&admin)
        .await;
    assert_eq!(response.status(), 404, "the section route: {}", response.text());
}

// --- Consumption waits for the stale check; stale rows stay untouched ----------------------------

async fn upload_manual(app: &Application, admin: &str) -> String {
    let response = crate::m17_files_fixtures::post(
        app,
        admin,
        crate::m17_files_fixtures::upload_form("products", "manual", "m.pdf", &crate::m17_files_fixtures::pdf()),
    )
    .await;
    response.assert_status(201);
    response.json()["upload"].as_str().unwrap_or_default().to_owned()
}

#[laravel::test]
async fn a_write_with_a_token_waits_for_the_stale_check() {
    DIRECTORY.with_borrow_mut(|directory| *directory = "manuals");
    let dir = tempfile::tempdir().expect("tempdir");
    let db = common::scratch().leave();
    let root = dir.path().join("media");
    let first = application(&db, root.clone(), false).create();
    first.command("migrate").await.assert_successful();
    let admin = common::token(&first, "user:1", backroom::ActorKind::Human, &["admin"]).await;
    let token = upload_manual(&first, &admin).await;
    statement(
        &first,
        "INSERT INTO m17_products (id, name, status) VALUES (1, 'Mug', 'active')".to_owned(),
    )
    .await;
    // The ledger can't be read any more: the next process boots without its stale check.
    statement(
        &first,
        "ALTER TABLE backroom_uploads RENAME COLUMN parent TO parent_was".to_owned(),
    )
    .await;

    let app = application(&db, root, false).create();
    app.boot().await.expect("an unreadable ledger doesn't fail boot");
    let admin = common::token(&app, "user:1", backroom::ActorKind::Human, &["admin"]).await;
    let response = app
        .patch("/api/admin/v2/resources/products/records/1")
        .token(&admin)
        .json(serde_json::json!({ "manual": { "upload": token } }))
        .await;
    assert_eq!(response.status(), 503, "{}", response.text());
    assert_eq!(response.json()["error"]["code"], "unavailable", "{}", response.text());
}

#[laravel::test]
async fn a_stale_row_under_an_old_prefix_is_never_let_go_of_nor_described() {
    use sha2::Digest as _;
    DIRECTORY.with_borrow_mut(|directory| *directory = "manuals");
    let dir = tempfile::tempdir().expect("tempdir");
    let db = common::scratch().leave();
    let root = dir.path().join("media");
    let first = application(&db, root.clone(), false).create();
    first.command("migrate").await.assert_successful();
    let current = destination(&first).await;
    seed(&first, 1, &current, "attached", "backroom/manuals").await;
    let key = "backroom/manuals/object-1.pdf";
    let hash = hex::encode(sha2::Sha256::digest(format!("media\n{current}\n{key}").as_bytes()));
    statement(
        &first,
        format!("UPDATE backroom_uploads SET record_key = '1', object_hash = '{hash}' WHERE id = 'row-1'"),
    )
    .await;
    statement(
        &first,
        format!("INSERT INTO m17_products (id, name, status, manual) VALUES (1, 'Mug', 'active', '{key}')"),
    )
    .await;

    DIRECTORY.with_borrow_mut(|directory| *directory = "docs");
    let app = application(&db, root, true).create();
    app.boot().await.expect("allow_stale_destinations() boots");
    let admin = common::token(&app, "user:1", backroom::ActorKind::Human, &["admin"]).await;
    let token = upload_manual(&app, &admin).await;
    app.patch("/api/admin/v2/resources/products/records/1")
        .token(&admin)
        .json(serde_json::json!({ "manual": { "upload": token } }))
        .await
        .assert_ok();
    let status: Option<String> = app
        .scope(async || {
            laravel::db::table("backroom_uploads")
                .filter(laravel::db::col("id").eq("row-1"))
                .value::<String>("status")
                .await
        })
        .await
        .expect("status");
    assert_eq!(status.as_deref(), Some("attached"), "the stale row stays untouched");
    let before: Option<serde_json::Value> = app
        .scope(async || {
            laravel::db::table("backroom_audit_logs")
                .filter(laravel::db::col("event").eq("resource.updated"))
                .value::<serde_json::Value>("before")
                .await
        })
        .await
        .expect("audit");
    let before = before.unwrap_or_default();
    assert_eq!(
        before["manual"],
        serde_json::json!({ "name": "Manual", "type": "application/octet-stream", "size": null }),
        "a stale row describes nothing: {before}"
    );
    DIRECTORY.with_borrow_mut(|directory| *directory = "manuals");
}
