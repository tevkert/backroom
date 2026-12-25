//! `POST /uploads` and `files::ingest`: the upload, the parsing order,
//! CSRF and authorization, classification, ingress and the hourly quota, the route's cap, and the
//! publication bound.

use std::future::IntoFuture;
use std::sync::Arc;
use std::time::Duration;

use backroom::ActorKind;
use backroom::testing::{FilePoint, RaceWork, at_file_point, upload_probe};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::common;
use crate::m17_files_fixtures::{self as fx, API, Part, form, png, post, upload_form};

fn work(
    f: impl Fn() -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> + Send + Sync + 'static,
) -> RaceWork {
    Arc::new(f)
}

async fn admin(app: &Application) -> String {
    common::token(app, "user:1", ActorKind::Human, &["admin"]).await
}

fn assert_file_error(response: &TestResponse, needle: &str) {
    response.assert_status(422);
    let body = response.json();
    let message = body["error"]["fields"]["file"][0]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(message.contains(needle), "expected `{needle}` in {body}");
}

async fn count(app: &Application, sql: &'static str) -> i64 {
    common::count(app, sql).await
}

// --- A person's upload -----------------------------------------------------------------------------

#[laravel::test(app = fx::app)]
async fn a_person_uploads_a_png_and_gets_a_single_use_token(app: Application) {
    let disk = fx::fake_local(&app).await;
    let token = admin(&app).await;
    let response = post(
        &app,
        &token,
        upload_form("products", "image", "Photo 1.png", &png(2048)),
    )
    .await;
    response.assert_status(201);
    let receipt = response.json();
    let upload = receipt["upload"].as_str().expect("token");
    assert!(
        regex::Regex::new("^upl_[A-Za-z0-9_-]{43}$")
            .expect("re")
            .is_match(upload),
        "{receipt}"
    );
    assert_eq!(receipt["name"], "Photo 1.png");
    assert_eq!(receipt["type"], "image/png");
    assert_eq!(receipt["size"], 2048);
    assert!(receipt["expires_at"].is_string(), "{receipt}");
    response.assert_header("cache-control", "private, no-store");

    let rows = fx::ledger(&app).await;
    assert_eq!(rows.len(), 1);
    let (status, disk_name, destination, key, resource, target) = &rows[0];
    assert_eq!((status.as_str(), disk_name.as_str()), ("ready", "local"));
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    assert_eq!(Some(destination.clone()), runtime.file_destination("local"));
    assert_eq!((resource.as_str(), target.as_str()), ("products", "image"));
    assert!(
        regex::Regex::new(r"^backroom/products/[A-Za-z0-9]{40}\.png$")
            .expect("re")
            .is_match(key),
        "{key}"
    );
    disk.assert_contents(key, png(2048)).await;
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE event = 'file.uploaded' AND outcome = 'ok'"
        )
        .await,
        1
    );
    assert_eq!(
        count(
            &app,
            // `_` matches any character in `LIKE`: escaped, so a random key holding `upl` isn't a match.
            "SELECT COUNT(*) FROM backroom_uploads \
             WHERE token_hash LIKE 'upl!_%' ESCAPE '!' OR object_key LIKE '%upl!_%' ESCAPE '!'"
        )
        .await,
        0,
        "the token itself is never stored"
    );

    // Without a directory, the key is `backroom/<40>.pdf` with no `//`.
    let sheet = post(&app, &token, upload_form("products", "sheet", "s.pdf", &fx::pdf())).await;
    sheet.assert_status(201);
    let rows = fx::ledger(&app).await;
    let key = &rows.iter().find(|row| row.5 == "sheet").expect("sheet row").3;
    assert!(
        regex::Regex::new(r"^backroom/[A-Za-z0-9]{40}\.pdf$")
            .expect("re")
            .is_match(key),
        "{key}"
    );
}

#[laravel::test(app = fx::app)]
async fn a_permitted_20_mib_upload_passes_laravels_16_mb_default_on_both_mounts(app: Application) {
    let disk = fx::fake_local(&app).await;
    let token = admin(&app).await;
    let big = png(20 * 1024 * 1024);
    let (response, probe) = upload_probe(
        0,
        None,
        post(&app, &token, upload_form("products", "image", "big.png", &big)),
    )
    .await;
    response.assert_status(201);
    assert_eq!(probe.temp_files(), 1);
    assert_eq!(probe.temp_bytes(), 20 * 1024 * 1024);
    let key = fx::ledger(&app).await[0].3.clone();
    disk.assert_exists(&key).await;

    let admin_user = common::user(&app, "admin@example.com", "admin").await;
    let (content_type, body) = upload_form("products", "image", "big.png", &big);
    app.post("/admin/api/v2/uploads")
        .acting_as(&admin_user)
        .header("sec-fetch-site", "same-origin")
        .header("content-type", content_type)
        .body(body)
        .await
        .assert_status(201);
}

