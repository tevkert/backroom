//! `.writable()`: a timestamp the model stamps, opened for backdating. An omitted value is still
//! stamped, `.read_only_on_update()` keeps it create-only, a copy leaves it out (whatever its
//! column's name), and boot refuses it on columns the model, the resource or the kernel fills.

use crate::common;

use backroom::prelude::*;
use laravel::crypt::Encrypted;
use laravel::db::col;
use laravel::foundation::ApplicationBuilder;
use laravel::hash::PasswordHash;
use laravel::model::model;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

/// The resources the requests use (the boot cases below are their own modules).
mod live {
    use super::*;

    /// Both stamps writable; `updated_at` on create only.
    #[model(table = "m72d_entries")]
    #[derive(Admin)]
    pub struct Entry {
        pub id: i64,
        pub title: String,
        pub created_at: Timestamp,
        pub updated_at: Timestamp,
    }

    #[backroom::resource]
    impl ModelResource for Entry {
        fn options(o: &mut Options<Self>) {
            o.duplicate();
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(Entry::created_at).writable();
            f.field(Entry::updated_at).writable().read_only_on_update();
        }
    }

    /// The entries for agents: they write the title; `created_at` is open, but not to them.
    #[model(table = "m72d_entries")]
    #[derive(Admin)]
    pub struct Diary {
        pub id: i64,
        pub title: String,
        pub created_at: Timestamp,
        pub updated_at: Timestamp,
    }

    #[backroom::resource]
    impl ModelResource for Diary {
        fn fields(f: &mut Fields<Self>) {
            f.field(Diary::id);
            f.field(Diary::title);
            f.field(Diary::created_at).writable().write_roles(["admin"]);
            f.field(Diary::updated_at);
        }

        fn policy() -> Policy<Self> {
            Policy::admins().allow(["writer"], Ops::READ | Ops::CREATE | Ops::UPDATE)
        }
    }

    /// The same, with `created_at` open to every writer.
    #[model(table = "m72d_entries")]
    #[derive(Admin)]
    pub struct OpenDiary {
        pub id: i64,
        pub title: String,
        pub created_at: Timestamp,
        pub updated_at: Timestamp,
    }

    #[backroom::resource]
    impl ModelResource for OpenDiary {
        fn fields(f: &mut Fields<Self>) {
            f.field(OpenDiary::id);
            f.field(OpenDiary::title);
            f.field(OpenDiary::created_at).writable();
            f.field(OpenDiary::updated_at);
        }

        fn policy() -> Policy<Self> {
            Policy::admins().allow(["writer"], Ops::READ | Ops::CREATE | Ops::UPDATE)
        }
    }

    /// A `created_at` stored in `inserted_at`.
    #[model(table = "m72d_ledgers")]
    #[derive(Admin)]
    pub struct Ledger {
        pub id: i64,
        pub title: String,
        #[column("inserted_at")]
        pub created_at: Timestamp,
        pub updated_at: Timestamp,
    }

    #[backroom::resource]
    impl ModelResource for Ledger {
        fn options(o: &mut Options<Self>) {
            o.duplicate();
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(Ledger::created_at).writable();
            f.field(Ledger::updated_at).writable();
        }
    }
}

fn app() -> Application {
    common::configure_with(common::panel().discover(concat!(module_path!(), "::live"))).create()
}

async fn admin(app: &Application) -> String {
    common::token(app, "user:admin", ActorKind::Human, &["admin"]).await
}

async fn create(app: &Application, token: &str, slug: &str, body: Value) -> TestResponse {
    app.post(format!("{API}/resources/{slug}"))
        .token(token)
        .json(body)
        .await
}

async fn update(app: &Application, token: &str, slug: &str, id: &Value, body: Value) -> TestResponse {
    app.patch(format!("{API}/resources/{slug}/records/{id}"))
        .token(token)
        .json(body)
        .await
}

