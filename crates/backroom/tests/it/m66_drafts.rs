//! Partial drafts, selection validation and read-only evaluation.

use crate::common;
use backroom::Token;
use backroom::prelude::*;
use laravel::db::{Values, col};
use laravel::model::model;
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use std::cell::Cell;

const API: &str = "/api/admin/v2";
const ROOT: &str = "/api/admin/v2/resources/tickets";
const SECTION: &str = "/api/admin/v2/pages/desk/sections/one";

#[model(table = "m28b_tickets")]
#[derive(Admin)]
pub struct Ticket {
    pub id: i64,
    pub title: String,
    pub priority: i64,
    pub warehouse: Option<String>,
    pub owner_id: Option<i64>,
}

thread_local! {
    static CASE: Cell<&'static str> = const { Cell::new("") };
    static CALLS: Cell<usize> = const { Cell::new(0) };
    static SAVES: Cell<usize> = const { Cell::new(0) };
}

async fn hubs(_: &AdminContext, draft: &DraftValues) -> backroom::Result<Vec<(String, String)>> {
    CALLS.set(CALLS.get() + 1);
    assert_eq!(draft.get(Ticket::owner_id), None);
    let title = draft.get(Ticket::title).unwrap();
    let priority = draft.get(Ticket::priority).unwrap();
    let choice = format!("{title}-{priority}");
    Ok(match title.as_str() {
        "many" => (0..priority).map(|i| (i.to_string(), format!("Hub {i}"))).collect(),
        "twice" => vec![(choice.clone(), "X".into()), (choice, "Y".into())],
        _ => vec![(choice, "Main hub".into())],
    })
}

async fn summary(_: &AdminContext, d: &DraftValues) -> backroom::Result<Option<String>> {
    assert_eq!(d.get(Ticket::priority), None);
    // A real application read, observable even for a draft without a stored parent.
    let _ = Ticket::query().count().await?;
    Ok(d.get(Ticket::title))
}

#[backroom::action(mutating, roles("admin"))]
async fn promote(_ticket: One<Ticket>) -> backroom::Result<ActionResponse> {
    unreachable!()
}

#[backroom::resource]
impl ModelResource for Ticket {
    fn actions() -> Actions<Self> {
        actions![promote]
    }

