//! Data presentation and page composition:
//! tables (totals, record masking, keys, links, the row cap, formats), table plots, CSV, item
//! ETags, page tabs, page-owned actions, page badges and code entries.

use crate::common;

use backroom::BackroomResult;
use backroom::Sort;
use backroom::data::{LinkCell, plain};
use backroom::prelude::*;
use laravel::model::{create, model};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// The shared case table (the SPA test reads the same file).
#[test]
fn bytes_and_compact_read_the_same_on_every_surface() {
    let cases: Vec<Value> = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../ui/test/fixtures/format-cases.json"
    )))
    .expect("cases");
    for case in cases {
        let value = Num::from_json(&case["value"]).expect("a number");
        let format: Format = serde_json::from_value(case["format"].clone()).expect("a format");
        assert_eq!(plain(&value, &format), case["text"].as_str().expect("text"), "{case}");
    }
}

// --- CSV export ---------------------------------------------------------------------------------

const API: &str = "/api/admin/v2";

#[model(table = "m27a_accounts")]
#[derive(Admin)]
pub struct Account {
    pub id: i64,
    pub name: String,
    pub region: String,
    pub balance: String,
}

#[backroom::resource]
impl ModelResource for Account {
    fn fields(f: &mut Fields<Self>) {
        f.field(Account::id);
        f.field(Account::name);
        f.field(Account::region);
        f.field(Account::balance);
    }

    fn options(o: &mut Options<Self>) {
        o.title(Account::name).widget(account_memos).widget(account_glance);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["clerk", "nocsv"], Ops::LIST | Ops::GET)
            .scope(["clerk"], Ops::EXPORT, field(Account::region).eq("eu"))
            .scope(["eulist"], Ops::LIST | Ops::GET, field(Account::region).eq("eu"))
    }

    fn metrics() -> Metrics<Self> {
        metrics![Metric::count("Accounts")]
    }

    fn views() -> Views<Self> {
        views![
            View::new("eu", "EU").filter(field(Account::region).eq("eu")),
            View::new("us", "US")
                .filter(field(Account::region).eq("us"))
                .roles(["admin"]),
        ]
    }
}

#[model(table = "m27a_memos")]
#[derive(Admin)]
pub struct Memo {
    pub id: i64,
    pub account_id: i64,
    pub body: String,
}

#[backroom::resource]
impl ModelResource for Memo {
    fn fields(f: &mut Fields<Self>) {
        f.field(Memo::id);
        f.field(Memo::account_id);
        f.field(Memo::body);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk", "nocsv", "eulist"], Ops::READ)
    }
}

fn by_id() -> Sort {
    Sort::asc("id")
}

/// Every account, with a total.
#[backroom::widget(
    roles("admin", "clerk", "nocsv"),
    reads(Account::id, Account::name, Account::balance),
    cache_for = "5m"
)]
pub async fn account_report(ctx: &AdminContext, q: WidgetQuery) -> BackroomResult<TableData> {
    let rows = q
        .data::<Account>(ctx)
        .rows(&["id", "name", "balance"], None, by_id(), 50)
        .await?;
    let total: f64 = rows
        .iter()
        .filter_map(|row| row.get(Account::balance)?.parse::<f64>().ok())
        .sum();
    Ok(TableData::new()
        .record("Account", "accounts")
        .text("Name")
        .number("Balance", Format::number().decimals(2))
        .link("Site")
        .actor("By")
        .instant("At")
        .rows(rows.iter().map(|row| {
            let id = row.get(Account::id).unwrap_or_default();
            cells![
                id,
                row.get(Account::name),
                row.get(Account::balance),
                LinkCell::new("Open", format!("https://example.com/a/{id}")),
                ActorRef::new(ActorKind::Agent, "agent:bot"),
                "2026-01-02T03:04:05Z"
            ]
        }))
        .totals(cells![
            Value::Null,
            "Total",
            format!("{total:.2}"),
            Value::Null,
            Value::Null,
            Value::Null
        ])
        .export_csv())
}

/// Memos, naming their account (a resource this widget doesn't read).
#[backroom::widget(
    roles("admin", "clerk", "nocsv", "eulist"),
    reads(Memo::id, Memo::account_id, Memo::body)
)]
pub async fn memo_report(ctx: &AdminContext, q: WidgetQuery) -> BackroomResult<TableData> {
    let rows = q
        .data::<Memo>(ctx)
        .rows(&["id", "account_id", "body"], None, by_id(), 50)
        .await?;
    Ok(TableData::new()
        .record("Account", "accounts")
        .text("Body")
        .rows(
            rows.iter()
                .map(|row| cells![row.get(Memo::account_id), row.get(Memo::body)]),
        )
        .export_csv())
}

/// Always fails.
#[backroom::widget(roles("admin"))]
pub async fn broken_report(_: &AdminContext, _: WidgetQuery) -> BackroomResult<TableData> {
    Err(BackroomError::Busy)
}

/// A table without CSV.
#[backroom::widget(roles("admin"), reads(Account::id))]
pub async fn quiet_table(_: &AdminContext, _: WidgetQuery) -> BackroomResult<TableData> {
    Ok(TableData::new().text("A").rows([cells!["x"]]))
}

/// Up to its own cap of 250 rows (the store has fewer).
#[backroom::widget(roles("admin"), reads(Account::id), max_rows = 250)]
pub async fn wide_report(ctx: &AdminContext, q: WidgetQuery) -> BackroomResult<TableData> {
    let rows = q.data::<Account>(ctx).rows(&["id"], None, by_id(), 250).await?;
    Ok(TableData::new().text("Id").rows(
        rows.iter()
            .map(|row| cells![row.get(Account::id).map(|id| id.to_string())]),
    ))
}

/// Asks for one row more than the default cap of 50.
#[backroom::widget(roles("admin"), reads(Account::id))]
pub async fn over_cap_report(ctx: &AdminContext, q: WidgetQuery) -> BackroomResult<TableData> {
    q.data::<Account>(ctx).rows(&["id"], None, by_id(), 51).await?;
    Ok(TableData::new())
}

/// Asks for no rows.
#[backroom::widget(roles("admin"), reads(Account::id))]
pub async fn zero_rows_report(ctx: &AdminContext, q: WidgetQuery) -> BackroomResult<TableData> {
    q.data::<Account>(ctx).rows(&["id"], None, by_id(), 0).await?;
    Ok(TableData::new())
}

/// Not a table.
#[backroom::widget(roles("admin"), reads(Account::id), ranges(Days(30), Days(90)))]
pub async fn account_count(ctx: &AdminContext, q: WidgetQuery) -> BackroomResult<ValueCard> {
    Ok(ValueCard::count(q.data::<Account>(ctx).count(None).await?))
}

/// The account's memos.
#[backroom::widget(
    record(Account::id),
    roles("admin", "clerk", "nocsv"),
    reads(Memo::account_id, Memo::body)
)]
pub async fn account_memos(
    ctx: &AdminContext,
    account: Picked<'_, Account>,
    q: WidgetQuery,
) -> BackroomResult<TableData> {
    let id = account.get(Account::id).ok_or(BackroomError::NotFound)?;
    let rows = q
        .data::<Memo>(ctx)
        .rows(&["body"], Some(field(Memo::account_id).eq(id)), Sort::asc("body"), 50)
        .await?;
    Ok(TableData::new()
        .text("Memo")
        .rows(rows.iter().map(|row| cells![row.get(Memo::body)]))
        .export_csv())
}

/// The account at a glance.
#[backroom::widget(record(Account::name), roles("admin", "clerk"))]
pub async fn account_glance(
    _: &AdminContext,
    account: Picked<'_, Account>,
    _: WidgetQuery,
) -> BackroomResult<ValueCard> {
    Ok(ValueCard::count(
        account.get(Account::name).unwrap_or_default().len() as u64
    ))
}

