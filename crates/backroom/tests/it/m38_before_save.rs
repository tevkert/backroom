//! `before_save`: the hook derives columns inside the write, after authorization and the actor's
//! gates and before the required check, the rules, `validate` and the one store write; dry runs run
//! it and roll back what it did.

use crate::common;

use std::cell::Cell;
use std::sync::Mutex;

use backroom::prelude::*;
use backroom::schema::Relatable;
use backroom::testing::{WritePoint, WriteStep, WriteWork};
use laravel::db::{Values, col};
use laravel::model::{BelongsTo, BelongsToMany, model};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

thread_local! {
    /// How many times the bookings' hook ran.
    static RUNS: Cell<u32> = const { Cell::new(0) };
    /// What the last run's `Save::dry_run` said.
    static DRY: Cell<Option<bool>> = const { Cell::new(None) };
    /// The `total` the last `after_update` saw.
    static AFTER_TOTAL: Cell<Option<i64>> = const { Cell::new(None) };
    /// The `total` the last `validate` saw.
    static VALIDATED: Cell<Option<i64>> = const { Cell::new(None) };
    /// The vendor the `far` guest's hook picks.
    static FAR: Cell<i64> = const { Cell::new(0) };
}

fn runs() -> u32 {
    RUNS.with(Cell::get)
}

fn reset() {
    RUNS.with(|runs| runs.set(0));
    DRY.with(|dry| dry.set(None));
}

#[model(table = "m38_vendors")]
#[derive(Admin)]
pub struct Vendor {
    pub id: i64,
    pub name: String,
    pub region: String,
    pub active: bool,
}

#[backroom::resource]
impl ModelResource for Vendor {
    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["viewer"], Ops::READ)
            .scope(["clerk"], Ops::READ, field(Vendor::region).eq("n"))
    }
}

/// A booking: the hook derives the required `total` from `nights * rate`, stamps `closed_by` (only
/// admins read or write it) when it closes, sets the read-only `code` for a
/// `code:<code>` guest, and does what its guest says for the rest.
#[model(table = "m38_bookings")]
#[derive(Admin)]
pub struct Booking {
    pub id: i64,
    pub guest: String,
    pub nights: i64,
    pub rate: i64,
    pub total: Option<i64>,
    pub status: String,
    pub closed_by: Option<String>,
    pub code: Option<String>,
    pub vendor_id: Option<i64>,
    #[belongs_to]
    pub vendor: BelongsTo<Option<Vendor>>,
    #[belongs_to_many(
        table = "m38_booking_vendor",
        foreign_join_key = "booking_id",
        related_join_key = "vendor_id"
    )]
    pub partners: BelongsToMany<Vendor>,
    pub stamp: Option<i64>,
    pub noted: bool,
    pub memo: Option<String>,
}

#[backroom::resource]
impl ModelResource for Booking {
    fn options(o: &mut Options<Self>) {
        o.slug("bookings");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Booking::total).required(true).rules(rules![min(0)]);
        f.field(Booking::closed_by).read_roles(["admin"]).write_roles(["admin"]);
        f.field(Booking::code).read_only().rules(rules![unique]);
        f.field(Booking::noted).default(false);
        f.field(Booking::stamp).set_on_save(|_ctx| Some(7_i64));
        f.field(Booking::memo).visible_when(field(Booking::noted).eq(true));
        f.field(Booking::vendor_id)
            .relatable_scope(field(Vendor::active).eq(true));
        f.many(Booking::partners);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["clerk"], Ops::READ | Ops::WRITE)
            .allow(["viewer"], Ops::READ)
    }

    async fn before_save(ctx: &AdminContext, save: &mut Save<'_, Self>) -> backroom::Result<()> {
        RUNS.with(|runs| runs.set(runs.get() + 1));
        DRY.with(|dry| dry.set(Some(save.dry_run())));
        if let (Some(nights), Some(rate)) = (save.get(Booking::nights), save.get(Booking::rate)) {
            save.set(Booking::total, nights * rate);
        }
        if save.changed(Booking::status) && save.get(Booking::status).as_deref() == Some("closed") {
            save.set(Booking::closed_by, ctx.actor.id.clone());
        }
        let guest = save.get(Booking::guest).unwrap_or_default();
        if let Some(code) = guest.strip_prefix("code:") {
            save.set(Booking::code, code);
        }
        match guest.as_str() {
            "negative" => save.set(Booking::total, -1_i64),
            "invalid" => return Err(Invalid::field(Booking::closed_by, "Too dear.").into()),
            "set:id" => save.set(Booking::id, 999_i64),
            "set:stamp" => save.set(Booking::stamp, 5_i64),
            "set:noted" => save.set(Booking::noted, true),
            "blank:status" => save.set(Booking::status, ""),
            "set:memo" => save.set(Booking::memo, "noted"),
            "far" => save.set(Booking::vendor_id, FAR.with(Cell::get)),
            _ => {}
        }
        Ok(())
    }

    async fn validate(_ctx: &AdminContext, write: &Write<'_, Self>) -> backroom::Result<()> {
        let total = write.get(Booking::total).flatten();
        VALIDATED.with(|seen| seen.set(total));
        if total.is_some_and(|total| total > 10_000) {
            return Err(Invalid::field(Booking::closed_by, "Too dear.").into());
        }
        Ok(())
    }

    async fn after_update(_ctx: &AdminContext, _before: &Self, after: &Self) -> backroom::Result<()> {
        AFTER_TOTAL.with(|seen| seen.set(after.total));
        Ok(())
    }

    fn actions() -> Actions<Self> {
        actions![rename_guests]
    }
}

