//! A relation's detach that a foreign key refuses is the person's to resolve, like a delete:
//! `409` `conflict` with the message `error.link_still_referenced`, through `@detach.<rel>` and
//! through a record update's `remove`, and nothing is detached. A detach nothing refers to goes
//! through. An approved detach that a foreign key refuses keeps the approval reply's masked
//! message. Any other database failure keeps its own mapping, including a trigger on SQLite whose
//! message only starts like the foreign key's.
//!
//! The pivot has its own key, which other rows (picks) refer to; the tables, their foreign keys
//! and the trigger are the test's own DDL, so each test runs on a scratch database.

use backroom::prelude::*;
use laravel::db::{Driver, Values};
use laravel::model::{BelongsToMany, model};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common::{self, token};

const API: &str = "/api/admin/v2";
const STILL_REFERENCED: &str = "Other records still refer to this link, so it can't be detached.";
/// What the trigger raises when tag 3 is detached: SQLite reports it under the same extended code
/// as a foreign key's refusal of a delete, with a message that starts the same way.
const TRIGGER_MESSAGE: &str = "FOREIGN KEY constraint failed to initialize the guard";

/// A rack, with tags. People detach at once; an agent's detach waits for an admin.
#[model(table = "rdr_racks")]
#[derive(Admin)]
pub struct Rack {
    pub id: i64,
    pub title: String,
    #[belongs_to_many(table = "rdr_rack_tag")]
    pub tags: BelongsToMany<Tag>,
}

#[backroom::resource]
impl ModelResource for Rack {
    fn fields(f: &mut Fields<Self>) {
        f.field(Rack::id);
        f.field(Rack::title);
        f.many(Rack::tags)
            .write_roles(["admin", "bot"])
            .approval(ApprovalRule::by(["admin"]).bots_only());
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["bot"], Ops::READ | Ops::WRITE)
    }
}

#[model(table = "rdr_tags")]
#[derive(Admin)]
pub struct Tag {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Tag {
    fn fields(f: &mut Fields<Self>) {
        f.field(Tag::id);
        f.field(Tag::name);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["bot"], Ops::READ)
    }
}

/// Racks, tags and their pivot (with its own key and the unique pair a writable pivot needs);
/// picks refer to pivot rows through a foreign key that restricts deletes; detaching tag 3 makes a
/// trigger raise [`TRIGGER_MESSAGE`].
fn tables() -> Vec<String> {
    let statements: &[&str] = match common::driver() {
        Driver::Sqlite => &[
            "create table rdr_racks (id integer primary key autoincrement not null, title varchar not null)",
            "create table rdr_tags (id integer primary key autoincrement not null, name varchar not null)",
            "create table rdr_rack_tag (id integer primary key autoincrement not null, \
             rack_id integer not null references rdr_racks (id), tag_id integer not null references rdr_tags (id))",
            "create unique index rdr_rack_tag_pair on rdr_rack_tag (rack_id, tag_id)",
            "create table rdr_picks (id integer primary key autoincrement not null, \
             rack_tag_id integer not null references rdr_rack_tag (id) on delete restrict)",
            "create trigger rdr_rack_tag_guard before delete on rdr_rack_tag when old.tag_id = 3 \
             begin select raise(abort, 'FOREIGN KEY constraint failed to initialize the guard'); end",
        ],
        Driver::Postgres => &[
            "create table rdr_racks (id bigserial primary key, title varchar(255) not null)",
            "create table rdr_tags (id bigserial primary key, name varchar(255) not null)",
            "create table rdr_rack_tag (id bigserial primary key, \
             rack_id bigint not null references rdr_racks (id), tag_id bigint not null references rdr_tags (id))",
            "create unique index rdr_rack_tag_pair on rdr_rack_tag (rack_id, tag_id)",
            "create table rdr_picks (id bigserial primary key, \
             rack_tag_id bigint not null references rdr_rack_tag (id) on delete restrict)",
            "create function rdr_guard() returns trigger language plpgsql as $$ begin \
             raise exception 'FOREIGN KEY constraint failed to initialize the guard'; end $$",
            "create trigger rdr_rack_tag_guard before delete on rdr_rack_tag for each row \
             when (old.tag_id = 3) execute function rdr_guard()",
        ],
        Driver::MySql | Driver::MariaDb => &[
            "create table rdr_racks (id bigint auto_increment primary key, title varchar(255) not null) \
             engine = InnoDB",
            "create table rdr_tags (id bigint auto_increment primary key, name varchar(255) not null) engine = InnoDB",
            "create table rdr_rack_tag (id bigint auto_increment primary key, rack_id bigint not null, \
             tag_id bigint not null, \
             constraint rdr_rack_tag_rack foreign key (rack_id) references rdr_racks (id), \
             constraint rdr_rack_tag_tag foreign key (tag_id) references rdr_tags (id)) engine = InnoDB",
            "create unique index rdr_rack_tag_pair on rdr_rack_tag (rack_id, tag_id)",
            "create table rdr_picks (id bigint auto_increment primary key, rack_tag_id bigint not null, \
             constraint rdr_picks_link foreign key (rack_tag_id) references rdr_rack_tag (id) on delete restrict) \
             engine = InnoDB",
            "create trigger rdr_rack_tag_guard before delete on rdr_rack_tag for each row begin \
             if old.tag_id = 3 then signal sqlstate '45000' \
             set message_text = 'FOREIGN KEY constraint failed to initialize the guard'; end if; end",
        ],
    };
    statements.iter().map(|sql| (*sql).to_owned()).collect()
}