fn csv_panel() -> BackroomPanel {
    common::panel()
        .discover(module_path!())
        .resource(crate::m18b_impersonation::People::new())
        .impersonation::<common::User>(|i| i.auth_key(common::User::id).roles(["admin"]))
        .dashboard(|d| {
            d.widget(account_report)
                .widget(memo_report)
                .widget(quiet_table)
                .widget(account_count)
                .widget(broken_report)
                .rest()
        })
        .page(Page::new("reports", "Reports").widget(account_report))
        .page(
            Page::new("caps", "Caps")
                .widget(wide_report)
                .widget(over_cap_report)
                .widget(zero_rows_report),
        )
}

fn csv_app() -> Application {
    common::configure_with(csv_panel()).create()
}

struct Seeded {
    eu: i64,
    us: i64,
}

async fn seed(app: &Application) -> Seeded {
    app.scope(async || {
        let eu = create!(Account {
            name: "Acme, Inc",
            region: "eu",
            balance: "100.25",
        })
        .await?;
        let us = create!(Account {
            name: "-x",
            region: "us",
            balance: "-42.5",
        })
        .await?;
        for (account, body) in [(eu.id, "=eu memo"), (us.id, "us memo")] {
            create!(Memo {
                account_id: account,
                body: body,
            })
            .await?;
        }
        Ok::<_, laravel::Error>(Seeded { eu: eu.id, us: us.id })
    })
    .await
    .expect("seeded")
}

async fn human(app: &Application, role: &str) -> String {
    common::token(app, &format!("user:{role}"), ActorKind::Human, &[role]).await
}

fn error_code(response: &TestResponse) -> Value {
    response.json()["error"]["code"].clone()
}

fn csv_lines(response: &TestResponse) -> Vec<String> {
    response.text().lines().map(str::to_owned).collect()
}

/// CSV on `/widgets/{id}`: the header, the rows, the totals; a number as is, a text formula
/// neutralized; the headers and the audit entry.
#[laravel::test(app = csv_app)]
async fn a_table_downloads_as_csv_with_its_totals(app: Application) {
    let seeded = seed(&app).await;
    let admin = human(&app, "admin").await;
    let reply = app
        .get(format!("{API}/widgets/account-report?format=csv"))
        .token(&admin)
        .await;
    reply.assert_ok();
    assert_eq!(reply.header("content-type"), Some("text/csv; charset=utf-8"));
    assert_eq!(
        reply.header("content-disposition"),
        Some("attachment; filename=\"account-report.csv\"")
    );
    assert_eq!(reply.header("cache-control"), Some("private, no-store"));
    assert_eq!(
        csv_lines(&reply),
        [
            "Account,Name,Balance,Site,By,At".to_owned(),
            format!(
                "\"Acme, Inc\",\"Acme, Inc\",100.25,https://example.com/a/{},agent:agent:bot,2026-01-02T03:04:05Z",
                seeded.eu
            ),
            format!(
                "'-x,'-x,-42.5,https://example.com/a/{},agent:agent:bot,2026-01-02T03:04:05Z",
                seeded.us
            ),
            ",Total,57.75,,,".to_owned(),
        ]
    );
    let audit: Value = app
        .get(format!("{API}/audit?event=widget.exported"))
        .token(&admin)
        .await
        .json();
    let entries = audit["data"].as_array().cloned().unwrap_or_default();
    assert_eq!(entries.len(), 1, "{audit}");
    assert_eq!(
        entries[0]["after"],
        json!({ "item": "account-report", "format": "csv", "rows": 2 })
    );
    assert_eq!(entries[0]["resource_slug"], Value::Null);
}

/// The page item route and the record widget route; the audit names the page or the
/// resource.
#[laravel::test(app = csv_app)]
async fn the_page_and_record_widget_routes_download_too(app: Application) {
    let seeded = seed(&app).await;
    let admin = human(&app, "admin").await;
    let page = app
        .get(format!("{API}/pages/reports/items/account-report?format=csv"))
        .token(&admin)
        .await;
    page.assert_ok();
    assert_eq!(csv_lines(&page).len(), 4);
    let record = app
        .get(format!(
            "{API}/resources/accounts/records/{}/widgets/account-memos?format=csv",
            seeded.eu
        ))
        .token(&admin)
        .await;
    record.assert_ok();
    assert_eq!(csv_lines(&record), ["Memo", "'=eu memo"]);
    assert_eq!(
        record.header("content-disposition"),
        Some("attachment; filename=\"account-memos.csv\"")
    );
    let audit: Value = app
        .get(format!("{API}/audit?event=widget.exported"))
        .token(&admin)
        .await
        .json();
    let mut entries: Vec<Value> = audit["data"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|entry| json!({ "resource": entry["resource_slug"], "after": entry["after"] }))
        .collect();
    entries.sort_by_key(|entry| entry["after"]["item"].to_string());
    assert_eq!(
        entries,
        [
            json!({ "resource": "accounts", "after": { "item": "account-memos", "format": "csv", "rows": 1 } }),
            json!({ "resource": null, "after": { "item": "account-report", "page": "reports", "format": "csv", "rows": 2 } }),
        ]
    );
}

/// A non-table, a table without `export_csv` and an unknown format are `400`; the
/// visibility `404` comes first.
#[laravel::test(app = csv_app)]
async fn what_cannot_be_exported_is_a_bad_request(app: Application) {
    seed(&app).await;
    let admin = human(&app, "admin").await;
    for path in [
        "/widgets/account-count?format=csv",
        "/widgets/quiet-table?format=csv",
        "/widgets/account-report?format=xml",
        "/pages/reports/items/account-report?format=xlsx",
    ] {
        let reply = app.get(format!("{API}{path}")).token(&admin).await;
        assert_eq!(reply.status().as_u16(), 400, "{path}: {}", reply.text());
        assert_eq!(error_code(&reply), "bad_request", "{path}");
    }
    let unavailable = app
        .get(format!("{API}/widgets/quiet-table?format=csv"))
        .token(&admin)
        .await;
    assert_eq!(unavailable.json()["error"]["key"], "error.export_unavailable");
    let clerk = human(&app, "clerk").await;
    let hidden = app
        .get(format!("{API}/widgets/quiet-table?format=csv"))
        .token(&clerk)
        .await;
    assert_eq!(hidden.status().as_u16(), 404, "a hidden item stays hidden");
}

/// CSV authorization: no `Op::Export` on a read resource or the parent resource is `403`.
#[laravel::test(app = csv_app)]
async fn csv_needs_export_on_every_read_and_the_parent(app: Application) {
    let seeded = seed(&app).await;
    let nocsv = human(&app, "nocsv").await;
    let json_reply = app.get(format!("{API}/widgets/account-report")).token(&nocsv).await;
    json_reply.assert_ok();
    for path in [
        "/widgets/account-report?format=csv".to_owned(),
        format!(
            "/resources/accounts/records/{}/widgets/account-memos?format=csv",
            seeded.eu
        ),
    ] {
        let reply = app.get(format!("{API}{path}")).token(&nocsv).await;
        assert_eq!(reply.status().as_u16(), 403, "{path}: {}", reply.text());
    }
}