/// Renames the guests through the model: an action body's write, which no hook sees.
#[backroom::action(mutating, roles("admin"))]
async fn rename_guests(bookings: Targets<Booking>) -> backroom::Result<ActionResponse> {
    let keys: Vec<i64> = bookings.keys().to_vec();
    let renamed = Booking::query()
        .filter(Booking::id.is_in(keys))
        .update()
        .guest("renamed".to_owned())
        .await?;
    Ok(ActionResponse::message(format!("Renamed {renamed}.")))
}

/// The same bookings, their vendor scoped by `code` (the vendor's region); the hook moves a `move`
/// guest's booking to region `s`.
#[model(table = "m38_bookings")]
#[derive(Admin)]
pub struct RegionBooking {
    pub id: i64,
    pub guest: String,
    pub nights: i64,
    pub rate: i64,
    pub status: String,
    pub code: Option<String>,
    pub vendor_id: Option<i64>,
    #[belongs_to]
    pub vendor: BelongsTo<Option<Vendor>>,
}

#[backroom::resource]
impl ModelResource for RegionBooking {
    fn options(o: &mut Options<Self>) {
        o.slug("region_bookings");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(RegionBooking::vendor_id)
            .scoped_by(RegionBooking::code, Vendor::region);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }

    async fn before_save(_ctx: &AdminContext, save: &mut Save<'_, Self>) -> backroom::Result<()> {
        if save.get(RegionBooking::guest).as_deref() == Some("move") {
            save.set(RegionBooking::code, "s");
        }
        Ok(())
    }
}

// --- a hand-written resource on the unlocked pipeline ----------------------------------------------

/// Notes in memory: no database connection, so no atomic store.
#[derive(Default)]
struct NoteStore {
    rows: Mutex<Vec<Value>>,
}

impl NoteStore {
    fn rows(&self) -> Vec<Value> {
        self.rows.lock().unwrap().clone()
    }
}

impl ResourceStore for NoteStore {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default().create(true).update(true)
    }

    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        q: ListQuery,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
        Box::pin(async move { Ok(ListPage::new(self.rows(), q.page, q.per_page, None)) })
    }

    fn get<'a>(
        &'a self,
        _: &'a AdminContext,
        id: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        Box::pin(async move { Ok(self.rows().into_iter().find(|row| row["id"] == id)) })
    }

    fn create<'a>(
        &'a self,
        _: &'a AdminContext,
        data: Row,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Value, BackroomError>> {
        Box::pin(async move {
            let mut rows = self.rows.lock().unwrap();
            let mut row = data;
            row.insert("id".into(), json!(format!("n{}", rows.len() + 1)));
            for column in ["size", "pin"] {
                row.entry(column).or_insert(Value::Null);
            }
            let row = Value::Object(row);
            rows.push(row.clone());
            Ok(row)
        })
    }

    fn update<'a>(
        &'a self,
        _: &'a AdminContext,
        id: String,
        data: Row,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Value, BackroomError>> {
        Box::pin(async move {
            let mut rows = self.rows.lock().unwrap();
            let row = rows
                .iter_mut()
                .find(|row| row["id"] == id.as_str())
                .ok_or(BackroomError::NotFound)?;
            for (key, value) in data {
                row[key.as_str()] = value;
            }
            Ok(row.clone())
        })
    }
}

