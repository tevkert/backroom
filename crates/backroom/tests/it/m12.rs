//! Services follow the agent field opt-ins, exact decimal bounds, an empty sum is 0,
//! `/schema` publishes `global_search`, and expiring overdue approvals writes audit rows.

use crate::common;

use crate::common::token;
use backroom::prelude::*;
use laravel::model::model;
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

#[model]
#[derive(Admin)]
pub struct Gadget {
    pub id: i64,
    pub name: String,
    pub price: Decimal,
    pub stock: i64,
    pub discount: Option<i64>,
    pub code: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Gadget {
    fn fields(f: &mut Fields<Self>) {
        f.field(Gadget::id);
        f.field(Gadget::name);
        f.field(Gadget::price)
            .write_roles(["admin"])
            .rules(rules![min(0), max(1000)]);
        f.field(Gadget::stock);
        // A number-like rule on text: text never compares as a number.
        f.field(Gadget::code).human_only().rules(rules![min(5)]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["feed"], Ops::READ | Ops::UPDATE)
            .allow(["buyer"], Ops::READ | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![reorder]
    }

    fn metrics() -> Metrics<Self> {
        metrics![
            Metric::sum("Units", Gadget::stock),
            Metric::sum("Discounts", Gadget::discount),
            Metric::sum("Stock value", Gadget::price),
            Metric::avg("Average price", Gadget::price),
            Metric::min("Cheapest", Gadget::price),
            Metric::max("Priciest", Gadget::price),
        ]
    }
}

/// Orders more of the gadgets.
#[backroom::action(mutating, roles("buyer"), approval(by("admin")))]
async fn reorder(_gadgets: Targets<Gadget>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Ordered."))
}

/// A record whose key agents and services may not read.
#[model]
#[derive(Admin)]
pub struct Voucher {
    pub id: i64,
    pub title: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Voucher {
    fn fields(f: &mut Fields<Self>) {
        f.field(Voucher::id).human_only();
        f.field(Voucher::title);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }

    fn actions() -> Actions<Self> {
        actions![close_voucher, audit_voucher]
    }
}

thread_local! {
    /// Makes `audit_voucher`'s `can_run` refuse. Each test runs on its own current-thread
    /// runtime, so tests running in parallel never see each other's switch.
    static FROZEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn not_frozen(_: &AdminContext, _: &Row) -> Option<String> {
    FROZEN.get().then(|| "Vouchers are frozen.".to_owned())
}

/// Audits the vouchers (refused while they're frozen).
#[backroom::action(
    mutating,
    roles("admin"),
    approval(by("approver")),
    can_run(not_frozen, Voucher::title)
)]
async fn audit_voucher(_vouchers: Targets<Voucher>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Audited."))
}

fn plan_title(_: &AdminContext, _: &Row, _: &Value) -> Value {
    json!({ "title": "Closed" })
}

/// Closes the vouchers.
#[backroom::action(
    mutating,
    roles("admin"),
    approval(by("approver")),
    preview(plan_title, Voucher::title)
)]
async fn close_voucher(_vouchers: Targets<Voucher>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Closed."))
}

/// Left out of global search.
#[model]
#[derive(Admin)]
pub struct Bin {
    pub id: i64,
    pub name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Bin {
    fn options(o: &mut Options<Self>) {
        o.global_search(false);
    }
}

/// A widget agents may see.
struct Pulse;

impl backroom::widget::Widget for Pulse {
    fn id(&self) -> &'static str {
        "pulse"
    }
    fn title(&self) -> &'static str {
        "Pulse"
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin", "monitor"]
    }
    fn unscoped(&self) -> bool {
        true
    }
    fn shape(&self) -> backroom::widget::Shape {
        backroom::widget::Shape::Value
    }
    fn resolve<'a>(
        &'a self,
        _ctx: &'a AdminContext,
        _q: &'a backroom::widget::WidgetQuery,
    ) -> BoxFuture<'a, Result<backroom::widget::WidgetData, BackroomError>> {
        Box::pin(async {
            Ok(backroom::widget::WidgetData::Value(
                backroom::data::ValueCard::count(60).label("Beats"),
            ))
        })
    }
}

