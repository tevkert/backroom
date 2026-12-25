//! The demo's file actions: "Import price list" on products (a CSV or a ZIP, approved by an
//! admin who downloads the file first), "Attach documents" on suppliers (a queued list of PDFs),
//! "Export to spreadsheet" on orders (an `.xlsx` artifact, also queued on the operations page), and
//! the operations page's inline check and import sharing one file input. Each surface once: REST,
//! MCP and `Acting`.

use app::models::{Product, Supplier};
use backroom::Token;
use base64::Engine as _;
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

fn seeded() -> Application {
    crate::common::configure().seed(app::seeders::database).create()
}

async fn mint(app: &Application, token: Token) -> String {
    app.scope(async move || backroom::panel().await?.mint(token).await)
        .await
        .expect("token minted")
        .secret
        .expose()
        .to_owned()
}

/// `POST /uploads` as multipart (the text parts first): the receipt's token.
pub(crate) async fn upload(
    app: &Application,
    raw: &str,
    resource: &str,
    field: &str,
    name: &str,
    bytes: &[u8],
) -> String {
    let boundary = "m29-demo-boundary";
    let mut body = Vec::new();
    for (part, value) in [("resource", resource), ("field", field)] {
        body.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{part}\"\r\n\r\n{value}\r\n").as_bytes(),
        );
    }
    body.extend_from_slice(
        format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\nContent-Type: application/octet-stream\r\n\r\n").as_bytes(),
    );
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    let response = app
        .post(format!("{API}/uploads"))
        .token(raw)
        .header("content-type", format!("multipart/form-data; boundary={boundary}"))
        .body(body)
        .await;
    response.assert_status(201);
    response.json()["upload"].as_str().expect("a token").to_owned()
}

async fn post(app: &Application, raw: &str, path: &str, body: Value) -> (u16, Value) {
    let response = app.post(format!("{API}{path}")).token(raw).json(body).await;
    (response.status().as_u16(), response.json())
}

async fn get(app: &Application, raw: &str, path: &str) -> Value {
    let response = app.get(format!("{API}{path}")).token(raw).await;
    response.assert_ok();
    response.json()
}

async fn mcp(app: &Application, raw: &str, name: &str, arguments: Value) -> Value {
    let response = app
        .post("/api/admin/mcp")
        .token(raw)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": arguments } }))
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    let result = &response.json()["result"];
    assert_ne!(result["isError"], true, "{name}: {result}");
    let text = result["content"][0]["text"].as_str().unwrap_or_default().to_owned();
    serde_json::from_str(&text).unwrap_or(Value::String(text))
}

/// A product's price (a decimal: SQLite stores `29`, PostgreSQL and MySQL `29.00`).
async fn price(app: &Application, sku: &'static str) -> Decimal {
    app.scope(async move || Product::query().filter(Product::sku.eq(sku)).first().await)
        .await
        .expect("query")
        .expect("a seeded product")
        .price
}

fn euros(amount: &str) -> Decimal {
    amount.parse().expect("a decimal literal")
}

/// A ZIP of stored entries.
fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let (mut out, mut directory) = (Vec::new(), Vec::new());
    for (name, data) in entries {
        let offset = u32::try_from(out.len()).expect("small");
        let size = u32::try_from(data.len()).expect("small").to_le_bytes();
        let name_len = u16::try_from(name.len()).expect("short").to_le_bytes();
        let head = [
            &20_u16.to_le_bytes()[..],
            &[0, 0, 0, 0, 0, 0, 0x21, 0],
            &crc32fast::hash(data).to_le_bytes(),
            &size,
            &size,
            &name_len,
            &[0, 0],
        ]
        .concat();
        out.extend_from_slice(b"PK\x03\x04");
        out.extend_from_slice(&head);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);
        directory.extend_from_slice(b"PK\x01\x02\x14\x00");
        directory.extend_from_slice(&head);
        directory.extend_from_slice(&[0; 10]);
        directory.extend_from_slice(&offset.to_le_bytes());
        directory.extend_from_slice(name.as_bytes());
    }
    let count = u16::try_from(entries.len()).expect("few").to_le_bytes();
    let start = u32::try_from(out.len()).expect("small").to_le_bytes();
    let length = u32::try_from(directory.len()).expect("small").to_le_bytes();
    out.extend_from_slice(&directory);
    out.extend_from_slice(&[&b"PK\x05\x06\0\0\0\0"[..], &count, &count, &length, &start, &[0, 0]].concat());
    out
}