/// Notes: the hook derives `size` from `body`; `secret` sets the write-only `pin`, `mark` inserts a
/// row into `m38_marks`, `nope` sets a name that isn't a field.
struct Notes {
    store: NoteStore,
}

impl Resource for Notes {
    type Store = NoteStore;

    fn slug(&self) -> &'static str {
        "notes"
    }
    fn label(&self) -> &'static str {
        "Note"
    }
    fn plural_label(&self) -> &'static str {
        "Notes"
    }
    fn fields(&self) -> Vec<FieldDef> {
        // Active vendors only.
        let mut vendor =
            FieldDef::new("vendor_id", FieldType::Relation(RelationDef::new("vendors", "name"))).nullable();
        let mut relatable = Relatable::default();
        relatable.scope = Some(FilterExpr::Eq {
            col: "active".to_owned(),
            val: FilterValue::Bool(true),
        });
        vendor.relatable = Some(relatable);
        vec![
            FieldDef::new("id", FieldType::String).read_only(),
            FieldDef::new("body", FieldType::String).required(),
            FieldDef::new("size", FieldType::Integer).nullable().read_only(),
            FieldDef::new("pin", FieldType::Password).nullable().read_only(),
            vendor,
        ]
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn access<'a>(&'a self, _: &'a AdminContext, _: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async { Ok(Access::Allow) })
    }
    fn has_before_save(&self) -> bool {
        true
    }
    fn before_save<'a>(
        &'a self,
        _: &'a AdminContext,
        save: &'a mut SaveRows,
    ) -> BoxFuture<'a, Result<(), BackroomError>> {
        Box::pin(async move {
            RUNS.with(|runs| runs.set(runs.get() + 1));
            let body = save.get("body").and_then(Value::as_str).unwrap_or_default().to_owned();
            save.set("size", json!(body.len()));
            match body.as_str() {
                "secret" => save.set("pin", json!("hush")),
                "mark" => {
                    laravel::db::table("m38_marks")
                        .insert(Values::new().set("note", "from a hook".to_owned()))
                        .await?;
                }
                "nope" => save.set("nope", json!(1)),
                _ => {}
            }
            Ok(())
        })
    }
}

fn app() -> Application {
    common::configure_with(
        common::panel()
            .resource(Notes {
                store: NoteStore::default(),
            })
            .discover(module_path!()),
    )
    .create()
}

/// On its own committing database, so a write retries (an application transaction allows one
/// attempt).
fn scratch_app() -> Application {
    common::configure_scratch(
        BackroomPanel::new("m38save")
            .admin_roles(["admin"])
            .discover(module_path!()),
    )
    .create()
}

struct Tokens {
    admin: String,
    clerk: String,
    viewer: String,
}

/// Vendors `Near` (region n, active) and `Far` (region s, inactive); returns the tokens and `(near, far)`.
async fn seed(app: &Application) -> (Tokens, i64, i64) {
    let (near, far) = app
        .scope(async || -> laravel::Result<(i64, i64)> {
            common::insert_rows(
                "m38_vendors",
                [("Near", "n", true), ("Far", "s", false)]
                    .into_iter()
                    .map(|(name, region, active)| {
                        Values::new()
                            .set("name", name.to_owned())
                            .set("region", region.to_owned())
                            .set("active", active)
                    })
                    .collect(),
            )
            .await?;
            let id = async |name: &str| {
                laravel::db::table("m38_vendors")
                    .filter(col("name").eq(name))
                    .value::<i64>("id")
                    .await
                    .map(|id| id.expect("a vendor"))
            };
            Ok((id("Near").await?, id("Far").await?))
        })
        .await
        .expect("vendors");
    FAR.with(|cell| cell.set(far));
    let tokens = Tokens {
        admin: common::token(app, "user:admin", ActorKind::Human, &["admin"]).await,
        clerk: common::token(app, "user:clerk", ActorKind::Human, &["clerk"]).await,
        viewer: common::token(app, "user:viewer", ActorKind::Human, &["viewer"]).await,
    };
    (tokens, near, far)
}