fn panel() -> BackroomPanel {
    BackroomPanel::new("m12")
        .admin_roles(["admin"])
        .widget(Pulse)
        .widget(common::PendingApprovals)
        .resource(Tallies { store: Tally })
        .discover(module_path!())
}

fn app() -> Application {
    common::configure_with(panel()).create()
}

fn ddl_app() -> Application {
    common::ddl_app(panel())
}

const API: &str = "/api/admin/v2";

async fn admin(app: &Application) -> String {
    token(app, "user:admin", ActorKind::Human, &["admin"]).await
}

async fn gadget(app: &Application, admin: &str, name: &str) -> Value {
    let response = app
        .post(format!("{API}/resources/gadgets"))
        .token(admin)
        .json(json!({ "name": name, "price": "12.50", "stock": 3, "code": "SECRET" }))
        .await;
    response.assert_status(201);
    response.json()["data"].clone()
}

#[laravel::test(app = app)]
async fn services_neither_see_nor_write_human_only_fields(app: Application) {
    let admin = admin(&app).await;
    let id = gadget(&app, &admin, "Sprocket").await["id"].clone();
    let feed = token(&app, "service:feed", ActorKind::Service, &["feed"]).await;
    let price = app
        .get(format!("{API}/resources/gadgets/records/{id}"))
        .token(&admin)
        .await
        .json()["data"]["price"]
        .clone();

    let row = app
        .get(format!("{API}/resources/gadgets/records/{id}"))
        .token(&feed)
        .await;
    row.assert_ok();
    let row = row.json()["data"].clone();
    assert_eq!(row["name"], "Sprocket");
    assert_eq!(row["price"], price);
    assert!(row.get("code").is_none(), "human-only, no read: {row}");

    let schema = app.get(format!("{API}/schema")).token(&feed).await.json();
    let fields: Vec<&str> = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == "gadgets")
        .expect("gadgets")["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .filter_map(|field| field["x-admin"]["name"].as_str())
        .collect();
    assert!(!fields.contains(&"code"), "{fields:?}");

    for (field, value) in [("code", json!("LEAK")), ("price", json!("1.00"))] {
        let response = app
            .patch(format!("{API}/resources/gadgets/records/{id}"))
            .token(&feed)
            .json(json!({ field: value }))
            .await;
        assert!(
            response.status() == 403 || response.status() == 422,
            "{field}: {} {}",
            response.status(),
            response.text()
        );
    }
    app.patch(format!("{API}/resources/gadgets/records/{id}"))
        .token(&feed)
        .json(json!({ "name": "Sprocket II" }))
        .await
        .assert_ok();
    let stored = app
        .get(format!("{API}/resources/gadgets/records/{id}"))
        .token(&admin)
        .await
        .json();
    assert_eq!(
        (&stored["data"]["code"], &stored["data"]["price"]),
        (&json!("SECRET"), &price)
    );
}

#[laravel::test(app = app)]
async fn decimal_bounds_are_enforced(app: Application) {
    let admin = admin(&app).await;
    for price in ["-0.01", "1000.01", "-5"] {
        let response = app
            .post(format!("{API}/resources/gadgets"))
            .token(&admin)
            .json(json!({ "name": "Cog", "price": price, "stock": 1 }))
            .await;
        response.assert_status(422);
        assert!(
            response.json()["error"]["fields"]["price"].is_array(),
            "{price}: {}",
            response.text()
        );
    }
    for price in ["0", "0.00", "1000", "1000.00"] {
        app.post(format!("{API}/resources/gadgets"))
            .token(&admin)
            .json(json!({ "name": "Cog", "price": price, "stock": 1 }))
            .await
            .assert_status(201);
    }
}

/// The card of metric `name` in a list of item envelopes.
fn metric<'a>(list: &'a Value, name: &str) -> &'a Value {
    list.as_array()
        .expect("metrics")
        .iter()
        .find(|item| item["metric"] == name)
        .map_or(&Value::Null, |item| &item["data"])
}

