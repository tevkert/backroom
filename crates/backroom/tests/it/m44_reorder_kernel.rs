//! A move through the update kernel: what `before_save` sees, a hook that moves a row out of
//! scope or starts another kernel write, a current `If-Match` on a respacing, imports and inline
//! child rows that append, the statements a move costs, and a scripted sequence of moves whose
//! positions every database must agree on.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::common;
use crate::m44_fixtures as fx;

use laravel::db::Values;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// Shelves (the categories' table under hooks and an import) and binders with inline leaves (the
/// books and chapters, with the chapters' order kept by the inline field).
pub mod hooked {
    use std::sync::Mutex;

    use backroom::import::ImportModes;
    use backroom::prelude::*;
    use laravel::db::{Values, col};
    use laravel::model::{BelongsTo, model};

    /// What the shelves' `before_save` saw: `(op, the submitted keys)`.
    pub static SAW: Mutex<Vec<(String, Vec<String>)>> = Mutex::new(Vec::new());

    #[model(table = "m44_categories")]
    #[derive(Admin)]
    pub struct Shelf {
        pub id: i64,
        pub name: String,
        pub position: i32,
    }

    #[backroom::resource]
    impl ModelResource for Shelf {
        fn fields(f: &mut Fields<Self>) {
            f.field(Shelf::id);
            f.field(Shelf::name);
            f.field(Shelf::position);
        }

        fn options(o: &mut Options<Self>) {
            o.slug("shelves").title(Shelf::name);
            o.reorderable(Shelf::position)
                .default_sort(Shelf::position, Direction::Asc);
            o.import(|i| {
                i.modes(ImportModes::CREATE).roles(["admin"]);
            });
        }

        fn policy() -> Policy<Self> {
            Policy::admins().allow(["hooker"], Ops::READ | Ops::CREATE).scope(
                ["hooker"],
                Ops::UPDATE,
                field(Shelf::name).ne("gone"),
            )
        }

        async fn before_save(_ctx: &AdminContext, save: &mut Save<'_, Self>) -> backroom::Result<()> {
            if save.get(Shelf::name).as_deref() == Some("watched") {
                let mut sent = Vec::new();
                if save.submitted(Shelf::name).is_some() {
                    sent.push("name".to_owned());
                }
                if save.submitted(Shelf::position).is_some() {
                    sent.push("position".to_owned());
                }
                SAW.lock().expect("saw").push((format!("{:?}", save.op()), sent));
            }
            Ok(())
        }

        async fn after_update(ctx: &AdminContext, _before: &Self, after: &Self) -> backroom::Result<()> {
            match after.name.as_str() {
                // Out of the hooker's update scope after the write.
                "escape" => {
                    laravel::db::table("m44_categories")
                        .filter(col("id").eq(after.id))
                        .update(Values::new().set("name", "gone"))
                        .await?;
                }
                // Another kernel write from inside this one.
                "nest" => {
                    let rt = backroom::panel().await?;
                    let mut data = backroom::Row::new();
                    data.insert("name".into(), serde_json::json!("nested"));
                    backroom::security::enforce::update(&rt, ctx, "shelves", &after.id.to_string(), data, None).await?;
                }
                _ => {}
            }
            Ok(())
        }
    }

    #[model(table = "m44_books")]
    #[derive(Admin)]
    pub struct Binder {
        pub id: i64,
        pub title: String,
    }

    #[backroom::resource]
    impl ModelResource for Binder {
        fn options(o: &mut Options<Self>) {
            o.slug("binders").title(Binder::title);
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(Binder::title);
            f.inline_related("leaves", Leaf::book_id)
                .fields((Leaf::title,))
                .order_by(Leaf::position);
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }

    #[model(table = "m44_chapters")]
    #[derive(Admin)]
    pub struct Leaf {
        pub id: i64,
        pub book_id: Option<i64>,
        #[belongs_to(foreign_key = "book_id")]
        pub binder: BelongsTo<Option<Binder>>,
        pub title: String,
        pub position: i64,
    }