async fn create(app: &Application, token: &str, body: Value) -> TestResponse {
    app.post(format!("{API}/resources/bookings"))
        .token(token)
        .json(body)
        .await
}

async fn update(app: &Application, token: &str, id: i64, body: Value) -> TestResponse {
    app.patch(format!("{API}/resources/bookings/records/{id}"))
        .token(token)
        .json(body)
        .await
}

fn booking(guest: &str) -> Value {
    json!({ "guest": guest, "nights": 2, "rate": 100, "status": "open" })
}

/// Creates a booking as admin; returns its id.
async fn booked(app: &Application, token: &str, guest: &str) -> i64 {
    let response = create(app, token, booking(guest)).await;
    response.assert_status(201);
    response.json()["data"]["id"].as_i64().expect("an id")
}

async fn stored(app: &Application, id: i64) -> Value {
    app.scope(async move || {
        let rows = laravel::db::table("m38_bookings")
            .select(["total", "closed_by", "code", "stamp", "memo", "guest"])
            .filter(col("id").eq(id))
            .into_query()
            .select()
            .await?;
        let row = rows.first().expect("the booking");
        Ok::<_, laravel::Error>(json!({
            "total": row.try_get::<Option<i64>>(0)?,
            "closed_by": row.try_get::<Option<String>>(1)?,
            "code": row.try_get::<Option<String>>(2)?,
            "stamp": row.try_get::<Option<i64>>(3)?,
            "memo": row.try_get::<Option<String>>(4)?,
            "guest": row.try_get::<String>(5)?,
        }))
    })
    .await
    .expect("stored")
}

async fn count(app: &Application, table: &'static str) -> u64 {
    app.scope(async move || laravel::db::table(table).count().await)
        .await
        .expect("count") as u64
}

/// The `after` of each audit row of `event` on `slug`, oldest first.
async fn audit_after(app: &Application, event: &str, slug: &str) -> Vec<Value> {
    let (event, slug) = (event.to_owned(), slug.to_owned());
    app.scope(async move || {
        let rows = laravel::db::table("backroom_audit_logs")
            .select(["after"])
            .filter(col("event").eq(event))
            .filter(col("resource_slug").eq(slug))
            .order_by(col("id").asc())
            .into_query()
            .select()
            .await?;
        rows.iter()
            .map(|row| Ok(row.try_get::<Option<Value>>(0)?.unwrap_or(Value::Null)))
            .collect::<laravel::Result<Vec<_>>>()
    })
    .await
    .expect("audits")
}

fn work<F, Fut>(f: F) -> WriteWork
where
    F: Fn() -> Fut + Send + Sync + 'static,
    Fut: Future<Output = backroom::Result<()>> + Send + 'static,
{
    std::sync::Arc::new(move || Box::pin(f()))
}

// --- S1: one write, audited, seen by the after-hook -----------------------------------------------

#[laravel::test(app = app)]
async fn the_derived_value_goes_out_in_the_one_write(app: Application) {
    let (t, _, _) = seed(&app).await;
    let (response, steps) = backroom::testing::write_steps(create(&app, &t.admin, booking("ada"))).await;
    response.assert_status(201);
    assert_eq!(
        steps.iter().filter(|step| **step == WriteStep::Unchecked).count(),
        1,
        "{steps:?}"
    );
    let id = response.json()["data"]["id"].as_i64().expect("an id");
    assert_eq!(response.json()["data"]["total"], 200);
    assert_eq!(stored(&app, id).await["total"], 200);
    assert_eq!(audit_after(&app, "resource.created", "bookings").await[0]["total"], 200);

    let (response, steps) = backroom::testing::write_steps(update(&app, &t.admin, id, json!({ "nights": 3 }))).await;
    response.assert_ok();
    assert_eq!(
        steps.iter().filter(|step| **step == WriteStep::Unchecked).count(),
        1,
        "{steps:?}"
    );
    assert_eq!(stored(&app, id).await["total"], 300);
    assert_eq!(AFTER_TOTAL.with(Cell::get), Some(300), "the after-hook sees it");
    assert_eq!(audit_after(&app, "resource.updated", "bookings").await[0]["total"], 300);
}

// --- S2 / S4: trusted values ----------------------------------------------------------------------