    fn options(o: &mut Options<Self>) {
        use backroom::import::ImportModes;
        if CASE.get() == "transition" {
            o.transitions(Self::priority, |t| {
                t.action(promote).from([1_i64]).to(2_i64);
            });
        }
        o.import(|i| {
            i.modes(ImportModes::UPDATE).match_on(Self::title);
        });
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Ticket::title).filterable(true).rules(rules![unique]);
        let priority = f.field(Ticket::priority);
        if CASE.get() == "transition" {
            priority.read_only_on_update();
        }
        let target = f
            .field(Ticket::warehouse)
            .options_depends_on((Ticket::title, Ticket::priority), hubs);
        match CASE.get() {
            "agent" => {
                target.human_only();
            }
            "create" => {
                target.hide_on_create();
            }
            "update" => {
                target.hide_on_update();
            }
            "role" => {
                target.write_roles(["admin"]);
            }
            "readonly_when" => {
                target.readonly_when(field(Ticket::priority).eq(1));
            }
            "visible_when" => {
                target.visible_when(field(Ticket::priority).eq(1));
            }
            "duplicate" => {
                target.options_depends_on((Ticket::priority,), hubs);
            }
            "cycle" => {
                f.field(Ticket::title).options_depends_on((Ticket::warehouse,), hubs);
            }
            "mixed" => {
                f.field(Ticket::title)
                    .required_when(field(Ticket::warehouse).eq("a".to_string()));
            }
            "self" => {
                f.field(Ticket::title).options_depends_on((Ticket::title,), hubs);
            }
            "collision" => {
                f.derived("priority", (Ticket::title,), summary);
            }
            "hidden" => {
                f.field(Ticket::title).redact();
            }
            "chain" => {
                f.field(Ticket::title).options_depends_on((Ticket::priority,), hubs);
            }
            _ => {}
        }
        f.tab("Delivery details", |f| {
            f.panel("Delivery", |f| {
                f.derived("summary", (Ticket::title,), summary).label("Summary");
            });
        });
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }

    async fn access(ctx: &AdminContext, op: Op, decided: Access) -> Result<Access, BackroomError> {
        match (ctx.actor.id.as_str(), op) {
            ("user:scoped" | "user:77", Op::Create | Op::Get) => Ok(Access::Scope(FilterExpr::eq("priority", 99_i64))),
            ("user:blind", Op::Get) => Ok(Access::Deny),
            _ => Ok(decided),
        }
    }

    async fn before_save(_: &AdminContext, save: &mut Save<'_, Self>) -> backroom::Result<()> {
        if save.get(Self::title).as_deref() == Some("Assigned") {
            save.set(Self::priority, 2_i64);
        }
        Ok(())
    }

    async fn after_create(_: &AdminContext, ticket: &Self) -> backroom::Result<()> {
        if ticket.title == "Assigned" {
            // The final comparison sees the value assigned by before_save as its baseline.
            // Change the controller once more, with no selection to revalidate.
            assert_eq!(ticket.priority, 2);
            laravel::db::table("m28b_tickets")
                .filter(col("id").eq(ticket.id))
                .update(Values::new().set("priority", 3_i64))
                .await?;
        }
        Ok(())
    }

    async fn after_update(_: &AdminContext, _: &Self, after: &Self) -> backroom::Result<()> {
        SAVES.set(SAVES.get() + 1);
        if after.owner_id == Some(9) {
            laravel::db::table("m28b_tickets")
                .filter(col("id").eq(after.id))
                .update(Values::new().set("priority", 3_i64))
                .await?;
        }
        Ok(())
    }
}

fn app() -> Application {
    common::configure_with(
        common::panel()
            .discover(module_path!())
            .page(Page::new("desk", "Desk").record::<Ticket>(1).section_id("one")),
    )
    .create()
}

#[laravel::test]
async fn boot_graph() {
    for (case, needle) in [
        ("transition", "transition column `priority`"),
        ("cycle", "cycle"),
        ("mixed", "cycle"),
        ("self", "title"),
        ("duplicate", "warehouse"),
        ("visible_when", "visible_when"),
        ("readonly_when", "readonly_when"),
        ("agent", "warehouse"),
        ("create", "Create"),
        ("update", "Update"),
        ("role", "warehouse"),
        ("collision", "priority"),
        ("hidden", "title"),
    ] {
        CASE.set(case);
        let err = app().boot().await.expect_err(case).to_string();
        assert!(err.contains(needle), "{case}: {err}");
        if case == "transition" {
            assert!(err.contains("tickets") && err.contains("warehouse"), "{err}");
        }
    }
    CASE.set("chain");
    app().boot().await.unwrap();
    CASE.set("");
}

async fn seed(app: &Application) -> String {
    app.scope(async || {
        common::insert_rows(
            "m28b_tickets",
            vec![
                Values::new()
                    .set("id", 1_i64)
                    .set("title", "East".to_owned())
                    .set("priority", 1_i64)
                    .set("warehouse", "East-1".to_owned()),
            ],
        )
        .await
    })
    .await
    .unwrap();
    common::token(app, "user:admin", ActorKind::Human, &["admin"]).await
}

#[laravel::test(app=app)]
async fn pure_evaluation(app: Application) {
    let token = seed(&app).await;
    for (path, expected) in [
        ("evaluate", vec![]),
        ("records/1/evaluate", vec![("m28b_tickets", "get")]),
    ] {
        let reply = common::read_only_draft(
            &app,
            async {
                app.post(format!("{ROOT}/{path}"))
                    .token(&token)
                    .json(json!({"data":{"title":"West","priority":9007199254740993_i64}}))
                    .await
            },
            &expected,
            &["m28b_tickets", "token_users"],
        )
        .await;
        assert_eq!(reply.status(), 200, "{}", reply.text());
        let body = reply.json();
        assert_eq!(body["derived"], json!([{"name":"summary","value":"West"}]));
        assert_eq!(
            body["choices"][0]["options"],
            json!([{"value":"West-9007199254740993","label":"Main hub"}])
        );
        assert_eq!(body.as_object().unwrap().len(), 4);
    }
    assert_eq!(SAVES.get(), 0);
    let read = app.get(SECTION).token(&token).await;
    assert_eq!(read.json()["data"]["title"], "East");
    assert!(!read.text().contains("Main hub"));
}

