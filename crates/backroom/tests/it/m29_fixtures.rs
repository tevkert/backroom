//! Upload and artifact fixtures: a resource whose actions take files and
//! produce artifacts, a stored-zip builder, and ledger helpers. Discover with
//! `.discover(m29_fixtures::MODULE)`.

use backroom::prelude::*;
use laravel::db::col;
use laravel::model::{create, model};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common;

/// This module's path, for `.discover(..)`.
pub const MODULE: &str = module_path!();

/// The bearer API mount.
pub const API: &str = "/api/admin/v2";

#[model(table = "m28b_jobs")]
#[derive(Admin)]
pub struct Item {
    pub id: i64,
    pub title: String,
    pub mode: Option<String>,
}

#[backroom::resource]
impl ModelResource for Item {
    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk"], Ops::READ | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![
            import,
            import_failing,
            import_gated,
            attach_docs,
            export,
            export_twice,
            export_later,
            export_gated,
            export_quietly,
            export_empty,
            import_held,
            import_described
        ]
    }
}

/// A price list: a CSV or a ZIP.
pub fn price_list() -> ActionUpload {
    ActionUpload::new([Accept::ZIP, Accept::XLSX, Accept::text(["csv"])]).max_size(MiB)
}

/// Reads the file and names what it read.
#[backroom::action(mutating, roles("admin", "clerk"), standalone(Item), uploads(file = price_list()))]
async fn import(
    ctx: &AdminContext,
    #[input] file: Upload,
    #[input] note: Option<String>,
) -> backroom::Result<ActionResponse> {
    let bytes = file.bytes(ctx).await?;
    let title = format!(
        "imported {} ({} bytes, {})",
        file.name(),
        bytes.len(),
        file.content_type()
    );
    create!(Item {
        title: title.clone(),
        mode: note
    })
    .await?;
    Ok(ActionResponse::message(title))
}

/// Writes, reads the file, then fails: the work rolls back and the token returns.
#[backroom::action(mutating, roles("admin", "clerk"), standalone(Item), uploads(file = price_list()))]
async fn import_failing(ctx: &AdminContext, #[input] file: Upload) -> backroom::Result<ActionResponse> {
    let _ = file.bytes(ctx).await?;
    create!(Item {
        title: "half-imported",
        mode: None::<String>
    })
    .await?;
    Err(BackroomError::invalid_field("file", "The price list has no prices."))
}

/// The same import, once an admin approves.
#[backroom::action(
    mutating,
    roles("admin", "clerk"),
    standalone(Item),
    approval(by("admin")),
    uploads(file = price_list())
)]
async fn import_gated(ctx: &AdminContext, #[input] file: Upload) -> backroom::Result<ActionResponse> {
    let bytes = file.bytes(ctx).await?;
    Ok(ActionResponse::message(format!(
        "approved import of {} bytes",
        bytes.len()
    )))
}

/// Queued: up to three PDFs.
#[backroom::action(
    mutating,
    roles("admin", "clerk"),
    standalone(Item),
    queued,
    uploads(docs = ActionUpload::new(Accept::PDF).max_files(3))
)]
async fn attach_docs(ctx: &AdminContext, #[input] docs: Vec<Upload>) -> backroom::Result<ActionResponse> {
    let mut total = 0;
    for doc in &docs {
        let mut file = doc.temp_file(ctx).await?;
        let mut read = Vec::new();
        std::io::Read::read_to_end(&mut file, &mut read).map_err(|error| BackroomError::Internal(error.to_string()))?;
        total += read.len();
    }
    Ok(ActionResponse::message(format!(
        "attached {} documents ({total} bytes)",
        docs.len()
    )))
}

/// `import_held`'s gate: the body says it entered, then waits to be let go.
pub struct Gate {
    pub entered: tokio::sync::Notify,
    pub release: tokio::sync::Notify,
}

/// The one gate (tests that use it run on their own scratch database, one at a time per process).
pub static GATE: std::sync::LazyLock<Gate> = std::sync::LazyLock::new(|| Gate {
    entered: tokio::sync::Notify::new(),
    release: tokio::sync::Notify::new(),
});

/// Reads its file, then holds its transaction open until the test lets it go.
#[backroom::action(mutating, roles("admin", "clerk"), standalone(Item), uploads(file = price_list()))]
async fn import_held(ctx: &AdminContext, #[input] file: Upload) -> backroom::Result<ActionResponse> {
    let bytes = file.bytes(ctx).await?;
    GATE.entered.notify_one();
    GATE.release.notified().await;
    Ok(ActionResponse::message(format!("held import of {} bytes", bytes.len())))
}

/// The report every export stages.
pub const REPORT: &[u8] = b"sku,price\nA-1,12.50\n";