/// The clerk can't write `code` (read-only) or `closed_by` (`write_roles`): the hook sets both,
/// with no `403`. Nobody submits the required `total`: the hook fills it, with no missing-field
/// answer.
#[laravel::test(app = app)]
async fn the_hook_fills_columns_the_actor_cant_write(app: Application) {
    let (t, _, _) = seed(&app).await;
    let response = create(&app, &t.clerk, booking("code:ABC")).await;
    response.assert_status(201);
    let id = response.json()["data"]["id"].as_i64().expect("an id");
    assert_eq!(stored(&app, id).await["total"], 200);
    assert_eq!(stored(&app, id).await["code"], "ABC");
    let closed = update(&app, &t.clerk, id, json!({ "status": "closed" })).await;
    closed.assert_ok();
    assert_eq!(stored(&app, id).await["closed_by"], "user:clerk");
}

// --- S3 / S5 / S14: checked like a server value ----------------------------------------------------

/// Required text is no emptier for coming from the hook.
#[laravel::test(app = app)]
async fn a_hook_cant_blank_required_text_on_an_update(app: Application) {
    let (t, _, _) = seed(&app).await;
    let created = create(&app, &t.admin, booking("Ann")).await;
    created.assert_status(201);
    let id = created.json()["data"]["id"].as_i64().unwrap();
    let blanked = update(&app, &t.admin, id, json!({ "guest": "blank:status" })).await;
    blanked.assert_status(422);
    assert!(
        blanked.json()["error"]["fields"]["status"].is_array(),
        "{}",
        blanked.text()
    );
    update(&app, &t.admin, id, json!({ "guest": "Bea" })).await.assert_ok();
}

#[laravel::test(app = app)]
async fn a_derived_value_meets_the_rules_and_validate(app: Application) {
    let (t, _, _) = seed(&app).await;
    let negative = create(&app, &t.admin, booking("negative")).await;
    negative.assert_status(422);
    assert!(
        negative.json()["error"]["fields"]["total"].is_array(),
        "{}",
        negative.text()
    );

    app.scope(async || {
        common::insert_rows(
            "m38_bookings",
            vec![
                Values::new()
                    .set("guest", "first".to_owned())
                    .set("nights", 1_i64)
                    .set("rate", 1_i64)
                    .set("status", "open".to_owned())
                    .set("code", "DUP".to_owned()),
            ],
        )
        .await
    })
    .await
    .expect("seeded");
    let dup = create(&app, &t.admin, booking("code:DUP")).await;
    dup.assert_status(422);
    assert!(dup.json()["error"]["fields"]["code"].is_array(), "{}", dup.text());

    let dear = create(
        &app,
        &t.admin,
        json!({ "guest": "rich", "nights": 200, "rate": 100, "status": "open" }),
    )
    .await;
    dear.assert_status(422);
    assert_eq!(
        dear.json()["error"]["fields"]["closed_by"],
        json!(["Too dear."]),
        "{}",
        dear.text()
    );
    assert_eq!(
        VALIDATED.with(Cell::get),
        Some(20_000),
        "validate saw the derived total"
    );
}

/// An `Invalid` from the hook answers as one from `validate`, projected the same way: the clerk,
/// who can't read `closed_by`, gets the same reply from both.
#[laravel::test(app = app)]
async fn an_invalid_from_the_hook_answers_as_validate(app: Application) {
    let (t, _, _) = seed(&app).await;
    for token in [&t.admin, &t.clerk] {
        let from_hook = create(&app, token, booking("invalid")).await;
        let from_validate = create(
            &app,
            token,
            json!({ "guest": "rich", "nights": 200, "rate": 100, "status": "open" }),
        )
        .await;
        from_hook.assert_status(422);
        let without_trace = |response: &TestResponse| {
            let mut body = response.json();
            body["error"].as_object_mut().expect("an error").remove("trace_id");
            body
        };
        assert_eq!(without_trace(&from_hook), without_trace(&from_validate));
    }
}

// --- S6: only authorized writes -------------------------------------------------------------------