/// CSV scoping: a narrower export scope narrows the rows and masks the keys outside it, also of a
/// resource the widget doesn't read; a record widget's parent outside it is `404`.
#[laravel::test(app = csv_app)]
async fn the_export_scope_narrows_rows_and_masks_keys(app: Application) {
    let seeded = seed(&app).await;
    let clerk = human(&app, "clerk").await;
    let report = app
        .get(format!("{API}/widgets/account-report?format=csv"))
        .token(&clerk)
        .await;
    report.assert_ok();
    let lines = csv_lines(&report);
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert!(lines[1].starts_with("\"Acme, Inc\""), "{lines:?}");
    let memos = app
        .get(format!("{API}/widgets/memo-report?format=csv"))
        .token(&clerk)
        .await;
    memos.assert_ok();
    assert_eq!(
        csv_lines(&memos),
        ["Account,Body", "\"Acme, Inc\",'=eu memo", ",us memo"],
        "the us account is outside the clerk's export scope"
    );
    // The JSON shows both: the list scope is wider.
    let json_memos: Value = app.get(format!("{API}/widgets/memo-report")).token(&clerk).await.json();
    assert_eq!(
        json_memos["data"]["data"]["rows"][1][0],
        json!(seeded.us),
        "{json_memos}"
    );
    // The parent visible in JSON, outside the export scope.
    let visible = app
        .get(format!(
            "{API}/resources/accounts/records/{}/widgets/account-memos",
            seeded.us
        ))
        .token(&clerk)
        .await;
    visible.assert_ok();
    let outside = app
        .get(format!(
            "{API}/resources/accounts/records/{}/widgets/account-memos?format=csv",
            seeded.us
        ))
        .token(&clerk)
        .await;
    assert_eq!(outside.status().as_u16(), 404, "{}", outside.text());
    let inside = app
        .get(format!(
            "{API}/resources/accounts/records/{}/widgets/account-memos?format=csv",
            seeded.eu
        ))
        .token(&clerk)
        .await;
    inside.assert_ok();
}

/// The CSV never reads or writes the item cache.
#[laravel::test(app = csv_app)]
async fn csv_skips_the_item_cache(app: Application) {
    seed(&app).await;
    let admin = human(&app, "admin").await;
    let rows = |body: &Value| body["data"]["data"]["rows"].as_array().map_or(0, Vec::len);
    let first: Value = app
        .get(format!("{API}/widgets/account-report"))
        .token(&admin)
        .await
        .json();
    let second: Value = app
        .get(format!("{API}/widgets/account-report"))
        .token(&admin)
        .await
        .json();
    assert_eq!(
        (rows(&first), second["data"]["cached"].clone()),
        (2, json!(true)),
        "{second}"
    );
    app.scope(async || {
        create!(Account {
            name: "New",
            region: "eu",
            balance: "1",
        })
        .await
    })
    .await
    .expect("created");
    let csv = app
        .get(format!("{API}/widgets/account-report?format=csv"))
        .token(&admin)
        .await;
    assert_eq!(csv_lines(&csv).len(), 5, "no cache read: {}", csv.text());
    let third: Value = app
        .get(format!("{API}/widgets/account-report"))
        .token(&admin)
        .await
        .json();
    assert_eq!(
        (rows(&third), third["data"]["cached"].clone()),
        (2, json!(true)),
        "no cache write"
    );
}

/// No CSV while viewing as someone.
#[laravel::test(app = csv_app)]
async fn no_csv_while_viewing_as_someone(app: Application) {
    seed(&app).await;
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let mia = common::user(&app, "mia@example.com", "clerk").await;
    let mut browser = crate::m18b_impersonation::Browser::sign_in(&app, &lena).await;
    browser
        .get(&app, "/widgets/account-report?format=csv")
        .await
        .assert_ok();
    browser.view_as(&app, &mia).await.assert_ok();
    let refused = browser.get(&app, "/widgets/account-report?format=csv").await;
    refused.assert_status(403);
    assert_eq!(refused.json()["error"]["key"], "impersonation.not_allowed");
}

// --- Item ETags ------------------------------------------------------------------------------------

fn etag(response: &TestResponse) -> String {
    response.header("etag").expect("an etag").to_owned()
}

/// A `304` on each of the four item routes, with the tag, `computed_at` and `cached`; `*`
/// never matches, a comma list does.
#[laravel::test(app = csv_app)]
async fn each_item_route_answers_304_for_its_tag(app: Application) {
    let seeded = seed(&app).await;
    let admin = human(&app, "admin").await;
    for path in [
        "/widgets/account-report".to_owned(),
        "/pages/reports/items/account-report".to_owned(),
        format!("/resources/accounts/records/{}/widgets/account-memos", seeded.eu),
        "/metrics/accounts/accounts".to_owned(),
    ] {
        let first = app.get(format!("{API}{path}")).token(&admin).await;
        first.assert_ok();
        let tag = etag(&first);
        assert!(tag.starts_with("W/\"") && tag.ends_with('"'), "{path}: {tag}");
        assert_eq!(first.header("cache-control"), Some("private, no-store"), "{path}");
        let again = app
            .get(format!("{API}{path}"))
            .token(&admin)
            .header("if-none-match", format!("W/\"nope\", {tag}"))
            .await;
        assert_eq!(again.status().as_u16(), 304, "{path}");
        assert_eq!(etag(&again), tag, "{path}");
        assert!(again.text().is_empty(), "{path}");
        let computed_at = again.header("x-backroom-computed-at").expect("computed at");
        assert!(
            computed_at.parse::<laravel::time::Timestamp>().is_ok(),
            "{path}: {computed_at}"
        );
        assert!(
            matches!(again.header("x-backroom-cached"), Some("true" | "false")),
            "{path}"
        );
        let star = app
            .get(format!("{API}{path}"))
            .token(&admin)
            .header("if-none-match", "*")
            .await;
        assert_eq!(star.status().as_u16(), 200, "{path}: `*` never matches an item");
    }
    let metrics = app.get(format!("{API}/metrics/accounts")).token(&admin).await;
    assert_eq!(metrics.header("cache-control"), Some("private, no-store"));
}

/// The tag varies with the credential, the range and the query; an item error has none.
#[laravel::test(app = csv_app)]
async fn the_tag_varies_with_the_caller_and_the_query(app: Application) {
    seed(&app).await;
    let one = human(&app, "admin").await;
    let two = human(&app, "admin").await;
    let tag = |token: String, path: &'static str| {
        let app = &app;
        async move { etag(&app.get(format!("{API}{path}")).token(&token).await) }
    };
    let base = tag(one.clone(), "/metrics/accounts/accounts").await;
    assert_eq!(base, tag(one.clone(), "/metrics/accounts/accounts").await, "stable");
    assert_ne!(base, tag(two, "/metrics/accounts/accounts").await, "another token");
    assert_ne!(
        tag(one.clone(), "/widgets/account-count").await,
        tag(one.clone(), "/widgets/account-count?range=90d").await,
        "another range"
    );
    assert_eq!(
        base,
        tag(one.clone(), "/metrics/accounts/accounts?fresh=1").await,
        "`fresh` isn't part of the variant"
    );
    let failed = app.get(format!("{API}/widgets/broken-report")).token(&one).await;
    assert_eq!(failed.status().as_u16(), 503);
    assert!(failed.header("etag").is_none(), "an item error has no tag");
    let csv = app
        .get(format!("{API}/widgets/account-report?format=csv"))
        .token(&one)
        .await;
    assert!(csv.header("etag").is_none(), "a CSV has no tag");
}

