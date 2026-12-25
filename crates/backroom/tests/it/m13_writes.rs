//! Writes: one refusal rule, one error projection, server values, value and uniqueness
//! rules, and the write pipeline's hooks.

use crate::common;

use std::cell::Cell;

use backroom::prelude::*;

use crate::common::token;
use laravel::hash::PasswordHash;
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

#[model(table = "m13_posts")]
#[derive(Admin)]
pub struct Post {
    pub id: i64,
    pub title: String,
    pub slug: String,
    pub handle: Option<String>,
    pub status: String,
    pub category: Option<String>,
    pub author_id: Option<i64>,
    pub owner: i64,
    pub edited_by: Option<String>,
    pub created_by: Option<String>,
    pub website: Option<String>,
    pub code: Option<String>,
    pub secret: Option<String>,
    pub notes: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

const SLUG: &str = r"^[\p{Alphabetic}\p{N}]+(?:-[\p{Alphabetic}\p{N}]+)*$";

#[backroom::resource]
impl ModelResource for Post {
    fn options(o: &mut Options<Self>) {
        o.duplicate().except((Post::category,));
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Post::id);
        f.field(Post::title).rules(rules![max_length(60)]);
        f.field(Post::slug).slug_from(Post::title).rules(rules![
            max_length(40),
            unique,
            pattern(SLUG, "Letters, digits and single dashes.")
        ]);
        f.field(Post::handle).slug_from_ascii(Post::title);
        f.field(Post::status).default("draft");
        f.field(Post::category).default("general");
        f.field(Post::author_id).default_with(|ctx| ctx.actor.user_key::<i64>());
        f.field(Post::owner)
            .human_only()
            .set_on_create(|ctx| ctx.actor.user_key::<i64>());
        f.field(Post::edited_by).set_on_save(|ctx| Some(ctx.actor.id.clone()));
        f.field(Post::created_by)
            .set_on_create(|ctx| Some(ctx.actor.id.clone()))
            .hidden();
        f.field(Post::website).rules(rules![url, unique]);
        f.field(Post::code)
            .human_only()
            .rules(rules![pattern(r"^\d{3}$", "Three digits.")]);
        f.field(Post::secret).read_roles(["admin"]);
        f.field(Post::notes).write_roles(["admin"]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["writer"], Ops::READ | Ops::CREATE | Ops::UPDATE | Ops::DELETE)
    }

    async fn validate(_ctx: &AdminContext, write: &Write<'_, Self>) -> backroom::Result<()> {
        VALIDATED.set(VALIDATED.get() + 1);
        let title = write.get(Post::title).unwrap_or_default();
        match title.as_str() {
            "forbidden" => return Err(Invalid::field(Post::title, "Not that title.").into()),
            "hidden-error" => return Err(Invalid::field(Post::secret, "The secret is wrong.").into()),
            "record-error" => return Err(Invalid::record("Posts are closed today.").into()),
            "hidden-forbidden" => {
                return Err(BackroomError::ForbiddenFields {
                    message: "nope".into(),
                    fields: [("secret".to_owned(), vec!["no".into()])].into(),
                });
            }
            _ => {}
        }
        let before = write.before().and_then(|row| row.get(Post::title));
        if before.as_deref() == Some("locked") && write.changed(Post::title) {
            return Err(Invalid::field(Post::title, "Locked posts keep their title.").into());
        }
        if write.op() == WriteOp::Create && write.submitted(Post::status).is_some() {
            return Err(Invalid::record("unexpected submitted status").into());
        }
        Ok(())
    }

    async fn after_create(_ctx: &AdminContext, record: &Self) -> backroom::Result<()> {
        CREATED.set(CREATED.get() + 1);
        if record.title == "explode" {
            return Err(BackroomError::Internal("boom".into()));
        }
        if record.title == "duplicate-in-hook" {
            laravel::model::create!(Part {
                vendor: 99,
                sku: "dup",
                label: "one",
            })
            .await?;
        }
        Ok(())
    }

