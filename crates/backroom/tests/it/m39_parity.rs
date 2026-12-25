//! Kernel parity: every row error an import reports is the code and the message the same actor's
//! single `POST` or `PATCH` would get.

use backroom::import::ImportModes;
use backroom::prelude::*;
use laravel::model::{BelongsTo, model};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common;
use crate::m39_fixtures::{self, API, admin, checked_on, clerk, commit_on, fake_local, id, seed};

#[model(table = "m39_customers")]
#[derive(Admin)]
pub struct ParityCustomer {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for ParityCustomer {
    fn options(o: &mut Options<Self>) {
        o.slug("parity_customers");
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk"], Ops::READ)
    }
}

/// The orders, with a customer, an admins' `secret`, and a `validate` hook that vetoes one status
/// and names `secret` for another.
#[model(table = "m39_orders")]
#[derive(Admin)]
pub struct ParityOrder {
    pub id: i64,
    pub number: String,
    pub status: String,
    pub quantity: i64,
    pub region: String,
    pub customer_id: Option<i64>,
    pub secret: Option<String>,
    #[belongs_to(foreign_key = "customer_id")]
    pub customer: BelongsTo<Option<ParityCustomer>>,
}

#[backroom::resource]
impl ModelResource for ParityOrder {
    fn options(o: &mut Options<Self>) {
        o.slug("parity_orders");
        o.import(|i| {
            i.modes(ImportModes::CREATE | ImportModes::UPDATE)
                .match_on(ParityOrder::number)
                .roles(["admin", "clerk"]);
        });
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(ParityOrder::number).filterable(true).rules(rules![unique]);
        f.field(ParityOrder::quantity).rules(rules![min(1)]);
        f.field(ParityOrder::secret)
            .read_roles(["admin"])
            .write_roles(["admin"]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["clerk"], Ops::READ)
            .scope(["clerk"], Ops::WRITE, field(ParityOrder::region).eq("n"))
    }

    async fn validate(_ctx: &AdminContext, write: &Write<'_, Self>) -> backroom::BackroomResult<()> {
        if write.get(ParityOrder::status).as_deref() == Some("veto") {
            return Err(Invalid::field(ParityOrder::status, "Vetoed.").into());
        }
        if write.get(ParityOrder::status).as_deref() == Some("hush") {
            return Err(Invalid::field(ParityOrder::secret, "Hidden.").into());
        }
        if write.get(ParityOrder::status).as_deref() == Some("long") {
            return Err(Invalid::field(ParityOrder::status, "Too long a story. ".repeat(70)).into());
        }
        Ok(())
    }
}

fn app() -> Application {
    common::configure_with(m39_fixtures::panel().discover(module_path!())).create()
}

const SLUG: &str = "parity_orders";

/// The commit's errors file, by row: `(code, field, message)`.
async fn errors(app: &Application, token: &str, run: &Value) -> Vec<(u64, String, Option<String>, String)> {
    let response = app.get(format!("{API}/runs/{}/artifact", id(run))).token(token).await;
    response.assert_ok();
    response
        .text()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).expect("a JSON line"))
        .filter(|line| line.get("_error").is_some())
        .map(|line| {
            (
                line["_row"].as_u64().expect("a row"),
                line["_error"]["code"].as_str().expect("a code").to_owned(),
                line["_error"]["field"].as_str().map(str::to_owned),
                line["_error"]["message"].as_str().expect("a message").to_owned(),
            )
        })
        .collect()
}

/// The single request's error message: the field's first message, or the error's own.
fn single(reply: &TestResponse, field: Option<&str>) -> String {
    let body = reply.json();
    assert!(reply.status().is_client_error(), "{body}");
    let message = match field {
        Some(field) => body["error"]["fields"][field][0].as_str(),
        None => body["error"]["message"].as_str(),
    };
    message
        .unwrap_or_else(|| panic!("a message for {field:?}: {body}"))
        .to_owned()
}

async fn post(app: &Application, token: &str, body: Value) -> TestResponse {
    app.post(format!("{API}/resources/{SLUG}"))
        .token(token)
        .json(body)
        .await
}

