//! An import commit compares the settings its check relied on with the deployed declaration: a
//! change refuses the commit request, and ends a commit admitted before it `stale`, before any
//! row or the file is read.
//!
//! A deploy is two applications on one scratch database and one disk root: the check (and, for a
//! commit that waits for approval, its request) on the first, the rest on the second, built after
//! [`VARIANT`] changed.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use backroom::import::{ImportFormats, ImportModes};
use backroom::prelude::*;
use laravel::config::filesystems::{DiskConfig, LocalDisk};
use laravel::model::model;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common;
use crate::m39_fixtures::{API, run, run_id};

/// What the deployed declaration changed, for the next application built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Variant {
    Base,
    MatchOnKey,
    NoUpsert,
    NoJsonl,
    NarrowColumns,
    FewerRows,
    SmallerFiles,
    StatusReadOnlyOnUpdate,
    StatusHiddenOnUpdate,
}

/// The declaration the next application builds (read when its panel resolves).
static VARIANT: Mutex<Variant> = Mutex::new(Variant::Base);

/// One deploy at a time: [`VARIANT`] is process-wide.
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn variant() -> Variant {
    *VARIANT.lock().expect("the variant")
}

fn set_variant(variant: Variant) {
    *VARIANT.lock().expect("the variant") = variant;
}

const SLUG: &str = "settings_orders";

/// The orders, imported in every mode, each commit waiting for an admin's approval so it can be
/// requested before a deploy and run after it.
#[model(table = "m39_orders")]
#[derive(Admin)]
pub struct SettingsOrder {
    pub id: i64,
    pub number: String,
    pub status: String,
    pub quantity: i64,
    pub region: String,
}

#[backroom::resource]
impl ModelResource for SettingsOrder {
    fn options(o: &mut Options<Self>) {
        o.slug(SLUG);
        let variant = variant();
        o.import(move |i| {
            let modes = if variant == Variant::NoUpsert {
                ImportModes::CREATE | ImportModes::UPDATE
            } else {
                ImportModes::CREATE | ImportModes::UPDATE | ImportModes::UPSERT
            };
            i.modes(modes).roles(["admin", "clerk"]).approval_above(1, ["admin"]);
            if variant == Variant::MatchOnKey {
                i.match_on(SettingsOrder::id);
            } else {
                i.match_on(SettingsOrder::number);
            }
            if variant == Variant::NoJsonl {
                i.formats(ImportFormats::CSV);
            }
            if variant == Variant::NarrowColumns {
                i.columns((SettingsOrder::number, SettingsOrder::quantity, SettingsOrder::region));
            }
            if variant == Variant::FewerRows {
                i.max_rows(1);
            }
            if variant == Variant::SmallerFiles {
                i.max_size(8);
            }
        });
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(SettingsOrder::number).filterable(true).rules(rules![unique]);
        match variant() {
            Variant::StatusReadOnlyOnUpdate => {
                f.field(SettingsOrder::status).read_only_on_update();
            }
            Variant::StatusHiddenOnUpdate => {
                f.field(SettingsOrder::status).hide_on_update();
            }
            _ => {}
        }
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk"], Ops::READ | Ops::CREATE | Ops::UPDATE)
    }
}

/// An application on `database` whose `local` disk is `root`, built with the current variant.
fn deploy(database: &str, root: &Path) -> Application {
    let root = root.to_path_buf();
    common::configure_on(common::panel().discover(module_path!()), database)
        .with_config(move |config, _| {
            config
                .filesystems
                .disks
                .insert("local".to_owned(), DiskConfig::Local(LocalDisk::new(root)));
        })
        .create()
}

/// The first application and the second, after `after` was deployed, on one database and disk.
struct Deploys {
    before: Application,
    after: Option<Application>,
    root: tempfile::TempDir,
    scratch: Option<common::scratch::Scratch>,
    _serial: tokio::sync::MutexGuard<'static, ()>,
}

impl Deploys {
    async fn new() -> Self {
        Self::starting(Variant::Base).await
    }