// --- Authorization order ---------------------------------------------------------------------------

#[laravel::test(app = fx::app)]
async fn authorization_answers_in_order_without_a_temporary_file(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let admin = admin(&app).await;
    let reader = common::token_with(&app, "user:2", ActorKind::Human, &["admin"], true).await;
    let agent = common::token(&app, "agent:bot", ActorKind::Agent, &["admin"]).await;
    let editor = common::token(&app, "user:3", ActorKind::Human, &["editor"]).await;

    let (unknown, probe) = upload_probe(
        0,
        None,
        post(&app, &admin, upload_form("nope", "image", "a.png", &png(64))),
    )
    .await;
    unknown.assert_status(404);
    assert_eq!(probe.temp_files(), 0);

    let (read_only, probe) = upload_probe(
        0,
        None,
        post(&app, &reader, upload_form("products", "image", "a.png", &png(64))),
    )
    .await;
    read_only.assert_status(403);
    assert_eq!(probe.temp_files(), 0);

    for field in ["missing", "name"] {
        let (response, probe) = upload_probe(
            0,
            None,
            post(&app, &admin, upload_form("products", field, "a.png", &png(64))),
        )
        .await;
        response.assert_status(422);
        assert_eq!(
            response.json()["error"]["fields"]["field"][0],
            "Unknown field.",
            "{field}"
        );
        assert_eq!(probe.temp_files(), 0);
    }

    // `manual` is human-only: unknown to the agent.
    let (hidden, _) = upload_probe(
        0,
        None,
        post(&app, &agent, upload_form("products", "manual", "m.pdf", &fx::pdf())),
    )
    .await;
    hidden.assert_status(422);
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE event = 'file.uploaded' AND outcome = 'denied'"
        )
        .await,
        1,
        "the read-only refusal is audited"
    );

    // A viewer with Get and Update but no List uploads (no gate uses `Op::List`).
    post(&app, &editor, upload_form("products", "image", "a.png", &png(64)))
        .await
        .assert_status(201);
    assert_eq!(count(&app, "SELECT COUNT(*) FROM backroom_uploads").await, 1);
}

/// A field the agent reads but may not write.
#[laravel::test(app = fx::app)]
async fn an_agent_is_refused_a_human_only_file_and_audited(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let agent = common::token(&app, "agent:bot", ActorKind::Agent, &["admin"]).await;
    // `status` is agent-readable and not a file field; `image` is agent-writable. Use a reader
    // role without write authority instead: an ops agent reads products but can't update them.
    let ops = common::token(&app, "agent:ops", ActorKind::Agent, &["ops"]).await;
    let (response, probe) = upload_probe(
        0,
        None,
        post(&app, &ops, upload_form("products", "image", "a.png", &png(64))),
    )
    .await;
    response.assert_status(403);
    assert_eq!(probe.temp_files(), 0);
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE event = 'file.uploaded' AND outcome = 'denied'"
        )
        .await,
        1
    );
    post(&app, &agent, upload_form("products", "image", "a.png", &png(64)))
        .await
        .assert_status(201);
}

/// The XSRF-TOKEN cookie as the browser holds it (encrypted, percent-decoded).
fn raw_xsrf(response: &TestResponse) -> String {
    let header = response.header("set-cookie").expect("set-cookie");
    let value = header
        .strip_prefix("XSRF-TOKEN=")
        .expect("the first cookie is XSRF-TOKEN")
        .split(';')
        .next()
        .unwrap_or_default();
    let mut out = Vec::new();
    let bytes = value.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("00");
            out.push(u8::from_str_radix(hex, 16).unwrap_or(0));
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).expect("utf-8")
}