#[laravel::test(app = app)]
async fn a_sum_over_no_rows_is_zero(app: Application) {
    let admin = admin(&app).await;
    let empty = app.get(format!("{API}/metrics/gadgets")).token(&admin).await;
    empty.assert_ok();
    let empty = empty.json()["data"].clone();
    assert_eq!(metric(&empty, "units")["value"], json!(0), "{empty}");
    assert_eq!(metric(&empty, "stock_value")["value"], json!("0"), "{empty}");
    for name in ["average_price", "cheapest", "priciest"] {
        assert_eq!(metric(&empty, name)["value"], Value::Null, "{name} has no value");
    }

    gadget(&app, &admin, "Sprocket").await;
    let one = app.get(format!("{API}/metrics/gadgets")).token(&admin).await.json()["data"].clone();
    assert_eq!(metric(&one, "units")["value"], json!(3));
    assert_eq!(
        metric(&one, "stock_value")["value"]
            .as_str()
            .and_then(|sum| sum.parse::<f64>().ok()),
        Some(12.5)
    );
}

#[laravel::test(app = app)]
async fn the_schema_says_which_resources_global_search_covers(app: Application) {
    let admin = admin(&app).await;
    let schema = app.get(format!("{API}/schema")).token(&admin).await.json();
    let flag = |slug: &str| {
        schema["resources"]
            .as_array()
            .expect("resources")
            .iter()
            .find(|resource| resource["slug"] == slug)
            .map(|resource| resource["global_search"].clone())
    };
    assert_eq!(flag("gadgets"), Some(json!(true)));
    assert_eq!(flag("bins"), Some(json!(false)));
}

#[laravel::test(app = app)]
async fn expiring_overdue_requests_writes_one_audit_row_each(app: Application) {
    let admin = admin(&app).await;
    let first = gadget(&app, &admin, "Sprocket").await["id"].to_string();
    let second = gadget(&app, &admin, "Flange").await["id"].to_string();
    let buyer = token(&app, "agent:buyer", ActorKind::Agent, &["buyer"]).await;
    for id in [&first, &second] {
        app.post(format!("{API}/resources/gadgets/actions/reorder"))
            .token(&buyer)
            .json(json!({ "target_ids": [id], "input": {} }))
            .await
            .assert_status(202);
    }

    app.travel(std::time::Duration::from_secs(2 * 3600));
    let expired = app
        .scope(async || backroom::approvals::expire_overdue().await)
        .await
        .expect("expired");
    assert_eq!(expired, 2);
    let again = app
        .scope(async || backroom::approvals::expire_overdue().await)
        .await
        .expect("nothing left");
    assert_eq!(again, 0);

    let audit = app
        .get(format!("{API}/audit?event=approval.expired"))
        .token(&admin)
        .await;
    audit.assert_ok();
    let rows = audit.json()["data"].as_array().cloned().expect("rows");
    assert_eq!(rows.len(), 2, "{rows:?}");
    let mut titles: Vec<&str> = rows.iter().filter_map(|row| row["subject_title"].as_str()).collect();
    titles.sort_unstable();
    assert_eq!(titles, ["Flange", "Sprocket"]);
    for row in &rows {
        assert_eq!(
            (&row["actor_id"], &row["actor_kind"], &row["surface"], &row["outcome"]),
            (&json!("system"), &json!("service"), &json!("system"), &json!("expired")),
            "{row}"
        );
        assert_eq!(
            (&row["requested_by_id"], &row["requested_by_kind"], &row["action_name"]),
            (&json!("agent:buyer"), &json!("agent"), &json!("reorder"))
        );
    }
    let filtered = app.get(format!("{API}/audit?outcome=expired")).token(&admin).await;
    filtered.assert_ok();
    assert_eq!(filtered.json()["data"].as_array().map(Vec::len), Some(2));
}

async fn audit_rows(app: &Application, admin: &str, event: &str) -> Vec<Value> {
    let response = app.get(format!("{API}/audit?event={event}")).token(admin).await;
    response.assert_ok();
    response.json()["data"].as_array().cloned().unwrap_or_default()
}