    /// The first application built with `variant`.
    async fn starting(variant: Variant) -> Self {
        let serial = SERIAL.lock().await;
        set_variant(variant);
        let root = tempfile::tempdir().expect("a disk root");
        let scratch = common::scratch();
        let before = deploy(scratch.url(), root.path());
        before.boot().await.expect("boots");
        set_variant(Variant::Base);
        before.command("migrate").await.assert_successful();
        Self {
            before,
            after: None,
            root,
            scratch: Some(scratch),
            _serial: serial,
        }
    }

    /// Deploys `variant` as the second application.
    async fn deploy(&mut self, variant: Variant) -> &Application {
        set_variant(variant);
        let url = self.scratch.as_ref().expect("the scratch database").url().to_owned();
        let app = deploy(&url, self.root.path());
        // Booted now, so it resolves its panel with this variant.
        app.boot().await.expect("boots");
        set_variant(Variant::Base);
        self.after.insert(app)
    }

    fn after(&self) -> &Application {
        self.after.as_ref().expect("deployed")
    }

    fn files(&self) -> Vec<PathBuf> {
        fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, out);
                } else {
                    out.push(path);
                }
            }
        }
        let mut out = Vec::new();
        walk(self.root.path(), &mut out);
        out
    }

    async fn drop(mut self) {
        let scratch = self.scratch.take().expect("the scratch database");
        drop(self.after.take());
        scratch.drop(self.before).await;
    }
}

async fn tokens(app: &Application) -> (String, String) {
    (
        common::token(app, "user:1", ActorKind::Human, &["admin"]).await,
        common::token(app, "user:clerk", ActorKind::Human, &["clerk"]).await,
    )
}

async fn seed(app: &Application) {
    app.scope(async || {
        for (number, status) in [("S-1", "old"), ("S-2", "old")] {
            laravel::db::table("m39_orders")
                .insert(laravel::db::values! {
                    number: number,
                    status: status,
                    quantity: 1,
                    region: "n",
                    paid: false,
                })
                .await?;
        }
        Ok::<_, laravel::Error>(())
    })
    .await
    .expect("seeded");
}

/// The orders' `(number, status, quantity)`, by number.
async fn orders(app: &Application) -> Vec<(String, String, i64)> {
    app.scope(async || {
        laravel::db::table("m39_orders")
            .select([
                laravel::db::col("number"),
                laravel::db::col("status"),
                laravel::db::col("quantity"),
            ])
            .order_by(laravel::db::col("number").asc())
            .get::<(String, String, i64)>()
            .await
    })
    .await
    .expect("orders")
}

fn unchanged() -> Vec<(String, String, i64)> {
    vec![
        ("S-1".to_owned(), "old".to_owned(), 1),
        ("S-2".to_owned(), "old".to_owned(), 1),
    ]
}

const CSV: &[u8] = b"number,status,quantity,region\nS-1,new,5,n\nS-2,new,6,n\n";
const JSONL: &[u8] = b"{\"number\":\"S-1\",\"status\":\"new\",\"quantity\":5,\"region\":\"n\"}\n{\"number\":\"S-2\",\"status\":\"new\",\"quantity\":6,\"region\":\"n\"}\n";

/// Checks `bytes` as `name` in `mode` on `app` as `token`; returns the finished check run.
async fn check(app: &Application, token: &str, name: &str, bytes: &[u8], mode: &str) -> Value {
    let check = check_with(app, token, name, bytes, json!({ "mode": mode })).await;
    assert_eq!(check["result"]["data"]["would_write"], 2, "{check}");
    check
}

/// A check of `bytes` with `input` besides the file.
async fn check_with(app: &Application, token: &str, name: &str, bytes: &[u8], mut input: Value) -> Value {
    let upload = crate::m39_fixtures::upload_to(app, token, SLUG, name, bytes).await;
    input["file"] = json!({ "upload": upload });
    let reply = app
        .post(format!("{API}/resources/{SLUG}/actions/@import_check"))
        .token(token)
        .json(json!({ "input": input }))
        .await;
    assert_eq!(reply.status(), 202, "{}", reply.json());
    let check = run(app, token, &run_id(&reply)).await;
    assert_eq!(check["status"], "succeeded", "{check}");
    check
}