/// Stages a CSV artifact.
#[backroom::action(read_only, roles("admin", "clerk"), standalone(Item))]
async fn export(ctx: &AdminContext) -> backroom::Result<ActionResponse> {
    let staged = ctx.stage_artifact("prices.csv", "text/csv", REPORT.to_vec()).await?;
    Ok(ActionResponse::message("Report ready").artifact(staged))
}

/// A download and an artifact: a bad response.
#[backroom::action(read_only, roles("admin"), standalone(Item))]
async fn export_twice(ctx: &AdminContext) -> backroom::Result<ActionResponse> {
    let staged = ctx.stage_artifact("prices.csv", "text/csv", REPORT.to_vec()).await?;
    Ok(ActionResponse::message("Two")
        .download("prices.csv", "https://example.com/prices.csv")
        .artifact(staged))
}

/// Queued export.
#[backroom::action(read_only, roles("admin", "clerk"), standalone(Item), queued)]
async fn export_later(ctx: &AdminContext) -> backroom::Result<ActionResponse> {
    let staged = ctx.stage_artifact("later.csv", "text/csv", REPORT.to_vec()).await?;
    Ok(ActionResponse::message("Report ready").artifact(staged))
}

/// Export after approval.
#[backroom::action(read_only, roles("admin", "clerk"), standalone(Item), approval(by("admin")))]
async fn export_gated(ctx: &AdminContext) -> backroom::Result<ActionResponse> {
    let staged = ctx.stage_artifact("gated.csv", "text/csv", REPORT.to_vec()).await?;
    Ok(ActionResponse::message("Report ready").artifact(staged))
}

/// A message without an artifact (the baseline).
#[backroom::action(read_only, roles("admin", "clerk"), standalone(Item))]
async fn export_quietly() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Nothing to download"))
}

/// Stages an empty artifact (a report with nothing in it is still a file).
#[backroom::action(read_only, roles("admin", "clerk"), standalone(Item))]
async fn export_empty(ctx: &AdminContext) -> backroom::Result<ActionResponse> {
    let staged = ctx.stage_artifact("empty.csv", "text/csv", Vec::new()).await?;
    Ok(ActionResponse::message("Report ready").artifact(staged))
}

/// An input struct whose file field has the author's own description.
#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct DescribedInput {
    /// The supplier's price list.
    pub file: Upload,
}

/// Names the file it got.
#[backroom::action(mutating, roles("admin"), standalone(Item), uploads(file = price_list()))]
async fn import_described(input: DescribedInput) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(input.file.name().to_owned()))
}

/// The panel with this module's resource.
pub fn panel(configure: impl FnOnce(backroom::files::Uploads) -> backroom::files::Uploads) -> BackroomPanel {
    common::panel().discover(MODULE).uploads(configure)
}

/// The test application.
pub fn app() -> Application {
    common::configure_with(panel(|u| u)).create()
}

/// Fakes laravel's default `local` disk for `app`.
pub async fn fake_local(app: &Application) -> laravel::storage::FakeDisk {
    app.scope(async || laravel::storage::fake("local"))
        .await
        .expect("the local disk is faked")
}

/// An admin's bearer token (`user:1`).
pub async fn admin(app: &Application) -> String {
    common::token(app, "user:1", ActorKind::Human, &["admin"]).await
}

/// A second admin (`user:2`), to decide `user:1`'s requests.
pub async fn approver(app: &Application) -> String {
    common::token(app, "user:2", ActorKind::Human, &["admin"]).await
}

/// A clerk agent.
pub async fn clerk(app: &Application) -> String {
    common::token(app, "agent:clerk", ActorKind::Agent, &["clerk"]).await
}

/// Uploads `bytes` as `name` to `@action.input` of `items`.
pub async fn upload(app: &Application, token: &str, target: &str, name: &str, bytes: &[u8]) -> TestResponse {
    crate::m17_files_fixtures::post(
        app,
        token,
        crate::m17_files_fixtures::upload_form("items", target, name, bytes),
    )
    .await
}

/// Uploads and returns the token (asserting `201`).
pub async fn token_for(app: &Application, token: &str, target: &str, name: &str, bytes: &[u8]) -> String {
    let response = upload(app, token, target, name, bytes).await;
    response.assert_status(201);
    response.json()["upload"].as_str().expect("a token").to_owned()
}

/// Runs `action` of `items` with `input`.
pub async fn run(app: &Application, token: &str, action: &str, input: Value) -> TestResponse {
    app.post(format!("{API}/resources/items/actions/{action}"))
        .token(token)
        .json(json!({ "input": input }))
        .await
}

/// The ledger rows of `purpose` as `(status, target, record_key)`.
pub async fn rows(app: &Application, purpose: &'static str) -> Vec<(String, String, Option<String>)> {
    app.scope(async move || {
        laravel::db::table("backroom_uploads")
            .select([col("status"), col("target"), col("record_key")])
            .filter(col("purpose").eq(purpose))
            .order_by(col("created_at").asc())
            .get::<(String, String, Option<String>)>()
            .await
    })
    .await
    .expect("ledger rows")
}