    #[backroom::resource]
    impl ModelResource for Leaf {
        fn options(o: &mut Options<Self>) {
            o.slug("leaves").title(Leaf::title);
            o.reorderable(Leaf::position).within(Leaf::book_id);
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }
}

fn app() -> Application {
    fx::app()
}

fn hooked_app() -> Application {
    common::configure_with(common::panel().discover(concat!(module_path!(), "::hooked"))).create()
}

async fn admin(app: &Application) -> String {
    fx::token(app, "admin").await
}

/// Seeds shelves `(name, position)`; returns their ids.
async fn shelves(app: &Application, rows: &[(&str, i64)]) -> Vec<i64> {
    let rows = rows
        .iter()
        .map(|(name, position)| Values::new().set("name", *name).set("position", *position))
        .collect();
    fx::insert(app, "m44_categories", rows).await
}

/// The shelves' names in list order.
async fn names(app: &Application) -> Vec<String> {
    app.scope(async || {
        laravel::db::table("m44_categories")
            .order_by("position")
            .order_by("id")
            .pluck::<String>("name")
            .await
    })
    .await
    .expect("names")
}

async fn move_shelf(app: &Application, token: &str, body: Value, version: Option<&str>) -> (u16, Value) {
    fx::reorder(app, token, "shelves", body, version).await
}

#[laravel::test(app = hooked_app)]
async fn before_save_sees_an_ordinary_update_of_the_position(app: Application) {
    let admin = admin(&app).await;
    let ids = shelves(&app, &[("a", 1024), ("b", 2048), ("watched", 3072)]).await;
    hooked::SAW.lock().expect("saw").clear();
    let (status, body) = move_shelf(&app, &admin, json!({ "id": ids[2], "after": null }), None).await;
    assert_eq!(status, 200, "{body}");
    let saw = hooked::SAW.lock().expect("saw").clone();
    assert_eq!(saw, vec![("Update".to_owned(), vec!["position".to_owned()])]);
}

#[laravel::test(app = hooked_app)]
async fn a_hook_that_moves_the_row_out_of_scope_rolls_the_move_back(app: Application) {
    let hooker = fx::token(&app, "hooker").await;
    let ids = shelves(&app, &[("a", 1024), ("b", 2048), ("escape", 3072)]).await;
    let (status, body) = move_shelf(&app, &hooker, json!({ "id": ids[2], "after": null }), None).await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(body["error"]["key"], "refusal.leaves_scope", "{body}");
    assert_eq!(names(&app).await, ["a", "b", "escape"]);
}

#[laravel::test(app = hooked_app)]
async fn a_hook_cant_start_another_kernel_write(app: Application) {
    let admin = admin(&app).await;
    let ids = shelves(&app, &[("a", 1024), ("nest", 2048)]).await;
    let (status, body) = move_shelf(&app, &admin, json!({ "id": ids[1], "after": null }), None).await;
    assert_eq!(status, 500, "{body}");
    assert_eq!(names(&app).await, ["a", "nest"], "rolled back");
}

/// A respacing with the moved row's current version: the moved row is checked against it, and
/// the renumbered rows are written without one.
#[laravel::test(app = hooked_app)]
async fn a_respacing_with_a_current_version_moves_and_renumbers(app: Application) {
    let admin = admin(&app).await;
    let ids = shelves(&app, &[("a", 1), ("b", 2), ("c", 3), ("d", 4)]).await;
    let version = fx::version(&app, &admin, "shelves", ids[3]).await;
    let (status, body) = move_shelf(&app, &admin, json!({ "id": ids[3], "after": ids[0] }), Some(&version)).await;
    assert_eq!(status, 200, "{body}");
    assert!(body["renumbered"].as_u64().is_some_and(|n| n > 0), "{body}");
    assert_eq!(names(&app).await, ["a", "d", "b", "c"]);
}

#[laravel::test(app = hooked_app)]
async fn an_import_appends_its_rows_in_order(app: Application) {
    let _disk = app
        .scope(async || laravel::storage::fake("local"))
        .await
        .expect("the local disk is faked");
    let admin = admin(&app).await;
    shelves(&app, &[("a", 1024), ("b", 4096)]).await;
    let file = b"name\nx\ny\nz\n";
    let upload = upload(&app, &admin, "shelves.csv", file).await;
    let check = action(
        &app,
        &admin,
        "@import_check",
        json!({ "file": { "upload": upload }, "mode": "create" }),
    )
    .await;
    assert_eq!(check["status"], "succeeded", "{check}");
    let committed = action(&app, &admin, "@import", json!({ "check": check["id"] })).await;
    assert_eq!(committed["status"], "succeeded", "{committed}");
    assert_eq!(names(&app).await, ["a", "b", "x", "y", "z"]);
    let positions: Vec<i64> = app
        .scope(async || {
            laravel::db::table("m44_categories")
                .order_by("position")
                .pluck::<i64>("position")
                .await
        })
        .await
        .expect("positions");
    assert_eq!(positions, [1024, 4096, 5120, 6144, 7168]);
}

/// Uploads `bytes` for the shelves' import check; the upload's token.
async fn upload(app: &Application, token: &str, name: &str, bytes: &[u8]) -> String {
    const BOUNDARY: &str = "m44-boundary-7f1d";
    let mut body = Vec::new();
    for (part, value) in [("resource", "shelves"), ("field", "@import_check.file")] {
        body.extend_from_slice(
            format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{part}\"\r\n\r\n{value}\r\n").as_bytes(),
        );
    }
    body.extend_from_slice(
        format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\n\
             Content-Type: application/octet-stream\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    let response = app
        .post(format!("{}/uploads", fx::API))
        .token(token)
        .header("content-type", format!("multipart/form-data; boundary={BOUNDARY}"))
        .body(body)
        .await;
    let reply: Value = response.json();
    assert_eq!(response.status(), 201, "{reply}");
    reply["upload"].as_str().expect("an upload token").to_owned()
}

/// Runs the shelves' `action` with `input` and returns its finished run.
async fn action(app: &Application, token: &str, action: &str, input: Value) -> Value {
    let reply = app
        .post(format!("{}/resources/shelves/actions/{action}", fx::API))
        .token(token)
        .json(json!({ "input": input }))
        .await;
    let body: Value = reply.json();
    assert_eq!(reply.status(), 202, "{body}");
    let run = body["run_id"].as_str().expect("a run id").to_owned();
    let response = app.get(format!("{}/runs/{run}", fx::API)).token(token).await;
    response.assert_ok();
    response.json()["data"].clone()
}

/// Inline child rows on a reorderable child keep the positions the inline plan gives them, and
/// no child row reads the partition's maximum.
#[laravel::test(app = hooked_app)]
async fn inline_rows_keep_their_planned_positions_without_a_max_per_row(app: Application) {
    let admin = admin(&app).await;
    let maxes = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&maxes);
    let client = app.clone();
    let token = admin.clone();
    let created: Value = app
        .scope(async move || {
            laravel::db::listen(move |query| {
                if query.sql.to_lowercase().contains("max(") {
                    counted.fetch_add(1, Ordering::SeqCst);
                }
            });
            let response = client
                .post(format!("{}/resources/binders", fx::API))
                .token(&token)
                .json(json!({
                    "title": "Inline",
                    "leaves": { "rows": [{ "title": "one" }, { "title": "two" }, { "title": "three" }] }
                }))
                .await;
            let body: Value = response.json();
            assert_eq!(response.status(), 201, "{body}");
            body
        })
        .await;
    assert_eq!(maxes.load(Ordering::SeqCst), 0, "no maximum read per child row");
    let book = created["data"]["id"].as_i64().expect("an id");
    let stored = fx::chapters(&app, book).await;
    let titles: Vec<&str> = stored.iter().map(|row| row.1.as_str()).collect();
    assert_eq!(titles, ["one", "two", "three"]);
    let positions: Vec<i64> = stored.iter().map(|row| row.2).collect();
    // The inline plan's own numbering, not an append after a maximum.
    assert_eq!(positions, [1, 2, 3]);
}

/// The statements one move into a gap costs, under a query listener.
async fn statements(app: &Application, token: &str, id: i64, after: i64) -> usize {
    let seen = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&seen);
    let client = app.clone();
    let token = token.to_owned();
    app.scope(async move || {
        laravel::db::listen(move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        let (status, body) = fx::after(&client, &token, id, Some(after)).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["renumbered"], 0, "{body}");
    })
    .await;
    seen.load(Ordering::SeqCst)
}