/// Imports `lines` as `mode` and commits them; returns the commit run.
async fn import(app: &Application, token: &str, mode: &str, lines: &[Value]) -> Value {
    let file: String = lines.iter().map(|line| format!("{line}\n")).collect();
    let check = checked_on(
        app,
        token,
        SLUG,
        "parity.jsonl",
        file.as_bytes(),
        json!({ "mode": mode }),
    )
    .await;
    assert_eq!(check["status"], "succeeded", "{check}");
    commit_on(app, token, SLUG, id(&check)).await
}

#[laravel::test(app = app)]
async fn a_create_rows_errors_are_the_single_posts(app: Application) {
    let _disk = fake_local(&app).await;
    seed(&app, &[("P-TAKEN", "open", 1, "n")]).await;
    let admin = admin(&app).await;
    let row = |number: &str, status: &str, quantity: i64, customer: Option<i64>| json!({ "number": number, "status": status, "quantity": quantity, "region": "n", "customer_id": customer });
    let lines = [
        row("P-1", "open", 0, None),
        row("P-TAKEN", "open", 1, None),
        row("P-3", "veto", 1, None),
        row("P-4", "open", 1, Some(999_999)),
        row("P-5", "open", 1, None),
    ];
    let committed = import(&app, &admin, "create", &lines).await;
    assert_eq!(committed["result"]["data"]["created"], 1, "{committed}");
    let found = errors(&app, &admin, &committed).await;
    let expected = [
        (1, "invalid", "quantity"),
        (2, "exists", "number"),
        (3, "validate", "status"),
        (4, "relation", "customer_id"),
    ];
    assert_eq!(found.len(), expected.len(), "{found:?}");
    for ((row, code, field, message), (want_row, want_code, want_field)) in found.iter().zip(expected) {
        assert_eq!(
            (*row, code.as_str(), field.as_deref()),
            (want_row, want_code, Some(want_field))
        );
        let line = &lines[usize::try_from(*row).unwrap() - 1];
        let mut body = line.clone();
        if *row == 2 {
            body["number"] = json!("P-TAKEN");
        }
        let reply = post(&app, &admin, body).await;
        assert_eq!(message, &single(&reply, Some(want_field)), "row {row}");
    }
}

#[laravel::test(app = app)]
async fn a_denied_rows_error_is_the_single_posts(app: Application) {
    let _disk = fake_local(&app).await;
    let clerk = clerk(&app).await;
    let lines = [
        json!({ "number": "D-1", "status": "open", "quantity": 1, "region": "s" }),
        json!({ "number": "D-2", "status": "open", "quantity": 1, "region": "n" }),
    ];
    let committed = import(&app, &clerk, "create", &lines).await;
    let found = errors(&app, &clerk, &committed).await;
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].1, "denied");
    let reply = post(&app, &clerk, lines[0].clone()).await;
    assert_eq!(reply.status(), 403, "{}", reply.json());
    assert_eq!(found[0].3, single(&reply, None));
}

#[laravel::test(app = app)]
async fn an_update_rows_errors_are_the_single_patches(app: Application) {
    let _disk = fake_local(&app).await;
    let ids = seed(&app, &[("V-1", "open", 1, "n"), ("V-2", "open", 1, "n")]).await;
    let admin = admin(&app).await;
    let lines = [
        json!({ "number": "V-9", "status": "paid" }),
        json!({ "number": "V-1", "status": "paid", "_version": "stale" }),
        json!({ "number": "V-2", "status": "paid" }),
    ];
    let committed = import(&app, &admin, "update", &lines).await;
    assert_eq!(committed["result"]["data"]["updated"], 1, "{committed}");
    let found = errors(&app, &admin, &committed).await;
    let codes: Vec<&str> = found.iter().map(|(_, code, _, _)| code.as_str()).collect();
    assert_eq!(codes, ["not_found", "record_changed"], "{found:?}");
    let missing = app
        .patch(format!("{API}/resources/{SLUG}/records/999999"))
        .token(&admin)
        .json(json!({ "status": "paid" }))
        .await;
    assert_eq!(missing.status(), 404, "{}", missing.json());
    assert_eq!(found[0].3, single(&missing, None));
    let stale = app
        .patch(format!("{API}/resources/{SLUG}/records/{}", ids[0]))
        .token(&admin)
        .header("if-match", "\"stale\"")
        .json(json!({ "status": "paid" }))
        .await;
    assert_eq!(stale.status(), 409, "{}", stale.json());
    assert_eq!(found[1].3, single(&stale, None));
}

