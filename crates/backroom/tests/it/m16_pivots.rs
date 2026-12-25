//! `relations::check_db`, the async boot check of pivots. A writable
//! many relation's pivot needs an unconditional unique index on exactly its two key columns (in
//! either order); a missing pivot table leaves the relation unverified (boot passes, writes get
//! `503` until `relations::ready` sees the table); the many-keys window runs once per connection.
//!
//! Runs on SQLite. PostgreSQL and MySQL catalog checks are unit-tested on fixed catalog rows in
//! `relations/pivots.rs` until the suite has a harness for them.

use backroom::prelude::*;
use backroom::relations::probe;
use laravel::db::Migrations;
use laravel::foundation::ApplicationBuilder;
use laravel::model::{BelongsToMany, model};
use laravel::testing::prelude::*;

#[model(table = "p16_items")]
#[derive(Admin)]
pub struct Item {
    pub id: i64,
    pub name: String,
    #[belongs_to_many]
    pub marks: BelongsToMany<Mark>,
    #[belongs_to_many(table = "item_links", related_join_key = "linked_id")]
    pub links: BelongsToMany<Item>,
}

#[model(table = "p16_marks")]
#[derive(Admin)]
pub struct Mark {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Item {
    fn fields(f: &mut Fields<Self>) {
        f.many(Item::marks);
        f.many(Item::links).read_only();
    }
}

laravel::db::migrations!(fn fresh = "tests/m16_pivots/fresh");
laravel::db::migrations!(fn unindexed = "tests/m16_pivots/unindexed");

fn application(migrations: Migrations) -> ApplicationBuilder {
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("APP_ENV", "testing"),
            ("DATABASE_URL", "sqlite::memory:"),
            ("SESSION_DRIVER", "memory"),
            ("CACHE_STORE", "memory"),
            ("QUEUE_CONNECTION", "sync"),
        ])
        .with_migrations(migrations)
        .refresh_database()
        .with_providers(|providers| {
            providers.add(
                BackroomPanel::new("pivots")
                    .admin_roles(["admin"])
                    .discover(module_path!()),
            );
        })
}

/// Boot's refusal of `item_mark`, with why each near miss doesn't count.
fn refusal(near_misses: &str) -> String {
    format!(
        "`items.marks` writes the pivot `item_mark`, which has no unconditional unique index on exactly \
         `item_id` and `mark_id`; add `table.unique([\"item_id\", \"mark_id\"])` to its migration{near_misses}"
    )
}

const NOT_READY: &str = "`items.marks` isn't available yet: its table isn't ready. Run the migrations, then retry.";

/// What `check_db`, `ready` and the readiness state say once `statements` built `item_mark` on a
/// fresh database that booted without it.
async fn after(
    statements: &'static [&'static str],
) -> (Result<(), String>, Result<(), BackroomError>, Option<&'static str>) {
    let app = application(fresh()).create();
    app.boot().await.expect("a database without the pivot boots");
    app.scope(async || {
        let rt = laravel::resolve::<backroom::PanelRegistry>()
            .await
            .map(|registry| registry.default_panel().clone())
            .expect("runtime");
        let db = laravel::db::default_connection().expect("connection");
        for sql in statements {
            db.query(*sql).statement().await.expect(sql);
        }
        let checked = probe::check_db(&rt).await.map_err(|error| error.to_string());
        let ready = probe::ready(&rt, "items", "marks").await;
        (checked, ready, probe::pivot_status(&rt, "items", "marks"))
    })
    .await
}

const TABLE: &str =
    "CREATE TABLE item_mark (item_id INTEGER NOT NULL, mark_id INTEGER NOT NULL, position INTEGER NOT NULL DEFAULT 0)";

async fn assert_refused(statements: &'static [&'static str], near_misses: &str) {
    let (checked, ready, status) = after(statements).await;
    assert_eq!(checked, Err(refusal(near_misses)));
    let error = ready.expect_err("an unindexed pivot isn't ready");
    assert_eq!(error.status().as_u16(), 503);
    assert_eq!(error.code(), "unavailable");
    assert_eq!(error.to_string(), NOT_READY);
    assert_eq!(status, Some("missing"));
}

async fn assert_accepted(statements: &'static [&'static str]) {
    let (checked, ready, status) = after(statements).await;
    assert_eq!(checked, Ok(()));
    ready.expect("a uniquely indexed pivot is ready");
    assert_eq!(status, Some("verified"));
}