async fn request_commit(app: &Application, token: &str, check: &Value) -> TestResponse {
    app.post(format!("{API}/resources/{SLUG}/actions/@import"))
        .token(token)
        .json(json!({ "input": { "check": check["id"] } }))
        .await
}

/// Requests the commit on `app`; returns the pending approval's id.
async fn pending(app: &Application, token: &str, check: &Value) -> String {
    let reply = request_commit(app, token, check).await;
    let body = reply.json();
    assert_eq!(reply.status(), 202, "{body}");
    body["approval_id"]
        .as_str()
        .unwrap_or_else(|| panic!("an approval: {body}"))
        .to_owned()
}

/// Approves `approval` on `app` as `token`; returns the commit run it started, finished, as its
/// requester `requester` sees it.
async fn approved(app: &Application, token: &str, approval: &str, requester: &str) -> Value {
    let reply = app
        .post(format!("{API}/approvals/{approval}/approve"))
        .token(token)
        .json(json!({}))
        .await;
    assert!(reply.status().is_success(), "{}", reply.json());
    let shown = app.get(format!("{API}/approvals/{approval}")).token(token).await.json();
    let run_id = shown["data"]["run_id"]
        .as_str()
        .unwrap_or_else(|| panic!("a run: {shown}"))
        .to_owned();
    run(app, requester, &run_id).await
}

/// Approves `approval` on `app` with the queue faked, so its commit run waits for a later
/// delivery; returns the run's id. A commit approved after the settings changed never gets a run
/// (its approval ends stale): this is the run that was handed off before.
async fn handed_off(app: &Application, token: &str, approval: &str) -> String {
    let queue = app.scope(async || laravel::queue::fake()).await;
    let reply = app
        .post(format!("{API}/approvals/{approval}/approve"))
        .token(token)
        .json(json!({}))
        .await;
    drop(queue);
    assert!(reply.status().is_success(), "{}", reply.json());
    let shown = app.get(format!("{API}/approvals/{approval}")).token(token).await.json();
    shown["data"]["run_id"]
        .as_str()
        .unwrap_or_else(|| panic!("a run: {shown}"))
        .to_owned()
}

/// Delivers run `id` on `app`; returns it, finished, as its requester sees it.
async fn delivered(app: &Application, id: &str, requester: &str) -> Value {
    let owned = id.to_owned();
    app.scope(async move || backroom::runs::execute(&owned).await)
        .await
        .expect("delivered");
    run(app, requester, id).await
}

fn assert_stale_on_settings(committed: &Value) {
    assert_eq!(committed["status"], "stale", "{committed}");
    assert_eq!(committed["error"]["code"], "stale", "{committed}");
    assert_eq!(
        committed["error"]["message"], "The import's settings changed since its check; check it again.",
        "{committed}"
    );
    assert_eq!(committed["result"]["data"]["stopped"], "stale", "{committed}");
}

async fn updates(app: &Application) -> i64 {
    crate::m39_fixtures::audits(app, "resource.updated", None).await
}

/// A commit requested before a deploy that changed `variant` and approved after it ends stale
/// without writing; one requested after it is refused.
async fn stale_across(variant: Variant, name: &str, bytes: &[u8], mode: &str) {
    let mut deploys = Deploys::new().await;
    let before = &deploys.before;
    seed(before).await;
    let (admin, clerk) = tokens(before).await;
    let first = check(before, &clerk, name, bytes, mode).await;
    let second = check(before, &clerk, name, bytes, mode).await;
    let approval = pending(before, &clerk, &first).await;
    let commit = handed_off(before, &admin, &approval).await;
    deploys.deploy(variant).await;
    let after = deploys.after();
    let committed = delivered(after, &commit, &clerk).await;
    assert_stale_on_settings(&committed);
    assert_eq!(orders(after).await, unchanged(), "{variant:?}: no row written");
    assert_eq!(updates(after).await, 0, "{variant:?}");
    let refused = request_commit(after, &clerk, &second).await;
    assert_eq!(refused.status(), 422, "{variant:?}: {}", refused.json());
    assert_eq!(
        refused.json()["error"]["field_keys"]["check"][0]["key"],
        "import.settings_changed",
        "{variant:?}: {}",
        refused.json()
    );
    assert_eq!(
        refused.json()["error"]["fields"]["check"][0],
        "The import's settings changed since this file was checked. Check it again.",
        "{}",
        refused.json()
    );
    deploys.drop().await;
}