/// A tag issued before a record key's visibility was revoked never answers `304`.
#[laravel::test(app = csv_app)]
async fn a_revoked_key_changes_the_tag(app: Application) {
    let seeded = seed(&app).await;
    let eulist = human(&app, "eulist").await;
    let first = app.get(format!("{API}/widgets/memo-report")).token(&eulist).await;
    first.assert_ok();
    assert_eq!(first.json()["data"]["data"]["rows"][0][0], json!(seeded.eu));
    let tag = etag(&first);
    let eu = seeded.eu;
    app.scope(async move || {
        laravel::db::table("m27a_accounts")
            .filter(laravel::db::col("id").eq(eu))
            .update(laravel::db::values! { region: "us" })
            .await
    })
    .await
    .expect("moved");
    let after = app
        .get(format!("{API}/widgets/memo-report"))
        .token(&eulist)
        .header("if-none-match", &tag)
        .await;
    assert_eq!(after.status().as_u16(), 200);
    assert_eq!(after.json()["data"]["data"]["rows"][0][0], Value::Null);
}

/// Viewing as someone changes the tag.
#[laravel::test(app = csv_app)]
async fn viewing_as_someone_changes_the_tag(app: Application) {
    seed(&app).await;
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let mia = common::user(&app, "mia@example.com", "admin").await;
    let mut browser = crate::m18b_impersonation::Browser::sign_in(&app, &lena).await;
    let own = etag(&browser.get(&app, "/widgets/account-report").await);
    let mia_own = crate::m18b_impersonation::Browser::sign_in(&app, &mia).await;
    let theirs = etag(&mia_own.get(&app, "/widgets/account-report").await);
    let clerk = common::user(&app, "clerk@example.com", "clerk").await;
    browser.view_as(&app, &clerk).await.assert_ok();
    let viewing = etag(&browser.get(&app, "/widgets/account-report").await);
    assert_ne!(own, theirs, "another person");
    assert_ne!(own, viewing, "viewing as someone");
}

// --- Page tabs ------------------------------------------------------------------------------------

fn tabs_app() -> Application {
    common::configure_with(
        csv_panel().page(
            Page::new("desk", "Desk")
                .widget(account_count)
                .tab("memos", "Memos", |tab| tab.widget(memo_report))
                .tab("admin", "Admin", |tab| tab.widget(quiet_table)),
        ),
    )
    .create()
}

fn page_of(manifest: &Value, id: &str) -> Value {
    manifest["pages"]
        .as_array()
        .and_then(|pages| pages.iter().find(|page| page["id"] == id))
        .cloned()
        .unwrap_or(Value::Null)
}

