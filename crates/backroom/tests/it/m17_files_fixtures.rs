//! File fixtures, shared by the upload, sweep and serve tests: a product resource with file
//! fields on laravel's default `local` disk (faked per test), a multipart form builder, the
//! file signatures, and ledger helpers. Discover with `.discover(m17_files_fixtures::MODULE)`.

use backroom::prelude::*;
use laravel::model::model;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

use crate::common;

/// This module's path, for `.discover(..)`.
pub const MODULE: &str = module_path!();

/// The bearer API mount.
pub const API: &str = "/api/admin/v2";

#[model(table = "m17_products")]
#[derive(Admin)]
pub struct Product {
    pub id: i64,
    pub name: String,
    pub status: String,
    pub image: Option<String>,
    pub manual: Option<String>,
    pub sheet: String,
    pub deleted_at: Option<laravel::time::Timestamp>,
}

#[backroom::resource]
impl ModelResource for Product {
    fn options(o: &mut Options<Self>) {
        o.duplicate();
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Product::id);
        f.field(Product::name);
        f.field(Product::status);
        f.field(Product::image).image().directory("products").max_size(25 * MiB);
        f.field(Product::manual)
            .file([Accept::PDF, Accept::text(["csv"])])
            .directory("manuals")
            .human_only();
        f.field(Product::sheet)
            .file(Accept::PDF)
            .max_size(4 * KiB)
            .read_roles(["admin"]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["editor"], Ops::GET | Ops::UPDATE).scope(
            ["ops"],
            Ops::LIST | Ops::GET,
            field(Product::status).eq("active"),
        )
    }
}

/// The panel: the common test panel (with its session resolver) plus this module's resources,
/// with `configure` applied to the upload settings.
pub fn panel(configure: impl FnOnce(backroom::files::Uploads) -> backroom::files::Uploads) -> BackroomPanel {
    common::panel().discover(MODULE).uploads(configure)
}

/// The test application with agents limited to 1 upload at a time and 3,000 bytes an hour.
pub fn app() -> Application {
    common::configure_with(panel(|u| u.per_actor(2).agents_per_hour(3000))).create()
}

/// Fakes laravel's default `local` disk for `app` (before any disk is resolved).
pub async fn fake_local(app: &Application) -> laravel::storage::FakeDisk {
    app.scope(async || laravel::storage::fake("local"))
        .await
        .expect("the local disk is faked")
}

/// One part of a multipart form.
pub enum Part<'a> {
    /// A text part.
    Text(&'a str, &'a str),
    /// A file part: name, file name, bytes.
    File(&'a str, &'a str, &'a [u8]),
}

/// The boundary of the forms [`form`] builds.
pub const BOUNDARY: &str = "m17-boundary-7d1f0c";

