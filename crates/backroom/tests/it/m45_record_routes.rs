//! Records have their own namespace, `/resources/{slug}/records/{id}`: a record keyed like a
//! collection route (`count`, `export`, `reorder`, `dry-run`, ...) is reachable through every
//! record route, the collection routes keep their paths, and the old record paths are gone.

use backroom::BackroomResult;
use backroom::prelude::*;
use laravel::db::values;
use laravel::model::{BelongsTo, model};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common::{self, record, record_sub};

const API: &str = "/api/admin/v2";
const SESSION: &str = "/admin/api/v2";

/// Every word a collection route uses below `/resources/{slug}/`, and the SPA's.
const KEYS: &[&str] = &[
    "count",
    "export",
    "views",
    "reorder",
    "records",
    "new",
    "edit",
    "dry-run",
    "options",
    "aggregate",
];

#[model(table = "m45_notes")]
#[derive(Admin)]
pub struct Note {
    #[key]
    pub key: String,
    pub title: String,
    pub attachment: Option<String>,
}

#[backroom::resource]
impl ModelResource for Note {
    fn options(o: &mut Options<Self>) {
        o.slug("m45-notes");
        o.duplicate();
        o.related(Comment::note_id);
        o.widget(note_title);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Note::key);
        f.field(Note::title);
        f.field(Note::attachment).file(Accept::text(["txt"]));
    }
}

#[model(table = "m45_comments")]
#[derive(Admin)]
pub struct Comment {
    pub id: i64,
    pub note_id: String,
    pub body: String,
    #[belongs_to]
    pub note: BelongsTo<Note>,
}

#[backroom::resource]
impl ModelResource for Comment {
    fn options(o: &mut Options<Self>) {
        o.slug("m45-comments");
    }
}

/// The note's title, on its page.
#[backroom::widget(record(Note::title), id = "title", roles("admin"), size(2, 1))]
pub async fn note_title(_: &AdminContext, note: Picked<'_, Note>, _: WidgetQuery) -> BackroomResult<KeyValueData> {
    Ok(KeyValueData::new().entry("Title", note.get(Note::title).unwrap_or_default(), None))
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

const SLUG: &str = "m45-notes";

async fn seed(app: &Application) {
    app.scope(async || {
        for key in KEYS {
            laravel::db::table("m45_notes")
                .insert(values! { key: (*key).to_owned(), title: format!("Note {key}"), attachment: format!("m45/{key}.txt") })
                .await?;
            laravel::db::table("m45_comments")
                .insert(values! { note_id: (*key).to_owned(), body: format!("About {key}") })
                .await?;
        }
        Ok::<_, laravel::Error>(())
    })
    .await
    .expect("seeded");
}

async fn admin(app: &Application) -> String {
    common::token(app, "user:1", ActorKind::Human, &["admin"]).await
}

/// Every record route answers for the record keyed `key`, never for the collection route of the
/// same word.
#[laravel::test(app = app)]
async fn a_record_keyed_like_a_collection_route_has_every_record_route(app: Application) {
    seed(&app).await;
    let admin = admin(&app).await;
    for key in KEYS {
        let path = format!("{API}{}", record(SLUG, key));
        let shown = app.get(&path).token(&admin).await;
        shown.assert_ok();
        let body = shown.json();
        assert_eq!(body["data"]["key"], *key, "{key}: {body}");
        let version = body["version"].as_str().expect("a version").to_owned();

        let previewed = app
            .patch(format!("{path}/dry-run"))
            .token(&admin)
            .header("if-match", format!("\"{version}\""))
            .json(json!({ "title": "Previewed" }))
            .await;
        previewed.assert_ok();
        assert_eq!(previewed.json()["status"], "dry_run", "{key}");
        let deleting = app.delete(format!("{path}/dry-run")).token(&admin).await;
        deleting.assert_ok();
        assert_eq!(deleting.json()["status"], "dry_run", "{key}");

        let copy = app.get(format!("{path}/duplicate")).token(&admin).await;
        copy.assert_ok();
        assert_eq!(copy.json()["data"]["title"], format!("Note {key}"), "{key}");

        let updated = app
            .patch(&path)
            .token(&admin)
            .header("if-match", format!("\"{version}\""))
            .json(json!({ "title": format!("Edited {key}") }))
            .await;
        updated.assert_ok();
        assert_eq!(updated.json()["data"]["title"], format!("Edited {key}"), "{key}");

        app.delete(&path).token(&admin).await.assert_status(204);
        app.get(&path).token(&admin).await.assert_not_found();
    }
    let left: i64 = common::count(&app, "SELECT COUNT(*) FROM m45_notes").await;
    assert_eq!(left, 0, "every note was deleted through its own route");
}

/// A record's sub-routes, for the record keyed `count`.
#[laravel::test(app = app)]
async fn the_record_sub_routes_reach_the_record(app: Application) {
    seed(&app).await;
    let disk = app
        .scope(async || laravel::storage::fake("local"))
        .await
        .expect("the local disk is faked");
    let writer = disk.clone();
    app.scope(async move || writer.put("m45/count.txt", b"count's file".to_vec()).await)
        .await
        .expect("written");
    let admin = admin(&app).await;

    let shown = app
        .get(format!("{API}{}", record(SLUG, "count")))
        .token(&admin)
        .await
        .json();
    let tab = shown["related"]
        .as_array()
        .and_then(|related| related.first())
        .and_then(|related| related["tab"].as_str())
        .map(str::to_owned);
    let schema = app.get(format!("{API}/schema")).token(&admin).await.json();
    let notes = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == SLUG)
        .cloned()
        .expect("the notes");
    let tab = tab
        .or_else(|| notes["related"][0]["tab"].as_str().map(str::to_owned))
        .unwrap_or_else(|| panic!("a related tab: {notes}"));
    let rows = app
        .get(format!("{API}{}", record_sub(SLUG, "count", &format!("tabs/{tab}"))))
        .token(&admin)
        .await;
    rows.assert_ok();
    let bodies: Vec<Value> = rows.json()["data"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["body"].clone())
        .collect();
    assert_eq!(bodies, [json!("About count")]);

    let widgets = app
        .get(format!("{API}{}", record_sub(SLUG, "count", "widgets")))
        .token(&admin)
        .await;
    widgets.assert_ok();
    let widget = app
        .get(format!("{API}{}", record_sub(SLUG, "count", "widgets/title")))
        .token(&admin)
        .await;
    widget.assert_ok();
    assert!(widget.json().to_string().contains("Note count"), "{}", widget.json());

    let file = format!("{API}{}", record_sub(SLUG, "count", "files/attachment"));
    let served = app.get(&file).token(&admin).await;
    served.assert_ok();
    assert_eq!(served.text(), "count's file");
    app.request(laravel::http::Method::HEAD, &file)
        .token(&admin)
        .await
        .assert_ok();
}

