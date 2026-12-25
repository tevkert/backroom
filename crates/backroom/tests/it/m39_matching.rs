//! Matching rows to stored records: never falling back to a create, typed lookups and JSONL's
//! per-line keys.

use backroom::import::ImportModes;
use backroom::prelude::*;
use laravel::model::model;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common;
use crate::m39_fixtures::{
    self, admin, audits, checked, checked_on, clerk, commit, commit_on, fake_local, orders, seed,
};

/// The orders again, matched on their key.
#[model(table = "m39_orders")]
#[derive(Admin)]
pub struct KeyedOrder {
    pub id: i64,
    pub number: String,
    pub status: String,
    pub quantity: i64,
    pub region: String,
}

#[backroom::resource]
impl ModelResource for KeyedOrder {
    fn options(o: &mut Options<Self>) {
        o.slug("keyed_orders");
        o.import(|i| {
            i.modes(ImportModes::UPDATE | ImportModes::UPSERT)
                .match_on(KeyedOrder::id)
                .roles(["admin", "clerk"]);
        });
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["clerk"], Ops::READ)
            .scope(["clerk"], Ops::WRITE, field(KeyedOrder::region).eq("n"))
    }
}

/// The orders again, whose `number` (the match column) and `quantity` a create sets and an
/// update never changes.
#[model(table = "m39_orders")]
#[derive(Admin)]
pub struct FrozenOrder {
    pub id: i64,
    pub number: String,
    pub status: String,
    pub quantity: i64,
    pub region: String,
}