/// `table`'s two stamp columns for row `id`, as stored.
async fn stamps(app: &Application, table: &'static str, created: &'static str, id: &Value) -> (Timestamp, Timestamp) {
    let id = id.as_i64().expect("an integer id");
    app.scope(async move || {
        let rows = laravel::db::table(table)
            .select([created, "updated_at"])
            .filter(col("id").eq(id))
            .into_query()
            .select()
            .await?;
        let row = rows.first().expect("the row");
        Ok::<_, laravel::Error>((row.try_get::<Timestamp>(0)?, row.try_get::<Timestamp>(1)?))
    })
    .await
    .expect("stored stamps")
}

fn at(text: &str) -> Timestamp {
    text.parse().expect("a timestamp")
}

/// The schema publishes both stamps as writable and optional.
#[laravel::test(app = app)]
async fn a_writable_stamp_is_an_optional_field(app: Application) {
    let token = admin(&app).await;
    let manifest = app.get(format!("{API}/schema")).token(&token).await;
    manifest.assert_ok();
    let entries = manifest.json()["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == "entries")
        .cloned()
        .expect("entries");
    for (name, on_update) in [("created_at", true), ("updated_at", false)] {
        let field = entries["fields"]
            .as_array()
            .expect("fields")
            .iter()
            .find(|field| field["x-admin"]["name"] == name)
            .cloned()
            .expect("the stamp's field");
        assert_eq!(field["x-admin"]["writable_on_create"], true, "{name}: {field}");
        assert_eq!(field["x-admin"]["writable_on_update"], on_update, "{name}: {field}");
        assert_eq!(field["x-admin"]["required"], false, "{name}: {field}");
    }
}

/// An omitted stamp is stamped; a supplied one is kept, on create and on update.
#[laravel::test(app = app)]
async fn omitted_stamps_are_stamped_and_supplied_ones_kept(app: Application) {
    let token = admin(&app).await;
    let before = laravel::now().timestamp();

    let fresh = create(&app, &token, "entries", json!({ "title": "Fresh" })).await;
    fresh.assert_status(201);
    let fresh_id = fresh.json()["data"]["id"].clone();
    let (created, updated) = stamps(&app, "m72d_entries", "created_at", &fresh_id).await;
    assert!(created >= at("2026-01-01T00:00:00Z") && updated >= at("2026-01-01T00:00:00Z"));
    assert!(created.as_second() >= before.as_second() - 5, "{created} vs {before}");

    let backdated = create(
        &app,
        &token,
        "entries",
        json!({ "title": "Old", "created_at": "2019-05-06T07:08:09Z", "updated_at": "2019-06-07T08:09:10Z" }),
    )
    .await;
    backdated.assert_status(201);
    let id = backdated.json()["data"]["id"].clone();
    let (created, updated) = stamps(&app, "m72d_entries", "created_at", &id).await;
    assert_eq!(created, at("2019-05-06T07:08:09Z"));
    assert_eq!(updated, at("2019-06-07T08:09:10Z"));

    // An update may move `created_at`; `updated_at` is stamped fresh.
    let moved = update(
        &app,
        &token,
        "entries",
        &id,
        json!({ "created_at": "2018-01-02T03:04:05Z" }),
    )
    .await;
    moved.assert_ok();
    let (created, updated) = stamps(&app, "m72d_entries", "created_at", &id).await;
    assert_eq!(created, at("2018-01-02T03:04:05Z"));
    assert!(updated > at("2026-01-01T00:00:00Z"), "stamped on update: {updated}");

    // An update that leaves `created_at` out keeps it.
    update(&app, &token, "entries", &id, json!({ "title": "Older" }))
        .await
        .assert_ok();
    let (created, _) = stamps(&app, "m72d_entries", "created_at", &id).await;
    assert_eq!(created, at("2018-01-02T03:04:05Z"));
}

/// `.read_only_on_update()` keeps a writable stamp create-only.
#[laravel::test(app = app)]
async fn read_only_on_update_keeps_a_writable_stamp_create_only(app: Application) {
    let token = admin(&app).await;
    let created = create(&app, &token, "entries", json!({ "title": "Kept" })).await;
    created.assert_status(201);
    let id = created.json()["data"]["id"].clone();
    let frozen = update(
        &app,
        &token,
        "entries",
        &id,
        json!({ "updated_at": "2019-01-01T00:00:00Z" }),
    )
    .await;
    assert_eq!(frozen.status(), 403, "{}", frozen.text());
    let (_, updated) = stamps(&app, "m72d_entries", "created_at", &id).await;
    assert!(updated > at("2026-01-01T00:00:00Z"), "{updated}");
}

/// A writable stamp keeps the field's own write roles: an agent that creates entries can't
/// backdate one where only admins may, and can where the field is open to every writer.
#[laravel::test(app = app)]
async fn a_writable_stamp_keeps_its_write_roles(app: Application) {
    let agent = common::token(&app, "agent:bot", ActorKind::Agent, &["writer"]).await;
    // Everything else is allowed: an ordinary create succeeds.
    create(&app, &agent, "diaries", json!({ "title": "Plain" }))
        .await
        .assert_status(201);
    // Only the stamp is refused.
    let refused = create(
        &app,
        &agent,
        "diaries",
        json!({ "title": "Bot", "created_at": "2019-05-06T07:08:09Z" }),
    )
    .await;
    assert_eq!(refused.status(), 403, "{}", refused.text());
    assert!(refused.text().contains("created_at"), "{}", refused.text());
    // Without them the same body is a backdated create.
    let opened = create(
        &app,
        &agent,
        "open-diaries",
        json!({ "title": "Bot", "created_at": "2019-05-06T07:08:09Z" }),
    )
    .await;
    opened.assert_status(201);
    let id = opened.json()["data"]["id"].clone();
    let (created, _) = stamps(&app, "m72d_entries", "created_at", &id).await;
    assert_eq!(created, at("2019-05-06T07:08:09Z"));
}

/// A writable `updated_at` without `.read_only_on_update()` takes the value an update sends.
#[laravel::test(app = app)]
async fn a_writable_updated_at_keeps_what_an_update_sends(app: Application) {
    let token = admin(&app).await;
    let created = create(&app, &token, "ledgers", json!({ "title": "Kept" })).await;
    created.assert_status(201);
    let id = created.json()["data"]["id"].clone();
    update(
        &app,
        &token,
        "ledgers",
        &id,
        json!({ "title": "Moved", "updated_at": "2019-01-02T03:04:05Z" }),
    )
    .await
    .assert_ok();
    let (_, updated) = stamps(&app, "m72d_ledgers", "inserted_at", &id).await;
    assert_eq!(updated, at("2019-01-02T03:04:05Z"));
    // Sent again as it is stored, it still isn't moved to now.
    update(
        &app,
        &token,
        "ledgers",
        &id,
        json!({ "title": "Again", "updated_at": "2019-01-02T03:04:05Z" }),
    )
    .await
    .assert_ok();
    let (_, updated) = stamps(&app, "m72d_ledgers", "inserted_at", &id).await;
    assert_eq!(updated, at("2019-01-02T03:04:05Z"));
}

/// A copy leaves both stamps out, whatever their columns are called.
#[laravel::test(app = app)]
async fn a_copy_leaves_writable_stamps_out(app: Application) {
    let token = admin(&app).await;
    for (slug, created_at) in [("entries", "created_at"), ("ledgers", "inserted_at")] {
        let created = create(
            &app,
            &token,
            slug,
            json!({ "title": "Source", created_at: "2019-05-06T07:08:09Z", "updated_at": "2019-05-06T07:08:09Z" }),
        )
        .await;
        created.assert_status(201);
        let id = created.json()["data"]["id"].clone();
        let draft = app
            .get(format!("{API}/resources/{slug}/records/{id}/duplicate"))
            .token(&token)
            .await;
        draft.assert_ok();
        let data = draft.json()["data"].clone();
        assert_eq!(data["title"], "Source", "{slug}: {data}");
        for left_out in ["created_at", "updated_at", "inserted_at"] {
            assert!(data.get(left_out).is_none(), "{slug}: {left_out} in {data}");
        }
        assert!(
            !draft.json()["omitted"]
                .as_array()
                .is_some_and(|omitted| omitted.iter().any(|name| name == created_at)),
            "a stamp isn't reported as omitted: {}",
            draft.json()
        );
    }
    let ledger = create(
        &app,
        &token,
        "ledgers",
        json!({ "title": "Backdated", "inserted_at": "2019-05-06T07:08:09Z" }),
    )
    .await;
    ledger.assert_status(201);
    let id = ledger.json()["data"]["id"].clone();
    let (created, _) = stamps(&app, "m72d_ledgers", "inserted_at", &id).await;
    assert_eq!(created, at("2019-05-06T07:08:09Z"));
}

// --- boot refusals --------------------------------------------------------------------------------

/// A resource over `m72d_entries` whose options and fields are the case's.
macro_rules! case {
    ($module:ident, |$o:ident| $options:block, |$f:ident| $fields:block) => {
        mod $module {
            #[allow(unused_imports)]
            use super::*;

            #[model(table = "m72d_locked")]
            #[derive(Admin)]
            pub struct Row {
                pub id: i64,
                pub title: String,
                pub team_id: i64,
                pub owner_id: i64,
                #[serde(skip)]
                pub secret: Option<Encrypted<String>>,
                #[serde(skip)]
                pub password: PasswordHash,
                pub deleted_at: Option<Timestamp>,
                pub created_at: Timestamp,
            }

            #[backroom::resource]
            impl ModelResource for Row {
                #[allow(unused_variables)]
                fn options($o: &mut Options<Self>) $options

                fn fields($f: &mut Fields<Self>) $fields
            }
        }
    };
    ($module:ident, |$f:ident| $fields:block) => {
        case!($module, |o| {}, |$f| $fields);
    };
}

case!(ok, |f| {
    f.field(Row::created_at).writable();
    f.field(Row::title).writable();
});
case!(key, |f| {
    f.field(Row::id).writable();
});
case!(undecodable, |f| {
    f.field(Row::secret).writable();
});
case!(password, |f| {
    f.field(Row::password).writable();
});
case!(trash, |f| {
    f.field(Row::deleted_at).writable();
});
case!(
    tenant,
    |o| {
        o.tenant(Row::team_id);
    },
    |f| {
        f.field(Row::team_id).writable();
    }
);
case!(
    owner,
    |o| {
        o.owned_by(Row::owner_id);
    },
    |f| {
        f.field(Row::owner_id).writable();
    }
);
case!(server, |f| {
    f.field(Row::title).writable().set_on_save(|_| "fixed".to_owned());
});
case!(both, |f| {
    f.field(Row::created_at).writable().read_only();
});
case!(both_reversed, |f| {
    f.field(Row::created_at).read_only().writable();
});

fn boot_app(panel: BackroomPanel) -> ApplicationBuilder {
    common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel);
        })
}