#[laravel::test(app = seeded)]
async fn a_price_list_waits_for_an_admin_who_can_download_it_first(app: Application) {
    // Ada asks; Lena, the other admin, decides.
    let ada = mint(&app, Token::human(1).role("admin")).await;
    let admin = mint(&app, Token::human(3).role("admin")).await;
    let csv = b"sku,price\nBAG-0001,31.25\nNOPE-1,1.00\n";
    let token = upload(&app, &ada, "products", "@import_price_list.file", "prices.csv", csv).await;
    let (status, reply) = post(
        &app,
        &ada,
        "/resources/products/actions/import_price_list",
        json!({ "input": { "file": { "upload": token } } }),
    )
    .await;
    assert_eq!(
        (status, reply["status"].as_str()),
        (202, Some("pending_approval")),
        "{reply}"
    );
    let id = reply["approval_id"].as_str().expect("an approval").to_owned();

    // The approver sees the file as metadata with its download link, and downloads it.
    let detail = get(&app, &admin, &format!("/approvals/{id}")).await;
    let file = &detail["data"]["input"]["file"];
    assert_eq!(file["name"], "prices.csv", "{file}");
    assert_eq!(file["size"], csv.len(), "{file}");
    assert!(!file.to_string().contains("$backroom_file"), "{file}");
    let url = file["download_url"].as_str().expect("a download link");
    let download = app.get(url).token(&admin).await;
    download.assert_ok();
    assert_eq!(download.text(), String::from_utf8_lossy(csv));

    let before = price(&app, "BAG-0001").await;
    assert_ne!(before, euros("31.25"));
    let (status, decided) = post(&app, &admin, &format!("/approvals/{id}/approve"), json!({})).await;
    assert_eq!(status, 200, "{decided}");
    assert_eq!(decided["data"]["status"], "executed", "{decided}");
    // The result is the requester's to read.
    let mine = get(&app, &ada, &format!("/approvals/{id}")).await;
    assert!(
        mine["data"]["result"].to_string().contains("No product has SKU NOPE-1"),
        "{mine}"
    );
    assert_eq!(price(&app, "BAG-0001").await, euros("31.25"));
}

#[laravel::test(app = seeded)]
async fn an_agent_attaches_documents_through_mcp_and_the_run_notes_them(app: Application) {
    let ops = mint(&app, Token::delegated(2, "files").role("ops")).await;
    let supplier = app
        .scope(async || Supplier::query().order_by(Supplier::id).first().await)
        .await
        .expect("query")
        .expect("a seeded supplier");
    // Two pages under a page tree (`/Type /Pages` isn't a page).
    let pdf = b"%PDF-1.4\n1 0 obj << /Type /Pages /Count 2 >> endobj\n2 0 obj << /Type /Page >> endobj\n3 0 obj << /Type /Page >> endobj\n%%EOF\n";
    let mut tokens = Vec::new();
    for name in ["iso-9001.pdf", "prices-2027.pdf"] {
        let receipt = mcp(
            &app,
            &ops,
            "uploads_create",
            json!({ "resource": "suppliers", "field": "@attach_documents.docs",
                    "file": { "name": name, "data": base64::engine::general_purpose::STANDARD.encode(pdf) } }),
        )
        .await;
        tokens.push(json!({ "upload": receipt["upload"].as_str().expect("a token") }));
    }
    let outcome = mcp(
        &app,
        &ops,
        "suppliers_action_attach_documents",
        json!({ "target_ids": [supplier.id.to_string()], "input": { "docs": tokens } }),
    )
    .await;
    // MCP answers a queued run in words: "Queued as run <id>. …".
    let text = outcome.as_str().unwrap_or_default();
    let run = text
        .strip_prefix("Queued as run ")
        .and_then(|rest| rest.split_once(". "))
        .map(|(id, _)| id.to_owned())
        .unwrap_or_else(|| panic!("a queued run: {outcome}"));
    let view = mcp(&app, &ops, "runs_get", json!({ "id": run })).await;
    assert_eq!(view["data"]["status"], "succeeded", "{view}");
    let notes = app
        .scope(async move || Supplier::query().filter(Supplier::id.eq(supplier.id)).first().await)
        .await
        .expect("query")
        .expect("the supplier")
        .notes
        .unwrap_or_default();
    assert!(
        notes.contains("iso-9001.pdf") && notes.contains("prices-2027.pdf"),
        "{notes}"
    );
    assert!(notes.contains("about 2 pages"), "{notes}");
}