fn section_items(sections: &Value) -> Vec<Vec<String>> {
    sections
        .as_array()
        .map(|sections| {
            sections
                .iter()
                .map(|section| {
                    section["items"]
                        .as_array()
                        .map(|items| {
                            items
                                .iter()
                                .map(|item| item["id"].as_str().unwrap_or_default().to_owned())
                                .collect()
                        })
                        .unwrap_or_default()
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Shared blocks stay in `sections`; each tab lists its own; a tab the actor sees nothing of
/// is omitted, and a page visible only through a tab is visible.
#[laravel::test(app = tabs_app)]
async fn the_manifest_gives_each_visible_tab_its_sections(app: Application) {
    let admin = human(&app, "admin").await;
    let manifest: Value = app.get(format!("{API}/schema")).token(&admin).await.json();
    let desk = page_of(&manifest, "desk");
    assert_eq!(section_items(&desk["sections"]), [["account-count"]], "{desk}");
    let tabs = desk["tabs"].as_array().cloned().unwrap_or_default();
    assert_eq!(
        tabs.iter()
            .map(|tab| (tab["id"].clone(), tab["label"].clone(), section_items(&tab["sections"])))
            .collect::<Vec<_>>(),
        [
            (json!("memos"), json!("Memos"), vec![vec!["memo-report".to_owned()]]),
            (json!("admin"), json!("Admin"), vec![vec!["quiet-table".to_owned()]]),
        ]
    );
    let reports = page_of(&manifest, "reports");
    assert!(reports.get("tabs").is_none(), "no tabs, no key: {reports}");

    let clerk = human(&app, "clerk").await;
    let manifest: Value = app.get(format!("{API}/schema")).token(&clerk).await.json();
    let desk = page_of(&manifest, "desk");
    assert_eq!(desk["sections"], json!([]), "{desk}");
    let tabs: Vec<Value> = desk["tabs"].as_array().cloned().unwrap_or_default();
    assert_eq!(tabs.len(), 1, "the admin tab is empty for a clerk: {desk}");
    assert_eq!(tabs[0]["id"], "memos");
    // Every item resolves through the page, whatever the tab.
    let item = app
        .get(format!("{API}/pages/desk/items/memo-report"))
        .token(&clerk)
        .await;
    item.assert_ok();
}

/// `pages_list` names each visible tab's items and sections; `pages_get` returns every item.
#[laravel::test(app = tabs_app)]
async fn pages_list_names_the_tabs(app: Application) {
    seed(&app).await;
    let admin = human(&app, "admin").await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let listed = common::mcp_call(&app, &admin_agent, "pages_list", json!({})).await;
    let desk = page_of(&listed, "desk");
    assert_eq!(
        desk["tabs"],
        json!([
            { "id": "memos", "label": "Memos", "items": ["memo-report"], "sections": [] },
            { "id": "admin", "label": "Admin", "items": ["quiet-table"], "sections": [] },
        ]),
        "{desk}"
    );
    let got = common::mcp_call(&app, &admin_agent, "pages_get", json!({ "id": "desk" })).await;
    let ids: Vec<Value> = got["items"]
        .as_array()
        .map(|items| items.iter().map(|item| item["id"].clone()).collect())
        .unwrap_or_default();
    assert_eq!(
        ids,
        [json!("account-count"), json!("memo-report"), json!("quiet-table")],
        "{got}"
    );
}

// --- Page-owned actions ---------------------------------------------------------------------------

/// Checks the links.
#[backroom::action(standalone, read_only, roles("admin", "clerk"))]
async fn check_links() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Links fine."))
}

/// Rebuilds the cache (people only).
#[backroom::action(standalone, read_only, roles("admin", "clerk"), human_only)]
async fn rebuild_cache() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Rebuilt."))
}

/// Purges everything (admins only).
#[backroom::action(standalone, read_only, roles("admin"))]
async fn purge_all() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Purged."))
}

fn ops_app() -> Application {
    common::configure_with(
        csv_panel()
            .page(
                Page::new("ops", "Operations")
                    .standalone_action(check_links)
                    .standalone_action(rebuild_cache)
                    .standalone_action(purge_all),
            )
            .page(
                Page::new("quiet-ops", "Quiet")
                    .human_only()
                    .standalone_action(check_links),
            )
            .page(
                Page::new("admin-ops", "Admin ops")
                    .roles(["admin"])
                    .standalone_action(check_links),
            ),
    )
    .create()
}

async fn agent(app: &Application, role: &str) -> String {
    common::token(app, &format!("agent:{role}"), ActorKind::Agent, &[role]).await
}

async fn run_page(app: &Application, raw: &str, slug: &str, action: &str, body: Value) -> TestResponse {
    app.post(format!("{API}/resources/{slug}/actions/{action}"))
        .token(raw)
        .json(body)
        .await
}

/// The JSON-RPC reply to a `tools/call` (an unknown tool's refusal included), without its trace id
/// and its text copy, so two refusals compare.
async fn mcp_raw(app: &Application, raw: &str, name: &str, arguments: Value) -> Value {
    let response = app
        .post("/api/admin/mcp")
        .token(raw)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": arguments } }))
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    let mut reply = response.json();
    let result = &mut reply["result"];
    if let Some(error) = result["structuredContent"]["error"].as_object_mut() {
        error.remove("trace_id");
    }
    if let Some(content) = result.as_object_mut() {
        content.remove("content");
    }
    reply
}

/// A refusal without its trace id, so two refusals compare.
fn refusal(response: &TestResponse) -> (u16, Value) {
    let mut body = response.json();
    if let Some(error) = body.get_mut("error").and_then(Value::as_object_mut) {
        error.remove("trace_id");
    }
    (response.status().as_u16(), body)
}

/// A page action runs over REST as `page.{id}` and over MCP as `page_{id}_action_{name}`.
#[laravel::test(app = ops_app)]
async fn a_page_action_runs_over_rest_and_mcp(app: Application) {
    let clerk = human(&app, "clerk").await;
    let response = run_page(&app, &clerk, "page.ops", "check_links", json!({})).await;
    response.assert_ok();
    assert_eq!(response.json()["message"], "Links fine.", "{}", response.text());
    let rebuilt = run_page(&app, &clerk, "page.ops", "rebuild_cache", json!({})).await;
    rebuilt.assert_ok();

    let bot = agent(&app, "clerk").await;
    let tools: Vec<String> = common::mcp_tools(&app, &bot)
        .await
        .iter()
        .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
        .filter(|name| name.starts_with("page_"))
        .collect();
    assert_eq!(tools, ["page_ops_action_check_links"], "no people-only action or page");
    let ran = common::mcp_call(&app, &bot, "page_ops_action_check_links", json!({})).await;
    assert_eq!(ran["message"], "Links fine.", "{ran}");

    let audit = app
        .get(format!("{API}/audit?resource=page.ops"))
        .token(&human(&app, "admin").await)
        .await;
    audit.assert_ok();
    let rows = audit.json()["data"].as_array().cloned().unwrap_or_default();
    assert!(
        rows.iter()
            .any(|row| row["resource_slug"] == "page.ops" && row["action_name"] == "check_links"),
        "{rows:?}"
    );
}

/// A page action the actor can't see is refused exactly as an unknown one, before its body
/// is read.
#[laravel::test(app = ops_app)]
async fn hidden_page_actions_answer_as_unknown(app: Application) {
    let clerk = human(&app, "clerk").await;
    let unknown = refusal(&run_page(&app, &clerk, "page.ops", "nope", json!({})).await);
    assert_eq!(unknown.0, 404, "{unknown:?}");
    for (slug, action) in [
        ("page.ops", "purge_all"),
        ("page.admin-ops", "check_links"),
        ("page.nope", "check_links"),
        ("PAGE.ops", "check_links"),
    ] {
        let hidden = run_page(&app, &clerk, slug, action, json!("not an object")).await;
        assert_eq!(refusal(&hidden), unknown, "{slug} {action}");
        let dry = app
            .post(format!("{API}/resources/{slug}/actions/{action}/dry-run"))
            .token(&clerk)
            .json(json!("not an object"))
            .await;
        assert_eq!(refusal(&dry), unknown, "dry-run {slug} {action}");
    }
    // Visible, the same malformed body is the run's own error.
    let malformed = run_page(&app, &clerk, "page.ops", "check_links", json!("not an object")).await;
    assert_ne!(malformed.status().as_u16(), 404, "{}", malformed.text());

    let bot = agent(&app, "clerk").await;
    let unknown = mcp_raw(&app, &bot, "page_ops_action_nope", json!({ "bogus": 1 })).await;
    for tool in [
        "page_ops_action_rebuild_cache",
        "page_ops_action_purge_all",
        "page_quiet-ops_action_check_links",
        "page_admin-ops_action_check_links",
    ] {
        let hidden = mcp_raw(&app, &bot, tool, json!({ "bogus": 1 })).await;
        assert_eq!(hidden, unknown, "{tool}");
    }
}

/// The owner has no CRUD routes and no listing shows it.
#[laravel::test(app = ops_app)]
async fn the_owner_is_no_resource(app: Application) {
    let admin = human(&app, "admin").await;
    for path in [
        "/resources/page.ops",
        "/resources/page.ops/records/1",
        "/resources/page.ops/export",
    ] {
        let response = app.get(format!("{API}{path}")).token(&admin).await;
        assert_eq!(response.status().as_u16(), 404, "{path}: {}", response.text());
    }
    let manifest: Value = app.get(format!("{API}/schema")).token(&admin).await.json();
    let slugs: Vec<Value> = manifest["resources"]
        .as_array()
        .map(|resources| resources.iter().map(|resource| resource["slug"].clone()).collect())
        .unwrap_or_default();
    assert!(
        !slugs
            .iter()
            .any(|slug| slug.as_str().is_some_and(|slug| slug.starts_with("page."))),
        "{slugs:?}"
    );
    let ops = page_of(&manifest, "ops");
    let names: Vec<Value> = ops["actions"]
        .as_array()
        .map(|actions| {
            actions
                .iter()
                .map(|action| json!([action["resource"], action["action"]]))
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(
        names,
        [
            json!(["page.ops", "check_links"]),
            json!(["page.ops", "rebuild_cache"]),
            json!(["page.ops", "purge_all"]),
        ],
        "{ops}"
    );
    let badges = app.get(format!("{API}/badges")).token(&admin).await;
    assert!(!badges.text().contains("page."), "{}", badges.text());

    let bot = agent(&app, "admin").await;
    let tools = common::mcp_tools(&app, &bot).await;
    // The audit log is a person's to read.
    let people = common::person_tools(&app, "user:1", &["admin"]).await;
    let audit = people
        .iter()
        .find(|tool| tool["name"] == "audit_list")
        .expect("audit_list");
    let filter: Vec<Value> = audit["inputSchema"]["properties"]["resource"]["enum"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    for slug in ["page.ops", "page.quiet-ops", "page.admin-ops"] {
        assert!(filter.contains(&json!(slug)), "{slug}: {filter:?}");
    }
    assert!(!filter.contains(&json!("page.reports")), "no page actions: {filter:?}");
    let names: Vec<String> = tools
        .iter()
        .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
        .filter(|name| name.starts_with("page_"))
        .collect();
    assert_eq!(
        names,
        [
            "page_ops_action_check_links",
            "page_ops_action_purge_all",
            "page_admin-ops_action_check_links"
        ]
    );
    let listed = common::mcp_call(&app, &bot, "pages_list", json!({})).await;
    assert_eq!(
        page_of(&listed, "ops")["actions"],
        json!(["page_ops_action_check_links", "page_ops_action_purge_all"]),
        "{listed}"
    );
}

fn tenant_app() -> Application {
    common::configure_with(
        crate::m22b_reads::panel().page(Page::new("ops", "Operations").standalone_action(check_links)),
    )
    .create()
}

/// Under tenancy a bound actor without a tenant is refused visibly; with one, or exempt, the
/// action runs unscoped.
#[laravel::test(app = tenant_app)]
async fn a_bound_actor_needs_a_tenant(app: Application) {
    // A token needs the claim; a person's comes from the resolver, so one without a team is bound
    // with no tenant.
    let lost = crate::m22b_reads::person(&app, "lost@example.com", "admin").await;
    let refused = run_page(&app, &lost, "page.ops", "check_links", json!("not an object")).await;
    assert_eq!(refused.status().as_u16(), 403, "{}", refused.text());
    assert_eq!(
        refused.json()["error"]["key"],
        "refusal.no_tenant",
        "{}",
        refused.text()
    );

    let bound = crate::m22b_reads::agent(&app, "agent:bound", &["clerk"], json!({ "team_id": 1 })).await;
    let ran = run_page(&app, &bound, "page.ops", "check_links", json!({})).await;
    ran.assert_ok();
    let mcp = common::mcp_call(&app, &bound, "page_ops_action_check_links", json!({})).await;
    assert_eq!(mcp["message"], "Links fine.", "{mcp}");
    let exempt = crate::m22b_reads::person(&app, "root@example.com", "admin,platform").await;
    run_page(&app, &exempt, "page.ops", "check_links", json!({}))
        .await
        .assert_ok();
}

// --- The approvals key ----------------------------------------------------------------------------

/// Publishes the page (approved by an admin).
#[backroom::action(standalone, mutating, roles("admin", "clerk"), approval(by("admin")))]
async fn publish_page() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Published."))
}

/// Publishes the desk (any reader may ask; the page narrows who sees it).
#[backroom::action(standalone, mutating, roles("admin", "clerk", "viewer"), approval(by("admin")))]
async fn publish_desk() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Published."))
}

fn gated_app() -> Application {
    common::configure_with(
        csv_panel()
            .page(Page::new("ops", "Operations").standalone_action(publish_page))
            .page(
                Page::new("desk", "Desk")
                    .roles(["admin", "clerk"])
                    .standalone_action(publish_desk),
            )
            .page(Page::new("ops-2", "Operations 2").standalone_action(publish_page)),
    )
    .create()
}

/// One retry key on two pages' `publish_page` makes two approvals, each replayed on its own.
#[laravel::test(app = gated_app)]
async fn two_pages_never_share_a_retry_key(app: Application) {
    let bot = agent(&app, "clerk").await;
    let mut ids = Vec::new();
    for slug in ["page.ops", "page.ops-2", "page.ops"] {
        let response = run_page(&app, &bot, slug, "publish_page", json!({ "idempotency_key": "k1" })).await;
        assert_eq!(response.status().as_u16(), 202, "{slug}: {}", response.text());
        ids.push(response.json()["approval_id"].clone());
    }
    assert_ne!(ids[0], ids[1], "{ids:?}");
    assert_eq!(ids[0], ids[2], "the retry replays: {ids:?}");
    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM backroom_approvals WHERE resource_slug LIKE 'page.%'"
        )
        .await,
        2
    );
}

/// `backroom:inspect page.{id}` reports the page's own actions; the capability snapshot
/// (version 2) lists them by page under `page_actions`, and a change there is one diff line.
#[laravel::test(app = ops_app)]
async fn inspect_and_snapshots_list_page_actions(app: Application) {
    let run = app
        .command("backroom:inspect page.ops --kind agent --role clerk --json")
        .await;
    run.assert_successful();
    let report: Value = serde_json::from_str(run.output().trim()).expect("JSON");
    assert_eq!(report["page"], "ops", "{report}");
    let actions = &report["page_actions"];
    assert_eq!(actions["check_links"]["access"], "allow", "{report}");
    assert_eq!(actions["check_links"]["tool"], "page_ops_action_check_links");
    assert_eq!(actions["rebuild_cache"]["access"], "deny", "human-only: {report}");
    assert_eq!(actions["purge_all"]["access"], "deny", "admins only: {report}");
    let text = app.command("backroom:inspect page.ops --kind human --role clerk").await;
    text.assert_successful();
    assert!(
        text.output().contains("Page actions of page `ops`"),
        "{}",
        text.output()
    );
    assert!(text.output().contains("rebuild_cache"), "{}", text.output());

    let run = app.command("backroom:inspect --all --actor agent:clerk --json").await;
    run.assert_successful();
    let snapshot: Value = serde_json::from_str(run.output().trim()).expect("JSON");
    assert_eq!(snapshot["version"], 2);
    let pages = &snapshot["actors"][0]["page_actions"];
    assert_eq!(pages["ops"]["check_links"]["access"], "allow", "{pages}");
    assert_eq!(
        pages["quiet-ops"]["check_links"]["access"], "deny",
        "the page isn't for agents: {pages}"
    );
    assert!(snapshot["actors"][0]["resources"].get("page.ops").is_none());
    let mut old = snapshot.clone();
    old["actors"][0]["page_actions"]["ops"]["check_links"]["access"] = "deny".into();
    assert_eq!(
        backroom::inspect::diff(&old, &snapshot),
        ["agent:clerk@mcp › page_actions › ops › check_links › access: deny → allow"]
    );
}

// --- Action groups ----------------------------------------------------------------------------------

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct NoteInput {
    /// A note for the log.
    pub note: String,
}

/// Approves every waiting account.
#[backroom::action(standalone, mutating, roles("admin", "clerk"))]
async fn approve_all(input: NoteInput) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Approved: {}.", input.note)))
}