#[laravel::test(app = app)]
async fn a_move_costs_the_same_in_a_partition_of_5_and_of_400(app: Application) {
    let editor = fx::token(&app, "editor").await;
    let small: Vec<(String, i64)> = (1..=5).map(|n| (format!("s{n}"), n * 1024)).collect();
    let small: Vec<(&str, i64)> = small
        .iter()
        .map(|(title, position)| (title.as_str(), *position))
        .collect();
    let (_, small_ids) = fx::book(&app, "Small", &small).await;
    let big: Vec<(String, i64)> = (1..=400).map(|n| (format!("b{n}"), n * 1024)).collect();
    let big: Vec<(&str, i64)> = big
        .iter()
        .map(|(title, position)| (title.as_str(), *position))
        .collect();
    let (_, big_ids) = fx::book(&app, "Big", &big).await;
    // The token's first use writes its last-used time once; spend it before counting.
    fx::version(&app, &editor, "chapters", small_ids[0]).await;
    let few = statements(&app, &editor, small_ids[4], small_ids[0]).await;
    let many = statements(&app, &editor, big_ids[399], big_ids[0]).await;
    assert!(few > 0, "the listener saw the move");
    assert_eq!(few, many, "no statement per row of the partition");
}

/// Thirty scripted moves over forty chapters with dense, gapped and tied positions: the final
/// positions are the same on every database.
#[laravel::test(app = app)]
async fn thirty_moves_end_in_the_same_positions_on_every_database(app: Application) {
    let editor = fx::token(&app, "editor").await;
    let seeded: Vec<(String, i64)> = (0..40)
        .map(|n| {
            let position = match n {
                0..=14 => n + 1,                  // dense
                15..=24 => 100 + (n - 15) * 1024, // gapped
                _ => 20_000 + (n - 25) / 3,       // ties, three by three
            };
            (format!("c{n:02}"), position)
        })
        .collect();
    let rows: Vec<(&str, i64)> = seeded
        .iter()
        .map(|(title, position)| (title.as_str(), *position))
        .collect();
    let (book, ids) = fx::book(&app, "Parity", &rows).await;
    // A fixed pseudo-random script: each step moves one chapter after, before, to the top or to
    // the bottom.
    let mut seed: u64 = 44;
    let mut next = |bound: usize| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(seed >> 33).expect("fits") % bound
    };
    for step in 0..30 {
        let id = ids[next(ids.len())];
        let neighbour = ids[next(ids.len())];
        let body = match next(4) {
            0 => json!({ "id": id, "after": null }),
            1 => json!({ "id": id, "before": null }),
            2 => json!({ "id": id, "after": neighbour }),
            _ => json!({ "id": id, "before": neighbour }),
        };
        let (status, reply) = fx::reorder(&app, &editor, "chapters", body.clone(), None).await;
        let same = id == neighbour && body.get("after").or(body.get("before")).is_some_and(|k| !k.is_null());
        if same {
            assert_eq!(status, 422, "step {step}: {body} → {reply}");
        } else {
            assert_eq!(status, 200, "step {step}: {body} → {reply}");
        }
    }
    let stored: Vec<(String, i64)> = fx::chapters(&app, book)
        .await
        .into_iter()
        .map(|(_, title, position)| (title, position))
        .collect();
    let golden = parity_golden();
    assert_eq!(stored, golden, "{stored:?}");
}