/// The collection routes keep their paths; an old record path reaches no route.
#[laravel::test(app = app)]
async fn collection_routes_keep_their_paths_and_old_record_paths_are_gone(app: Application) {
    seed(&app).await;
    let admin = admin(&app).await;
    let count = app.get(format!("{API}/resources/{SLUG}/count")).token(&admin).await;
    count.assert_ok();
    assert_eq!(count.json()["total"], KEYS.len(), "{}", count.json());
    for (method, path) in [
        ("GET", format!("{API}/resources/{SLUG}/edit")),
        ("PATCH", format!("{API}/resources/{SLUG}/edit")),
        ("DELETE", format!("{API}/resources/{SLUG}/edit")),
        ("GET", format!("{API}/resources/{SLUG}/edit/duplicate")),
        ("GET", format!("{API}/resources/{SLUG}/records")),
    ] {
        let reply = match method {
            "GET" => app.get(&path).token(&admin).await,
            "PATCH" => app.patch(&path).token(&admin).json(json!({ "title": "x" })).await,
            _ => app.delete(&path).token(&admin).await,
        };
        reply.assert_not_found();
        assert_eq!(reply.json()["error"]["code"], "not_found", "{method} {path}");
    }
    let untouched: i64 = common::count(&app, "SELECT COUNT(*) FROM m45_notes WHERE title LIKE 'Note %'").await;
    assert_eq!(untouched, i64::try_from(KEYS.len()).unwrap());
}

/// A path shaped like an old record route says where record routes are now. It reads only the
/// path: a resource that exists and one that doesn't get the same answer. A path below a
/// collection word stays a plain `404`.
#[laravel::test(app = app)]
async fn an_old_record_path_says_where_record_routes_are(app: Application) {
    seed(&app).await;
    let admin = admin(&app).await;
    let hint = |slug: &str| format!("Not found. Record routes are under /resources/{slug}/records/.");
    for slug in [SLUG, "no-such-thing"] {
        for path in [
            format!("{API}/resources/{slug}/edit"),
            format!("{API}/resources/{slug}/edit/duplicate"),
        ] {
            let reply = app.get(&path).token(&admin).await;
            reply.assert_not_found();
            let body = reply.json();
            assert_eq!(body["error"]["code"], "not_found", "{path}: {body}");
            assert_eq!(body["error"]["message"], hint(slug), "{path}: {body}");
            let mut shown = body["error"].clone();
            shown["message"] = json!(null);
            shown["params"] = json!(null);
            shown["trace_id"] = json!(null);
            let mut known = app
                .get(format!("{API}/resources/{SLUG}/edit"))
                .token(&admin)
                .await
                .json()["error"]
                .clone();
            known["message"] = json!(null);
            known["params"] = json!(null);
            known["trace_id"] = json!(null);
            assert_eq!(shown, known, "{path}");
        }
    }
    for (method, path) in [
        ("GET", format!("{API}/resources/{SLUG}/count/7")),
        ("GET", format!("{API}/resources/{SLUG}/records")),
        ("GET", format!("{API}/nothing/{SLUG}/edit")),
    ] {
        let reply = match method {
            "GET" => app.get(&path).token(&admin).await,
            _ => app.delete(&path).token(&admin).await,
        };
        reply.assert_not_found();
        assert_eq!(
            reply.json()["error"]["message"],
            "Not found.",
            "{method} {path}: {}",
            reply.json()
        );
    }
}

/// The session mount serves the same record routes.
#[laravel::test(app = app)]
async fn the_session_mount_serves_the_record_routes(app: Application) {
    seed(&app).await;
    let person = common::user(&app, "m45-notes@example.com", "admin").await;
    let login = app.post(format!("/test-login/{}", person.id)).await;
    login.assert_ok();
    let path = format!("{SESSION}{}", record(SLUG, "count"));
    let shown = app.get(&path).with_cookies_from(&login).await;
    shown.assert_ok();
    assert_eq!(shown.json()["data"]["key"], "count");
    let csrf = shown.cookie("XSRF-TOKEN").expect("the XSRF-TOKEN cookie");
    let updated = app
        .patch(&path)
        .with_cookies_from(&login)
        .header("x-csrf-token", &csrf)
        .json(json!({ "title": "Edited in the panel" }))
        .await;
    updated.assert_ok();
    assert_eq!(updated.json()["data"]["title"], "Edited in the panel");
}