#[laravel::test(app = app)]
async fn exports_and_token_changes_are_audited(app: Application) {
    let admin = admin(&app).await;
    gadget(&app, &admin, "Sprocket").await;
    gadget(&app, &admin, "Flange").await;
    app.get(format!("{API}/resources/gadgets/export?format=jsonl"))
        .token(&admin)
        .await
        .assert_ok();
    let exported = audit_rows(&app, &admin, "resource.exported").await;
    assert_eq!(exported.len(), 1, "{exported:?}");
    assert_eq!(
        (
            &exported[0]["actor_id"],
            &exported[0]["resource_slug"],
            &exported[0]["outcome"]
        ),
        (&json!("user:admin"), &json!("gadgets"), &json!("ok"))
    );
    assert_eq!(exported[0]["after"], json!({ "format": "jsonl", "rows": 2 }));

    let minted = app
        .post(format!("{API}/tokens"))
        .token(&admin)
        .json(json!({ "name": "Release bot", "label": "release", "on_behalf_of": "user:admin", "actor_kind": "agent", "roles": ["admin"] }))
        .await;
    minted.assert_status(201);
    let minted = minted.json();
    let id = minted["data"]["token"]["id"].as_str().expect("id").to_owned();
    let raw = minted["reveal"]["value"].as_str().expect("raw").to_owned();
    let rows = audit_rows(&app, &admin, "token.minted").await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(
        (&rows[0]["actor_id"], &rows[0]["record_id"], &rows[0]["subject_title"]),
        (&json!("user:admin"), &json!(id), &json!("Release bot"))
    );
    assert_eq!(rows[0]["after"]["actor_id"], "agent:user:admin/release");
    assert_eq!(rows[0]["after"]["roles"], json!(["admin"]));
    let text = serde_json::to_string(&rows[0]).expect("json");
    assert!(!text.contains(&raw), "the secret never reaches the audit log");

    for _ in 0..2 {
        app.delete(format!("{API}/tokens/{id}")).token(&admin).await.assert_ok();
    }
    let rows = audit_rows(&app, &admin, "token.revoked").await;
    assert_eq!(rows.len(), 1, "revoking a revoked token records nothing: {rows:?}");
    assert_eq!(
        (&rows[0]["actor_id"], &rows[0]["record_id"]),
        (&json!("user:admin"), &json!(id))
    );
}

fn widget_ids(body: &Value) -> Vec<String> {
    body["data"]
        .as_array()
        .expect("widgets")
        .iter()
        .filter_map(|entry| entry["id"].as_str().map(str::to_owned))
        .collect()
}

#[laravel::test(app = app)]
async fn an_undeclared_widget_is_for_people_unless_it_is_unscoped(app: Application) {
    let person = token(&app, "user:ada", ActorKind::Human, &["admin"]).await;
    let seen = app.get(format!("{API}/widgets")).token(&person).await.json();
    assert!(widget_ids(&seen).contains(&"pending-approvals".to_owned()), "{seen}");
    for (id, kind, role) in [
        ("agent:root", ActorKind::Agent, "admin"),
        ("service:root", ActorKind::Service, "monitor"),
    ] {
        let bot = token(&app, id, kind, &[role]).await;
        let seen = app.get(format!("{API}/widgets")).token(&bot).await;
        seen.assert_ok();
        let seen = seen.json();
        assert_eq!(widget_ids(&seen), ["pulse"], "{id}: {seen}");
        let schema = app.get(format!("{API}/schema")).token(&bot).await.json();
        assert_eq!(schema["widgets"], json!([{ "id": "pulse", "title": "Pulse" }]), "{id}");
        let outsider = token(&app, &format!("{id}-x"), kind, &["feed"]).await;
        let seen = app.get(format!("{API}/widgets")).token(&outsider).await.json();
        assert!(widget_ids(&seen).is_empty(), "`unscoped` never skips the roles: {seen}");
    }
}