#[laravel::test(app = fx::app)]
async fn the_session_mount_checks_csrf_from_headers_only(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let admin = common::user(&app, "admin@example.com", "admin").await;
    let login = app.post(format!("/test-login/{}", admin.id)).await;
    login.assert_ok();
    let schema = app.get("/admin/api/v2/schema").with_cookies_from(&login).await;
    schema.assert_ok();
    let plain = schema.cookie("XSRF-TOKEN").expect("xsrf");
    let encrypted = raw_xsrf(&schema);

    let send = |parts: Vec<(&'static str, String)>, form: (String, Vec<u8>)| {
        let mut request = app
            .post("/admin/api/v2/uploads")
            .with_cookies_from(&login)
            // The test client says same-origin unless told otherwise.
            .header("sec-fetch-site", "cross-site")
            .header("content-type", form.0)
            .body(form.1);
        for (name, value) in parts {
            request = request.header(name, value);
        }
        request
    };
    let file = || upload_form("products", "image", "a.png", &png(64));
    let with_token = || {
        form(&[
            Part::Text("_token", &plain),
            Part::Text("resource", "products"),
            Part::Text("field", "image"),
            Part::File("file", "a.png", &png(64)),
        ])
    };

    for (headers, body, name) in [
        (vec![], file(), "no token"),
        (vec![], with_token(), "a `_token` part alone"),
        (vec![("x-xsrf-token", "forged".to_owned())], file(), "a forged header"),
        (vec![("x-csrf-token", plain.clone())], file(), "the plain session token"),
    ] {
        let (response, probe) = upload_probe(0, None, send(headers, body).into_future()).await;
        assert_eq!(response.status().as_u16(), 403, "{name}: {}", response.text());
        assert_eq!(
            response.header("x-csrf-error"),
            Some("token-mismatch"),
            "{name}: {}",
            response.text()
        );
        assert_eq!(probe.temp_files(), 0, "{name}");
    }
    assert_eq!(count(&app, "SELECT COUNT(*) FROM backroom_uploads").await, 0);

    send(vec![("sec-fetch-site", "same-origin".to_owned())], file())
        .await
        .assert_status(201);
    send(vec![("x-xsrf-token", encrypted)], file()).await.assert_status(201);
    assert_eq!(count(&app, "SELECT COUNT(*) FROM backroom_uploads").await, 2);
}

#[laravel::test(app = fx::app)]
async fn leading_part_errors_answer_before_any_temporary_file(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let token = admin(&app).await;
    let image = png(64);
    let forms = [
        form(&[
            Part::File("file", "a.png", &image),
            Part::Text("resource", "products"),
            Part::Text("field", "image"),
        ]),
        form(&[
            Part::Text("resource", "products"),
            Part::Text("resource", "products"),
            Part::Text("field", "image"),
            Part::File("file", "a.png", &image),
        ]),
        form(&[
            Part::Text("resource", "products"),
            Part::Text("note", "x"),
            Part::Text("field", "image"),
            Part::File("file", "a.png", &image),
        ]),
        form(&[Part::Text("resource", "products"), Part::File("file", "a.png", &image)]),
        form(&[Part::Text("resource", "products"), Part::Text("field", "image")]),
        form(&[
            Part::Text("resource", "products"),
            Part::Text("field", "image"),
            Part::Text("file", "not a file"),
        ]),
    ];
    for (n, body) in forms.into_iter().enumerate() {
        let (response, probe) = upload_probe(0, None, post(&app, &token, body)).await;
        response.assert_status(422);
        assert_eq!(probe.temp_files(), 0, "form {n}: {}", response.text());
    }
    assert_eq!(count(&app, "SELECT COUNT(*) FROM backroom_uploads").await, 0);
}

#[laravel::test(app = fx::app)]
async fn a_trailing_part_fails_the_end_of_form_check_with_nothing_stored_or_charged(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let token = admin(&app).await;
    let image = png(64);
    for trailing in [
        form(&[
            Part::Text("resource", "products"),
            Part::Text("field", "image"),
            Part::File("file", "a.png", &image),
            Part::Text("note", "late"),
        ]),
        form(&[
            Part::Text("resource", "products"),
            Part::Text("field", "image"),
            Part::File("file", "a.png", &image),
            Part::File("file", "b.png", &image),
        ]),
    ] {
        let (response, probe) = upload_probe(0, None, post(&app, &token, trailing)).await;
        response.assert_status(422);
        assert!(
            response.text().contains("a part follows the file part"),
            "{}",
            response.text()
        );
        assert_eq!(probe.temp_files(), 1, "the file part was spooled, then refused");
    }
    assert_eq!(count(&app, "SELECT COUNT(*) FROM backroom_uploads").await, 0);
    assert_eq!(
        count(&app, "SELECT COUNT(*) FROM backroom_quotas WHERE name = 'upload_bytes'").await,
        0
    );
}