#[laravel::test]
async fn another_match_column_ends_the_commit_stale_and_refuses_new_requests() {
    stale_across(Variant::MatchOnKey, "orders.csv", CSV, "update").await;
}

#[laravel::test]
async fn a_removed_mode_ends_the_commit_stale_and_refuses_new_requests() {
    stale_across(Variant::NoUpsert, "orders.csv", CSV, "upsert").await;
}

#[laravel::test]
async fn a_removed_format_ends_the_commit_stale_and_refuses_new_requests() {
    stale_across(Variant::NoJsonl, "orders.jsonl", JSONL, "update").await;
}

#[laravel::test]
async fn a_narrower_allow_list_ends_the_commit_stale() {
    stale_across(Variant::NarrowColumns, "orders.csv", CSV, "update").await;
}

#[laravel::test]
async fn a_lower_row_limit_ends_the_commit_stale() {
    stale_across(Variant::FewerRows, "orders.csv", CSV, "update").await;
}

#[laravel::test]
async fn a_lower_size_limit_ends_the_commit_stale() {
    stale_across(Variant::SmallerFiles, "orders.csv", CSV, "update").await;
}

#[laravel::test]
async fn a_written_field_turned_read_only_on_update_ends_the_commit_stale() {
    stale_across(Variant::StatusReadOnlyOnUpdate, "orders.csv", CSV, "update").await;
}

#[laravel::test]
async fn a_written_field_hidden_on_update_ends_the_commit_stale() {
    stale_across(Variant::StatusHiddenOnUpdate, "orders.csv", CSV, "update").await;
}

/// A check that named its format keeps that name in its stored input. The admission compares the
/// format with the declaration (`import.settings_changed`) before anything reads the input against
/// it, which would answer that the stored check is unreadable.
#[laravel::test]
async fn a_named_format_no_longer_offered_refuses_on_the_settings() {
    let mut deploys = Deploys::new().await;
    let before = &deploys.before;
    seed(before).await;
    let (_, clerk) = tokens(before).await;
    let named = check_with(
        before,
        &clerk,
        "orders.jsonl",
        JSONL,
        json!({ "mode": "update", "format": "jsonl" }),
    )
    .await;
    deploys.deploy(Variant::NoJsonl).await;
    let after = deploys.after();
    let refused = request_commit(after, &clerk, &named).await;
    assert_eq!(refused.status(), 422, "{}", refused.json());
    assert_eq!(
        refused.json()["error"]["field_keys"]["check"][0]["key"],
        "import.settings_changed",
        "{}",
        refused.json()
    );
    deploys.drop().await;
}

/// Nothing changed between the two deploys: the commit runs as it always did.
#[laravel::test]
async fn an_unchanged_deploy_commits() {
    let mut deploys = Deploys::new().await;
    let before = &deploys.before;
    seed(before).await;
    let (admin, clerk) = tokens(before).await;
    let first = check(before, &clerk, "orders.csv", CSV, "upsert").await;
    let second = check(before, &clerk, "orders.csv", CSV, "upsert").await;
    let approval = pending(before, &clerk, &first).await;
    deploys.deploy(Variant::Base).await;
    let after = deploys.after();
    let committed = approved(after, &admin, &approval, &clerk).await;
    assert_eq!(committed["status"], "succeeded", "{committed}");
    assert_eq!(committed["result"]["data"]["updated"], 2, "{committed}");
    let reply = request_commit(after, &clerk, &second).await;
    assert_eq!(reply.status(), 202, "{}", reply.json());
    deploys.drop().await;
}