#[backroom::resource]
impl ModelResource for FrozenOrder {
    fn options(o: &mut Options<Self>) {
        o.slug("frozen_orders");
        o.import(|i| {
            i.modes(ImportModes::UPDATE | ImportModes::UPSERT)
                .match_on(FrozenOrder::number)
                .roles(["admin"]);
        });
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(FrozenOrder::number)
            .filterable(true)
            .rules(rules![unique])
            .read_only_on_update();
        f.field(FrozenOrder::quantity).read_only_on_update();
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// Zones keyed by a text code that a create sets, matched on it: admins may write the code,
/// clerks may create and update zones but never set one.
#[model(table = "m20_zones")]
#[derive(Admin)]
pub struct CodedZone {
    #[key]
    pub code: String,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for CodedZone {
    fn options(o: &mut Options<Self>) {
        o.slug("coded_zones");
        o.import(|i| {
            i.modes(ImportModes::UPDATE | ImportModes::UPSERT)
                .roles(["admin", "clerk"]);
        });
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(CodedZone::code).write_roles(["admin"]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk"], Ops::READ | Ops::WRITE)
    }
}

fn app() -> Application {
    common::configure_with(m39_fixtures::panel().discover(module_path!())).create()
}

/// The check's row errors as `(row, field, code)`.
fn errors(report: &Value) -> Vec<(u64, String, String)> {
    report["sample_errors"]
        .as_array()
        .expect("sample errors")
        .iter()
        .map(|error| {
            (
                error["row"].as_u64().expect("a row"),
                error["field"].as_str().unwrap_or_default().to_owned(),
                error["code"].as_str().expect("a code").to_owned(),
            )
        })
        .collect()
}

#[laravel::test(app = app)]
async fn an_empty_match_cell_is_required_and_never_a_create(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    let file = b"number,status,quantity,region\n,open,1,n\nE-2,open,1,n\n";
    let check = checked(&app, &admin, "orders.csv", file, json!({ "mode": "upsert" })).await;
    let report = &check["result"]["data"];
    assert_eq!(
        errors(report),
        vec![(1, "number".to_owned(), "required".to_owned())],
        "{report}"
    );
    assert_eq!(report["would_create"], 1, "{report}");
    let committed = commit(&app, &admin, m39_fixtures::id(&check)).await;
    assert_eq!(committed["result"]["data"]["created"], 1, "{committed}");
    assert_eq!(committed["result"]["data"]["rejected"], 1, "{committed}");
    assert_eq!(m39_fixtures::order_count(&app).await, 1);
}

#[laravel::test(app = app)]
async fn a_row_outside_the_update_scope_is_not_found_in_an_update(app: Application) {
    let _disk = fake_local(&app).await;
    // The clerk reads every order but writes only the `n` region's.
    seed(&app, &[("S-1", "open", 1, "s"), ("N-1", "open", 1, "n")]).await;
    let clerk = clerk(&app).await;
    let file = b"number,status\nS-1,paid\nS-9,paid\nN-1,paid\n";
    let check = checked(&app, &clerk, "orders.csv", file, json!({ "mode": "update" })).await;
    let report = &check["result"]["data"];
    assert_eq!(
        errors(report),
        vec![
            (1, "number".to_owned(), "not_found".to_owned()),
            (2, "number".to_owned(), "not_found".to_owned())
        ],
        "{report}"
    );
    let messages: Vec<&Value> = report["sample_errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|error| &error["message"])
        .collect();
    assert_eq!(
        messages[0], messages[1],
        "an invisible row reads like a missing one: {report}"
    );
    let committed = commit(&app, &clerk, m39_fixtures::id(&check)).await;
    assert_eq!(committed["result"]["data"]["updated"], 1, "{committed}");
    assert_eq!(
        orders(&app).await,
        vec![
            ("N-1".to_owned(), "paid".to_owned(), 1),
            ("S-1".to_owned(), "open".to_owned(), 1)
        ]
    );
}

#[laravel::test(app = app)]
async fn an_upsert_never_overwrites_a_row_it_may_not_update(app: Application) {
    let _disk = fake_local(&app).await;
    seed(&app, &[("S-1", "open", 1, "s")]).await;
    let clerk = clerk(&app).await;
    let file = b"number,status,quantity,region\nS-1,paid,5,n\nS-2,open,1,n\n";
    let check = checked(&app, &clerk, "orders.csv", file, json!({ "mode": "upsert" })).await;
    let report = &check["result"]["data"];
    assert_eq!(
        errors(report),
        vec![(1, "number".to_owned(), "exists".to_owned())],
        "{report}"
    );
    let committed = commit(&app, &clerk, m39_fixtures::id(&check)).await;
    let summary = &committed["result"]["data"];
    assert_eq!(
        (
            summary["created"].clone(),
            summary["updated"].clone(),
            summary["rejected"].clone()
        ),
        (json!(1), json!(0), json!(1)),
        "{summary}"
    );
    assert_eq!(
        orders(&app).await,
        vec![
            ("S-1".to_owned(), "open".to_owned(), 1),
            ("S-2".to_owned(), "open".to_owned(), 1)
        ]
    );
    assert_eq!(audits(&app, "resource.created", None).await, 1);
    assert_eq!(audits(&app, "resource.updated", None).await, 0);
}

#[laravel::test(app = app)]
async fn an_upsert_matching_a_trashed_row_is_exists(app: Application) {
    let _disk = fake_local(&app).await;
    let ids = seed(&app, &[("T-1", "open", 1, "n")]).await;
    app.scope(async move || {
        laravel::db::table("m39_orders")
            .filter(laravel::db::col("id").eq(ids[0]))
            .update(laravel::db::values! { deleted_at: laravel::time::Timestamp::now() })
            .await
    })
    .await
    .expect("trashed");
    let admin = admin(&app).await;
    let file = b"number,status,quantity,region\nT-1,paid,5,n\n";
    let check = checked(&app, &admin, "orders.csv", file, json!({ "mode": "upsert" })).await;
    let report = &check["result"]["data"];
    assert_eq!(
        errors(report),
        vec![(1, "number".to_owned(), "exists".to_owned())],
        "{report}"
    );
}

#[laravel::test(app = app)]
async fn a_mistyped_key_is_one_invalid_row_and_the_others_commit(app: Application) {
    let _disk = fake_local(&app).await;
    let ids = seed(&app, &[("K-1", "open", 1, "n")]).await;
    let admin = admin(&app).await;
    let file = format!(
        "{{\"id\":\"abc\",\"status\":\"x\"}}\n{{\"id\":{},\"status\":\"paid\"}}\n",
        ids[0]
    );
    let check = checked_on(
        &app,
        &admin,
        "keyed_orders",
        "orders.jsonl",
        file.as_bytes(),
        json!({ "mode": "update" }),
    )
    .await;
    let report = &check["result"]["data"];
    assert_eq!(
        errors(report),
        vec![(1, "id".to_owned(), "invalid".to_owned())],
        "{report}"
    );
    assert_eq!(report["would_update"], 1, "{report}");
    let committed = commit_on(&app, &admin, "keyed_orders", m39_fixtures::id(&check)).await;
    assert_eq!(committed["status"], "succeeded", "{committed}");
    assert_eq!(committed["result"]["data"]["updated"], 1, "{committed}");
    assert_eq!(orders(&app).await[0].1, "paid");
}

#[laravel::test(app = app)]
async fn jsonl_keys_are_classified_per_line_without_echoing_values(app: Application) {
    let _disk = fake_local(&app).await;
    let clerk = clerk(&app).await;
    let file = concat!(
        r#"{"number":"J-1","status":"open","quantity":1,"region":"n","note":"read only"}"#,
        "\n",
        r#"{"number":"J-2","status":"open","quantity":1,"region":"n","nope":"marker-unknown-7f"}"#,
        "\n",
        r#"{"number":"J-3","status":"open","quantity":1,"region":"n","secret":"marker-hidden-7f"}"#,
        "\n",
        r#"{"number":"J-4","status":"open","quantity":1,"region":"n","note":"again"}"#,
        "\n",
    );
    let check = checked(
        &app,
        &clerk,
        "orders.jsonl",
        file.as_bytes(),
        json!({ "mode": "create" }),
    )
    .await;
    let report = &check["result"]["data"];
    assert_eq!(
        errors(report),
        vec![
            (2, "nope".to_owned(), "invalid".to_owned()),
            (3, "secret".to_owned(), "invalid".to_owned())
        ],
        "{report}"
    );
    assert_eq!(
        report["sample_errors"][0]["message"], report["sample_errors"][1]["message"],
        "an unknown key and an unreadable one read the same: {report}"
    );
    assert_eq!(
        report["ignored_columns"],
        json!([{ "column": "note", "reason": "read_only" }]),
        "{report}"
    );
    assert_eq!(report["would_create"], 2, "{report}");
    let text = report.to_string();
    assert!(!text.contains("marker-"), "no value is echoed: {report}");
}

#[laravel::test(app = app)]
async fn an_update_matches_on_a_column_it_may_not_change(app: Application) {
    let _disk = fake_local(&app).await;
    seed(&app, &[("F-1", "open", 1, "n")]).await;
    let admin = admin(&app).await;
    let file = b"number,status\nF-1,paid\n";
    let check = checked_on(
        &app,
        &admin,
        "frozen_orders",
        "orders.csv",
        file,
        json!({ "mode": "update" }),
    )
    .await;
    let report = &check["result"]["data"];
    assert_eq!(check["status"], "succeeded", "{check}");
    assert_eq!(errors(report), Vec::new(), "{report}");
    assert_eq!(report["would_update"], 1, "{report}");
    assert_eq!(
        report["columns"],
        json!(["status"]),
        "the match column is read, never written: {report}"
    );
    let committed = commit_on(&app, &admin, "frozen_orders", m39_fixtures::id(&check)).await;
    assert_eq!(committed["result"]["data"]["updated"], 1, "{committed}");
    assert_eq!(orders(&app).await, vec![("F-1".to_owned(), "paid".to_owned(), 1)]);
}

#[laravel::test(app = app)]
async fn an_upsert_writes_a_create_only_column_on_its_creates_alone(app: Application) {
    let _disk = fake_local(&app).await;
    seed(&app, &[("F-1", "open", 1, "n")]).await;
    let admin = admin(&app).await;
    let file = b"number,status,quantity,region\nF-1,paid,9,n\nF-2,open,3,n\n";
    let check = checked_on(
        &app,
        &admin,
        "frozen_orders",
        "orders.csv",
        file,
        json!({ "mode": "upsert" }),
    )
    .await;
    let report = &check["result"]["data"];
    assert_eq!(errors(report), Vec::new(), "{report}");
    assert_eq!(
        (report["would_update"].clone(), report["would_create"].clone()),
        (json!(1), json!(1)),
        "{report}"
    );
    let committed = commit_on(&app, &admin, "frozen_orders", m39_fixtures::id(&check)).await;
    let summary = &committed["result"]["data"];
    assert_eq!(
        (
            summary["updated"].clone(),
            summary["created"].clone(),
            summary["rejected"].clone()
        ),
        (json!(1), json!(1), json!(0)),
        "{summary}"
    );
    assert_eq!(audits(&app, "resource.updated", Some("denied")).await, 0);
    assert_eq!(
        orders(&app).await,
        vec![
            ("F-1".to_owned(), "paid".to_owned(), 1),
            ("F-2".to_owned(), "open".to_owned(), 3)
        ],
        "the update leaves the create-only quantity as it was"
    );
}

#[laravel::test(app = app)]
async fn an_upsert_on_a_key_it_cant_write_never_creates(app: Application) {
    let _disk = fake_local(&app).await;
    let ids = seed(&app, &[("S-1", "open", 1, "s"), ("N-1", "open", 1, "n")]).await;
    let clerk = clerk(&app).await;
    // An id no record has, one the clerk can't update, and one it can.
    let file = format!("id,status\n999999,paid\n{},paid\n{},paid\n", ids[0], ids[1]);
    let check = checked_on(
        &app,
        &clerk,
        "keyed_orders",
        "orders.csv",
        file.as_bytes(),
        json!({ "mode": "upsert" }),
    )
    .await;
    let report = &check["result"]["data"];
    assert_eq!(
        errors(report),
        vec![
            (1, "id".to_owned(), "not_found".to_owned()),
            (2, "id".to_owned(), "not_found".to_owned())
        ],
        "{report}"
    );
    assert_eq!(
        report["sample_errors"][0]["message"], report["sample_errors"][1]["message"],
        "an invisible record reads like a missing one: {report}"
    );
    assert_eq!(report["would_create"], 0, "{report}");
    let committed = commit_on(&app, &clerk, "keyed_orders", m39_fixtures::id(&check)).await;
    let summary = &committed["result"]["data"];
    assert_eq!(
        (
            summary["created"].clone(),
            summary["updated"].clone(),
            summary["rejected"].clone()
        ),
        (json!(0), json!(1), json!(2)),
        "{summary}"
    );
    assert_eq!(audits(&app, "resource.created", None).await, 0);
    assert_eq!(m39_fixtures::order_count(&app).await, 2);
}

/// Upserts `file` on the orders as an admin: the check's `(would_create, would_update, invalid)`
/// and the commit's `(created, updated, rejected)`.
async fn upsert_twice(app: &Application, file: &str) -> (Value, Value) {
    let admin = admin(app).await;
    let check = checked(app, &admin, "orders.csv", file.as_bytes(), json!({ "mode": "upsert" })).await;
    let report = &check["result"]["data"];
    let planned = json!([report["would_create"], report["would_update"], report["invalid"]]);
    let committed = commit(app, &admin, m39_fixtures::id(&check)).await;
    let summary = &committed["result"]["data"];
    (
        planned,
        json!([summary["created"], summary["updated"], summary["rejected"]]),
    )
}

#[laravel::test(app = app)]
async fn a_match_value_repeated_in_a_chunk_creates_then_updates(app: Application) {
    let _disk = fake_local(&app).await;
    let file = "number,status,quantity,region\nD-1,open,1,n\nD-1,paid,2,n\n";
    let (planned, done) = upsert_twice(&app, file).await;
    assert_eq!(planned, json!([1, 1, 0]));
    assert_eq!(done, json!([1, 1, 0]));
    assert_eq!(orders(&app).await, vec![("D-1".to_owned(), "paid".to_owned(), 2)]);
}

#[laravel::test(app = app)]
async fn a_match_value_repeated_across_chunks_creates_then_updates(app: Application) {
    let _disk = fake_local(&app).await;
    // Rows 10 and 11 land in two chunks of ten.
    let mut file = "number,status,quantity,region\n".to_owned();
    for n in 1..=9 {
        file.push_str(&format!("X-{n},open,1,n\n"));
    }
    file.push_str("D-1,open,1,n\nD-1,paid,2,n\n");
    let (planned, done) = upsert_twice(&app, &file).await;
    assert_eq!(planned, json!([10, 1, 0]));
    assert_eq!(done, json!([10, 1, 0]));
    let all = orders(&app).await;
    assert_eq!(all[0], ("D-1".to_owned(), "paid".to_owned(), 2), "{all:?}");
    assert_eq!(all.len(), 10);
}

/// The zones' `(code, name)`, by code.
async fn zones(app: &Application) -> Vec<(String, String)> {
    let mut zones: Vec<(String, String)> = app
        .scope(async || CodedZone::query().get().await)
        .await
        .expect("zones")
        .into_iter()
        .map(|zone| (zone.code, zone.name))
        .collect();
    zones.sort();
    zones
}

/// Checks `file` as an upsert on the zones and commits it: the check's report and the commit's
/// summary.
async fn upsert_zones(app: &Application, token: &str, name: &str, file: &str) -> (Value, Value) {
    let check = checked_on(
        app,
        token,
        "coded_zones",
        name,
        file.as_bytes(),
        json!({ "mode": "upsert" }),
    )
    .await;
    let report = check["result"]["data"].clone();
    let committed = commit_on(app, token, "coded_zones", m39_fixtures::id(&check)).await;
    (report, committed["result"]["data"].clone())
}

#[laravel::test(app = app)]
async fn an_upsert_by_a_key_it_writes_creates_the_records_it_misses(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    for (name, file) in [
        ("zones.csv", "code,name\nZ-1,One\n"),
        ("zones.jsonl", "{\"code\":\"Z-2\",\"name\":\"Two\"}\n"),
    ] {
        let (report, summary) = upsert_zones(&app, &admin, name, file).await;
        assert_eq!(report["would_create"], 1, "{name}: {report}");
        assert_eq!(
            report["columns"],
            json!(["code", "name"]),
            "{name}: the key is written: {report}"
        );
        assert_eq!(
            (summary["created"].clone(), summary["rejected"].clone()),
            (json!(1), json!(0)),
            "{name}: {summary}"
        );
    }
    assert_eq!(
        zones(&app).await,
        vec![
            ("Z-1".to_owned(), "One".to_owned()),
            ("Z-2".to_owned(), "Two".to_owned())
        ]
    );
    // An update only matches on its key: it isn't a written column.
    let check = checked_on(
        &app,
        &admin,
        "coded_zones",
        "zones.csv",
        b"code,name\nZ-1,Uno\n",
        json!({ "mode": "update" }),
    )
    .await;
    assert_eq!(check["result"]["data"]["columns"], json!(["name"]), "{check}");
}

#[laravel::test(app = app)]
async fn a_key_is_written_at_commit_only_when_its_check_wrote_it(app: Application) {
    let _disk = fake_local(&app).await;
    common::insert_rows("m20_zones", vec![laravel::db::values! { code: "Z-0", name: "Zero" }])
        .await
        .expect("a zone");
    // The token may act as both roles; the person's live roles decide which it has.
    let token = common::token(&app, "user:clerk", ActorKind::Human, &["clerk", "admin"]).await;

    // A clerk can't set a code: the check matches only, so the new code is not found, and a
    // promotion before the commit doesn't make it a create.
    common::register_token_user_in(&app, "user:clerk", &["clerk"]).await;
    let file = "code,name\nZ-0,Renamed\nZ-4,Four\n";
    let check = checked_on(
        &app,
        &token,
        "coded_zones",
        "zones.csv",
        file.as_bytes(),
        json!({ "mode": "upsert" }),
    )
    .await;
    let report = &check["result"]["data"];
    assert_eq!(report["columns"], json!(["name"]), "{report}");
    assert_eq!(
        (
            report["would_create"].clone(),
            report["would_update"].clone(),
            report["invalid"].clone()
        ),
        (json!(0), json!(1), json!(1)),
        "{report}"
    );
    common::register_token_user_in(&app, "user:clerk", &["clerk", "admin"]).await;
    let committed = commit_on(&app, &token, "coded_zones", m39_fixtures::id(&check)).await;
    let summary = &committed["result"]["data"];
    assert_eq!(
        (
            summary["created"].clone(),
            summary["updated"].clone(),
            summary["rejected"].clone()
        ),
        (json!(0), json!(1), json!(1)),
        "{summary}"
    );

    // An admin's check sets the code; a demotion before the commit sends it anyway, and the
    // kernel denies the row.
    let (report, summary) = {
        let check = checked_on(
            &app,
            &token,
            "coded_zones",
            "zones.csv",
            b"code,name\nZ-5,Five\n",
            json!({ "mode": "upsert" }),
        )
        .await;
        let report = check["result"]["data"].clone();
        common::register_token_user_in(&app, "user:clerk", &["clerk"]).await;
        let committed = commit_on(&app, &token, "coded_zones", m39_fixtures::id(&check)).await;
        (report, committed["result"]["data"].clone())
    };
    assert_eq!(report["would_create"], 1, "{report}");
    assert_eq!(
        (
            summary["created"].clone(),
            summary["rejected"].clone(),
            summary["denied"].clone()
        ),
        (json!(0), json!(1), json!(1)),
        "{summary}"
    );
    assert_eq!(zones(&app).await, vec![("Z-0".to_owned(), "Renamed".to_owned())]);
}

/// Checks then commits `file` on the orders in `mode` as an admin: the check's
/// `(would_create, would_update, unchanged, invalid)` and the commit's
/// `(created, updated, unchanged, rejected)`.
async fn check_and_commit(app: &Application, mode: &str, file: &str) -> (Value, Value) {
    let admin = admin(app).await;
    let check = checked(app, &admin, "orders.csv", file.as_bytes(), json!({ "mode": mode })).await;
    let report = &check["result"]["data"];
    let planned = json!([
        report["would_create"],
        report["would_update"],
        report["unchanged"],
        report["invalid"]
    ]);
    let committed = commit(app, &admin, m39_fixtures::id(&check)).await;
    let summary = &committed["result"]["data"];
    (
        planned,
        json!([
            summary["created"],
            summary["updated"],
            summary["unchanged"],
            summary["rejected"]
        ]),
    )
}

#[laravel::test(app = app)]
async fn a_repeated_update_is_checked_against_the_earlier_rows_write(app: Application) {
    let _disk = fake_local(&app).await;
    seed(&app, &[("U-1", "open", 1, "n")]).await;
    // The second row puts back the stored status, but the commit finds the first row's.
    let file = "number,status\nU-1,paid\nU-1,open\n";
    let (planned, done) = check_and_commit(&app, "update", file).await;
    assert_eq!(planned, json!([0, 2, 0, 0]));
    assert_eq!(done, planned);
    assert_eq!(orders(&app).await, vec![("U-1".to_owned(), "open".to_owned(), 1)]);
}

#[laravel::test(app = app)]
async fn a_row_repeating_an_earlier_create_is_unchanged(app: Application) {
    let _disk = fake_local(&app).await;
    let file = "number,status,quantity,region\nN-1,open,1,n\nN-1,open,1,n\n";
    let (planned, done) = check_and_commit(&app, "upsert", file).await;
    assert_eq!(planned, json!([1, 0, 1, 0]));
    assert_eq!(done, planned);
    assert_eq!(orders(&app).await, vec![("N-1".to_owned(), "open".to_owned(), 1)]);
}