#[laravel::test]
async fn a_fresh_database_boots_unverified_and_ready_passes_after_the_migration() {
    let app = application(fresh()).create();
    app.boot().await.expect("a database without the pivot boots");
    app.scope(async || {
        let rt = laravel::resolve::<backroom::PanelRegistry>()
            .await
            .map(|registry| registry.default_panel().clone())
            .expect("runtime");
        assert_eq!(probe::pivot_status(&rt, "items", "marks"), Some("unverified"));
        // A read-only relation needs its table, not a unique index.
        assert_eq!(probe::pivot_status(&rt, "items", "links"), Some("verified"));
        // The many-keys window ran once on the default connection (over `item_links`).
        assert_eq!(probe::window_status(&rt, None), Some(true));

        let error = probe::ready(&rt, "items", "marks").await.expect_err("no table yet");
        assert_eq!(error.status().as_u16(), 503);
        assert_eq!(error.code(), "unavailable");
        assert_eq!(error.to_string(), NOT_READY);
        assert_eq!(probe::pivot_status(&rt, "items", "marks"), Some("unverified"));

        let db = laravel::db::default_connection().expect("connection");
        db.query(TABLE).statement().await.expect("table");
        db.query("CREATE UNIQUE INDEX item_mark_pair ON item_mark (item_id, mark_id)")
            .statement()
            .await
            .expect("index");
        probe::ready(&rt, "items", "marks")
            .await
            .expect("ready after the migration");
        assert_eq!(probe::pivot_status(&rt, "items", "marks"), Some("verified"));
        probe::ready(&rt, "items", "marks").await.expect("still ready");
    })
    .await;
}

#[laravel::test]
async fn boot_refuses_a_writable_pivot_without_a_unique_pair_index() {
    let error = application(unindexed())
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string();
    let expected = refusal(" (`item_mark_item_id_mark_id_index` doesn't count: it isn't unique)");
    assert!(error.contains(&expected), "expected `{expected}` in: {error}");
}

#[laravel::test]
async fn a_partial_unique_index_is_refused() {
    assert_refused(
        &[
            TABLE,
            "CREATE UNIQUE INDEX item_mark_partial ON item_mark (item_id, mark_id) WHERE item_id > 0",
        ],
        " (`item_mark_partial` doesn't count: it is partial)",
    )
    .await;
}

#[laravel::test]
async fn an_expression_index_is_refused() {
    assert_refused(
        &[
            TABLE,
            "CREATE UNIQUE INDEX item_mark_expression ON item_mark (item_id, (mark_id + 0))",
        ],
        " (`item_mark_expression` doesn't count: it has an expression part)",
    )
    .await;
}

#[laravel::test]
async fn a_three_column_unique_index_is_refused() {
    assert_refused(
        &[
            TABLE,
            "CREATE UNIQUE INDEX item_mark_three ON item_mark (item_id, mark_id, position)",
        ],
        " (`item_mark_three` doesn't count: its columns are `item_id`, `mark_id`, `position`)",
    )
    .await;
}

#[laravel::test]
async fn a_non_unique_index_is_refused() {
    assert_refused(
        &[TABLE, "CREATE INDEX item_mark_plain ON item_mark (item_id, mark_id)"],
        " (`item_mark_plain` doesn't count: it isn't unique)",
    )
    .await;
}

#[laravel::test]
async fn a_pivot_without_any_index_is_refused() {
    assert_refused(&[TABLE], "").await;
}

#[laravel::test]
async fn a_unique_constraint_counts() {
    assert_accepted(&[
        "CREATE TABLE item_mark (item_id INTEGER NOT NULL, mark_id INTEGER NOT NULL, UNIQUE (item_id, mark_id))",
    ])
    .await;
}

#[laravel::test]
async fn a_unique_index_counts() {
    assert_accepted(&[
        TABLE,
        "CREATE UNIQUE INDEX item_mark_pair ON item_mark (item_id, mark_id)",
    ])
    .await;
}

#[laravel::test]
async fn a_composite_primary_key_counts() {
    assert_accepted(&[
        "CREATE TABLE item_mark (item_id INTEGER NOT NULL, mark_id INTEGER NOT NULL, PRIMARY KEY (item_id, mark_id))",
    ])
    .await;
}

#[laravel::test]
async fn either_column_order_counts() {
    assert_accepted(&[
        "CREATE TABLE item_mark (item_id INTEGER NOT NULL, mark_id INTEGER NOT NULL, UNIQUE (mark_id, item_id))",
    ])
    .await;
}

#[laravel::test]
async fn one_qualifying_index_is_enough_beside_near_misses() {
    assert_accepted(&[
        TABLE,
        "CREATE UNIQUE INDEX item_mark_partial ON item_mark (item_id, mark_id) WHERE item_id > 0",
        "CREATE UNIQUE INDEX item_mark_pair ON item_mark (mark_id, item_id)",
    ])
    .await;
}