#[laravel::test(app = app)]
async fn an_unauthorized_write_never_runs_the_hook(app: Application) {
    let (t, _, _) = seed(&app).await;
    let id = booked(&app, &t.admin, "ada").await;
    let version = app
        .get(format!("{API}/resources/bookings/records/{id}"))
        .token(&t.admin)
        .await
        .json()["version"]
        .as_str()
        .expect("a version")
        .to_owned();
    update(&app, &t.admin, id, json!({ "guest": "bea" })).await.assert_ok();
    reset();

    create(&app, &t.viewer, booking("cy")).await.assert_status(403);
    update(&app, &t.viewer, id, json!({ "guest": "cy" }))
        .await
        .assert_status(403);
    create(
        &app,
        &t.clerk,
        json!({ "guest": "cy", "nights": 1, "rate": 1, "status": "open", "code": "mine" }),
    )
    .await
    .assert_status(403);
    app.patch(format!("{API}/resources/bookings/records/{id}"))
        .token(&t.admin)
        .header("if-match", version)
        .json(json!({ "guest": "cy" }))
        .await
        .assert_status(409);
    assert_eq!(runs(), 0);
}

// --- S7: dry runs ---------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_dry_run_shows_the_derived_value_and_stores_nothing(app: Application) {
    let (t, _, _) = seed(&app).await;
    let id = booked(&app, &t.admin, "ada").await;
    reset();
    let dry = app
        .patch(format!("{API}/resources/bookings/records/{id}/dry-run"))
        .token(&t.admin)
        .json(json!({ "nights": 5 }))
        .await;
    assert_eq!(dry.status(), 200, "{}", dry.text());
    let changes = dry.json()["changes"].clone();
    assert!(
        changes
            .as_array()
            .expect("changes")
            .iter()
            .any(|change| change["field"] == "total" && change["after"] == 500),
        "{changes}"
    );
    assert_eq!(DRY.with(Cell::get), Some(true));
    assert_eq!(stored(&app, id).await["total"], 200, "nothing stored");

    let hidden = app
        .patch(format!("{API}/resources/bookings/records/{id}/dry-run"))
        .token(&t.clerk)
        .json(json!({ "status": "closed" }))
        .await;
    assert_eq!(hidden.status(), 200, "{}", hidden.text());
    let body = hidden.json();
    assert!(!body["changes"].to_string().contains("closed_by"), "{body}");
    assert_eq!(body["changes_hidden"], 1, "{body}");

    let created = app
        .post(format!("{API}/resources/bookings/dry-run"))
        .token(&t.clerk)
        .json(booking("cy"))
        .await;
    assert_eq!(
        created.status(),
        200,
        "the hook fills the required total: {}",
        created.text()
    );
    assert_eq!(count(&app, "m38_bookings").await, 1);
    reset();
    update(&app, &t.admin, id, json!({ "nights": 4 })).await.assert_ok();
    assert_eq!(DRY.with(Cell::get), Some(false));
}

// --- S8: what the hook may not set ----------------------------------------------------------------

#[laravel::test(app = app)]
async fn the_hook_may_not_set_what_another_stage_owns(app: Application) {
    let (t, _, _) = seed(&app).await;
    let rt = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    for (guest, name, why) in [
        ("set:id", "id", "key"),
        ("set:stamp", "stamp", "server"),
        ("set:noted", "noted", "condition"),
        ("set:memo", "memo", "hidden"),
    ] {
        create(&app, &t.admin, booking(guest)).await.assert_status(500);
        let rt = rt.clone();
        let error = app
            .scope(async move || {
                rt.acting_as(Actor::human("user:admin").roles(["admin"]))
                    .resource("bookings")
                    .create(booking(guest))
                    .await
            })
            .await
            .expect_err(guest);
        let message = error.to_string();
        assert!(message.contains(&format!("sets `{name}`")), "{guest}: {message}");
        assert!(message.contains(why), "{guest}: {message}");
    }
    assert_eq!(count(&app, "m38_bookings").await, 0);

    // `memo` shows while `noted` holds: the hook may set it then.
    let response = create(
        &app,
        &t.admin,
        json!({ "guest": "set:memo", "nights": 1, "rate": 1, "status": "open", "noted": true }),
    )
    .await;
    response.assert_status(201);
    let id = response.json()["data"]["id"].as_i64().expect("an id");
    assert_eq!(stored(&app, id).await["memo"], "noted");
}

// --- S9: relation-only bodies ---------------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_relation_only_body_runs_no_hook(app: Application) {
    let (t, near, _) = seed(&app).await;
    let id = booked(&app, &t.admin, "ada").await;
    reset();
    update(&app, &t.admin, id, json!({ "partners": { "add": [near] } }))
        .await
        .assert_ok();
    assert_eq!(runs(), 0);
}

