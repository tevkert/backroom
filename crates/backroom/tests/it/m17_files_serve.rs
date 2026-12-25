//! Serving files. One authorized lookup; every refusal is the same `404`;
//! managed images are inline with their recorded type and everything else is an
//! `application/octet-stream` attachment; the response is built inside the handler, so a missing
//! object is the `404` and an outage is `503`.

use std::sync::Arc;

use backroom::ActorKind;
use backroom::testing::{FilePoint, RaceWork, at_file_point};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;

use crate::common;
use crate::m17_files_fixtures::{self as fx, API, attach, pdf, png, products, set};

fn work(
    f: impl Fn() -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> + Send + Sync + 'static,
) -> RaceWork {
    Arc::new(f)
}

fn url(id: i64, field: &str) -> String {
    format!("{API}/resources/products/records/{id}/files/{field}")
}

async fn get(app: &Application, token: &str, path: &str) -> TestResponse {
    app.get(path).token(token).await
}

async fn head(app: &Application, token: &str, path: &str) -> TestResponse {
    app.request(laravel::http::Method::HEAD, path).token(token).await
}

const FIXED: [(&str, &str); 5] = [
    ("x-content-type-options", "nosniff"),
    ("content-security-policy", "sandbox; default-src 'none'"),
    ("referrer-policy", "no-referrer"),
    ("cache-control", "private, no-store"),
    ("accept-ranges", "none"),
];

fn assert_served(response: &TestResponse, content_type: &str, disposition: &str, len: usize) {
    response.assert_status(200);
    for (name, value) in FIXED {
        response.assert_header(name, value);
    }
    response.assert_header("content-type", content_type);
    response.assert_header("content-disposition", disposition);
    response.assert_header("content-length", &len.to_string());
}

/// The `404` body with its trace id normalized, after checking its cache headers are absent.
fn refusal(response: &TestResponse, case: &str) -> Value {
    assert_eq!(response.status(), 404, "{case}: {}", response.text());
    for name in ["cache-control", "etag", "last-modified"] {
        assert!(response.header(name).is_none(), "{case}: no `{name}`");
    }
    let text = response.text();
    if text.is_empty() {
        return Value::Null;
    }
    let mut body: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    body["error"]["trace_id"] = Value::from("…");
    body
}

// --- what is served --------------------------------------------------------------------------------

#[laravel::test(app = fx::app)]
async fn a_managed_image_is_inline_with_its_recorded_type_on_both_mounts(app: Application) {
    let _disk = fx::fake_local(&app).await;
    products(&app).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let image = png(300);
    attach(&app, &admin, 1, "image", "Red mug.png", &image).await;

    let response = get(&app, &admin, &url(1, "image")).await;
    assert_served(&response, "image/png", "inline; filename=\"Red mug.png\"", image.len());
    assert_eq!(response.text(), String::from_utf8_lossy(&image));

    // `?download=1` makes it an attachment, without the recorded type.
    let response = get(&app, &admin, &format!("{}?download=1", url(1, "image"))).await;
    assert_served(
        &response,
        "application/octet-stream",
        "attachment; filename=\"Red mug.png\"",
        image.len(),
    );

    // A `Range` request gets the whole body with `200`.
    let response = app
        .get(url(1, "image"))
        .token(&admin)
        .header("range", "bytes=0-9")
        .await;
    assert_served(&response, "image/png", "inline; filename=\"Red mug.png\"", image.len());
    assert_eq!(response.text(), String::from_utf8_lossy(&image), "the whole body");

    // `HEAD`: the headers, no body.
    let response = head(&app, &admin, &url(1, "image")).await;
    assert_served(&response, "image/png", "inline; filename=\"Red mug.png\"", image.len());
    assert!(response.text().is_empty(), "no body");

    // The session mount serves the same file.
    let user = common::user(&app, "admin@example.com", "admin").await;
    let response = app
        .get("/admin/api/v2/resources/products/records/1/files/image")
        .acting_as(&user)
        .await;
    assert_served(&response, "image/png", "inline; filename=\"Red mug.png\"", image.len());
}

