//! The impersonation gate of an upload for an action's input. A
//! read-only impersonation uploads for no action (`Write`, even for a read-only action); a writing
//! one uploads for a plain action but never for one that would wait for approval, run queued or
//! reveal a secret (`Never`). An artifact made in an impersonation downloads only inside it.
//! The session fixtures are the impersonation tests'.

use backroom::prelude::*;
use laravel::model::model;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

use crate::common::{self, User};
use crate::m17_files_fixtures::{self as files, upload_form};
use crate::m18b_impersonation::{Browser, People, key_of};

const API: &str = "/admin/api/v2";

#[model(table = "m28b_jobs")]
#[derive(Admin)]
pub struct Intake {
    pub id: i64,
    pub title: String,
    pub mode: Option<String>,
}

#[backroom::resource]
impl ModelResource for Intake {
    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk"], Ops::READ | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![
            take_sheet,
            check_sheet,
            take_sheet_gated,
            take_sheets_later,
            reveal_code,
            export_sheet
        ]
    }
}

fn sheet() -> ActionUpload {
    ActionUpload::new(Accept::text(["csv"])).max_size(MiB)
}

/// A plain action.
#[backroom::action(mutating, roles("admin", "clerk"), standalone(Intake), uploads(file = sheet()))]
async fn take_sheet(#[input] file: Upload) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(file.name().to_owned()))
}

/// A read-only action: its upload still stores bytes.
#[backroom::action(read_only, roles("admin", "clerk"), standalone(Intake), uploads(file = sheet()))]
async fn check_sheet(#[input] file: Upload) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(file.name().to_owned()))
}

/// Waits for an admin's approval.
#[backroom::action(
    mutating,
    roles("admin", "clerk"),
    standalone(Intake),
    approval(by("admin")),
    uploads(file = sheet())
)]
async fn take_sheet_gated(#[input] file: Upload) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(file.name().to_owned()))
}

/// Runs queued.
#[backroom::action(
    mutating,
    roles("admin", "clerk"),
    standalone(Intake),
    queued,
    uploads(files = ActionUpload::new(Accept::text(["csv"])).max_files(3))
)]
async fn take_sheets_later(#[input] files: Vec<Upload>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("{} files", files.len())))
}

/// Reveals a secret (boot refuses upload inputs here, so the gate is all an upload meets).
#[backroom::action(destructive, roles("admin", "clerk"), standalone(Intake), reveals)]
async fn reveal_code() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Rotated.").reveal(Secret::new("Code", "s3cret")))
}

/// Stages a CSV for its requester.
#[backroom::action(read_only, roles("admin", "clerk"), standalone(Intake))]
async fn export_sheet(ctx: &AdminContext) -> backroom::Result<ActionResponse> {
    let staged = ctx
        .stage_artifact("sheet.csv", "text/csv", b"sku,price\n".to_vec())
        .await?;
    Ok(ActionResponse::message("Exported.").artifact(staged))
}

fn panel(writes: bool) -> BackroomPanel {
    common::panel()
        .discover(module_path!())
        .resource(People::new())
        .impersonation::<User>(|i| i.auth_key(User::id).roles(["admin", "support"]).writes(writes))
}

fn read_only_app() -> Application {
    common::configure_with(panel(false)).create()
}

fn writing_app() -> Application {
    common::configure_with(panel(true)).create()
}

/// Uploads a CSV to `@action.input` of `intakes` in `browser`'s session.
async fn upload(app: &Application, browser: &Browser, target: &str) -> TestResponse {
    let (content_type, body) = upload_form("intakes", target, "prices.csv", b"sku,price\n");
    browser
        .send(app.post(format!("{API}/uploads")))
        .header("content-type", content_type)
        .body(body)
        .await
}

async fn input_rows(app: &Application) -> i64 {
    common::count(
        app,
        "SELECT COUNT(*) FROM backroom_uploads WHERE purpose = 'action_input'",
    )
    .await
}

/// An admin viewing as a clerk.
async fn viewing_as_a_clerk(app: &Application) -> Browser {
    let lena = common::user(app, "lena@example.com", "admin").await;
    let mia = common::user(app, "mia@example.com", "clerk").await;
    let mut browser = Browser::sign_in(app, &lena).await;
    let started = browser.view_as(app, &mia).await;
    assert_eq!(started.status(), 200, "{}", started.text());
    browser
}