/// An error naming a field the actor can't see is projected as the single write's is: no field
/// named, "The record is invalid.".
#[laravel::test(app = app)]
async fn an_error_on_a_hidden_field_is_projected_as_the_single_posts(app: Application) {
    let _disk = fake_local(&app).await;
    let clerk = clerk(&app).await;
    let hushed = json!({ "number": "H-1", "status": "hush", "quantity": 1, "region": "n" });
    let lines = [
        hushed.clone(),
        json!({ "number": "H-2", "status": "open", "quantity": 1, "region": "n" }),
    ];
    let committed = import(&app, &clerk, "create", &lines).await;
    let found = errors(&app, &clerk, &committed).await;
    assert_eq!(found.len(), 1, "{found:?}");
    let reply = post(&app, &clerk, hushed).await;
    assert_eq!(reply.status(), 422, "{}", reply.json());
    assert!(
        reply.json()["error"]["fields"].get("secret").is_none(),
        "{}",
        reply.json()
    );
    let (row, code, field, message) = &found[0];
    assert_eq!(
        (*row, code.as_str(), field.as_deref()),
        (1, "validate", None),
        "{found:?}"
    );
    assert_eq!(message, &single(&reply, None));
}

/// The orders again, whose customer only admins see.
#[model(table = "m39_orders")]
#[derive(Admin)]
pub struct SecretCustomerOrder {
    pub id: i64,
    pub number: String,
    pub status: String,
    pub quantity: i64,
    pub region: String,
    pub customer_id: Option<i64>,
    #[belongs_to(foreign_key = "customer_id")]
    pub customer: BelongsTo<Option<ParityCustomer>>,
}

#[backroom::resource]
impl ModelResource for SecretCustomerOrder {
    fn options(o: &mut Options<Self>) {
        o.slug("secret_customer_orders");
        o.import(|i| {
            i.modes(ImportModes::CREATE).roles(["admin", "clerk"]);
        });
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(SecretCustomerOrder::customer_id)
            .read_roles(["admin"])
            .write_roles(["admin"]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk"], Ops::READ | Ops::CREATE)
    }
}

#[laravel::test(app = app)]
async fn a_hidden_relations_label_column_is_refused_like_an_unknown_one(app: Application) {
    let _disk = fake_local(&app).await;
    let (admin, clerk) = (admin(&app).await, clerk(&app).await);
    let check = |token: String, header: &'static str| {
        let app = &app;
        async move {
            let file = format!("number,status,quantity,region,{header}\nS-1,open,1,n,Ada\n");
            checked_on(
                app,
                &token,
                "secret_customer_orders",
                "orders.csv",
                file.as_bytes(),
                json!({}),
            )
            .await
        }
    };
    let hidden = check(clerk.clone(), "customer_id_label").await;
    let unknown = check(clerk, "nothing_label").await;
    assert_eq!(hidden["status"], "failed", "{hidden}");
    assert_eq!(
        hidden["error"], unknown["error"],
        "one answer for a hidden field and none"
    );
    // An admin, who reads the customer, has the export's label column read past.
    let read = check(admin, "customer_id_label").await;
    assert_eq!(read["status"], "succeeded", "{read}");
    assert_eq!(
        read["result"]["data"]["ignored_columns"],
        json!([{ "column": "customer_id_label", "reason": "sidecar" }]),
        "{read}"
    );
}

#[laravel::test(app = app)]
async fn a_commit_summary_with_long_reasons_fits_its_stored_result(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    let mut file = String::from("number,status,quantity,region\n");
    for n in 1..=120 {
        file.push_str(&format!("LG-{n:03},long,1,n\n"));
    }
    let check = checked_on(
        &app,
        &admin,
        SLUG,
        "orders.csv",
        file.as_bytes(),
        json!({ "mode": "create" }),
    )
    .await;
    assert_eq!(check["result"]["data"]["would_create"], 120, "{check}");
    let committed = commit_on(&app, &admin, SLUG, id(&check)).await;
    let summary = &committed["result"]["data"];
    assert_eq!(summary["failed"], 120, "{summary}");
    let size = committed["result"].to_string().len();
    assert!(size <= 56 * 1024, "{size} bytes stored");
    let kept = summary["outcomes"]["failed"].as_array().expect("failed outcomes").len();
    assert!(kept > 0 && kept < 100, "{kept} kept");
    assert_eq!(summary["outcomes"]["truncated"], true, "{summary}");
}