#[laravel::test(app = fx::app)]
async fn other_files_are_octet_stream_attachments(app: Application) {
    let disk = fx::fake_local(&app).await;
    products(&app).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let manual = pdf();
    attach(&app, &admin, 1, "manual", "Manual ü.pdf", &manual).await;
    let response = get(&app, &admin, &url(1, "manual")).await;
    assert_served(
        &response,
        "application/octet-stream",
        "attachment; filename=\"Manual _.pdf\"; filename*=UTF-8''Manual%20%C3%BC.pdf",
        manual.len(),
    );

    let csv = b"sku,name\n1,Mug\n";
    attach(&app, &admin, 2, "manual", "list.csv", csv).await;
    let response = get(&app, &admin, &url(2, "manual")).await;
    assert_served(
        &response,
        "application/octet-stream",
        "attachment; filename=\"list.csv\"",
        csv.len(),
    );

    // An application-written `.png` key: unmanaged, named after the field label.
    let legacy = png(40);
    let (writer, bytes) = (disk.clone(), legacy.clone());
    app.scope(async move || writer.put("legacy/photos/scan-0042.png", bytes).await)
        .await
        .expect("written");
    set(&app, 1, "image", "legacy/photos/scan-0042.png").await;
    let response = get(&app, &admin, &url(1, "image")).await;
    assert_served(
        &response,
        "application/octet-stream",
        "attachment; filename=\"Image.png\"",
        legacy.len(),
    );
    assert_eq!(response.text(), String::from_utf8_lossy(&legacy));
}

// --- every refusal is the same 404 -----------------------------------------------------------------

#[laravel::test(app = fx::app)]
async fn every_refusal_is_the_same_404(app: Application) {
    let disk = fx::fake_local(&app).await;
    products(&app).await;
    fx::execute(
        &app,
        "INSERT INTO m17_products (id, name, status, sheet) VALUES (3, 'Empty', 'active', ''), \
         (4, 'Trashed', 'active', '')"
            .to_owned(),
    )
    .await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let ops = common::token(&app, "user:2", ActorKind::Human, &["ops"]).await;
    let editor = common::token(&app, "user:3", ActorKind::Human, &["editor"]).await;
    let agent = common::token(&app, "agent:bot", ActorKind::Agent, &["admin"]).await;

    let inactive = attach(&app, &admin, 2, "image", "a.png", &png(64)).await;
    attach(&app, &admin, 1, "sheet", "s.pdf", &pdf()).await;
    attach(&app, &admin, 1, "manual", "m.pdf", &pdf()).await;
    attach(&app, &admin, 4, "image", "t.png", &png(64)).await;
    fx::execute(
        &app,
        "UPDATE m17_products SET deleted_at = '2026-01-01 00:00:00' WHERE id = 4".to_owned(),
    )
    .await;

    // Product 1's image holds a key bound to product 2: never served as unmanaged.
    set(&app, 1, "image", &inactive).await;
    // Product 3 holds the rest in turn.
    let missing_managed = attach(&app, &admin, 3, "image", "gone.png", &png(64)).await;
    let (deleter, key) = (disk.clone(), missing_managed.clone());
    app.scope(async move || deleter.delete(&key).await)
        .await
        .expect("deleted");

    let cases: Vec<(String, String, String)> = vec![
        ("ops, an inactive product".into(), ops.clone(), url(2, "image")),
        ("a field outside read_roles".into(), editor.clone(), url(1, "sheet")),
        ("an agent, on a human-only file".into(), agent.clone(), url(1, "manual")),
        ("an unknown field".into(), admin.clone(), url(1, "nope")),
        ("a non-file field".into(), admin.clone(), url(1, "name")),
        (
            "an unknown resource".into(),
            admin.clone(),
            format!("{API}/resources/nope/records/1/files/image"),
        ),
        ("an unknown record".into(), admin.clone(), url(99, "image")),
        ("an empty value".into(), admin.clone(), url(3, "manual")),
        ("a key bound to another record".into(), admin.clone(), url(1, "image")),
        ("a missing managed object".into(), admin.clone(), url(3, "image")),
        ("a trashed record".into(), admin.clone(), url(4, "image")),
        (
            "a trashed record for ops".into(),
            ops.clone(),
            format!("{}?trashed=with", url(4, "image")),
        ),
        (
            "a malformed trashed".into(),
            admin.clone(),
            format!("{}?trashed=only", url(1, "image")),
        ),
    ];
    let keyed = |name: &str, key: &str| (name.to_owned(), key.to_owned());
    let keys = [
        keyed("a parent segment", "backroom/../products/x.png"),
        keyed("a dot segment", "legacy/./x.png"),
        keyed("an empty segment", "legacy//x.png"),
        keyed("a backslash", "legacy\\x.png"),
        keyed("a leading slash", "/legacy/x.png"),
        keyed("a control character", "legacy/x\u{1}.png"),
        keyed("laravel's temporary prefix", "legacy/.laravel-storage-x.png"),
        keyed("a key laravel refuses (InvalidPath)", "legacy/x\u{85}.png"),
        keyed("a missing unmanaged object", "legacy/missing.png"),
        keyed(
            "a mixed-case namespace key",
            &inactive.replacen("backroom", "BackRoom", 1),
        ),
    ];
    let mut bodies = Vec::new();
    for (case, token, path) in &cases {
        bodies.push((case.clone(), refusal(&get(&app, token, path).await, case)));
        refusal(&head(&app, token, path).await, case);
    }
    for (case, key) in keys {
        set(&app, 3, "manual", &key).await;
        bodies.push((
            case.clone(),
            refusal(&get(&app, &admin, &url(3, "manual")).await, &case),
        ));
        refusal(&head(&app, &admin, &url(3, "manual")).await, &case);
    }
    let (first_case, first) = bodies[0].clone();
    assert_eq!(first["error"]["code"], "not_found", "{first}");
    assert_eq!(first["error"]["message"], "Not found.", "{first}");
    for (case, body) in &bodies {
        assert_eq!(body, &first, "{case} differs from {first_case}");
    }

    // With trash access and `trashed=with`, the trashed record's file is served.
    get(&app, &admin, &format!("{}?trashed=with", url(4, "image")))
        .await
        .assert_status(200);
}