/// The settings come before the file: a commit whose settings changed ends with their message
/// even when its file is gone, so the file is never read.
#[laravel::test]
async fn changed_settings_end_the_commit_before_its_file_is_read() {
    let mut deploys = Deploys::new().await;
    let before = &deploys.before;
    seed(before).await;
    let (admin, clerk) = tokens(before).await;
    let first = check(before, &clerk, "orders.csv", CSV, "update").await;
    let approval = pending(before, &clerk, &first).await;
    let commit = handed_off(before, &admin, &approval).await;
    let files = deploys.files();
    assert!(!files.is_empty(), "the check keeps its file");
    for file in files {
        std::fs::remove_file(file).expect("removed");
    }
    deploys.deploy(Variant::MatchOnKey).await;
    let after = deploys.after();
    let committed = delivered(after, &commit, &clerk).await;
    assert_stale_on_settings(&committed);
    assert_eq!(orders(after).await, unchanged());
    deploys.drop().await;
}

/// Authorization answers before the settings do: an actor the import no longer admits gets its
/// own refusal, not `import.settings_changed`.
#[laravel::test]
async fn authorization_answers_before_changed_settings() {
    let mut deploys = Deploys::new().await;
    let before = &deploys.before;
    seed(before).await;
    let (_, clerk) = tokens(before).await;
    let first = check(before, &clerk, "orders.csv", CSV, "update").await;
    deploys.deploy(Variant::MatchOnKey).await;
    let after = deploys.after();
    common::register_token_user_in(after, "user:clerk", &["visitor"]).await;
    let refused = request_commit(after, &clerk, &first).await;
    assert_eq!(refused.status(), 403, "{}", refused.json());
    deploys.drop().await;
}

/// An upsert previews both operations: a field that lost only its update would leave the statuses
/// the check showed changing as they were, so the commit ends stale instead.
#[laravel::test]
async fn an_upsert_column_that_loses_one_operation_ends_the_commit_stale() {
    stale_across(Variant::StatusHiddenOnUpdate, "orders.csv", CSV, "upsert").await;
}

/// A declaration that already limits a field to one operation, unchanged by the deploy, commits:
/// each row writes what the check previewed for its operation.
#[laravel::test]
async fn an_unchanged_one_operation_field_commits_what_the_check_previewed() {
    const MIXED: &[u8] = b"number,status,quantity,region\nS-1,new,5,n\nS-2,new,6,n\nS-3,new,7,n\n";
    let mut deploys = Deploys::starting(Variant::StatusHiddenOnUpdate).await;
    let before = &deploys.before;
    seed(before).await;
    let (admin, clerk) = tokens(before).await;
    let first = check_with(before, &clerk, "orders.csv", MIXED, json!({ "mode": "upsert" })).await;
    let report = &first["result"]["data"];
    assert_eq!(report["would_create"], 1, "{report}");
    assert_eq!(report["would_update"], 2, "{report}");
    assert_eq!(
        report["writes"],
        json!({ "create": ["number", "status", "quantity", "region"], "update": ["quantity", "region"] }),
        "{report}"
    );
    let approval = pending(before, &clerk, &first).await;
    deploys.deploy(Variant::StatusHiddenOnUpdate).await;
    let after = deploys.after();
    let committed = approved(after, &admin, &approval, &clerk).await;
    assert_eq!(committed["status"], "succeeded", "{committed}");
    assert_eq!(committed["result"]["data"]["created"], 1, "{committed}");
    assert_eq!(committed["result"]["data"]["updated"], 2, "{committed}");
    assert_eq!(
        orders(after).await,
        vec![
            ("S-1".to_owned(), "old".to_owned(), 5),
            ("S-2".to_owned(), "old".to_owned(), 6),
            ("S-3".to_owned(), "new".to_owned(), 7),
        ]
    );
    deploys.drop().await;
}