/// Holds every waiting account.
#[backroom::action(standalone, mutating, roles("admin"))]
async fn hold_all(input: NoteInput) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Held: {}.", input.note)))
}

fn groups_app() -> Application {
    common::configure_with(
        csv_panel().page(
            Page::new("desk", "Desk")
                .standalone_action(check_links)
                .standalone_action(rebuild_cache)
                .standalone_action(approve_all)
                .standalone_action(hold_all)
                .widget(account_count)
                .action_group("Maintenance", ["rebuild_cache"])
                .section_id("upkeep")
                .tab("queue", "Queue", |tab| tab.actions_inline(["approve_all", "hold_all"])),
        ),
    )
    .create()
}

/// A group is a section of its own (`actions-{n}` unless named), its actions leave the
/// header, an action the actor may not run isn't shown, and a group with none isn't either.
#[laravel::test(app = groups_app)]
async fn action_groups_are_sections(app: Application) {
    let admin = human(&app, "admin").await;
    let manifest: Value = app.get(format!("{API}/schema")).token(&admin).await.json();
    let desk = page_of(&manifest, "desk");
    let header: Vec<Value> = desk["actions"]
        .as_array()
        .map(|actions| actions.iter().map(|action| action["action"].clone()).collect())
        .unwrap_or_default();
    assert_eq!(
        header,
        [json!("check_links")],
        "grouped actions leave the header: {desk}"
    );
    let group = desk["sections"]
        .as_array()
        .and_then(|sections| sections.iter().find(|section| section["kind"] == "actions"))
        .cloned()
        .unwrap_or(Value::Null);
    assert_eq!(group["id"], "upkeep", "{desk}");
    assert_eq!(group["label"], "Maintenance");
    assert_eq!(group["inline"], false);
    assert_eq!(group["actions"][0]["resource"], "page.desk");
    assert_eq!(group["actions"][0]["action"], "rebuild_cache");
    let inline = &desk["tabs"][0]["sections"][0];
    assert_eq!(inline["kind"], "actions", "{desk}");
    assert_eq!(inline["id"], "actions-2");
    assert_eq!(inline["label"], Value::Null);
    assert_eq!(inline["inline"], true);
    let names: Vec<Value> = inline["actions"]
        .as_array()
        .map(|actions| actions.iter().map(|action| action["action"].clone()).collect())
        .unwrap_or_default();
    assert_eq!(names, [json!("approve_all"), json!("hold_all")]);

    // A clerk can't hold; an agent clerk can't rebuild (people only): the group goes.
    let bot = agent(&app, "clerk").await;
    let manifest: Value = app.get(format!("{API}/schema")).token(&bot).await.json();
    let desk = page_of(&manifest, "desk");
    assert!(
        !desk["sections"]
            .as_array()
            .is_some_and(|sections| sections.iter().any(|section| section["kind"] == "actions")),
        "{desk}"
    );
    let names: Vec<Value> = desk["tabs"][0]["sections"][0]["actions"]
        .as_array()
        .map(|actions| actions.iter().map(|action| action["action"].clone()).collect())
        .unwrap_or_default();
    assert_eq!(names, [json!("approve_all")], "{desk}");
    let listed = common::mcp_call(&app, &bot, "pages_list", json!({})).await;
    assert_eq!(
        page_of(&listed, "desk")["actions"],
        json!(["page_desk_action_check_links", "page_desk_action_approve_all"]),
        "{listed}"
    );
    let ran = common::mcp_call(
        &app,
        &bot,
        "page_desk_action_approve_all",
        json!({ "input": { "note": "ok" } }),
    )
    .await;
    assert_eq!(ran["message"], "Approved: ok.", "{ran}");
}