#[laravel::test(app = app)]
async fn the_audit_log_is_for_people_only(app: Application) {
    let admin = admin(&app).await;
    let id = gadget(&app, &admin, "Sprocket").await["id"].to_string();
    for (actor, kind, role) in [
        ("service:root", ActorKind::Service, "feed"),
        ("agent:root", ActorKind::Agent, "admin"),
    ] {
        let bot = token(&app, actor, kind, &[role]).await;
        for query in ["", "?resource=gadgets", &format!("?resource=gadgets&record={id}")] {
            app.get(format!("{API}/audit{query}"))
                .token(&bot)
                .await
                .assert_forbidden();
        }
        let governance = app.get(format!("{API}/governance")).token(&bot).await.json();
        assert_eq!(
            governance["data"]["agent_actions"],
            Value::Null,
            "{actor}: {governance}"
        );
    }
    app.get(format!("{API}/audit?resource=gadgets&record={id}"))
        .token(&admin)
        .await
        .assert_ok();
}

async fn run_sql(app: &Application, sql: &'static str) {
    app.scope(async || laravel::db::default_connection()?.query(sql).statement().await)
        .await
        .expect("statement");
}

#[laravel::test(app = ddl_app)]
async fn a_token_change_commits_with_its_audit_row_or_not_at_all(app: Application) {
    common::migrated(&app).await;
    let admin = admin(&app).await;
    let mint = |name: &str| json!({ "name": name, "label": "release", "on_behalf_of": "user:admin", "actor_kind": "agent", "roles": ["admin"] });
    let first = app
        .post(format!("{API}/tokens"))
        .token(&admin)
        .json(mint("First"))
        .await;
    first.assert_status(201);
    let id = first.json()["data"]["token"]["id"].as_str().expect("id").to_owned();
    let before = common::count(&app, "SELECT COUNT(*) FROM backroom_tokens").await;

    // The audit insert fails from here on.
    run_sql(&app, "DROP TABLE backroom_audit_logs").await;
    app.post(format!("{API}/tokens"))
        .token(&admin)
        .json(mint("Second"))
        .await
        .assert_server_error();
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM backroom_tokens").await,
        before,
        "no token without its audit row"
    );
    app.delete(format!("{API}/tokens/{id}"))
        .token(&admin)
        .await
        .assert_server_error();
    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM backroom_tokens WHERE revoked_at IS NOT NULL"
        )
        .await,
        0,
        "no revocation without its audit row"
    );
}

#[laravel::test(app = app)]
async fn approvals_never_show_bots_a_key_they_cant_read(app: Application) {
    let admin = admin(&app).await;
    let created = app
        .post(format!("{API}/resources/vouchers"))
        .token(&admin)
        .json(json!({ "title": "Q4" }))
        .await;
    created.assert_status(201);
    let voucher = created.json()["data"]["id"].to_string();
    // The bot asks itself: a non-human sees only its own approvals, whatever its roles.
    let service = token(&app, "agent:root", ActorKind::Agent, &["admin"]).await;
    let asked = app
        .post(format!("{API}/resources/vouchers/actions/close_voucher"))
        .token(&service)
        .json(json!({ "target_ids": [voucher], "input": {} }))
        .await;
    asked.assert_status(202);
    let approval = asked.json()["approval_id"].as_str().expect("id").to_owned();

    let person = app
        .get(format!("{API}/approvals/{approval}"))
        .token(&admin)
        .await
        .json()["data"]
        .clone();
    assert_eq!(person["target_ids"], json!([voucher]), "{person}");
    assert!(
        person.get("target_etag").is_none(),
        "the full-row hash stays internal: {person}"
    );
    assert_eq!(person["diff_preview"]["changes"][0]["id"], json!(voucher), "{person}");

    let seen = app.get(format!("{API}/approvals/{approval}")).token(&service).await;
    seen.assert_ok();
    let seen = seen.json()["data"].clone();
    assert!(seen.get("target_etag").is_none(), "{seen}");
    assert!(
        seen.get("request_hash").is_none() && person.get("request_hash").is_none(),
        "a hash over the target IDs would give a hidden key away: {seen}"
    );
    assert_eq!(seen["target_ids"], json!([]), "{seen}");
    assert!(seen["diff_preview"]["targets"][0].get("id").is_none(), "{seen}");
    assert!(seen["diff_preview"]["changes"][0].get("id").is_none(), "{seen}");
    assert_eq!(
        seen["diff_preview"]["changes"][0]["fields"]["title"]["after"], "Closed",
        "{seen}"
    );
    // A record filter on a key it can't read matches nothing (was `403`).
    for path in [
        format!("{API}/approvals?resource=vouchers&record={voucher}"),
        format!("{API}/approvals?view=history&resource=vouchers&record={voucher}"),
    ] {
        let filtered = app.get(path.clone()).token(&service).await;
        filtered.assert_ok();
        assert_eq!(filtered.json()["data"], json!([]), "{path}");
    }
    app.get(format!("{API}/approvals?resource=vouchers&record={voucher}"))
        .token(&admin)
        .await
        .assert_ok();
}