// --- S10: a retry runs it again -------------------------------------------------------------------

#[laravel::test(app = scratch_app)]
async fn a_retried_attempt_runs_the_hook_again_from_its_own_row(app: Application) {
    use laravel::testing::MakesConsoleRequests;

    app.command("migrate").await.assert_successful();
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let id = booked(&app, &admin, "ada").await;
    reset();
    let busy = work(|| async { Err(BackroomError::Busy) });
    let between = work(move || async move {
        laravel::db::table("m38_bookings")
            .filter(col("id").eq(id))
            .update(Values::new().set("nights", 5_i64))
            .await?;
        Ok(())
    });
    let response = backroom::testing::at_write_points(
        vec![(WritePoint::BeforeCommit, busy), (WritePoint::BeforeLock, between)],
        update(&app, &admin, id, json!({ "guest": "bea" })),
    )
    .await;
    response.assert_ok();
    assert_eq!(runs(), 2);
    assert_eq!(stored(&app, id).await["total"], 500, "from the second attempt's row");
}

// --- S11 / S12: the unlocked pipeline -------------------------------------------------------------

#[laravel::test(app = app)]
async fn an_unlocked_write_runs_the_hook_and_marks_a_secret_it_sets(app: Application) {
    let (t, _, _) = seed(&app).await;
    let created = app
        .post(format!("{API}/resources/notes"))
        .token(&t.admin)
        .json(json!({ "body": "hello" }))
        .await;
    created.assert_status(201);
    let id = created.json()["data"]["id"].as_str().expect("an id").to_owned();
    assert_eq!(audit_after(&app, "resource.created", "notes").await[0]["size"], 5);

    let updated = app
        .patch(format!("{API}/resources/notes/records/{id}"))
        .token(&t.admin)
        .json(json!({ "body": "secret" }))
        .await;
    updated.assert_ok();
    let after = audit_after(&app, "resource.updated", "notes").await[0].clone();
    assert_eq!(after["size"], 6, "{after}");
    assert_eq!(after["pin"], "[changed]", "{after}");

    let secret = app
        .post(format!("{API}/resources/notes"))
        .token(&t.admin)
        .json(json!({ "body": "secret" }))
        .await;
    secret.assert_status(201);
    assert_eq!(
        audit_after(&app, "resource.created", "notes").await[1]["pin"],
        "[changed]"
    );

    app.post(format!("{API}/resources/notes"))
        .token(&t.admin)
        .json(json!({ "body": "nope" }))
        .await
        .assert_status(500);
}

#[laravel::test(app = app)]
async fn an_unlocked_dry_run_rolls_back_what_its_hook_wrote(app: Application) {
    let (t, _, _) = seed(&app).await;
    let dry = app
        .post(format!("{API}/resources/notes/dry-run"))
        .token(&t.admin)
        .json(json!({ "body": "mark" }))
        .await;
    assert_eq!(dry.status(), 200, "{}", dry.text());
    assert!(dry.json()["changes"].to_string().contains("\"size\""), "{}", dry.text());
    assert_eq!(count(&app, "m38_marks").await, 0);

    let created = app
        .post(format!("{API}/resources/notes"))
        .token(&t.admin)
        .json(json!({ "body": "plain" }))
        .await;
    created.assert_status(201);
    let id = created.json()["data"]["id"].as_str().expect("an id").to_owned();
    let dry = app
        .patch(format!("{API}/resources/notes/records/{id}/dry-run"))
        .token(&t.admin)
        .json(json!({ "body": "mark" }))
        .await;
    assert_eq!(dry.status(), 200, "{}", dry.text());
    assert_eq!(count(&app, "m38_marks").await, 0);
}

// --- S13: a derived belongs-to key ----------------------------------------------------------------