#[test]
fn evaluation_cannot_construct_a_write() {
    let reader = include_str!("../../src/security/enforce/inline.rs")
        .split_once("struct InlineSetReader")
        .unwrap()
        .1;
    let reader = reader.split_once("impl<'a> InlineWrite").unwrap().0;
    assert!(!reader.contains("LockedWrite"));
    assert!(!include_str!("../../src/security/enforce/evaluate.rs").contains("LockedWrite"));
}

#[laravel::test(app=app)]
async fn bounded_choices(app: Application) {
    let token = seed(&app).await;
    for (title, count, status) in [("many", 200, 200), ("many", 201, 500), ("twice", 1, 500)] {
        let response = app
            .post(format!("{ROOT}/evaluate"))
            .token(&token)
            .json(json!({"data":{"title":title,"priority":count}}))
            .await;
        assert_eq!(response.status(), status, "{}", response.text());
        if status == 200 {
            assert_eq!(response.json()["choices"][0]["options"].as_array().unwrap().len(), 200);
        }
    }
}

#[laravel::test(app=app)]
async fn retained_choice(app: Application) {
    let token = seed(&app).await;
    for (path, body) in [
        ("records/1", json!({"priority":2})),
        ("records/1", json!({"title":"West","warehouse":"East-1"})),
        ("records/1/dry-run", json!({"title":"West"})),
    ] {
        let refused = app.patch(format!("{ROOT}/{path}")).token(&token).json(body).await;
        assert_eq!(refused.status(), 422, "{}", refused.text());
        assert!(refused.text().contains("warehouse"), "{}", refused.text());
    }
    let version = app.get(SECTION).token(&token).await.json()["version"]
        .as_str()
        .unwrap()
        .to_owned();
    for (body, status) in [
        (json!({"priority":3}), 422),
        (json!({"priority":3,"warehouse":null}), 200),
    ] {
        let r = app
            .patch(SECTION)
            .token(&token)
            .header("if-match", format!("\"{version}\""))
            .json(body)
            .await;
        assert_eq!(r.status(), status, "{}", r.text());
    }
    let saved = app.get(SECTION).token(&token).await.json();
    assert_eq!(saved["data"]["priority"], 3);
    assert_eq!(saved["data"]["warehouse"], Value::Null);
}

#[laravel::test(app=app)]
async fn final_choice(app: Application) {
    let token = seed(&app).await;
    let r = app
        .patch(format!("{ROOT}/records/1"))
        .token(&token)
        .json(json!({"owner_id":9}))
        .await;
    assert_eq!(r.status(), 422, "{}", r.text());
    assert!(r.text().contains("warehouse"), "{}", r.text());
    let saved = app.get(SECTION).token(&token).await.json();
    assert_eq!(saved["data"]["priority"], 1);
    assert_eq!(saved["data"]["owner_id"], Value::Null);
}