/// The statuses of the `action_input` rows.
pub async fn input_statuses(app: &Application) -> Vec<String> {
    rows(app, "action_input")
        .await
        .into_iter()
        .map(|(status, ..)| status)
        .collect()
}

/// The number of `attached` action input rows (every lifecycle test ends at zero).
pub async fn attached_inputs(app: &Application) -> i64 {
    common::count(
        app,
        "SELECT COUNT(*) FROM backroom_uploads WHERE purpose = 'action_input' AND status = 'attached'",
    )
    .await
}

/// Item titles, in insertion order.
pub async fn titles(app: &Application) -> Vec<String> {
    app.scope(async || {
        laravel::db::table("m28b_jobs")
            .select([col("title")])
            .order_by(col("id").asc())
            .get::<(String,)>()
            .await
    })
    .await
    .expect("titles")
    .into_iter()
    .map(|(title,)| title)
    .collect()
}

/// An item, for actions that need a record.
pub async fn item(app: &Application) -> i64 {
    app.scope(async || {
        Ok::<_, laravel::Error>(
            create!(Item {
                title: "seed",
                mode: None::<String>
            })
            .await?
            .id,
        )
    })
    .await
    .expect("an item")
}

// --- zip ---------------------------------------------------------------------------------------------

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// A stored (uncompressed) zip of `entries`, with an EOCD `comment`.
pub fn zip_with_comment(entries: &[(&str, &[u8])], comment: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut directory = Vec::new();
    for (name, data) in entries {
        let offset = u32::try_from(out.len()).expect("small");
        let crc = crc32(data);
        let size = u32::try_from(data.len()).expect("small");
        let name_len = u16::try_from(name.len()).expect("short");
        out.extend_from_slice(b"PK\x03\x04");
        out.extend_from_slice(&20_u16.to_le_bytes()); // version
        out.extend_from_slice(&0_u16.to_le_bytes()); // flags
        out.extend_from_slice(&0_u16.to_le_bytes()); // stored
        out.extend_from_slice(&[0, 0, 0x21, 0]); // time, date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);

        directory.extend_from_slice(b"PK\x01\x02");
        directory.extend_from_slice(&20_u16.to_le_bytes()); // made by
        directory.extend_from_slice(&20_u16.to_le_bytes()); // needed
        directory.extend_from_slice(&0_u16.to_le_bytes());
        directory.extend_from_slice(&0_u16.to_le_bytes());
        directory.extend_from_slice(&[0, 0, 0x21, 0]);
        directory.extend_from_slice(&crc.to_le_bytes());
        directory.extend_from_slice(&size.to_le_bytes());
        directory.extend_from_slice(&size.to_le_bytes());
        directory.extend_from_slice(&name_len.to_le_bytes());
        directory.extend_from_slice(&0_u16.to_le_bytes()); // extra
        directory.extend_from_slice(&0_u16.to_le_bytes()); // comment
        directory.extend_from_slice(&0_u16.to_le_bytes()); // disk
        directory.extend_from_slice(&0_u16.to_le_bytes()); // internal
        directory.extend_from_slice(&0_u32.to_le_bytes()); // external
        directory.extend_from_slice(&offset.to_le_bytes());
        directory.extend_from_slice(name.as_bytes());
    }
    let start = u32::try_from(out.len()).expect("small");
    let size = u32::try_from(directory.len()).expect("small");
    let count = u16::try_from(entries.len()).expect("few");
    out.extend_from_slice(&directory);
    out.extend_from_slice(b"PK\x05\x06");
    out.extend_from_slice(&0_u16.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&start.to_le_bytes());
    out.extend_from_slice(&u16::try_from(comment.len()).expect("short").to_le_bytes());
    out.extend_from_slice(comment);
    out
}

/// A stored zip of `entries`.
pub fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    zip_with_comment(entries, b"")
}

/// The smallest archive a workbook check accepts: `[Content_Types].xml` and an `xl/` entry.
pub fn xlsx() -> Vec<u8> {
    zip(&[
        ("[Content_Types].xml", b"<Types/>".as_slice()),
        ("xl/workbook.xml", b"<workbook/>".as_slice()),
    ])
}

/// A workbook generated by openpyxl 3.1.5 (`tests/it/fixtures/m29/openpyxl.xlsx`).
pub fn openpyxl_xlsx() -> Vec<u8> {
    include_bytes!("fixtures/m29/openpyxl.xlsx").to_vec()
}

/// The `{ "upload": token }` wire object.
pub fn wire(token: &str) -> Value {
    json!({ "upload": token })
}