#[laravel::test(app = app)]
async fn decimal_bounds_are_exact_strings_in_the_schema_and_text_never_compares_as_a_number(app: Application) {
    let admin = admin(&app).await;
    let schema = app.get(format!("{API}/schema")).token(&admin).await.json();
    let price = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == "gadgets")
        .expect("gadgets")["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["x-admin"]["name"] == "price")
        .cloned()
        .expect("price");
    assert!(
        price.get("minimum").is_none() && price.get("maximum").is_none(),
        "{price}"
    );
    assert_eq!(
        (&price["x-admin"]["minimum"], &price["x-admin"]["maximum"]),
        (&json!("0"), &json!("1000")),
        "{price}"
    );
    app.post(format!("{API}/resources/gadgets"))
        .token(&admin)
        .json(json!({ "name": "Cog", "price": "1", "stock": 1, "code": "3" }))
        .await
        .assert_status(201);
    for price in [" 5", "5 ", "1e4", "+1000.01"] {
        app.post(format!("{API}/resources/gadgets"))
            .token(&admin)
            .json(json!({ "name": "Cog", "price": price, "stock": 1 }))
            .await
            .assert_status(422);
    }
}

#[laravel::test(app = app)]
async fn a_sum_over_rows_without_values_has_no_value(app: Application) {
    let admin = admin(&app).await;
    let metrics =
        async |app: &Application| app.get(format!("{API}/metrics/gadgets")).token(&admin).await.json()["data"].clone();
    assert_eq!(
        metric(&metrics(&app).await, "discounts")["value"],
        json!(0),
        "no rows: 0"
    );
    gadget(&app, &admin, "Sprocket").await;
    gadget(&app, &admin, "Flange").await;
    assert_eq!(
        metric(&metrics(&app).await, "discounts")["value"],
        Value::Null,
        "rows whose values are all unset: no value"
    );
    app.post(format!("{API}/resources/gadgets"))
        .token(&admin)
        .json(json!({ "name": "Cog", "price": "1", "stock": 1, "discount": 4 }))
        .await
        .assert_status(201);
    assert_eq!(metric(&metrics(&app).await, "discounts")["value"], json!(4));
}

#[laravel::test(app = app)]
async fn the_agent_tile_counts_the_outcomes_its_link_shows(app: Application) {
    use backroom::audit::{self, AuditEntry, Outcome};
    let admin = admin(&app).await;
    app.scope(async || {
        let rt = laravel::resolve::<backroom::PanelRegistry>()
            .await
            .map(|registry| registry.default_panel().clone())
            .map_err(BackroomError::from_laravel)?;
        let agent = Actor::agent("agent:a");
        let ctx = rt.context(agent, Surface::Mcp, "t");
        for (event, outcome) in [
            ("approval.expired", Outcome::Expired),
            ("resource.updated", Outcome::Ok),
            ("resource.updated", Outcome::Denied),
        ] {
            audit::record(&ctx, AuditEntry::new(event, outcome)).await?;
        }
        Ok::<_, BackroomError>(())
    })
    .await
    .expect("recorded");
    let row = app.get(format!("{API}/governance")).token(&admin).await.json()["data"].clone();
    assert_eq!(row["agent_actions"], 2, "{row}");
    assert_eq!(
        row["agent_outcomes"],
        json!(["ok", "error", "pending_approval", "expired"]),
        "{row}"
    );
}