#[laravel::test(app=app)]
async fn draft_scope(app: Application) {
    let token = seed(&app).await;
    let scoped = common::token(&app, "user:scoped", ActorKind::Human, &["admin"]).await;
    let blind = common::token(&app, "user:blind", ActorKind::Human, &["admin"]).await;
    let data = json!({"data":{"title":"A","priority":2}});
    for (actor, path) in [
        (&scoped, "evaluate"),
        (&scoped, "records/1/evaluate"),
        (&blind, "records/1/evaluate"),
    ] {
        let r = app.post(format!("{ROOT}/{path}")).token(actor).json(data.clone()).await;
        assert_eq!(r.status(), 404, "{}", r.text());
    }
    let r = app
        .post(format!("{ROOT}/records/1/evaluate"))
        .token(&token)
        .header("if-match", "\"stale\"")
        .json(data)
        .await;
    assert_eq!(r.status(), 409, "{}", r.text());
    for bad in [
        json!({"other":1,"data":{}}),
        json!({"data":{"summary":"X"}}),
        json!({"data":{"priority":[]}}),
    ] {
        let r = app.post(format!("{ROOT}/evaluate")).token(&token).json(bad).await;
        assert_eq!(r.status(), 422, "{}", r.text());
    }
    assert_eq!(CALLS.get(), 0);
    let r = app
        .patch(format!("{ROOT}/records/1"))
        .token(&blind)
        .json(json!({"title":"West"}))
        .await;
    assert_eq!(r.status(), 403, "{}", r.text());
}

#[laravel::test(app=app)]
async fn surfaces(app: Application) {
    let token = seed(&app).await;
    let schema = app.get(format!("{API}/schema")).token(&token).await.json();
    assert!(schema.get("today").is_none());
    let plan = &schema["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["slug"] == "tickets")
        .unwrap()["evaluation"];
    assert_eq!(plan["create"]["evaluates_on"], json!(["title", "priority"]), "{plan}");
    let display = &plan["create"]["derived"][0];
    assert_eq!(display["tab"], "delivery-details", "{plan}");
    assert_eq!(display["panel"], "Delivery", "{plan}");
    let section = &schema["pages"][0]["sections"][0];
    assert!(section.get("evaluation").is_none());
    assert_eq!(section["fields"][2]["x-admin"]["dependent_options"], true, "{section}");
    let agent = app
        .scope(async || backroom::panel().await?.mint(common::admin_agent("draft").await).await)
        .await
        .unwrap()
        .acting;
    let tools = agent.tools().read_only().only(["tickets_evaluate"]);
    let args = json!({"data":{"title":"West","priority":2}});
    let http = app
        .post(format!("{ROOT}/evaluate"))
        .token(&token)
        .json(args.clone())
        .await;
    let reply = app
        .scope(async || tools.call("tickets_evaluate", args.clone()).await)
        .await
        .unwrap();
    assert_eq!(reply.value, http.json());
    assert!(
        app.scope(async || tools
            .call("tickets_evaluate", json!({"data":{},"expected_version":"x"}))
            .await)
            .await
            .is_err()
    );
    assert!(
        app.scope(async || agent.tools().only(["whoami"]).call("tickets_evaluate", json!({})).await)
            .await
            .is_err()
    );
}

#[laravel::test(app=app)]
async fn imports_revalidate_retained_and_replaced_choices(app: Application) {
    use crate::m39_fixtures::{checked_on, commit_on, fake_local, id};
    let _disk = fake_local(&app).await;
    let token = seed(&app).await;
    app.scope(async || {
        common::insert_rows(
            "m28b_tickets",
            vec![
                Values::new()
                    .set("id", 2_i64)
                    .set("title", "South".to_owned())
                    .set("priority", 1_i64),
            ],
        )
        .await
    })
    .await
    .unwrap();
    for (csv, invalid) in [
        ("title,priority\nEast,2\nSouth,2\n", true),
        ("title,priority,warehouse\nEast,2,East-2\n", false),
    ] {
        let checked = checked_on(
            &app,
            &token,
            "tickets",
            "tickets.csv",
            csv.as_bytes(),
            json!({"mode":"update"}),
        )
        .await;
        let report = &checked["result"]["data"];
        if invalid {
            assert_eq!(report["invalid"], 1, "{checked}");
            assert_eq!(report["sample_errors"][0]["field"], "warehouse", "{checked}");
        } else {
            assert_eq!(report["would_update"], 1, "{checked}");
        }
        let done = commit_on(&app, &token, "tickets", id(&checked)).await;
        assert_eq!(done["progress"]["skipped"], i64::from(invalid), "{done}");
        let saved = app.get(SECTION).token(&token).await.json();
        let priority = if invalid { 1 } else { 2 };
        assert_eq!(saved["data"]["priority"], priority);
        assert_eq!(saved["data"]["warehouse"], format!("East-{priority}"));
    }
}

#[laravel::test(app=app)]
async fn an_owners_scope_and_a_read_only_mode_withhold_the_create_plan(app: Application) {
    use backroom::AccessMode;
    for (owner, mode) in [(77, AccessMode::Full), (79, AccessMode::ReadOnly)] {
        common::ensure_token_user(&app, &format!("user:{owner}"), ActorKind::Human, &["admin"]).await;
        let token = app
            .scope(async || {
                let minted = backroom::panel()
                    .await?
                    .mint(Token::delegated(owner, "draft").role("admin").mode(mode))
                    .await?;
                Ok::<_, BackroomError>(minted.secret.expose().to_owned())
            })
            .await
            .unwrap();
        let reply = app.get(format!("{API}/schema")).token(&token).await;
        assert_eq!(reply.status(), 200, "{}", reply.text());
        let schema = reply.json();
        let resource = schema["resources"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["slug"] == "tickets")
            .unwrap();
        assert!(resource["evaluation"].get("create").is_none(), "{resource}");
        let r = app
            .post(format!("{ROOT}/evaluate"))
            .token(&token)
            .json(json!({"data":{"title":"East","priority":1}}))
            .await;
        assert_eq!(r.status(), 404, "{}", r.text());
    }
    assert_eq!(CALLS.get(), 0);
    // An agent that asks before destructive writes creates like its owner.
    let (_, token) = common::standard_agent(&app, 78, "draft", &["admin"]).await;
    let schema = app.get(format!("{API}/schema")).token(&token).await.json();
    let resources = schema["resources"].as_array().unwrap();
    let tickets = resources.iter().find(|r| r["slug"] == "tickets").unwrap();
    assert!(tickets["evaluation"].get("create").is_some(), "{tickets}");
}

#[laravel::test(app=app)]
async fn blind_create_accepts_an_omitted_nullable_choice(app: Application) {
    let token = common::token(&app, "user:blind", ActorKind::Human, &["admin"]).await;
    let r = app
        .post(ROOT)
        .token(&token)
        .json(json!({"title":"East","priority":1}))
        .await;
    assert_eq!(r.status(), 201, "{}", r.text());
}

#[laravel::test(app=app)]
async fn blind_create_accepts_a_null_choice_after_the_controller_changes(app: Application) {
    let token = common::token(&app, "user:blind", ActorKind::Human, &["admin"]).await;
    let r = app.post(ROOT).token(&token).json(json!({"title":"Assigned"})).await;
    assert_eq!(r.status(), 201, "{}", r.text());
    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM m28b_tickets WHERE priority = 3 AND warehouse IS NULL"
        )
        .await,
        1
    );
    assert_eq!(CALLS.get(), 0);
}