/// A read-only agent isn't offered a writing page action. Its call answers as a nonexistent tool
/// and runs nothing, and the refusal is audited as the REST route's is.
#[laravel::test(app = groups_app)]
async fn an_unlisted_page_actions_refusal_is_audited(app: Application) {
    let admin = human(&app, "admin").await;
    let read_only = common::token_with(&app, "agent:reader", ActorKind::Agent, &["admin"], true).await;
    let tools = common::mcp_tools(&app, &read_only).await;
    assert!(!tools.iter().any(|tool| tool["name"] == "page_desk_action_approve_all"));
    let denied = |app: &Application| {
        let (app, admin) = (app.clone(), admin.clone());
        async move {
            let page: Value = app
                .get(format!("{API}/audit?outcome=denied&resource=page.desk"))
                .token(&admin)
                .await
                .json();
            page["data"].as_array().map_or(0, Vec::len)
        }
    };
    let input = json!({ "input": { "note": "ok" } });
    let rest = run_page(&app, &read_only, "page.desk", "approve_all", input.clone()).await;
    assert_eq!(rest.status(), 403, "{}", rest.text());
    assert_eq!(denied(&app).await, 1, "the REST refusal");
    let mcp = common::mcp_call(&app, &read_only, "page_desk_action_approve_all", input).await;
    assert_eq!(mcp["error"]["code"], "not_found", "{mcp}");
    assert_eq!(denied(&app).await, 2, "the MCP refusal too");
}

// --- Page badges --------------------------------------------------------------------------------------

fn badges_app() -> Application {
    common::configure_with(
        csv_panel()
            .page(
                Page::new("desk", "Desk")
                    .widget(account_count)
                    .badge::<Account>(Tone::Warning),
            )
            .page(
                Page::new("eu-desk", "EU desk")
                    .widget(memo_report)
                    .badge_view::<Account>("eu", Tone::Critical),
            )
            .page(
                Page::new("us-desk", "US desk")
                    .widget(quiet_table)
                    .badge_view::<Account>("us", Tone::Info),
            )
            .page(
                Page::new("vault", "Vault")
                    .roles(["admin"])
                    .widget(broken_report)
                    .badge::<Memo>(Tone::Neutral),
            ),
    )
    .create()
}

/// `/badges` gives each admitted page's badge under `pages`, counted as the resource's own
/// (the `List` scope, a view's availability); the manifest marks a page with one.
#[laravel::test(app = badges_app)]
async fn pages_have_badges(app: Application) {
    let admin = human(&app, "admin").await;
    // No badge at zero.
    let empty = app.get(format!("{API}/badges")).token(&admin).await.json();
    assert!(empty["pages"].get("desk").is_none(), "{empty}");
    seed(&app).await;
    let badges = app.get(format!("{API}/badges")).token(&admin).await;
    badges.assert_ok();
    let pages = &badges.json()["pages"];
    assert_eq!(pages["desk"]["count"], 2, "{pages}");
    assert_eq!(pages["desk"]["tone"], "warning");
    assert_eq!(pages["eu-desk"]["count"], 1);
    assert_eq!(pages["eu-desk"]["view"], "eu");
    assert_eq!(pages["us-desk"]["count"], 1);
    assert_eq!(pages["vault"]["count"], 2);
    let manifest: Value = app.get(format!("{API}/schema")).token(&admin).await.json();
    assert_eq!(page_of(&manifest, "desk")["badge"], true);
    assert!(page_of(&manifest, "reports").get("badge").is_none());

    // `eulist` lists EU accounts only and gets no `us` view; the vault doesn't admit them.
    let eulist = human(&app, "eulist").await;
    let pages = app.get(format!("{API}/badges")).token(&eulist).await.json()["pages"].clone();
    assert_eq!(pages["desk"]["count"], 1, "{pages}");
    assert_eq!(pages["eu-desk"]["count"], 1);
    assert!(pages.get("us-desk").is_none(), "{pages}");
    assert!(pages.get("vault").is_none(), "{pages}");
}

// --- Code in a key-value card ---------------------------------------------------------------------------

#[backroom::widget(roles("admin"))]
async fn build_config(_: &AdminContext, _: WidgetQuery) -> backroom::Result<KeyValueData> {
    Ok(KeyValueData::new()
        .entry("Version", "1.2.3", None)
        .code("Config", "[server]\nport = 8080\n<script>"))
}

#[backroom::widget(roles("admin"))]
async fn huge_config(_: &AdminContext, _: WidgetQuery) -> backroom::Result<KeyValueData> {
    Ok(KeyValueData::new().code("Config", "x".repeat(64 * 1024 + 1)))
}

fn code_app() -> Application {
    common::configure_with(csv_panel().page(Page::new("system", "System").widget(build_config).widget(huge_config)))
        .create()
}

/// A code entry is marked `code: true` and keeps its text; more than 64 KiB fails the item.
#[laravel::test(app = code_app)]
async fn key_value_cards_carry_code(app: Application) {
    let admin = human(&app, "admin").await;
    let item = app
        .get(format!("{API}/pages/system/items/build-config"))
        .token(&admin)
        .await;
    item.assert_ok();
    let entries = item.json()["data"]["data"]["entries"].clone();
    assert_eq!(entries[0].get("code"), None, "only a code entry says so: {entries}");
    assert_eq!(entries[1]["code"], true, "{entries}");
    assert_eq!(entries[1]["value"], "[server]\nport = 8080\n<script>");
    let huge = app
        .get(format!("{API}/pages/system/items/huge-config"))
        .token(&admin)
        .await;
    assert!(huge.json()["data"]["error"].is_object(), "{}", huge.text());
}

/// A widget reads up to its own `max_rows`; a limit of 0 or over the cap is `Invalid`
/// (`422`), naming the numbers.
#[laravel::test(app = csv_app)]
async fn row_limits_follow_the_widgets_cap(app: Application) {
    seed(&app).await;
    let admin = human(&app, "admin").await;
    let wide = app
        .get(format!("{API}/pages/caps/items/wide-report"))
        .token(&admin)
        .await;
    wide.assert_ok();
    for (item, limit) in [("over-cap-report", "not 51."), ("zero-rows-report", "not 0.")] {
        let refused = app.get(format!("{API}/pages/caps/items/{item}")).token(&admin).await;
        assert_eq!(refused.status().as_u16(), 422, "{item}: {}", refused.text());
        let body = refused.text();
        assert!(body.contains("1 to 50 rows") && body.contains(limit), "{item}: {body}");
    }
}

/// Sweeps in a worker (a queued page action).
#[backroom::action(standalone, mutating, roles("admin"), queued)]
async fn sweep_later() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Swept."))
}

fn queued_page_app() -> Application {
    common::configure_with(csv_panel().page(Page::new("jobs", "Jobs").standalone_action(sweep_later))).create()
}

fn tool_names(tools: &[Value]) -> Vec<String> {
    tools
        .iter()
        .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
        .collect()
}

/// A page's queued action is a run like any other, so the run tools are listed for it even
/// when no resource has a queued action.
#[laravel::test(app = queued_page_app)]
async fn a_queued_page_action_lists_the_run_tools(app: Application) {
    let admin = agent(&app, "admin").await;
    let names = tool_names(&common::mcp_tools(&app, &admin).await);
    for tool in ["runs_get", "runs_list", "runs_cancel"] {
        assert!(names.iter().any(|name| name == tool), "{tool}: {names:?}");
    }
}