#[laravel::test(app = seeded)]
async fn the_order_export_is_a_workbook_artifact_at_once_and_queued(app: Application) {
    let admin = mint(&app, Token::human(1).role("admin")).await;
    let (status, reply) = post(
        &app,
        &admin,
        "/resources/orders/actions/export_spreadsheet",
        json!({ "input": {} }),
    )
    .await;
    assert_eq!(status, 200, "{reply}");
    assert_eq!(reply["artifact"]["name"], "orders.xlsx", "{reply}");
    let url = reply["download"]["url"].as_str().expect("a download link");
    let workbook = app.get(url).token(&admin).await;
    workbook.assert_ok();
    // Always an attachment: the workbook downloads, never renders.
    assert_eq!(workbook.header("content-type"), Some("application/octet-stream"));
    let bytes = workbook.text();
    assert!(bytes.starts_with("PK\u{3}\u{4}"), "a ZIP");
    assert!(bytes.contains("xl/worksheets/sheet1.xml") && bytes.contains("Placed on"));

    // The operations page runs it in the background; the run links the same kind of file.
    let (status, queued) = post(
        &app,
        &admin,
        "/resources/page.operations/actions/export_spreadsheet",
        json!({ "input": {} }),
    )
    .await;
    assert_eq!(status, 202, "{queued}");
    let run = get(
        &app,
        &admin,
        &format!("/runs/{}", queued["run_id"].as_str().expect("a run")),
    )
    .await;
    assert_eq!(run["data"]["status"], "succeeded", "{run}");
    assert_eq!(run["data"]["result"]["artifact"]["name"], "orders.xlsx", "{run}");
    let url = run["data"]["result"]["download"]["url"]
        .as_str()
        .expect("a download link");
    app.get(url).token(&admin).await.assert_ok();
}

#[laravel::test(app = seeded)]
async fn the_inline_price_actions_read_a_zipped_list_through_acting(app: Application) {
    let csv = b"sku,price\nBAG-0001,29.00\nbroken line\n";
    let archive = zip(&[("prices/list.csv", csv.as_slice())]);
    let (checked, imported) = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let acting = panel.user(1).await?;
            let page = acting.resource("page.operations");
            let request = |token: &str| {
                serde_json::from_value::<backroom::ActionRequest>(json!({ "input": { "file": { "upload": token } } }))
                    .expect("a request")
            };
            let first = acting
                .upload("page.operations", "@check_file.file", "prices.zip", archive.clone())
                .await?;
            let checked = page
                .run("check_file", request(&first.upload))
                .await
                .map_err(|error| laravel::Error::msg(format!("{error:?}")))?;
            let second = acting
                .upload("page.operations", "@import_file.file", "prices.zip", archive)
                .await?;
            let imported = page.run("import_file", request(&second.upload)).await?;
            Ok::<_, laravel::Error>((serde_json::to_value(&checked)?, serde_json::to_value(&imported)?))
        })
        .await
        .expect("both ran");
    assert_eq!(
        checked["message"], "prices.zip has 1 price; 1 matches a product, 1 line can't be read.",
        "{checked}"
    );
    assert_eq!(imported["message"], "Updated 1 price from prices.zip.", "{imported}");
    assert_eq!(price(&app, "BAG-0001").await, euros("29"));
}

/// Review (B m3): an agent uploads for a page action from its tool's description alone: the
/// description names both `uploads_create` arguments.
#[laravel::test(app = seeded)]
async fn an_agent_uploads_for_a_page_action_from_its_description(app: Application) {
    let ops = mint(&app, Token::delegated(2, "files").role("ops")).await;
    let listed = app
        .post("/api/admin/mcp")
        .token(&ops)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }))
        .header("accept", "application/json, text/event-stream")
        .await;
    listed.assert_ok();
    let tool = listed.json()["result"]["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|tool| tool["name"] == "page_operations_action_check_file")
        .cloned()
        .expect("the check tool");
    let description = tool["inputSchema"]["properties"]["input"]["properties"]["file"]["description"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    // `… (MCP: uploads_create) with resource "<resource>" and field "<field>": …`
    let quoted = |after: &str| {
        description
            .split_once(after)
            .and_then(|(_, rest)| rest.split('"').nth(1))
            .unwrap_or_else(|| panic!("`{after}` in: {description}"))
            .to_owned()
    };
    let (resource, field) = (quoted("with resource"), quoted("and field"));
    let csv = b"sku,price\nBAG-0001,29.00\n";
    let receipt = mcp(
        &app,
        &ops,
        "uploads_create",
        json!({ "resource": resource, "field": field,
                "file": { "name": "prices.csv", "data": base64::engine::general_purpose::STANDARD.encode(csv) } }),
    )
    .await;
    let token = receipt["upload"]
        .as_str()
        .unwrap_or_else(|| panic!("a token: {receipt}"));
    let checked = mcp(
        &app,
        &ops,
        "page_operations_action_check_file",
        json!({ "input": { "file": { "upload": token } } }),
    )
    .await;
    let text = checked.to_string();
    assert!(
        text.contains("prices.csv has 1 price; 1 matches a product, 0 lines can't be read."),
        "{text}"
    );
}