/// The app on a scratch database holding [`tables`], migrated.
async fn app() -> (common::scratch::Scratch, Application) {
    let scratch = common::scratch().with_sql(tables());
    let app = common::configure_on(
        BackroomPanel::new("rdr")
            .admin_roles(["admin"])
            .discover(module_path!()),
        scratch.url(),
    )
    .create();
    app.command("migrate").await.assert_successful();
    (scratch, app)
}

/// Racks 1 and 2; tags 1, 2 and 3. Rack 1 has tags 1, 2 and 3 (links 1, 2, 3), rack 2 has
/// tag 1 (link 4). Picks refer to links 1 and 4.
async fn seed(app: &Application) {
    app.scope(async || {
        let rack = |id: i64, title: &str| Values::new().set("id", id).set("title", title.to_owned());
        common::insert_rows("rdr_racks", vec![rack(1, "S-1"), rack(2, "S-2")]).await?;
        let tag = |id: i64, name: &str| Values::new().set("id", id).set("name", name.to_owned());
        common::insert_rows("rdr_tags", vec![tag(1, "red"), tag(2, "blue"), tag(3, "guarded")]).await?;
        let link = |id: i64, rack: i64, tag: i64| Values::new().set("id", id).set("rack_id", rack).set("tag_id", tag);
        common::insert_rows(
            "rdr_rack_tag",
            vec![link(1, 1, 1), link(2, 1, 2), link(3, 1, 3), link(4, 2, 1)],
        )
        .await?;
        let pick = |id: i64, link: i64| Values::new().set("id", id).set("rack_tag_id", link);
        common::insert_rows("rdr_picks", vec![pick(1, 1), pick(2, 4)]).await
    })
    .await
    .expect("seed");
}

async fn admin(app: &Application) -> String {
    token(app, "user:1", ActorKind::Human, &["admin"]).await
}

/// `POST …/actions/@detach.tags` on one rack.
async fn detach(app: &Application, raw: &str, rack: i64, tags: Value) -> TestResponse {
    app.post(format!("{API}/resources/racks/actions/%40detach.tags"))
        .token(raw)
        .json(json!({ "target_ids": [rack.to_string()], "input": { "ids": tags } }))
        .await
}

/// The tags linked to `rack`, in order.
async fn tags(app: &Application, rack: i64) -> Vec<i64> {
    app.scope(async move || {
        let rows = laravel::db::table("rdr_rack_tag")
            .select(["tag_id"])
            .filter(laravel::db::col("rack_id").eq(rack))
            .order_by(laravel::db::col("tag_id").asc())
            .into_query()
            .select()
            .await?;
        rows.iter()
            .map(|row| row.try_get::<i64>(0))
            .collect::<laravel::Result<Vec<_>>>()
    })
    .await
    .expect("links")
}