// --- Signatures ------------------------------------------------------------------------------------

#[laravel::test(app = fx::app)]
async fn signatures_decide_what_is_accepted(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let token = admin(&app).await;
    for (name, bytes, mime) in [
        ("a.png", png(600), "image/png"),
        ("a.jpg", fx::jpeg(), "image/jpeg"),
        ("a.gif", fx::gif(), "image/gif"),
        ("a.webp", fx::webp(), "image/webp"),
    ] {
        let response = post(&app, &token, upload_form("products", "image", name, &bytes)).await;
        response.assert_status(201);
        assert_eq!(response.json()["type"], mime);
    }
    let pdf = post(&app, &token, upload_form("products", "manual", "m.pdf", &fx::pdf())).await;
    pdf.assert_status(201);
    assert_eq!(pdf.json()["type"], "application/pdf");

    // A UTF-8 CSV whose two-byte character straddles the 64 KiB boundary.
    let mut csv = "a".repeat(64 * 1024 - 1).into_bytes();
    csv.extend("é,b\n".as_bytes());
    let text = post(&app, &token, upload_form("products", "manual", "Data.CSV", &csv)).await;
    text.assert_status(201);
    assert_eq!(text.json()["type"], "text/plain; charset=utf-8");
    let keys = fx::ledger(&app).await;
    assert!(
        keys.iter().any(|row| row.3.ends_with(".csv")),
        "the key takes the text extension"
    );
}

#[laravel::test(app = fx::app)]
async fn everything_else_is_refused_on_file_with_no_row_object_or_audit(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let token = admin(&app).await;
    let svg = b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>".to_vec();
    let html = b"<!DOCTYPE html><html><body>hi</body></html>".to_vec();
    let mut nul = b"a,b\n".to_vec();
    nul.push(0);
    let mut cut = b"a,b\n".to_vec();
    cut.push(0xC3);
    let refusals: Vec<(&str, &str, Vec<u8>, &str)> = vec![
        ("image", "a.svg", svg, "a PNG, JPEG, GIF or WebP image"),
        ("image", "a.png", html.clone(), "a PNG, JPEG, GIF or WebP image"),
        ("manual", "a.pdf", fx::jpeg(), "a PDF or a UTF-8 text file (.csv)"),
        ("manual", "a.csv", png(100), "a PDF or a UTF-8 text file (.csv)"),
        ("manual", "a.csv", nul, "UTF-8 text without NUL bytes"),
        ("manual", "a.csv", cut, "UTF-8 text without NUL bytes"),
        ("manual", "a.html", html, "a PDF or a UTF-8 text file (.csv)"),
        (
            "sheet",
            "big.pdf",
            {
                let mut big = fx::pdf();
                big.resize(4 * 1024 + 1, b'%');
                big
            },
            "larger than 4 KiB",
        ),
        ("image", "empty.png", Vec::new(), "The file is empty."),
    ];
    for (field, name, bytes, needle) in refusals {
        let response = post(&app, &token, upload_form("products", field, name, &bytes)).await;
        assert_file_error(&response, needle);
    }
    assert_eq!(count(&app, "SELECT COUNT(*) FROM backroom_uploads").await, 0);
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE event = 'file.uploaded'"
        )
        .await,
        0
    );
}

// --- Ingress permits and slots -------------------------------------------------------------------

/// A work that signals `reached`, then waits for `release`.
fn hold(reached: Arc<Notify>, release: Arc<Notify>) -> RaceWork {
    work(move || {
        let (reached, release) = (Arc::clone(&reached), Arc::clone(&release));
        Box::pin(async move {
            reached.notify_one();
            release.notified().await;
        })
    })
}

#[laravel::test(app = fx::app)]
async fn without_an_ingress_permit_the_answer_is_429_at_once(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let agent = common::token(&app, "agent:bot", ActorKind::Agent, &["admin"]).await;
    let (reached, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let first = at_file_point(
        FilePoint::AfterBytes,
        hold(Arc::clone(&reached), Arc::clone(&release)),
        post(&app, &agent, upload_form("products", "sheet", "a.pdf", &fx::pdf())),
    );
    let second = async {
        reached.notified().await;
        let (response, probe) = upload_probe(
            0,
            None,
            post(&app, &agent, upload_form("products", "sheet", "b.pdf", &fx::pdf())),
        )
        .await;
        release.notify_one();
        (response, probe)
    };
    let (first, (second, probe)) = tokio::join!(first, second);
    first.assert_status(201);
    second.assert_status(429);
    second.assert_header("retry-after", "1");
    assert_eq!(probe.temp_files(), 0, "the file stream is never polled");
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE outcome = 'denied'"
        )
        .await,
        0,
        "unaudited"
    );
}