/// Only active vendors may be picked: a hook that picks the inactive `Far` gets the answer a
/// submitted `Far` gets, on the real write and its dry run.
#[laravel::test(app = app)]
async fn a_derived_belongs_to_key_meets_the_actors_eligibility(app: Application) {
    let (t, _, far) = seed(&app).await;
    let submitted = create(
        &app,
        &t.clerk,
        json!({ "guest": "bo", "nights": 1, "rate": 1, "status": "open", "vendor_id": far }),
    )
    .await;
    assert_eq!(submitted.status(), 422, "{}", submitted.text());
    let derived = create(&app, &t.clerk, booking("far")).await;
    assert_eq!(derived.status(), 422, "{}", derived.text());
    assert_eq!(
        derived.json()["error"]["fields"]["vendor_id"],
        submitted.json()["error"]["fields"]["vendor_id"]
    );
    let dry = app
        .post(format!("{API}/resources/bookings/dry-run"))
        .token(&t.clerk)
        .json(booking("far"))
        .await;
    assert_eq!(dry.status(), 422, "{}", dry.text());
    assert_eq!(
        dry.json()["error"]["fields"]["vendor_id"],
        submitted.json()["error"]["fields"]["vendor_id"]
    );
    assert_eq!(count(&app, "m38_bookings").await, 0);
}

// --- S15: action bodies and `Acting` --------------------------------------------------------------

#[laravel::test(app = app)]
async fn an_action_body_skips_the_hook_and_acting_runs_it(app: Application) {
    let (t, _, _) = seed(&app).await;
    let id = booked(&app, &t.admin, "ada").await;
    reset();
    let ran = app
        .post(format!("{API}/resources/bookings/actions/rename_guests"))
        .token(&t.admin)
        .json(json!({ "target_ids": [id] }))
        .await;
    assert_eq!(ran.status(), 200, "{}", ran.text());
    assert_eq!(stored(&app, id).await["guest"], "renamed");
    assert_eq!(runs(), 0);

    let rt = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let written = app
        .scope(async move || {
            rt.acting_as(Actor::human("user:admin").roles(["admin"]))
                .resource("bookings")
                .create(json!({ "guest": "acting", "nights": 3, "rate": 10, "status": "open" }))
                .await
        })
        .await
        .expect("written");
    assert_eq!(runs(), 1);
    let id = written.data["id"].as_i64().expect("an id");
    assert_eq!(stored(&app, id).await["total"], 30);
}

// --- `scoped_by` parents and the order of the checks ----------------------------------------------

/// A hook that changes a `scoped_by` parent checks the key it keeps, as a body that sends the
/// parent does: the dry run and the write both refuse it.
#[laravel::test(app = app)]
async fn a_hook_that_moves_a_scoped_by_parent_checks_the_kept_key(app: Application) {
    let (t, near, _) = seed(&app).await;
    let id = app
        .scope(async move || -> laravel::Result<i64> {
            common::insert_rows(
                "m38_bookings",
                vec![
                    Values::new()
                        .set("guest", "stay".to_owned())
                        .set("nights", 1_i64)
                        .set("rate", 1_i64)
                        .set("status", "open".to_owned())
                        .set("code", "n".to_owned())
                        .set("vendor_id", near),
                ],
            )
            .await?;
            Ok(laravel::db::table("m38_bookings")
                .filter(col("guest").eq("stay"))
                .value::<i64>("id")
                .await?
                .expect("the booking"))
        })
        .await
        .expect("a booking");
    for url in [
        format!("{API}/resources/region_bookings/records/{id}/dry-run"),
        format!("{API}/resources/region_bookings/records/{id}"),
    ] {
        let response = app.patch(&url).token(&t.admin).json(json!({ "guest": "move" })).await;
        assert_eq!(response.status(), 422, "{url}: {}", response.text());
        let vendor = response.json()["error"]["fields"]["vendor_id"].to_string();
        assert!(vendor.contains("No longer fits"), "{url}: {vendor}");
    }
    assert_eq!(stored(&app, id).await["code"], "n");
}

/// On the unlocked create, a submitted key the actor may not pick is refused before the hook runs.
#[laravel::test(app = app)]
async fn an_unlocked_create_checks_its_keys_before_the_hook(app: Application) {
    let (t, _, far) = seed(&app).await;
    reset();
    let response = app
        .post(format!("{API}/resources/notes"))
        .token(&t.admin)
        .json(json!({ "body": "hello", "vendor_id": far }))
        .await;
    assert_eq!(response.status(), 422, "{}", response.text());
    assert!(
        response.json()["error"]["fields"].get("vendor_id").is_some(),
        "{}",
        response.text()
    );
    assert_eq!(runs(), 0, "the hook ran on a refused key");
}