mod retained {
    use super::*;
    use laravel::model::BelongsTo;
    #[model(table = "m43_invoices")]
    #[derive(Admin)]
    pub struct Invoice {
        pub id: i64,
        pub title: String,
    }

    #[backroom::resource]
    impl ModelResource for Invoice {
        fn fields(f: &mut Fields<Self>) {
            f.inline_related("lines", Line::invoice_id).fields(Line::sku);
        }
        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }

    #[model(table = "m43_lines")]
    #[derive(Admin)]
    pub struct Line {
        pub id: i64,
        pub invoice_id: Option<i64>,
        #[belongs_to]
        pub invoice: BelongsTo<Option<Invoice>>,
        pub sku: Option<String>,
        pub secret: Option<String>,
        pub code: Option<String>,
    }
    async fn codes(_: &AdminContext, _: &DraftValues) -> backroom::Result<Vec<(String, String)>> {
        unreachable!("no controller value")
    }
    #[backroom::resource]
    impl ModelResource for Line {
        fn fields(f: &mut Fields<Self>) {
            f.field(Line::code).options_depends_on((Line::secret,), codes);
        }
        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }

    #[model(table = "m42_orders")]
    #[derive(Admin)]
    pub struct Order {
        pub id: i64,
        pub title: String,
        pub placed_local: Option<laravel::time::civil::DateTime>,
        pub note: Option<String>,
        pub budget: Option<laravel::numeric::Decimal>,
        pub cap: Option<i64>,
    }
    async fn caps(_: &AdminContext, _: &DraftValues) -> backroom::Result<Vec<(i64, String)>> {
        Ok(vec![(1, "One".into())])
    }
    async fn notes(_: &AdminContext, _: &DraftValues) -> backroom::Result<Vec<(String, String)>> {
        Ok(vec![("yes".into(), "Yes".into())])
    }
    #[backroom::resource]
    impl ModelResource for Order {
        fn fields(f: &mut Fields<Self>) {
            f.field(Order::note).options_depends_on((Order::placed_local,), notes);
            f.field(Order::cap).options_depends_on((Order::budget,), caps);
        }
        fn policy() -> Policy<Self> {
            Policy::admins()
        }
        async fn access(_: &AdminContext, op: Op, decided: Access) -> Result<Access, BackroomError> {
            Ok(if op == Op::Get { Access::Deny } else { decided })
        }
    }
    fn app() -> Application {
        common::configure_with(common::panel().discover(module_path!())).create()
    }