    async fn after_update(_ctx: &AdminContext, before: &Self, after: &Self) -> backroom::Result<()> {
        UPDATED.with_borrow_mut(|seen| seen.push((before.title.clone(), after.title.clone())));
        if after.title == "explode" {
            return Err(BackroomError::Internal("boom".into()));
        }
        if after.title == "after-commit-fails" {
            laravel::db::after_commit(|| async { Err(laravel::Error::msg("the mail server is down")) }).await?;
        }
        Ok(())
    }

    async fn after_delete(_ctx: &AdminContext, record: &Self) -> backroom::Result<()> {
        if record.title == "undeletable" {
            return Err(Invalid::record("This post can't go.").into());
        }
        Ok(())
    }
}

thread_local! {
    static VALIDATED: Cell<u32> = const { Cell::new(0) };
    static CREATED: Cell<u32> = const { Cell::new(0) };
    static UPDATED: std::cell::RefCell<Vec<(String, String)>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[model(table = "m13_parts")]
#[derive(Admin)]
pub struct Part {
    pub id: i64,
    pub vendor: i64,
    pub sku: String,
    pub label: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Part {
    fn fields(f: &mut Fields<Self>) {
        f.field(Part::sku).rules(rules![unique_within(Part::vendor)]);
    }
}

#[model(table = "m13_accounts")]
#[derive(Admin)]
pub struct Account {
    pub id: i64,
    pub name: String,
    #[serde(skip)]
    pub password: PasswordHash,
    #[serde(skip)]
    pub pin: Option<PasswordHash>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Account {
    fn fields(f: &mut Fields<Self>) {
        f.field(Account::password).password().hide_on_update();
        f.field(Account::pin).password().hide_on_create().hide_on_update();
    }
}

fn app() -> Application {
    common::configure_with(
        BackroomPanel::new("m13")
            .admin_roles(["admin"])
            .discover(module_path!()),
    )
    .create()
}

const API: &str = "/api/admin/v2";

async fn admin(app: &Application) -> String {
    token(app, "user:1", ActorKind::Human, &["admin"]).await
}

async fn writer(app: &Application) -> String {
    token(app, "user:7", ActorKind::Human, &["writer"]).await
}

async fn bot(app: &Application) -> String {
    token(app, "agent:bot", ActorKind::Agent, &["writer"]).await
}

async fn post(app: &Application, raw: &str, body: Value) -> laravel::testing::TestResponse {
    app.post(format!("{API}/resources/posts")).token(raw).json(body).await
}

async fn patch(app: &Application, raw: &str, id: &Value, body: Value) -> laravel::testing::TestResponse {
    app.patch(format!("{API}/resources/posts/records/{id}"))
        .token(raw)
        .json(body)
        .await
}

fn error(response: &laravel::testing::TestResponse) -> Value {
    response.json()["error"].clone()
}

async fn denials(app: &Application) -> Vec<Value> {
    let admin = admin(app).await;
    let response = app
        .get(format!("{API}/audit?outcome=denied&event=resource.created"))
        .token(&admin)
        .await;
    response.assert_ok();
    response.json()["data"].as_array().cloned().unwrap_or_default()
}

#[laravel::test(app = app)]
async fn unknown_keys_are_one_422_and_known_unwritable_keys_one_403(app: Application) {
    let writer = writer(&app).await;

    let typo = post(&app, &writer, json!({ "titel": "x", "title": "Hello" })).await;
    typo.assert_status(422);
    assert_eq!(
        error(&typo)["fields"],
        json!({ "titel": ["Unknown field."] }),
        "the typo is echoed"
    );

    // `secret` is unreadable for a writer: unknown, so it answers alone, before `notes`.
    let mixed = post(&app, &writer, json!({ "title": "Hello", "secret": "x", "notes": "y" })).await;
    mixed.assert_status(422);
    assert_eq!(error(&mixed)["fields"], json!({ "secret": ["Unknown field."] }));

    let one = post(&app, &writer, json!({ "title": "Hello", "notes": "y" })).await;
    one.assert_status(403);
    assert_eq!(error(&one)["code"], "forbidden");
    assert_eq!(error(&one)["message"], "You can't change Notes.");
    assert_eq!(
        error(&one)["fields"],
        json!({ "notes": ["You can't change this field."] })
    );

    let several = post(
        &app,
        &writer,
        json!({ "title": "Hello", "notes": "y", "edited_by": "me", "created_by": "me" }),
    )
    .await;
    several.assert_status(403);
    assert_eq!(error(&several)["message"], "You can't change these fields.");
    assert_eq!(
        error(&several)["fields"]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>(),
        ["created_by", "edited_by", "notes"],
        "stamped fields are known and refused"
    );

    let bot = bot(&app).await;
    let notes = post(&app, &bot, json!({ "title": "Hello", "notes": "x" })).await;
    notes.assert_status(403);
    assert_eq!(
        error(&notes)["fields"],
        json!({ "notes": ["You can't change this field."] })
    );
    let stamped = post(&app, &bot, json!({ "title": "Hello", "edited_by": "me" })).await;
    stamped.assert_status(403);
    let unreadable = post(&app, &bot, json!({ "title": "Hello", "code": "123" })).await;
    unreadable.assert_status(422);

    let rows = denials(&app).await;
    let named: Vec<&Value> = rows.iter().map(|row| &row["after"]["fields"]).collect();
    assert!(named.contains(&&json!(["notes"])), "{named:?}");
    assert!(
        named.contains(&&json!(["created_by", "edited_by", "notes"])),
        "{named:?}"
    );
    assert_eq!(rows.len(), 4, "403s are audited, 422s aren't: {rows:?}");
}

#[laravel::test(app = app)]
async fn write_only_fields_are_known_only_through_a_write_schema_the_actor_has(app: Application) {
    let admin = admin(&app).await;
    let created = app
        .post(format!("{API}/resources/accounts"))
        .token(&admin)
        .json(json!({ "name": "Ada", "password": "correct horse" }))
        .await;
    created.assert_status(201);
    let id = created.json()["data"]["id"].clone();
    let hidden_on_update = app
        .patch(format!("{API}/resources/accounts/records/{id}"))
        .token(&admin)
        .json(json!({ "password": "another" }))
        .await;
    hidden_on_update.assert_status(403);
    assert_eq!(
        error(&hidden_on_update)["fields"],
        json!({ "password": ["You can't change this field."] })
    );
    let hidden_on_both = app
        .patch(format!("{API}/resources/accounts/records/{id}"))
        .token(&admin)
        .json(json!({ "pin": "1234" }))
        .await;
    hidden_on_both.assert_status(422);
    assert_eq!(error(&hidden_on_both)["fields"], json!({ "pin": ["Unknown field."] }));
}

#[laravel::test(app = app)]
async fn mcp_refusals_use_the_same_envelope(app: Application) {
    let writer = common::agent_of(&app, &writer(&app).await).await;
    let result = common::mcp_call(&app, &writer, "posts_create", json!({ "title": "Hi", "notes": "x" })).await;
    assert_eq!(result["error"]["code"], "forbidden", "{result}");
    assert_eq!(
        result["error"]["fields"],
        json!({ "notes": ["You can't change this field."] })
    );
}

#[laravel::test(app = app)]
async fn errors_never_name_fields_the_actor_cant_see(app: Application) {
    let writer = writer(&app).await;
    let hook = post(&app, &writer, json!({ "title": "hidden-error" })).await;
    hook.assert_status(422);
    assert_eq!(error(&hook)["message"], "The record is invalid.");
    assert!(error(&hook).get("fields").is_none(), "{}", error(&hook));

    let record = post(&app, &writer, json!({ "title": "record-error" })).await;
    record.assert_status(422);
    assert_eq!(error(&record)["message"], "Posts are closed today.");

    let forbidden = post(&app, &writer, json!({ "title": "hidden-forbidden" })).await;
    forbidden.assert_status(403);
    assert_eq!(error(&forbidden)["message"], "This action is unauthorized.");
    assert!(error(&forbidden).get("fields").is_none());

    // The agent's `owner` stamp has no value, on a field the agent can't read.
    let bot = bot(&app).await;
    let stamp = post(&app, &bot, json!({ "title": "From a bot" })).await;
    stamp.assert_status(422);
    assert_eq!(error(&stamp)["message"], "The record is invalid.");
    assert!(error(&stamp).get("fields").is_none(), "{}", error(&stamp));

    // The same stamp error names the field for an admin who can read it.
    let unnamed = token(&app, "user:feed", ActorKind::Human, &["admin"]).await;
    let named = post(&app, &unnamed, json!({ "title": "From a service" })).await;
    named.assert_status(422);
    assert_eq!(
        error(&named)["fields"]["owner"],
        json!(["Set automatically, but there is no value for you here."])
    );
}

#[laravel::test(app = app)]
async fn server_values_fill_in_on_create(app: Application) {
    let admin = admin(&app).await;
    let created = post(&app, &admin, json!({ "title": "Привет мир", "category": null })).await;
    created.assert_status(201);
    let data = created.json()["data"].clone();
    assert_eq!(data["slug"], "привет-мир", "Cyrillic is kept");
    assert_eq!(data["handle"], "privet-mir", "`_ascii` transliterates");
    assert_eq!(data["status"], "draft", "an omitted default is applied");
    assert_eq!(data["category"], Value::Null, "an explicit null isn't replaced");
    assert_eq!(data["author_id"], 1, "default_with sees the actor");
    assert_eq!(data["owner"], 1);
    assert_eq!(data["edited_by"], "user:1");
    assert_eq!(data["created_by"], "user:1");

    for (body, slug) in [
        (json!({ "title": "Omitted" }), "omitted"),
        (json!({ "title": "Empty", "slug": "" }), "empty"),
        (json!({ "title": "Null", "slug": null }), "null"),
        (json!({ "title": "Kept", "slug": "my-own" }), "my-own"),
    ] {
        let response = post(&app, &admin, body).await;
        response.assert_status(201);
        assert_eq!(response.json()["data"]["slug"], slug);
    }

    let bot = bot(&app).await;
    let writer = writer(&app).await;
    let by_writer = post(&app, &writer, json!({ "title": "By a writer" })).await;
    by_writer.assert_status(201);
    let row = by_writer.json()["data"].clone();
    assert_eq!(row["status"], "draft", "a default the writer can't write still applies");
    assert_eq!(row["category"], "general");
    assert_eq!(row["author_id"], 7);

    let edited = patch(&app, &bot, &row["id"], json!({ "title": "Retitled" })).await;
    edited.assert_ok();
    assert_eq!(edited.json()["data"]["edited_by"], "agent:bot", "set_on_save on update");
    assert_eq!(
        edited.json()["data"]["slug"],
        "by-a-writer",
        "never recomputed on update"
    );

    let long = post(&app, &admin, json!({ "title": "a".repeat(41) })).await;
    long.assert_status(422);
    assert_eq!(
        error(&long)["fields"]["slug"],
        json!(["Generated from Title: Must be at most 40 characters."])
    );
    let empty = post(&app, &admin, json!({ "title": "!!!" })).await;
    empty.assert_status(422);
    assert_eq!(
        error(&empty)["fields"]["slug"],
        json!(["Generated from Title, which is empty. Enter a slug or a title."])
    );
}

#[laravel::test(app = app)]
async fn schemas_and_the_kernel_agree_on_required(app: Application) {
    let writer = writer(&app).await;
    let writer_agent = common::agent_of(&app, &writer).await;
    let manifest = app.get(format!("{API}/schema")).token(&writer).await;
    manifest.assert_ok();
    let posts = manifest.json()["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|res| res["slug"] == "posts")
        .cloned()
        .unwrap();
    let field = |name: &str| {
        posts["fields"]
            .as_array()
            .unwrap()
            .iter()
            .find(|field| field["x-admin"]["name"] == name)
            .cloned()
            .unwrap_or(Value::Null)
    };
    assert_eq!(field("title")["x-admin"]["required"], true);
    for generated in ["slug", "status", "author_id"] {
        assert_eq!(field(generated)["x-admin"]["required"], false, "{generated}");
    }
    assert_eq!(field("slug")["x-admin"]["slug_from"], "title");
    assert_eq!(field("author_id")["x-admin"]["server_value"], "default_with");
    assert_eq!(field("edited_by")["x-admin"]["server_value"], "set_on_save");
    assert_eq!(field("edited_by")["description"], "Set automatically.");
    let rules = field("slug")["x-admin"]["rules"].clone();
    assert_eq!(rules[0], json!({ "rule": "unique" }));
    assert_eq!(rules[1]["portable"], true);

    let tools = common::mcp_tools(&app, &writer_agent).await;
    let create = tools.iter().find(|tool| tool["name"] == "posts_create").unwrap();
    assert_eq!(create["inputSchema"]["required"], json!(["title"]));
    let slug = &create["inputSchema"]["properties"]["slug"];
    assert_eq!(slug["type"], json!(["string", "null"]), "{slug}");
    assert!(slug["pattern"].as_str().unwrap().starts_with("^$|(?:"), "{slug}");
    assert!(slug.get("minLength").is_none());
    assert!(
        slug["description"].as_str().unwrap().contains("Generated from Title"),
        "{slug}"
    );
    let properties = &create["inputSchema"]["properties"];
    assert!(
        properties.get("notes").is_none(),
        "admin-only writes stay out of the writer's schema"
    );
    assert!(properties.get("edited_by").is_none(), "stamps are in no write schema");
}

/// Required text can't be blanked by an update either, a field the server fills in on create among
/// them, and the update schema says so. Nothing else about an update is demanded.
#[laravel::test(app = app)]
async fn an_update_cant_blank_required_text(app: Application) {
    let admin = admin(&app).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let created = post(&app, &admin, json!({ "title": "Kept", "category": "news" })).await;
    created.assert_status(201);
    let id = created.json()["data"]["id"].clone();
    for name in ["title", "slug", "status"] {
        for blank in [json!(""), Value::Null] {
            let refused = patch(&app, &admin, &id, json!({ name: blank })).await;
            refused.assert_status(422);
            assert_eq!(
                error(&refused)["fields"],
                json!({ name: ["This field is required."] }),
                "{name}: {blank}"
            );
        }
    }
    patch(&app, &admin, &id, json!({ "title": " ", "category": "" }))
        .await
        .assert_ok();
    let refused = common::mcp_call(&app, &bot(&app).await, "posts_update", json!({ "id": id, "title": "" })).await;
    assert_eq!(
        refused["error"]["fields"],
        json!({ "title": ["This field is required."] }),
        "{refused}"
    );

    let manifest = app.get(format!("{API}/schema")).token(&admin).await.json();
    let posts = manifest["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|res| res["slug"] == "posts")
        .unwrap()
        .clone();
    let update_schema = |name: &str| {
        posts["fields"]
            .as_array()
            .unwrap()
            .iter()
            .find(|field| field["x-admin"]["name"] == name)
            .unwrap()["x-admin"]["update_schema"]
            .clone()
    };
    for name in ["title", "slug", "status"] {
        assert_eq!(update_schema(name)["minLength"], 1, "{name}");
    }
    assert!(update_schema("category").get("minLength").is_none());
    let tools = common::mcp_tools(&app, &admin_agent).await;
    let update = tools.iter().find(|tool| tool["name"] == "posts_update").unwrap();
    assert_eq!(update["inputSchema"]["properties"]["title"]["minLength"], 1);
    assert_eq!(
        update["inputSchema"]["required"],
        json!(["id"]),
        "a title may be left out"
    );
}

/// A record blanked before its text was required still takes changes to its other fields.
#[laravel::test(app = app)]
async fn a_record_already_blank_still_takes_other_changes(app: Application) {
    let admin = admin(&app).await;
    let created = post(&app, &admin, json!({ "title": "Old" })).await;
    created.assert_status(201);
    let id = created.json()["data"]["id"].clone();
    app.scope(async || {
        laravel::db::table("m13_posts")
            .update(laravel::db::Values::new().set("title", String::new()))
            .await
    })
    .await
    .unwrap();
    patch(&app, &admin, &id, json!({ "website": "https://a.example" }))
        .await
        .assert_ok();
    patch(&app, &admin, &id, json!({ "title": "", "website": null }))
        .await
        .assert_status(422);
}

#[laravel::test(app = app)]
async fn unique_rules_check_inside_the_write(app: Application) {
    let admin = admin(&app).await;
    let first = post(&app, &admin, json!({ "title": "Same", "website": "https://a.example" })).await;
    first.assert_status(201);
    let taken = post(&app, &admin, json!({ "title": "Same" })).await;
    taken.assert_status(422);
    assert_eq!(error(&taken)["fields"], json!({ "slug": ["Already taken."] }));
    let site = post(
        &app,
        &admin,
        json!({ "title": "Other", "website": "https://a.example" }),
    )
    .await;
    site.assert_status(422);
    assert_eq!(error(&site)["fields"]["website"], json!(["Already taken."]));
    for title in ["No site 1", "No site 2"] {
        post(&app, &admin, json!({ "title": title, "website": null }))
            .await
            .assert_status(201);
    }

    let id = first.json()["data"]["id"].clone();
    patch(&app, &admin, &id, json!({ "title": "Same, retitled" }))
        .await
        .assert_ok();
    patch(&app, &admin, &id, json!({ "slug": "same" })).await.assert_ok();

    let part = |vendor: i64, sku: &str, label: &str| json!({ "vendor": vendor, "sku": sku, "label": label });
    let parts = format!("{API}/resources/parts");
    app.post(&parts)
        .token(&admin)
        .json(part(1, "A-1", "one"))
        .await
        .assert_status(201);
    let other_vendor = app.post(&parts).token(&admin).json(part(2, "A-1", "two")).await;
    other_vendor.assert_status(201);
    let same_vendor = app.post(&parts).token(&admin).json(part(1, "A-1", "three")).await;
    same_vendor.assert_status(422);
    assert_eq!(error(&same_vendor)["fields"], json!({ "sku": ["Already taken."] }));
    let moved = app
        .patch(format!("{parts}/records/{}", other_vendor.json()["data"]["id"]))
        .token(&admin)
        .json(json!({ "vendor": 1 }))
        .await;
    moved.assert_status(422);
    assert_eq!(
        error(&moved)["fields"],
        json!({ "sku": ["Already taken."] }),
        "moving to another vendor re-checks the unchanged SKU"
    );
    let unrelated = app.post(&parts).token(&admin).json(part(3, "B-1", "one")).await;
    unrelated.assert_status(409);
    assert_eq!(
        error(&unrelated)["code"],
        "conflict",
        "an index without a rule stays 409"
    );

    let in_hook = post(&app, &admin, json!({ "title": "duplicate-in-hook" })).await;
    in_hook.assert_status(409);
}

#[laravel::test(app = app)]
async fn url_and_pattern_rules(app: Application) {
    let admin = admin(&app).await;
    for bad in [
        "javascript:alert(1)",
        "//example.com",
        "https://",
        "https://exa mple.com",
    ] {
        let response = post(&app, &admin, json!({ "title": bad, "slug": "x", "website": bad })).await;
        response.assert_status(422);
        assert_eq!(
            error(&response)["fields"]["website"],
            json!(["Must be a URL."]),
            "{bad}"
        );
    }
    let code = post(&app, &admin, json!({ "title": "Code", "code": "12" })).await;
    code.assert_status(422);
    assert_eq!(error(&code)["fields"]["code"], json!(["Three digits."]));
    let slug = post(&app, &admin, json!({ "title": "Bad slug", "slug": "a--b" })).await;
    assert_eq!(
        error(&slug)["fields"]["slug"],
        json!(["Letters, digits and single dashes."])
    );
    let both = post(&app, &admin, json!({ "title": "Both", "code": "1", "website": "nope" })).await;
    assert_eq!(
        error(&both)["fields"].as_object().unwrap().keys().collect::<Vec<_>>(),
        ["code", "website"],
        "every failing field in one answer"
    );
}

#[laravel::test(app = app)]
async fn hooks_run_inside_the_transaction(app: Application) {
    let admin = admin(&app).await;
    let created = post(&app, &admin, json!({ "title": "locked" })).await;
    created.assert_status(201);
    assert_eq!(CREATED.get(), 1, "after_create ran once");
    assert!(VALIDATED.get() >= 1);
    let id = created.json()["data"]["id"].clone();

    let refused = patch(&app, &admin, &id, json!({ "title": "unlocked" })).await;
    refused.assert_status(422);
    assert_eq!(
        error(&refused)["fields"]["title"],
        json!(["Locked posts keep their title."])
    );
    let unchanged = patch(&app, &admin, &id, json!({ "category": "news" })).await;
    unchanged.assert_ok();

    let audit_rows = || async {
        common::count(
            &app,
            "select count(*) from backroom_audit_logs where event = 'resource.updated' and outcome = 'ok'",
        )
        .await
    };
    let plain = post(&app, &admin, json!({ "title": "Plain", "category": "news" })).await;
    let id = plain.json()["data"]["id"].clone();
    let before = audit_rows().await;
    let rolled_back = patch(&app, &admin, &id, json!({ "category": "x", "title": "explode" })).await;
    rolled_back.assert_status(500);
    assert_eq!(audit_rows().await, before, "the audit row rolled back");
    let fresh = app
        .get(format!("{API}/resources/posts/records/{id}"))
        .token(&admin)
        .await;
    assert_eq!(fresh.json()["data"]["category"], "news", "the write rolled back");

    let posted = post(&app, &admin, json!({ "title": "explode" })).await;
    posted.assert_status(500);
    assert_eq!(
        common::count(&app, "select count(*) from m13_posts where title = 'explode'").await,
        0
    );

    let second = post(&app, &admin, json!({ "title": "Second" })).await;
    let second_id = second.json()["data"]["id"].clone();
    let committed = patch(&app, &admin, &second_id, json!({ "title": "after-commit-fails" })).await;
    committed.assert_status(500);
    assert_eq!(error(&committed)["code"], "after_commit_failed");
    assert_eq!(
        error(&committed)["message"],
        "The change was saved, but follow-up work failed. Don't retry the change."
    );
    assert_eq!(
        common::count(
            &app,
            "select count(*) from m13_posts where title = 'after-commit-fails'"
        )
        .await,
        1,
        "the write committed"
    );
    let seen = UPDATED.with_borrow(Clone::clone);
    assert!(
        seen.contains(&("Second".to_owned(), "after-commit-fails".to_owned())),
        "{seen:?}"
    );

    let doomed = post(&app, &admin, json!({ "title": "undeletable" })).await;
    let doomed_id = doomed.json()["data"]["id"].clone();
    let delete = app
        .delete(format!("{API}/resources/posts/records/{doomed_id}"))
        .token(&admin)
        .await;
    delete.assert_status(422);
    assert_eq!(error(&delete)["message"], "This post can't go.");
    app.get(format!("{API}/resources/posts/records/{doomed_id}"))
        .token(&admin)
        .await
        .assert_ok();
}

#[laravel::test(app = app)]
async fn duplicate_prefills_a_copy_and_writes_nothing(app: Application) {
    let admin = admin(&app).await;
    let created = post(
        &app,
        &admin,
        json!({ "title": "Original", "website": "https://o.example", "notes": "n", "category": "news" }),
    )
    .await;
    created.assert_status(201);
    let id = created.json()["data"]["id"].clone();
    let before = common::count(&app, "select count(*) from m13_posts").await;
    let draft = app
        .get(format!("{API}/resources/posts/records/{id}/duplicate"))
        .token(&admin)
        .await;
    draft.assert_ok();
    let data = draft.json()["data"].clone();
    assert_eq!(draft.json()["title"], "Original");
    assert_eq!(data["title"], "Original");
    assert_eq!(data["notes"], "n");
    for left_out in [
        "id",
        "slug",
        "website",
        "category",
        "owner",
        "created_by",
        "edited_by",
        "created_at",
    ] {
        assert!(data.get(left_out).is_none(), "{left_out}: {data}");
    }
    assert_eq!(common::count(&app, "select count(*) from m13_posts").await, before);

    let writer = writer(&app).await;
    let by_writer = app
        .get(format!("{API}/resources/posts/records/{id}/duplicate"))
        .token(&writer)
        .await;
    by_writer.assert_ok();
    assert!(
        by_writer.json()["data"].get("notes").is_none(),
        "unwritable for a writer"
    );
    let manifest = app.get(format!("{API}/schema")).token(&writer).await;
    let posts = manifest.json()["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|res| res["slug"] == "posts")
        .cloned()
        .unwrap();
    assert_eq!(posts["abilities"]["duplicate"], true);
    app.get(format!("{API}/resources/parts/records/1/duplicate"))
        .token(&admin)
        .await
        .assert_status(404);
}