/// Without one, they aren't.
#[laravel::test(app = ops_app)]
async fn without_a_queued_action_there_are_no_run_tools(app: Application) {
    let admin = agent(&app, "admin").await;
    let names = tool_names(&common::mcp_tools(&app, &admin).await);
    assert!(!names.iter().any(|name| name.starts_with("runs_")), "{names:?}");
}

fn uploads_app() -> Application {
    use crate::m17_files_fixtures as files;
    common::configure_with(files::panel(|u| u).page(Page::new("ops", "Operations").standalone_action(check_links)))
        .create()
}

/// The upload routes answer a page's action resource as an unknown slug.
#[laravel::test(app = uploads_app)]
async fn uploads_answer_a_page_owner_as_unknown(app: Application) {
    use crate::m17_files_fixtures as files;
    files::fake_local(&app).await;
    let admin = human(&app, "admin").await;
    let page = files::post(
        &app,
        &admin,
        files::upload_form("page.ops", "id", "a.png", &files::png(64)),
    )
    .await;
    let unknown = files::post(
        &app,
        &admin,
        files::upload_form("page.nope", "id", "a.png", &files::png(64)),
    )
    .await;
    assert_eq!(refusal(&page), refusal(&unknown));
    assert_eq!(page.status().as_u16(), 404, "{}", page.text());
}

/// Inspect and the snapshot fold a page action's availability in, as for a resource's: a
/// read-only actor is allowed the mutating page action but can't run it.
#[laravel::test(app = queued_page_app)]
async fn a_read_only_actor_sees_a_mutating_page_action_unavailable(app: Application) {
    let run = app
        .command("backroom:inspect page.jobs --kind human --role admin --read-only --json")
        .await;
    run.assert_successful();
    let report: Value = serde_json::from_str(run.output().trim()).expect("JSON");
    let sweep = &report["page_actions"]["sweep_later"];
    assert_eq!(sweep["access"], "allow", "{report}");
    assert_eq!(sweep["available"], false, "{report}");
    let writer = app
        .command("backroom:inspect page.jobs --kind human --role admin --json")
        .await;
    let report: Value = serde_json::from_str(writer.output().trim()).expect("JSON");
    assert_eq!(report["page_actions"]["sweep_later"]["available"], true, "{report}");
    let text = app
        .command("backroom:inspect page.jobs --kind human --role admin --read-only")
        .await;
    assert!(
        text.output().contains("allow; unavailable mutating"),
        "the text says so too: {}",
        text.output()
    );
    let run = app
        .command("backroom:inspect --all --actor human:admin:ro --json")
        .await;
    run.assert_successful();
    let snapshot: Value = serde_json::from_str(run.output().trim()).expect("JSON");
    assert_eq!(
        snapshot["actors"][0]["page_actions"]["jobs"]["sweep_later"]["access"],
        json!({ "unavailable": "allow" }),
        "{snapshot}"
    );
}

/// A page action's preflight holds a delegated token to its owner's live roles: once the owner loses the
/// action's role, a malformed request gets the unknown action's `404`, not a `422` that would tell
/// the action exists. (The token's own roles already follow the owner's live ones; the
/// preflight's owner check is a second layer over that.)
#[laravel::test(app = ops_app)]
async fn the_preflight_holds_a_delegated_token_to_its_owner(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let minted = app
        .scope(async move || {
            backroom::panel()
                .await?
                .mint(backroom::Token::delegated(ada.id, "helper").roles(["admin"]))
                .await
        })
        .await
        .expect("minted");
    let raw = minted.secret.expose().to_owned();
    let malformed = json!({ "target_ids": [], "input": 5 });
    let before = run_page(&app, &raw, "page.ops", "purge_all", malformed.clone()).await;
    assert_eq!(before.status().as_u16(), 422, "{}", before.text());
    let ada_id = ada.id;
    app.scope(async move || {
        laravel::db::table("users")
            .filter(laravel::db::col("id").eq(ada_id))
            .update(laravel::db::values! { role: "clerk".to_owned() })
            .await
    })
    .await
    .expect("role set");
    let after = run_page(&app, &raw, "page.ops", "purge_all", malformed.clone()).await;
    let unknown = run_page(&app, &raw, "page.ops", "no_such_action", malformed).await;
    assert_eq!(refusal(&after), refusal(&unknown));
    assert_eq!(after.status().as_u16(), 404, "{}", after.text());
}

/// Approving re-checks the requester against the action and the page: a person who lost
/// the action's role (`publish_page`), or only the page's (`publish_desk` still allows `viewer`,
/// the desk doesn't), since asking gets nothing run on their behalf.
#[laravel::test(app = gated_app)]
async fn an_approval_rechecks_the_requesters_admission(app: Application) {
    let admin = human(&app, "admin").await;
    for (n, (slug, action)) in [("page.ops", "publish_page"), ("page.desk", "publish_desk")]
        .into_iter()
        .enumerate()
    {
        let ada = common::user(&app, &format!("ada{n}@example.com"), "clerk").await;
        let raw = common::token(&app, &format!("user:{}", ada.id), ActorKind::Human, &["clerk"]).await;
        let requested = run_page(&app, &raw, slug, action, json!({})).await;
        assert_eq!(requested.status().as_u16(), 202, "{slug}: {}", requested.text());
        let approval = requested.json()["approval_id"].as_str().expect("approval").to_owned();
        let report = app.command("backroom:preflight --strict --json").await;
        report.assert_successful();
        let body: Value = serde_json::from_str(report.output()).unwrap();
        assert!(
            body["groups"]
                .as_array()
                .unwrap()
                .iter()
                .any(|g| g["resource"] == slug && g["action"] == action && g["verdict"] == "compatible"),
            "{body}"
        );
        let ada_id = ada.id;
        app.scope(async move || {
            laravel::db::table("users")
                .filter(laravel::db::col("id").eq(ada_id))
                .update(laravel::db::values! { role: "viewer".to_owned() })
                .await
        })
        .await
        .expect("role set");
        let approved = app
            .post(format!("{API}/approvals/{approval}/approve"))
            .token(&admin)
            .json(json!({}))
            .await;
        assert_eq!(approved.status().as_u16(), 403, "{slug}: {}", approved.text());
        assert_eq!(approved.json()["error"]["key"], "refusal.no_longer_allowed", "{slug}");
    }
}

#[path = "../../../backroom-contract/tests/support/openapi.rs"]
mod openapi;

#[laravel::test(app=ops_app)]
async fn openapi_expands_page_only_actions_and_advertises_the_item_csv(app: Application) {
    let run = app
        .command("backroom:openapi --surface api --kind agent --role clerk")
        .await;
    run.assert_successful();
    let doc: Value = serde_json::from_str(run.output()).unwrap();
    let paths = &doc["paths"];
    assert!(paths["/resources/page.ops/actions/check_links"]["post"].is_object());
    assert!(paths.get("/resources/page.ops").is_none());
    assert!(paths.get("/resources/page.ops/actions/rebuild_cache").is_none());

    seed(&app).await;
    let admin = human(&app, "admin").await;
    let run = app
        .command("backroom:openapi --surface api --kind human --role admin")
        .await;
    run.assert_successful();
    let doc = openapi::Document::new(serde_json::from_str(run.output()).unwrap());
    doc.structure();
    let uri = format!("{API}/pages/reports/items/account-report?format=csv");
    let op = doc.request("GET", &uri, &[], None, false);
    let reply = app.get(&uri).token(&admin).await;
    reply.assert_ok();
    assert_eq!(csv_lines(&reply).len(), 4);
    doc.reply(op, 200, reply.header("content-type").unwrap(), reply.text().as_bytes());
}