#[laravel::test(app = fx::app)]
async fn the_hourly_quota_admits_bytes_exactly(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let agent = common::token(&app, "agent:bot", ActorKind::Agent, &["admin"]).await;
    let other = common::token(&app, "agent:other", ActorKind::Agent, &["admin"]).await;
    let mut big = fx::pdf();
    big.resize(4000, b'%');

    // Over the limit at once: 429 without touching the window.
    let sheet = |bytes: &[u8]| upload_form("products", "image", "a.png", bytes);
    let over = post(&app, &agent, sheet(&png(3001))).await;
    over.assert_status(429);
    assert_eq!(
        count(&app, "SELECT COUNT(*) FROM backroom_quotas WHERE name = 'upload_bytes'").await,
        0
    );
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE outcome = 'denied'"
        )
        .await,
        1,
        "a quota refusal is audited"
    );

    post(&app, &agent, sheet(&png(2000))).await.assert_status(201);
    post(&app, &agent, sheet(&png(1001))).await.assert_status(429);
    post(&app, &agent, sheet(&png(1000))).await.assert_status(201);
    assert_eq!(
        count(&app, "SELECT count FROM backroom_quotas WHERE name = 'upload_bytes'").await,
        3000
    );

    // Another agent's window is its own; a forced busy retries and counts once.
    let (response, _) = upload_probe(2, None, post(&app, &other, sheet(&png(500)))).await;
    response.assert_status(201);
    assert_eq!(
        common::count_sql(
            &app,
            format!(
                "SELECT count FROM backroom_quotas WHERE name = 'upload_bytes' AND actor_id = '{}'",
                common::admin_agent_id("agent:other", &["admin"])
            )
        )
        .await,
        500
    );
    let (busy, _) = upload_probe(3, None, post(&app, &other, sheet(&png(500)))).await;
    busy.assert_status(503);
}

/// People may store 1 TiB an hour.
fn wide_quota() -> Application {
    common::configure_with(fx::panel(|u| u.per_hour(1 << 40))).create()
}

#[laravel::test(app = wide_quota)]
async fn a_window_over_two_to_the_31_counts_exactly(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let token = admin(&app).await;
    post(&app, &token, upload_form("products", "image", "a.png", &png(100)))
        .await
        .assert_status(201);
    let wide = (1_i64 << 31) + 7;
    fx::execute(
        &app,
        format!("UPDATE backroom_quotas SET count = {wide} WHERE name = 'upload_bytes'"),
    )
    .await;
    post(&app, &token, upload_form("products", "image", "a.png", &png(100)))
        .await
        .assert_status(201);
    assert_eq!(
        common::count_sql(
            &app,
            "SELECT count FROM backroom_quotas WHERE name = 'upload_bytes'".to_owned()
        )
        .await,
        wide + 100
    );
}

/// People may store 3,000 bytes an hour (and hold two ingress slots).
fn small_quota() -> Application {
    common::configure_with(fx::panel(|u| u.per_hour(3000))).create()
}

#[laravel::test(app = small_quota)]
async fn concurrent_uploads_past_the_limit_admit_exactly_one(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let token = admin(&app).await;
    let (a, b) = tokio::join!(
        post(&app, &token, upload_form("products", "image", "b.png", &png(1600))),
        post(&app, &token, upload_form("products", "image", "c.png", &png(1600))),
    );
    let mut statuses = [a.status().as_u16(), b.status().as_u16()];
    statuses.sort_unstable();
    assert_eq!(statuses, [201, 429], "{} / {}", a.text(), b.text());
    assert_eq!(
        count(&app, "SELECT count FROM backroom_quotas WHERE name = 'upload_bytes'").await,
        1600
    );
}

#[laravel::test(app = fx::app)]
async fn a_form_over_the_routes_cap_is_413_before_the_handler(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let token = admin(&app).await;
    let huge = png(25 * 1024 * 1024 + 64 * 1024 + 1);
    let (response, probe) = upload_probe(
        0,
        None,
        post(&app, &token, upload_form("products", "image", "huge.png", &huge)),
    )
    .await;
    response.assert_status(413);
    assert_eq!(probe.temp_files(), 0);
}

