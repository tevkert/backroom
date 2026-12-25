//! Commits that wait for an approval: the bound the approval is asked on, the bound the commit
//! holds to, the frozen ticket, and the check's file while the approval is pending.

use backroom::import::ImportModes;
use backroom::prelude::*;
use laravel::db::{self, col};
use laravel::model::model;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Span;
use serde_json::{Value, json};

use crate::common;
use crate::m39_fixtures::{
    self, API, admin, checked_on, clerk, commit_on, fake_local, id, order_count, request_commit, run, run_id, seed,
};

/// The orders, with commits above five rows waiting for an admin.
#[model(table = "m39_orders")]
#[derive(Admin)]
pub struct GatedOrder {
    pub id: i64,
    pub number: String,
    pub status: String,
    pub quantity: i64,
    pub region: String,
}

#[backroom::resource]
impl ModelResource for GatedOrder {
    fn options(o: &mut Options<Self>) {
        o.slug("gated_orders");
        o.import(|i| {
            i.modes(ImportModes::CREATE | ImportModes::UPSERT)
                .match_on(GatedOrder::number)
                .roles(["admin", "clerk"])
                .approval_above(5, ["admin"]);
        });
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(GatedOrder::number).filterable(true).rules(rules![unique]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk"], Ops::READ | Ops::CREATE | Ops::UPDATE)
    }
}

fn app() -> Application {
    common::configure_with(m39_fixtures::panel().discover(module_path!())).create()
}

const SLUG: &str = "gated_orders";

/// Seeds `G-01`..`G-20`, then checks a create of those twenty and two new rows: twenty rows fail
/// `exists`, two would write, and the file can still write all twenty-two.
async fn check_22(app: &Application, token: &str) -> Value {
    let clashes: Vec<String> = (1..=20).map(|n| format!("G-{n:02}")).collect();
    let rows: Vec<(&str, &str, i64, &str)> = clashes.iter().map(|number| (number.as_str(), "old", 1, "n")).collect();
    seed(app, &rows).await;
    let mut file = String::from("number,status,quantity,region\n");
    for n in 1..=22 {
        file.push_str(&format!("G-{n:02},new,1,n\n"));
    }
    let check = checked_on(
        app,
        token,
        SLUG,
        "orders.csv",
        file.as_bytes(),
        json!({ "mode": "create" }),
    )
    .await;
    let report = &check["result"]["data"];
    assert_eq!(
        (report["would_write"].clone(), report["write_bound"].clone()),
        (json!(2), json!(22)),
        "{report}"
    );
    assert_eq!(report["approval"]["required"], true, "{report}");
    check
}

/// Deletes the seeded clashes, so every row of the file can now be written.
async fn clear_clashes(app: &Application) {
    app.scope(async || db::table("m39_orders").filter(col("status").eq("old")).delete().await)
        .await
        .expect("cleared");
}

async fn approve(app: &Application, token: &str, approval: &str) -> TestResponse {
    app.post(format!("{API}/approvals/{approval}/approve"))
        .token(token)
        .json(json!({}))
        .await
}

fn approval_id(reply: &TestResponse) -> String {
    let body = reply.json();
    body["approval_id"]
        .as_str()
        .unwrap_or_else(|| panic!("an approval: {body}"))
        .to_owned()
}

/// Whether `owner` (`approval:<id>`) holds a file with no deadline.
async fn held(app: &Application, owner: String) -> bool {
    let held = app
        .scope(async move || {
            db::table("backroom_uploads")
                .filter(col("record_key").eq(owner) & col("status").eq("attached") & col("purge_after").is_null())
                .count()
                .await
        })
        .await
        .expect("the ledger");
    held == 1
}

#[laravel::test(app = app)]
async fn the_approval_is_asked_on_what_the_file_can_still_write(app: Application) {
    let _disk = fake_local(&app).await;
    let clerk = clerk(&app).await;
    let check = check_22(&app, &clerk).await;
    let reply = request_commit(&app, &clerk, SLUG, id(&check)).await;
    assert_eq!(reply.status(), 202, "{}", reply.json());
    let approval = approval_id(&reply);
    let admin = admin(&app).await;
    let shown = app.get(format!("{API}/approvals/{approval}")).token(&admin).await;
    shown.assert_ok();
    let preview = &shown.json()["data"]["diff_preview"]["import"];
    assert_eq!(
        (
            preview["would_write"].clone(),
            preview["write_bound"].clone(),
            preview["rows"].clone()
        ),
        (json!(2), json!(22), json!(22)),
        "{}",
        shown.json()
    );
    assert_eq!(
        shown.json()["data"]["input"],
        json!({ "check": id(&check) }),
        "the ticket stays the server's"
    );
}

#[laravel::test(app = app)]
async fn a_commit_never_writes_more_than_it_was_allowed(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    let check = check_22(&app, &admin).await;
    clear_clashes(&app).await;
    let committed = {
        let _off = backroom::testing::import_approval_off();
        commit_on(&app, &admin, SLUG, id(&check)).await
    };
    assert_eq!(committed["status"], "failed", "{committed}");
    assert_eq!(committed["error"]["code"], "needs_approval", "{committed}");
    let summary = &committed["result"]["data"];
    assert_eq!(summary["stopped"], "needs_approval", "{summary}");
    assert_eq!(summary["allowed_writes"], 5, "{summary}");
    assert_eq!(summary["created"], 5, "{summary}");
    assert_eq!(order_count(&app).await, 5);
}

#[laravel::test(app = app)]
async fn an_approved_commit_runs_from_its_ticket_without_its_check(app: Application) {
    let _disk = fake_local(&app).await;
    let clerk = clerk(&app).await;
    let check = check_22(&app, &clerk).await;
    let reply = request_commit(&app, &clerk, SLUG, id(&check)).await;
    let approval = approval_id(&reply);
    // The approval holds the file, with no deadline: the sweeper leaves it past the check's TTL.
    assert!(held(&app, format!("approval:{approval}")).await);
    let rt = laravel::resolve::<backroom::PanelRegistry>()
        .await
        .map(|registry| registry.default_panel().clone())
        .expect("runtime");
    let later = laravel::time::Timestamp::now()
        .checked_add(Span::new().hours(25))
        .expect("later");
    app.scope(async move || backroom::files::sweep(&rt, later, 100).await)
        .await
        .expect("swept");
    assert!(held(&app, format!("approval:{approval}")).await);
    // The check's run row is pruned; the commit needs only its ticket.
    let check_id = id(&check).to_owned();
    app.scope(async move || db::table("backroom_runs").filter(col("id").eq(check_id)).delete().await)
        .await
        .expect("pruned");
    let admin = admin(&app).await;
    let approved = approve(&app, &admin, &approval).await;
    assert!(approved.status().is_success(), "{}", approved.json());
    let shown = app
        .get(format!("{API}/approvals/{approval}"))
        .token(&admin)
        .await
        .json();
    let run_id = shown["data"]["run_id"]
        .as_str()
        .unwrap_or_else(|| panic!("a run: {shown}"))
        .to_owned();
    let committed = run(&app, &clerk, &run_id).await;
    assert_eq!(committed["status"], "succeeded", "{committed}");
    assert_eq!(committed["result"]["data"]["created"], 2, "{committed}");
    assert_eq!(committed["result"]["data"]["allowed_writes"], 22, "{committed}");
}

#[laravel::test(app = app)]
async fn an_approval_while_another_import_runs_stays_pending(app: Application) {
    let _disk = fake_local(&app).await;
    let clerk = clerk(&app).await;
    let check = check_22(&app, &clerk).await;
    let approval = approval_id(&request_commit(&app, &clerk, SLUG, id(&check)).await);
    let admin = admin(&app).await;
    let small = checked_on(
        &app,
        &admin,
        SLUG,
        "small.csv",
        b"number,status,quantity,region\nH-1,new,1,n\n",
        json!({ "mode": "create" }),
    )
    .await;
    let _queue = app.scope(async || laravel::queue::fake()).await;
    let queued = request_commit(&app, &admin, SLUG, id(&small)).await;
    assert_eq!(queued.status(), 202, "{}", queued.json());
    let busy = approve(&app, &admin, &approval).await;
    assert_eq!(busy.status(), 409, "{}", busy.json());
    assert_eq!(busy.json()["error"]["key"], "import.busy", "{}", busy.json());
    let shown = app
        .get(format!("{API}/approvals/{approval}"))
        .token(&admin)
        .await
        .json();
    assert_eq!(shown["data"]["status"], "pending", "{shown}");
    assert!(held(&app, format!("approval:{approval}")).await, "still holds the file");
    let _ = run_id(&queued);
}

/// An import's commit carries a reason, on every way it is asked. Taken back, its file is let go
/// and its check is spent: another commit of it answers the withdrawn request.
#[laravel::test(app = app)]
async fn a_withdrawn_commit_lets_its_file_go(app: Application) {
    let _disk = fake_local(&app).await;
    let clerk = clerk(&app).await;
    let check = check_22(&app, &clerk).await;
    let ask = async || {
        app.post(format!("{API}/resources/{SLUG}/actions/@import"))
            .token(&clerk)
            .json(json!({ "input": { "check": id(&check) }, "reason": "The spring list." }))
            .await
    };
    let reply = ask().await;
    assert_eq!(reply.status(), 202, "{}", reply.json());
    let approval = approval_id(&reply);
    let admin = admin(&app).await;
    let read = async || {
        let shown = app.get(format!("{API}/approvals/{approval}")).token(&admin).await;
        shown.assert_ok();
        shown.json()["data"].clone()
    };
    let shown = read().await;
    assert_eq!(shown["request_reason"], "The spring list.", "{shown}");
    assert_eq!(
        shown["changed_since"],
        Value::Null,
        "an import names no records: {shown}"
    );
    assert!(held(&app, format!("approval:{approval}")).await);

    let withdrawn = app
        .post(format!("{API}/approvals/{approval}/withdraw"))
        .token(&clerk)
        .json(json!({}))
        .await;
    withdrawn.assert_ok();
    assert_eq!(read().await["status"], "withdrawn");
    assert!(
        !held(&app, format!("approval:{approval}")).await,
        "its file is released"
    );
    let again = ask().await.json();
    assert_eq!(
        (&again["status"], &again["approval_id"]),
        (&json!("withdrawn"), &json!(approval)),
        "{again}"
    );
    assert_eq!(order_count(&app).await, 20, "nothing was written");
}

/// The import's own policy asks for nothing until a check counts its rows, so its tool takes a
/// reason wherever it has a threshold.
#[laravel::test(app = app)]
async fn an_import_with_a_threshold_takes_a_reason_as_a_tool(app: Application) {
    let tools = common::person_tools(&app, "user:clerk", &["clerk"]).await;
    let takes = |part: &str| {
        let mut found = tools
            .iter()
            .filter(|tool| tool["name"].as_str().is_some_and(|name| name == part));
        let tool = found.next().unwrap_or_else(|| panic!("{part} in {tools:?}"));
        tool["inputSchema"]["properties"]["reason"].is_object()
    };
    assert!(takes("gated_orders_import"));
    assert!(!takes("gated_orders_import_check"));
    assert!(!takes("orders_import"), "no threshold: it never waits");
}