fn panel(case: &str) -> BackroomPanel {
    let panel = BackroomPanel::new("m72d-writable")
        .admin_roles(["admin"])
        .discover(case);
    if case.ends_with("::tenant") {
        panel.tenancy(Tenancy::claim("team_id"))
    } else {
        panel
    }
}

macro_rules! here {
    ($case:ident) => {
        concat!(module_path!(), "::", stringify!($case))
    };
}

#[laravel::test]
async fn writable_opens_a_stamp_and_is_a_no_op_elsewhere() {
    boot_app(panel(here!(ok))).create().boot().await.expect("boots");
}

#[laravel::test]
async fn writable_refuses_what_the_model_or_the_kernel_fills() {
    for (case, why) in [
        (here!(key), "the database assigns the key"),
        (here!(undecodable), "don't decode"),
        (here!(password), "password column"),
        (here!(trash), "soft-delete column"),
        (here!(tenant), "tenant column"),
        (here!(owner), "owner column"),
        (here!(server), "a server value fills it"),
        (here!(both), "also `.read_only()`"),
        (here!(both_reversed), "also `.read_only()`"),
    ] {
        let error = boot_app(panel(case)).create().boot().await.expect_err(case).to_string();
        assert!(error.contains(why), "{case}: expected `{why}` in: {error}");
    }
}