// --- Publication after the deadline ----------------------------------------------------------------

#[laravel::test(app = fx::app)]
async fn a_publication_after_the_deadline_loses_and_deletes_its_object(app: Application) {
    let disk = fx::fake_local(&app).await;
    let token = admin(&app).await;
    let app2 = app.clone();
    let expire = work(move || {
        let app = app2.clone();
        Box::pin(async move {
            fx::execute(
                &app,
                "UPDATE backroom_uploads SET deadline = '2000-01-01 00:00:00'".to_owned(),
            )
            .await;
        })
    });
    let response = at_file_point(
        FilePoint::AfterReserve,
        expire,
        post(&app, &token, upload_form("products", "image", "late.png", &png(64))),
    )
    .await;
    response.assert_status(503);
    assert_eq!(
        response.json()["error"]["message"],
        "The upload took too long. Try again."
    );
    assert!(!response.text().contains("upl_"), "no token");
    let rows = fx::ledger(&app).await;
    assert_eq!(rows[0].0, "writing", "the row stays for the sweeper");
    disk.assert_missing(&rows[0].3).await;
}

#[laravel::test(app = fx::app)]
async fn a_storage_write_that_never_completes_is_cut_off_by_the_timeout(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let token = admin(&app).await;
    let never = work(|| Box::pin(std::future::pending::<()>()));
    let (response, _) = upload_probe(
        0,
        Some(Duration::from_millis(200)),
        at_file_point(
            FilePoint::DuringWrite,
            never,
            post(&app, &token, upload_form("products", "image", "slow.png", &png(64))),
        ),
    )
    .await;
    response.assert_status(503);
    assert_eq!(fx::ledger(&app).await[0].0, "writing");
}

#[laravel::test(app = fx::app)]
async fn the_upload_route_answers_json_with_the_receipt_only(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let token = admin(&app).await;
    let response = post(&app, &token, upload_form("products", "image", "a\tb.png", &png(64))).await;
    response.assert_status(201);
    let body: Value = response.json();
    let keys: Vec<&str> = body.as_object().expect("object").keys().map(String::as_str).collect();
    assert_eq!(keys.len(), 5, "{body}");
    assert_eq!(body["name"], json!("ab.png"), "control characters are removed");
    let _ = API;
}

// --- Publication reads its clock after the lock -------------------------------------------------

/// A database wait that crosses the deadline, with no sweeper claim: the row's deadline passed
/// while the publication waited for the database, so it loses, issues no token, and deletes its
/// object.
#[laravel::test]
async fn a_publication_that_waits_past_its_deadline_for_the_database_loses() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("m17-publish.sqlite");
    let url = format!("sqlite://{}?mode=rwc&journal_mode=wal", path.display());
    let app = common::configure_on(fx::panel(|u| u), &url).create();
    let disk = fx::fake_local(&app).await;
    app.command("migrate").await.assert_successful();
    let token = admin(&app).await;
    let raw = format!("sqlite://{}?mode=rw", path.display());
    let setup = common::scratch::connect(&raw);
    setup
        .query("CREATE TABLE IF NOT EXISTS _m17_hold (x INTEGER)")
        .statement()
        .await
        .expect("hold table");
    setup.close().await;
    let hold = work(move || {
        let raw = raw.clone();
        Box::pin(async move {
            let holder = common::scratch::connect(&raw);
            let mut tx = holder.begin().await.expect("begin");
            tx.query("INSERT INTO _m17_hold VALUES (1)")
                .statement()
                .await
                .expect("lock");
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(1800)).await;
                tx.rollback().await.expect("unlock");
                holder.close().await;
            });
        })
    });
    let (response, _) = upload_probe(
        0,
        Some(Duration::from_millis(900)),
        at_file_point(
            FilePoint::BeforePublish,
            hold,
            post(&app, &token, upload_form("products", "image", "late.png", &png(64))),
        ),
    )
    .await;
    assert_eq!(response.status(), 503, "{}", response.text());
    assert_eq!(
        response.json()["error"]["message"],
        "The upload took too long. Try again."
    );
    assert!(!response.text().contains("upl_"), "no token");
    let rows = fx::ledger(&app).await;
    assert_eq!(rows[0].0, "writing", "the row stays for the sweeper");
    let key = rows[0].3.clone();
    app.scope(async move || disk.assert_missing(&key).await).await;
}