/// A `multipart/form-data` body of `parts`, in order, and its content type.
pub fn form(parts: &[Part<'_>]) -> (String, Vec<u8>) {
    let mut body = Vec::new();
    for part in parts {
        body.extend_from_slice(format!("--{BOUNDARY}\r\n").as_bytes());
        match part {
            Part::Text(name, value) => {
                body.extend_from_slice(
                    format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes(),
                );
            }
            Part::File(name, file_name, bytes) => {
                body.extend_from_slice(
                    format!(
                        "Content-Disposition: form-data; name=\"{name}\"; filename=\"{file_name}\"\r\n\
                         Content-Type: application/octet-stream\r\n\r\n"
                    )
                    .as_bytes(),
                );
                body.extend_from_slice(bytes);
                body.extend_from_slice(b"\r\n");
            }
        }
    }
    body.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={BOUNDARY}"), body)
}

/// The usual form: `resource`, `field`, then the file.
pub fn upload_form(resource: &str, field: &str, name: &str, bytes: &[u8]) -> (String, Vec<u8>) {
    form(&[
        Part::Text("resource", resource),
        Part::Text("field", field),
        Part::File("file", name, bytes),
    ])
}

/// Posts `form` to the bearer mount's upload route as `token`.
pub async fn post(app: &Application, token: &str, (content_type, body): (String, Vec<u8>)) -> TestResponse {
    app.post(format!("{API}/uploads"))
        .token(token)
        .header("content-type", content_type)
        .body(body)
        .await
}

/// `bytes` padded with zeros to `len`.
fn padded(head: &[u8], len: usize) -> Vec<u8> {
    let mut bytes = head.to_vec();
    bytes.resize(len.max(head.len()), 0);
    bytes
}

/// A PNG (by signature) of `len` bytes.
pub fn png(len: usize) -> Vec<u8> {
    padded(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR", len)
}

/// A JPEG (by signature).
pub fn jpeg() -> Vec<u8> {
    padded(b"\xff\xd8\xff\xe0\0\x10JFIF\0", 512)
}

/// A GIF (by signature).
pub fn gif() -> Vec<u8> {
    padded(b"GIF89a\x01\0\x01\0", 512)
}

/// A WebP (by signature).
pub fn webp() -> Vec<u8> {
    padded(b"RIFF\x24\0\0\0WEBPVP8 ", 512)
}

/// A PDF (by signature).
pub fn pdf() -> Vec<u8> {
    let mut bytes = b"%PDF-1.7\n".to_vec();
    bytes.extend(std::iter::repeat_n(b'%', 600));
    bytes
}

/// The ledger's rows as `(status, disk, destination, object_key, resource, target)`.
pub async fn ledger(app: &Application) -> Vec<(String, String, String, String, String, String)> {
    app.scope(async || {
        laravel::db::table("backroom_uploads")
            .select([
                laravel::db::col("status"),
                laravel::db::col("disk"),
                laravel::db::col("destination"),
                laravel::db::col("object_key"),
                laravel::db::col("resource"),
                laravel::db::col("target"),
            ])
            .get::<(String, String, String, String, String, String)>()
            .await
    })
    .await
    .expect("ledger rows")
}

/// Runs `sql` (a test's direct write). An `INSERT INTO t (id, …)` with explicit ids then moves
/// PostgreSQL's sequence past them.
pub async fn execute(app: &Application, sql: String) {
    let keyed = sql
        .strip_prefix("INSERT INTO ")
        .and_then(|rest| rest.split_once(" (id,"))
        .map(|(table, _)| table.to_owned());
    app.scope(async move || {
        laravel::db::default_connection()?
            .query(laravel::db::AssertSqlSafe(sql))
            .statement()
            .await?;
        match keyed {
            Some(table) => crate::common::sync_ids(&[table.as_str()]).await,
            None => Ok(()),
        }
    })
    .await
    .expect("statement");
}

/// A ledger row a test seeds directly.
#[derive(Clone, Debug)]
pub struct Seed {
    pub id: String,
    pub status: &'static str,
    pub key: String,
    pub destination: String,
    pub target: &'static str,
    pub parent: String,
    pub deadline: laravel::time::Timestamp,
    pub tombstone: bool,
    pub claim: i64,
    pub claimed_at: Option<laravel::time::Timestamp>,
    pub purge_after: Option<laravel::time::Timestamp>,
    pub record_key: Option<String>,
}

impl Seed {
    /// A row of `products.image` on `local` (with `destination`), key `backroom/products/<id>.png`.
    pub fn new(id: &str, status: &'static str, destination: &str, deadline: laravel::time::Timestamp) -> Self {
        Self {
            id: id.to_owned(),
            status,
            key: format!("backroom/products/{id}.png"),
            destination: destination.to_owned(),
            target: "image",
            parent: "backroom/products".to_owned(),
            deadline,
            tombstone: false,
            claim: 0,
            claimed_at: None,
            purge_after: None,
            record_key: None,
        }
    }
}

/// Inserts `seed` into the ledger.
pub async fn seed(app: &Application, seed: Seed) {
    app.scope(async move || {
        laravel::db::table("backroom_uploads")
            .insert(laravel::db::values! {
                id: seed.id.clone(),
                token_hash: format!("token-{}", seed.id),
                actor_kind: "human",
                actor_id: "user:1",
                resource: "products",
                target: seed.target,
                disk: "local",
                destination: seed.destination.clone(),
                object_key: seed.key.clone(),
                parent: seed.parent.clone(),
                object_hash: format!("hash-{}", seed.id),
                client_name: "Photo.png",
                content_type: "image/png",
                size: 64_i64,
                status: seed.status,
                tombstone: seed.tombstone,
                claim: seed.claim,
                record_key: seed.record_key.clone(),
                created_at: seed.deadline,
                deadline: seed.deadline,
                purge_after: seed.purge_after,
                claimed_at: seed.claimed_at,
            })
            .await
    })
    .await
    .expect("seeded");
}

/// The `local` disk's destination fingerprint.
pub async fn local_destination(app: &Application) -> String {
    app.resolve::<backroom::PanelRegistry>()
        .await
        .default_panel()
        .clone()
        .file_destination("local")
        .expect("local has a fingerprint")
}

/// One text column of ledger row `id` (`None` when the row is gone).
pub async fn column(app: &Application, id: &str, column: &'static str) -> Option<String> {
    let id = id.to_owned();
    app.scope(async move || {
        laravel::db::table("backroom_uploads")
            .filter(laravel::db::col("id").eq(id))
            .value::<String>(column)
            .await
    })
    .await
    .expect("column")
}
/// Products 1 (active) and 2 (inactive).
pub async fn products(app: &Application) {
    execute(
        app,
        "INSERT INTO m17_products (id, name, status, sheet) VALUES (1, 'Mug', 'active', ''), \
         (2, 'Old mug', 'inactive', '')"
            .to_owned(),
    )
    .await;
}

/// Uploads `bytes` as `name` to `field` and attaches it to product `id` (the file bookkeeping,
/// done by hand): the key.
pub async fn attach(app: &Application, admin: &str, id: i64, field: &str, name: &str, bytes: &[u8]) -> String {
    let response = post(app, admin, upload_form("products", field, name, bytes)).await;
    response.assert_status(201);
    let token = response.json()["upload"].as_str().unwrap_or_default().to_owned();
    let key: String = {
        let hash = token_hash(&token);
        app.scope(async move || {
            laravel::db::table("backroom_uploads")
                .filter(laravel::db::col("token_hash").eq(hash))
                .value::<String>("object_key")
                .await
        })
        .await
        .expect("key")
        .expect("a row")
    };
    execute(
        app,
        format!("UPDATE backroom_uploads SET status = 'attached', record_key = '{id}' WHERE object_key = '{key}'"),
    )
    .await;
    set(app, id, field, &key).await;
    key
}

pub fn token_hash(token: &str) -> String {
    use sha2::Digest as _;
    hex::encode(sha2::Sha256::digest(token.as_bytes()))
}

/// Writes `key` into product `id`'s `field` (application code writing a column).
pub async fn set(app: &Application, id: i64, field: &str, key: &str) {
    let key = key.replace('\'', "''");
    execute(
        app,
        format!("UPDATE m17_products SET {field} = '{key}' WHERE id = {id}"),
    )
    .await;
}