#[laravel::test(app = read_only_app)]
async fn a_read_only_impersonation_uploads_for_no_action(app: Application) {
    files::fake_local(&app).await;
    let mut browser = viewing_as_a_clerk(&app).await;
    for (target, key) in [
        ("@take_sheet.file", "impersonation.read_only"),
        // A read-only action's upload is a write all the same.
        ("@check_sheet.file", "impersonation.read_only"),
        ("@take_sheet_gated.file", "impersonation.not_allowed"),
        ("@take_sheets_later.files", "impersonation.not_allowed"),
    ] {
        let refused = upload(&app, &browser, target).await;
        assert_eq!(refused.status(), 403, "{target}: {}", refused.text());
        assert_eq!(key_of(&refused), key, "{target}");
    }
    assert_eq!(input_rows(&app).await, 0);
    // The admin's own session uploads.
    browser.stop(&app).await.assert_ok();
    upload(&app, &browser, "@take_sheet.file").await.assert_status(201);
    assert_eq!(input_rows(&app).await, 1);
}

#[laravel::test(app = writing_app)]
async fn a_writing_impersonation_never_uploads_for_approval_queued_or_reveal(app: Application) {
    files::fake_local(&app).await;
    let mut browser = viewing_as_a_clerk(&app).await;
    // `Write` passes in a writing impersonation.
    for target in ["@take_sheet.file", "@check_sheet.file"] {
        let uploaded = upload(&app, &browser, target).await;
        assert_eq!(uploaded.status(), 201, "{target}: {}", uploaded.text());
    }
    for target in [
        "@take_sheet_gated.file",
        "@take_sheets_later.files",
        // Refused before the input is looked up: the gate, not the missing input, answers.
        "@reveal_code.file",
    ] {
        let refused = upload(&app, &browser, target).await;
        assert_eq!(refused.status(), 403, "{target}: {}", refused.text());
        assert_eq!(key_of(&refused), "impersonation.not_allowed", "{target}");
    }
    assert_eq!(input_rows(&app).await, 2);
    // Outside the impersonation the same admin uploads for the approval and queued inputs, and
    // the reveal action has no input to upload to.
    browser.stop(&app).await.assert_ok();
    for target in ["@take_sheet_gated.file", "@take_sheets_later.files"] {
        let uploaded = upload(&app, &browser, target).await;
        assert_eq!(uploaded.status(), 201, "{target}: {}", uploaded.text());
    }
    upload(&app, &browser, "@reveal_code.file").await.assert_status(422);
    assert_eq!(input_rows(&app).await, 4);
}

/// An artifact made while viewing as someone downloads only in that
/// impersonation: not in the admin's own session, not in the person's, and not in a later
/// impersonation of the same person.
#[laravel::test(app = writing_app)]
async fn an_artifact_made_in_an_impersonation_downloads_only_inside_it(app: Application) {
    files::fake_local(&app).await;
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let mia = common::user(&app, "mia@example.com", "clerk").await;
    let mut browser = Browser::sign_in(&app, &lena).await;
    let started = browser.view_as(&app, &mia).await;
    assert_eq!(started.status(), 200, "{}", started.text());
    let ran = browser
        .send(app.post(format!("{API}/resources/intakes/actions/export_sheet")))
        .json(serde_json::json!({ "input": {} }))
        .await;
    assert_eq!(ran.status(), 200, "{}", ran.text());
    let url = ran.json()["download"]["url"]
        .as_str()
        .unwrap_or_else(|| panic!("a download: {}", ran.text()))
        .to_owned();
    let inside = browser.send(app.get(&url)).await;
    assert_eq!(inside.status(), 200, "{}", inside.text());
    assert_eq!(inside.text(), "sku,price\n");

    // The admin outside the impersonation.
    browser.stop(&app).await.assert_ok();
    assert_eq!(browser.send(app.get(&url)).await.status(), 404);
    // A later impersonation of the same person.
    let again = browser.view_as(&app, &mia).await;
    assert_eq!(again.status(), 200, "{}", again.text());
    assert_eq!(browser.send(app.get(&url)).await.status(), 404);
    // The person, in their own session.
    let own = Browser::sign_in(&app, &mia).await;
    assert_eq!(own.send(app.get(&url)).await.status(), 404);
}