/// The chapters' `(title, position)` after the script, in list order.
fn parity_golden() -> Vec<(String, i64)> {
    PARITY
        .iter()
        .map(|(title, position)| ((*title).to_owned(), *position))
        .collect()
}

const PARITY: &[(&str, i64)] = &[
    ("c10", -3071),
    ("c35", -2047),
    ("c00", 1),
    ("c03", 4),
    ("c06", 7),
    ("c08", 8),
    ("c07", 9),
    ("c09", 10),
    ("c21", 42),
    ("c15", 100),
    ("c33", 612),
    ("c17", 2148),
    ("c19", 4196),
    ("c22", 7268),
    ("c23", 8292),
    ("c24", 9316),
    ("c18", 11987),
    ("c28", 14658),
    ("c26", 16439),
    ("c04", 17329),
    ("c38", 17551),
    ("c02", 17774),
    ("c27", 18220),
    ("c29", 19110),
    ("c30", 19259),
    ("c31", 19408),
    ("c13", 19482),
    ("c16", 19557),
    ("c34", 19706),
    ("c01", 19855),
    ("c37", 20004),
    ("c39", 20004),
    ("c14", 20260),
    ("c05", 20516),
    ("c32", 22052),
    ("c36", 23076),
    ("c25", 25124),
    ("c20", 27172),
    ("c12", 28196),
    ("c11", 29220),
];