/// A refusal as the person sees it: `409` `conflict` saying other records still refer to the link.
fn still_referenced(response: &TestResponse, what: &str) {
    assert_eq!(response.status(), 409, "{what}: {}", response.text());
    let body: Value = response.json();
    assert_eq!(body["error"]["code"], "conflict", "{what}: {body}");
    assert_eq!(body["error"]["message"], STILL_REFERENCED, "{what}: {body}");
}

#[laravel::test]
async fn a_detach_a_foreign_key_refuses_is_a_conflict_and_a_free_one_goes_through() {
    let (scratch, app) = app().await;
    seed(&app).await;
    let admin = admin(&app).await;

    still_referenced(&detach(&app, &admin, 1, json!([1])).await, "a link a pick refers to");
    // Several keys at once: nothing is detached, the free one included.
    still_referenced(
        &detach(&app, &admin, 1, json!([2, 1])).await,
        "a free link beside a referenced one",
    );
    // A record update's `remove` takes the same path.
    let updated = app
        .patch(format!("{API}/resources/racks/records/1"))
        .token(&admin)
        .json(json!({ "title": "S-1 (renamed)", "tags": { "remove": [1] } }))
        .await;
    still_referenced(&updated, "an update removing a referenced link");
    // So does the detach tool.
    let tool = common::person_call(
        &app,
        "user:1",
        &["admin"],
        "racks_detach",
        json!({ "id": "1", "relation": "tags", "ids": [1] }),
    )
    .await
    .expect_err("still referenced");
    assert_eq!(tool.status(), 409, "{tool}");
    assert_eq!(tool.to_string(), STILL_REFERENCED);
    assert_eq!(tags(&app, 1).await, [1, 2, 3]);
    assert_eq!(
        common::count_sql(&app, "select count(*) from rdr_racks where title = 'S-1'".to_owned()).await,
        1,
        "the update's own column isn't written either"
    );

    let freed = detach(&app, &admin, 1, json!([2])).await;
    freed.assert_ok();
    assert_eq!(freed.json()["result"]["detached"], json!([2]), "{}", freed.text());
    assert_eq!(tags(&app, 1).await, [1, 3]);
    scratch.drop(app).await;
}

#[laravel::test]
async fn an_approved_detach_a_foreign_key_refuses_keeps_the_masked_reply() {
    let (scratch, app) = app().await;
    seed(&app).await;
    let admin = admin(&app).await;
    let bot = token(&app, "agent:bot", ActorKind::Agent, &["bot"]).await;
    let receipt = detach(&app, &bot, 2, json!([1])).await;
    receipt.assert_status(202);
    let approval = receipt.json()["approval_id"].as_str().expect("an approval").to_owned();

    let approved = app
        .post(format!("{API}/approvals/{approval}/approve"))
        .token(&admin)
        .json(json!({}))
        .await;
    assert_eq!(approved.status(), 409, "{}", approved.text());
    let body: Value = approved.json();
    assert_eq!(body["error"]["code"], "conflict", "{body}");
    assert_eq!(body["error"]["message"], "It failed when it ran.", "{body}");
    assert!(!approved.text().contains("still_referenced"), "{body}");
    assert!(!approved.text().contains(STILL_REFERENCED), "{body}");

    let shown = app.get(format!("{API}/approvals/{approval}")).token(&admin).await;
    shown.assert_ok();
    assert_eq!(shown.json()["data"]["status"], "failed", "{}", shown.text());
    assert_eq!(tags(&app, 2).await, [1]);
    scratch.drop(app).await;
}

#[laravel::test]
async fn another_database_failure_on_detach_keeps_its_mapping() {
    let (scratch, app) = app().await;
    seed(&app).await;
    let admin = admin(&app).await;
    let failed = detach(&app, &admin, 1, json!([3])).await;
    assert_eq!(failed.status(), 500, "{}", failed.text());
    let body: Value = failed.json();
    assert_ne!(body["error"]["code"], "conflict", "{body}");
    assert!(
        !failed.text().contains(TRIGGER_MESSAGE),
        "a server fault keeps its detail: {body}"
    );
    assert_eq!(tags(&app, 1).await, [1, 2, 3]);
    scratch.drop(app).await;
}