    #[laravel::test(app=app)]
    async fn inline_create_omits_a_group_outside_the_editor(app: Application) {
        let token = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
        let r = app
            .post(format!("{API}/resources/invoices"))
            .token(&token)
            .json(json!({"title":"A","lines":{"rows":[{"sku":"X"}]}}))
            .await;
        assert_eq!(r.status(), 201, "{}", r.text());
        assert_eq!(
            common::count(&app, "SELECT COUNT(*) FROM m43_lines WHERE sku = 'X' AND code IS NULL").await,
            1
        );
    }

    #[model(table = "m61_items")]
    #[derive(Admin)]
    pub struct Item {
        pub id: i64,
        pub label: String,
        pub stamped_at: laravel::time::Timestamp,
        pub ratio: Option<f32>,
        pub rank: Option<i64>,
    }

    #[backroom::resource]
    impl ModelResource for Item {
        fn fields(f: &mut Fields<Self>) {
            f.field(Item::rank).options_depends_on((Item::ratio,), caps);
        }
        fn policy() -> Policy<Self> {
            Policy::admins()
        }
        async fn access(_: &AdminContext, op: Op, decided: Access) -> Result<Access, BackroomError> {
            Ok(if op == Op::Get { Access::Deny } else { decided })
        }
    }

    #[laravel::test(app=app)]
    async fn blind_create_compares_a_single_precision_controller_as_stored(app: Application) {
        let token = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
        for ratio in [0.1, 0.100000001] {
            let r = app
                .post(format!("{API}/resources/items"))
                .token(&token)
                .json(json!({"label":"Item","stamped_at":"2026-03-08T12:30:00Z","ratio":ratio,"rank":1}))
                .await;
            assert_eq!(r.status(), 201, "{ratio}: {}", r.text());
        }
    }

    #[laravel::test(app=app)]
    async fn blind_create_accepts_equivalent_decimal_scales(app: Application) {
        let token = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
        for budget in ["1.5", "1.50", "1.500"] {
            let r = app
                .post(format!("{API}/resources/orders"))
                .token(&token)
                .json(json!({"title":"Budget","budget":budget,"cap":1}))
                .await;
            assert_eq!(r.status(), 201, "{budget}: {}", r.text());
        }
    }

    #[laravel::test(app=app)]
    async fn blind_create_compares_the_stored_date_time(app: Application) {
        let token = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
        let r = app
            .post(format!("{API}/resources/orders"))
            .token(&token)
            .json(json!({"title":"A","placed_local":"2026-03-08T12:30:00.000","note":"yes"}))
            .await;
        assert_eq!(r.status(), 201, "{}", r.text());
    }
}