#[laravel::test(app = app)]
async fn a_refusal_never_names_a_key_the_viewer_cant_read(app: Application) {
    let admin = admin(&app).await;
    let created = app
        .post(format!("{API}/resources/vouchers"))
        .token(&admin)
        .json(json!({ "title": "Q4" }))
        .await;
    created.assert_status(201);
    let voucher = created.json()["data"]["id"].to_string();
    // A bot that can't read the key asks (a non-human sees only its own approvals).
    let service = token(&app, "agent:root", ActorKind::Agent, &["admin"]).await;
    let asked = app
        .post(format!("{API}/resources/vouchers/actions/audit_voucher"))
        .token(&service)
        .json(json!({ "target_ids": [voucher], "input": {} }))
        .await;
    asked.assert_status(202);
    let approval = asked.json()["approval_id"].as_str().expect("id").to_owned();

    FROZEN.set(true);
    let approver = token(&app, "user:approver", ActorKind::Human, &["approver"]).await;
    let decided = app
        .post(format!("{API}/approvals/{approval}/approve"))
        .token(&approver)
        .json(json!({}))
        .await;
    assert!(decided.status().is_client_error(), "refused: {}", decided.text());

    let person = app
        .get(format!("{API}/approvals/{approval}"))
        .token(&admin)
        .await
        .json()["data"]
        .clone();
    assert_eq!(person["decision_kind"], "refused", "{person}");
    assert!(
        person["decision_reason"]
            .as_str()
            .is_some_and(|reason| reason.contains(&format!("#{voucher}"))),
        "an admin who reads the key sees which record: {person}"
    );
    let seen = app
        .get(format!("{API}/approvals/{approval}"))
        .token(&service)
        .await
        .json()["data"]
        .clone();
    assert_eq!(seen["decision_kind"], "refused", "{seen}");
    let reason = seen["decision_reason"].as_str().unwrap_or_default();
    assert!(!reason.contains('#'), "no record key in the reason: {seen}");
}

/// A store that aggregates but can't count, like many custom stores.
struct Tally;

impl ResourceStore for Tally {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default().read_only(true).aggregate(true)
    }

    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        _: ListQuery,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
        Box::pin(async { Ok(ListPage::new(Vec::new(), 1, 25, None)) })
    }

    fn get<'a>(
        &'a self,
        _: &'a AdminContext,
        _: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        Box::pin(async { Ok(None) })
    }

    fn aggregate<'a>(
        &'a self,
        _: &'a AdminContext,
        _: AggregateOp,
        _: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        Box::pin(async { Ok(None) })
    }
}

struct Tallies {
    store: Tally,
}

impl Resource for Tallies {
    type Store = Tally;

    fn slug(&self) -> &'static str {
        "tallies"
    }
    fn label(&self) -> &'static str {
        "Tally"
    }
    fn plural_label(&self) -> &'static str {
        "Tallies"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::new("id", FieldType::Integer),
            FieldDef::new("amount", FieldType::Integer),
        ]
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn access<'a>(&'a self, ctx: &'a AdminContext, _: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        let allowed = ctx.actor.has_role("admin");
        Box::pin(async move { Ok(if allowed { Access::Allow } else { Access::Deny }) })
    }
    fn metrics(&self) -> Vec<MetricDef> {
        vec![{
            let mut metric_def = Metric::<()>::count("Amount").into_def();
            metric_def.op = AggregateOp::Sum;
            metric_def.column = Some("amount".into());
            metric_def
        }]
    }
}

#[laravel::test(app = app)]
async fn a_store_that_cant_count_still_sums_nothing_to_zero(app: Application) {
    let admin = admin(&app).await;
    let metrics = app.get(format!("{API}/metrics/tallies")).token(&admin).await;
    metrics.assert_ok();
    let metrics = metrics.json()["data"].clone();
    assert_eq!(metric(&metrics, "amount")["value"], json!(0), "{metrics}");
}