#[laravel::test(app = fx::app)]
async fn a_binding_under_another_destination_or_prefix_is_404(app: Application) {
    let _disk = fx::fake_local(&app).await;
    products(&app).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    attach(&app, &admin, 1, "image", "a.png", &png(64)).await;
    get(&app, &admin, &url(1, "image")).await.assert_status(200);

    fx::execute(&app, "UPDATE backroom_uploads SET disk = 'public'".to_owned()).await;
    refusal(&get(&app, &admin, &url(1, "image")).await, "another disk name");
    fx::execute(
        &app,
        "UPDATE backroom_uploads SET disk = 'local', destination = '0123456789abcdef0123456789abcdef'".to_owned(),
    )
    .await;
    refusal(&get(&app, &admin, &url(1, "image")).await, "another destination");
}

#[laravel::test(app = fx::app)]
async fn an_object_deleted_after_the_lookup_is_the_uniform_404(app: Application) {
    let disk = fx::fake_local(&app).await;
    products(&app).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let key = attach(&app, &admin, 1, "image", "a.png", &png(64)).await;
    let baseline = refusal(&get(&app, &admin, &url(99, "image")).await, "baseline");

    let (app2, disk2) = (app.clone(), disk.clone());
    let delete = work(move || {
        let (app, disk, key) = (app2.clone(), disk2.clone(), key.clone());
        Box::pin(async move {
            app.scope(async move || disk.delete(&key).await).await.expect("deleted");
        })
    });
    let response = at_file_point(FilePoint::AfterLocate, delete, get(&app, &admin, &url(1, "image"))).await;
    assert_eq!(refusal(&response, "deleted after locate"), baseline);
}

#[laravel::test(app = fx::app)]
async fn a_storage_outage_is_503(app: Application) {
    let disk = fx::fake_local(&app).await;
    products(&app).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    // A file where a directory of the key should be: opening it fails, and not with NotFound.
    let writer = disk.clone();
    app.scope(async move || writer.put("legacy/blocker", b"x".to_vec()).await)
        .await
        .expect("written");
    set(&app, 1, "image", "legacy/blocker/x.png").await;
    let response = get(&app, &admin, &url(1, "image")).await;
    response.assert_status(503);
    assert_eq!(response.json()["error"]["code"], "unavailable", "{}", response.text());
}

#[laravel::test(app = fx::app)]
async fn a_viewer_who_loses_scope_gets_the_404_next(app: Application) {
    let _disk = fx::fake_local(&app).await;
    products(&app).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let ops = common::token(&app, "user:2", ActorKind::Human, &["ops"]).await;
    attach(&app, &admin, 1, "image", "a.png", &png(64)).await;
    get(&app, &ops, &url(1, "image")).await.assert_status(200);
    fx::execute(
        &app,
        "UPDATE m17_products SET status = 'inactive' WHERE id = 1".to_owned(),
    )
    .await;
    refusal(&get(&app, &ops, &url(1, "image")).await, "after losing scope");
}
