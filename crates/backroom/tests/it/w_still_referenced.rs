//! A delete that a foreign key refuses is the person's to resolve: `409` `conflict` with the
//! message `error.still_referenced`, on a single delete and on a bulk `@force_delete`, which then
//! purges none of its targets. A delete nothing refers to goes through. An approved purge that a
//! foreign key refuses keeps the approval reply's masked message. Any other database failure keeps
//! its own mapping, including a trigger on SQLite whose message only starts like the foreign key's.
//!
//! The tables, their foreign keys and the trigger are the test's own DDL, so each test runs on a
//! scratch database.

use backroom::prelude::*;
use laravel::db::{AssertSqlSafe, Driver, Values};
use laravel::model::model;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::common::{self, token};

const API: &str = "/api/admin/v2";
const STILL_REFERENCED: &str = "Other records still refer to this one, so it can't be deleted.";
/// What a trigger raises: SQLite reports it under the same extended code as a foreign key's
/// refusal of a delete, with a message that starts the same way.
const TRIGGER_MESSAGE: &str = "FOREIGN KEY constraint failed to initialize the guard";

#[model(table = "wsr_customers")]
#[derive(Admin)]
pub struct Customer {
    pub id: i64,
    pub name: String,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}

#[backroom::resource]
impl ModelResource for Customer {
    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[model(table = "wsr_vendors")]
#[derive(Admin)]
pub struct Vendor {
    pub id: i64,
    pub name: String,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    pub deleted_at: Option<Timestamp>,
}

#[backroom::resource]
impl ModelResource for Vendor {
    fn policy() -> Policy<Self> {
        Policy::admins().allow(["cleanup"], Ops::READ | Ops::DELETE | Ops::FORCE_DELETE)
    }
}

#[model(table = "wsr_orders")]
#[derive(Admin)]
pub struct Order {
    pub id: i64,
    pub number: String,
    pub customer_id: Option<i64>,
    pub vendor_id: Option<i64>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}

#[backroom::resource]
impl ModelResource for Order {
    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// Orders refer to customers and vendors through foreign keys that restrict deletes; deleting the
/// order numbered `guarded` makes a trigger raise [`TRIGGER_MESSAGE`].
fn tables() -> Vec<String> {
    let statements: &[&str] = match common::driver() {
        Driver::Sqlite => &[
            "create table wsr_customers (id integer primary key autoincrement not null, name varchar not null, \
             created_at datetime null, updated_at datetime null)",
            "create table wsr_vendors (id integer primary key autoincrement not null, name varchar not null, \
             created_at datetime null, updated_at datetime null, deleted_at datetime null)",
            "create table wsr_orders (id integer primary key autoincrement not null, number varchar not null, \
             customer_id integer null references wsr_customers (id) on delete restrict, \
             vendor_id integer null references wsr_vendors (id) on delete restrict, \
             created_at datetime null, updated_at datetime null)",
            "create trigger wsr_orders_guard before delete on wsr_orders when old.number = 'guarded' \
             begin select raise(abort, 'FOREIGN KEY constraint failed to initialize the guard'); end",
        ],
        Driver::Postgres => &[
            "create table wsr_customers (id bigserial primary key, name varchar(255) not null, \
             created_at timestamp(0) null, updated_at timestamp(0) null)",
            "create table wsr_vendors (id bigserial primary key, name varchar(255) not null, \
             created_at timestamp(0) null, updated_at timestamp(0) null, deleted_at timestamp(0) null)",
            "create table wsr_orders (id bigserial primary key, number varchar(255) not null, \
             customer_id bigint null references wsr_customers (id) on delete restrict, \
             vendor_id bigint null references wsr_vendors (id) on delete restrict, \
             created_at timestamp(0) null, updated_at timestamp(0) null)",
            "create function wsr_guard() returns trigger language plpgsql as $$ begin \
             raise exception 'FOREIGN KEY constraint failed to initialize the guard'; end $$",
            "create trigger wsr_orders_guard before delete on wsr_orders for each row \
             when (old.number = 'guarded') execute function wsr_guard()",
        ],
        Driver::MySql | Driver::MariaDb => &[
            "create table wsr_customers (id bigint auto_increment primary key, name varchar(255) not null, \
             created_at timestamp null, updated_at timestamp null) engine = InnoDB",
            "create table wsr_vendors (id bigint auto_increment primary key, name varchar(255) not null, \
             created_at timestamp null, updated_at timestamp null, deleted_at timestamp null) engine = InnoDB",
            "create table wsr_orders (id bigint auto_increment primary key, number varchar(255) not null, \
             customer_id bigint null, vendor_id bigint null, \
             created_at timestamp null, updated_at timestamp null, \
             constraint wsr_orders_customer foreign key (customer_id) references wsr_customers (id) on delete restrict, \
             constraint wsr_orders_vendor foreign key (vendor_id) references wsr_vendors (id) on delete restrict) \
             engine = InnoDB",
            "create trigger wsr_orders_guard before delete on wsr_orders for each row begin \
             if old.number = 'guarded' then signal sqlstate '45000' \
             set message_text = 'FOREIGN KEY constraint failed to initialize the guard'; end if; end",
        ],
    };
    statements.iter().map(|sql| (*sql).to_owned()).collect()
}

/// The app on a scratch database holding [`tables`], migrated.
async fn app() -> (common::scratch::Scratch, Application) {
    let scratch = common::scratch().with_sql(tables());
    let app = common::configure_on(
        BackroomPanel::new("wsr")
            .admin_roles(["admin"])
            .discover(module_path!()),
        scratch.url(),
    )
    .create();
    app.command("migrate").await.assert_successful();
    (scratch, app)
}

/// Customers 1 and 2, vendors 1 and 2, and order 1 for customer 1 and vendor 1 (no timestamps:
/// the models take none). Order 2,
/// `guarded`, refers to nothing.
async fn seed(app: &Application) {
    app.scope(async || {
        let named = |id: i64, name: &str| Values::new().set("id", id).set("name", name.to_owned());
        common::insert_rows("wsr_customers", vec![named(1, "C-1"), named(2, "C-2")]).await?;
        common::insert_rows("wsr_vendors", vec![named(1, "V-1"), named(2, "V-2")]).await?;
        let order = |id: i64, number: &str, refers: Option<i64>| {
            Values::new()
                .set("id", id)
                .set("number", number.to_owned())
                .set("customer_id", refers)
                .set("vendor_id", refers)
        };
        common::insert_rows("wsr_orders", vec![order(1, "O-1", Some(1)), order(2, "guarded", None)]).await
    })
    .await
    .expect("seed");
}

async fn admin(app: &Application) -> String {
    token(app, "user:1", ActorKind::Human, &["admin"]).await
}

async fn delete(app: &Application, raw: &str, resource: &str, id: i64) -> TestResponse {
    app.delete(format!("{API}/resources/{resource}/records/{id}"))
        .token(raw)
        .await
}

async fn purge(app: &Application, raw: &str, ids: &[i64]) -> TestResponse {
    app.post(format!("{API}/resources/vendors/actions/@force_delete"))
        .token(raw)
        .json(json!({ "target_ids": ids }))
        .await
}

async fn rows(app: &Application, sql: &str) -> i64 {
    common::count_sql(app, sql.to_owned()).await
}

/// A refusal as the person sees it: `409` `conflict` saying other records still refer to it.
fn still_referenced(response: &TestResponse, what: &str) {
    assert_eq!(response.status(), 409, "{what}: {}", response.text());
    let body: Value = response.json();
    assert_eq!(body["error"]["code"], "conflict", "{what}: {body}");
    assert_eq!(body["error"]["message"], STILL_REFERENCED, "{what}: {body}");
}

/// The premise of the SQLite match: the driver reports a restricting foreign key's refusal of a
/// delete under the trigger constraint's extended code, with exactly this message.
async fn sqlite_reports_the_trigger_code(app: &Application) {
    let refused = app
        .scope(async || {
            laravel::db::default_connection()?
                .query(AssertSqlSafe("delete from wsr_customers where id = 1".to_owned()))
                .statement()
                .await
                .map(drop)
        })
        .await
        .expect_err("the foreign key refuses the delete");
    let server = refused
        .downcast_ref::<laravel::db::DatabaseError>()
        .and_then(laravel::db::DatabaseError::as_server_error)
        .unwrap_or_else(|| panic!("a server error: {refused}"));
    assert_eq!(server.code.as_deref(), Some("1811"), "{server:?}");
    assert_eq!(server.message, "FOREIGN KEY constraint failed", "{server:?}");
}

#[laravel::test]
async fn a_delete_a_foreign_key_refuses_is_a_conflict_and_a_free_one_goes_through() {
    let (scratch, app) = app().await;
    seed(&app).await;
    let admin = admin(&app).await;
    if common::driver() == Driver::Sqlite {
        sqlite_reports_the_trigger_code(&app).await;
    }

    still_referenced(
        &delete(&app, &admin, "customers", 1).await,
        "a customer an order refers to",
    );
    assert_eq!(rows(&app, "select count(*) from wsr_customers where id = 1").await, 1);

    delete(&app, &admin, "customers", 2).await.assert_status(204);
    assert_eq!(rows(&app, "select count(*) from wsr_customers where id = 2").await, 0);

    delete(&app, &admin, "orders", 1).await.assert_status(204);
    delete(&app, &admin, "customers", 1).await.assert_status(204);
    assert_eq!(rows(&app, "select count(*) from wsr_customers").await, 0);
    scratch.drop(app).await;
}

#[laravel::test]
async fn a_bulk_purge_with_one_referenced_target_purges_neither() {
    let (scratch, app) = app().await;
    seed(&app).await;
    let admin = admin(&app).await;
    for id in [1, 2] {
        delete(&app, &admin, "vendors", id).await.assert_status(204);
    }

    still_referenced(&purge(&app, &admin, &[2, 1]).await, "a purge with a referenced target");
    assert_eq!(
        rows(&app, "select count(*) from wsr_vendors where deleted_at is not null").await,
        2,
        "both stay in the trash"
    );

    purge(&app, &admin, &[2]).await.assert_ok();
    assert_eq!(rows(&app, "select count(*) from wsr_vendors").await, 1);
    scratch.drop(app).await;
}

#[laravel::test]
async fn an_approved_purge_a_foreign_key_refuses_keeps_the_masked_reply() {
    let (scratch, app) = app().await;
    seed(&app).await;
    let admin = admin(&app).await;
    delete(&app, &admin, "vendors", 1).await.assert_status(204);
    let (owner, cleanup) = common::standard_agent(&app, 5, "cleanup", &["cleanup"]).await;
    let receipt = purge(&app, &cleanup, &[1]).await;
    receipt.assert_status(202);
    let approval = receipt.json()["approval_id"].as_str().expect("an approval").to_owned();

    let approved = common::confirm(&app, &owner, &approval).await;
    assert_eq!(approved.status(), 409, "{}", approved.text());
    let body: Value = approved.json();
    assert_eq!(body["error"]["code"], "conflict", "{body}");
    assert_eq!(body["error"]["message"], "It failed when it ran.", "{body}");
    assert!(!approved.text().contains("still_referenced"), "{body}");
    assert!(!approved.text().contains(STILL_REFERENCED), "{body}");

    let shown = app.get(format!("{API}/approvals/{approval}")).token(&cleanup).await;
    shown.assert_ok();
    assert_eq!(shown.json()["data"]["status"], "failed", "{}", shown.text());
    assert_eq!(rows(&app, "select count(*) from wsr_vendors where id = 1").await, 1);
    scratch.drop(app).await;
}

#[laravel::test]
async fn another_database_failure_on_delete_keeps_its_mapping() {
    let (scratch, app) = app().await;
    seed(&app).await;
    let admin = admin(&app).await;
    let failed = delete(&app, &admin, "orders", 2).await;
    assert_eq!(failed.status(), 500, "{}", failed.text());
    let body: Value = failed.json();
    assert_ne!(body["error"]["code"], "conflict", "{body}");
    assert!(
        !failed.text().contains(TRIGGER_MESSAGE),
        "a server fault keeps its detail: {body}"
    );
    assert_eq!(rows(&app, "select count(*) from wsr_orders where id = 2").await, 1);
    scratch.drop(app).await;
}
