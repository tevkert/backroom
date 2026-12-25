//! Relation eligibility: one write
//! predicate for the picker and the write (`relatable_scope`, `scoped_by`), the options contract
//! (`purpose`, `id`, `with`, `key`), written and retained keys, the re-check
//! after every hook, a many field's `relatable_scope` (its options, its writes and an `@attach`
//! approval at apply time) and the manifest hints. The boot errors are in
//! `m28b_boot`.

use crate::common;

use backroom::prelude::*;
use laravel::db::{Values, col};
use laravel::model::{BelongsTo, BelongsToMany, model};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";
const INVALID: &str = "The selected record is invalid.";
const CONTROLLER: &str = "You can't change this here: it decides whether another field is used.";
const CHANGED: &str = "The database changed this field while saving, so nothing was saved.";

#[model(table = "m28b_countries")]
#[derive(Admin)]
pub struct Country {
    pub id: i64,
    pub name: String,
    pub archived: bool,
}

#[model(table = "m28b_cities")]
#[derive(Admin)]
pub struct City {
    pub id: i64,
    pub name: String,
    pub country_id: i64,
    /// The `scoped_by` child column is itself a belongs-to (the demo's cities): its key binds as
    /// the key it holds.
    #[belongs_to]
    pub country: BelongsTo<Country>,
}

#[model(table = "m28b_suppliers")]
#[derive(Admin)]
pub struct Supplier {
    pub id: i64,
    pub name: String,
    pub country: String,
    pub city: String,
    pub active: bool,
    pub secret: Option<String>,
}

#[model(table = "m28b_labels")]
#[derive(Admin)]
pub struct Label {
    pub id: i64,
    pub name: String,
    pub archived: bool,
}

#[model(table = "m28b_deliveries")]
#[derive(Admin)]
pub struct Delivery {
    pub id: i64,
    pub r#ref: String,
    pub country_id: Option<i64>,
    #[belongs_to]
    pub country: BelongsTo<Option<Country>>,
    pub city_id: Option<i64>,
    #[belongs_to]
    pub city: BelongsTo<Option<City>>,
    pub supplier_id: Option<i64>,
    #[belongs_to]
    pub supplier: BelongsTo<Option<Supplier>>,
    #[belongs_to_many(table = "m28b_delivery_label")]
    pub labels: BelongsToMany<Label>,
}

#[backroom::resource]
impl ModelResource for Country {
    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["dispatcher", "clerk"], Ops::READ)
            // Lists countries without opening one: no record links or peeks.
            .allow(["lister"], Ops::LIST)
    }
}

#[backroom::resource]
impl ModelResource for City {
    fn policy() -> Policy<Self> {
        Policy::admins().allow(["dispatcher", "clerk", "courier", "packer"], Ops::READ)
    }
}

#[backroom::resource]
impl ModelResource for Supplier {
    fn policy() -> Policy<Self> {
        // A dispatcher sees Dutch suppliers only.
        Policy::admins()
            .scope(["dispatcher"], Ops::READ, field(Supplier::country).eq("NL"))
            .allow(["clerk"], Ops::READ | Ops::CREATE)
            // Creates suppliers without listing them: no inline create (the SPA has no form).
            .allow(["stocker"], Ops::CREATE | Ops::GET)
    }
}

#[backroom::resource]
impl ModelResource for Label {
    fn fields(f: &mut Fields<Self>) {
        f.field(Label::id);
        f.field(Label::name);
        f.field(Label::archived);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["dispatcher", "clerk", "bot"], Ops::READ)
    }
}

#[backroom::resource]
impl ModelResource for Delivery {
    fn fields(f: &mut Fields<Self>) {
        f.field(Delivery::r#ref);
        f.field(Delivery::country_id);
        f.field(Delivery::city_id)
            .read_roles(["admin", "dispatcher"])
            .scoped_by(Delivery::country_id, City::country_id);
        f.field(Delivery::supplier_id)
            .relatable_scope(field(Supplier::active).eq(true))
            .create_inline();
        f.many(Delivery::labels)
            .write_roles(["admin", "dispatcher"])
            .relatable_scope(field(Label::archived).eq(false))
            .create_inline();
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["dispatcher", "clerk", "bot", "stocker"], Ops::READ | Ops::WRITE)
    }

    /// `swap`: the save hook points the supplier at the inactive one.
    async fn after_update(_ctx: &AdminContext, _before: &Self, after: &Self) -> backroom::Result<()> {
        if after.r#ref == "swap" {
            laravel::db::table("m28b_deliveries")
                .filter(col("id").eq(after.id))
                .update(Values::new().set("supplier_id", INACTIVE))
                .await?;
        }
        Ok(())
    }

    /// `rel-swap`: a label attached to it points the supplier at the inactive one.
    async fn after_attach(
        _ctx: &AdminContext,
        parent: &Self,
        _relation: &str,
        _keys: &[Value],
    ) -> backroom::Result<()> {
        if parent.r#ref == "rel-swap" {
            laravel::db::table("m28b_deliveries")
                .filter(col("id").eq(parent.id))
                .update(Values::new().set("supplier_id", INACTIVE))
                .await?;
        }
        Ok(())
    }
}

/// The same deliveries where a label waits for an admin's approval.
#[model(table = "m28b_deliveries")]
#[derive(Admin)]
pub struct HeldDelivery {
    pub id: i64,
    pub r#ref: String,
    #[belongs_to_many(table = "m28b_held_label", foreign_join_key = "delivery_id")]
    pub labels: BelongsToMany<Label>,
}

#[backroom::resource]
impl ModelResource for HeldDelivery {
    fn options(o: &mut Options<Self>) {
        o.slug("held_deliveries");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(HeldDelivery::id);
        f.field(HeldDelivery::r#ref);
        f.many(HeldDelivery::labels)
            .relatable_scope(field(Label::archived).eq(false))
            .approval(ApprovalRule::by(["admin"]));
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["bot"], Ops::READ | Ops::WRITE)
    }
}

/// The same deliveries, whose city and stops must be in a country that isn't archived: a
/// `relatable_scope` with a relation predicate. A courier can't read countries, so for
/// them nothing is eligible.
#[model(table = "m28b_deliveries")]
#[derive(Admin)]
pub struct RoutedDelivery {
    pub id: i64,
    pub r#ref: String,
    pub city_id: Option<i64>,
    #[belongs_to]
    pub city: BelongsTo<Option<City>>,
    #[belongs_to_many(table = "m28b_delivery_city", foreign_join_key = "delivery_id")]
    pub stops: BelongsToMany<City>,
}

#[backroom::resource]
impl ModelResource for RoutedDelivery {
    fn options(o: &mut Options<Self>) {
        o.slug("routed_deliveries");
    }

    fn fields(f: &mut Fields<Self>) {
        let open = || Clause::related(City::country_id, field(Country::archived).eq(false));
        f.field(RoutedDelivery::city_id).relatable_scope(open());
        f.many(RoutedDelivery::stops).relatable_scope(open());
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["courier"], Ops::READ | Ops::WRITE)
    }
}

/// The same deliveries, whose country only admins read: a packer writes the city, scoped by it.
#[model(table = "m28b_deliveries")]
#[derive(Admin)]
pub struct SealedDelivery {
    pub id: i64,
    pub r#ref: String,
    pub country_id: Option<i64>,
    pub city_id: Option<i64>,
    #[belongs_to]
    pub city: BelongsTo<Option<City>>,
}

#[backroom::resource]
impl ModelResource for SealedDelivery {
    fn options(o: &mut Options<Self>) {
        o.slug("sealed_deliveries");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(SealedDelivery::country_id).read_roles(["admin"]);
        f.field(SealedDelivery::city_id)
            .scoped_by(SealedDelivery::country_id, City::country_id);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["packer"], Ops::READ | Ops::WRITE)
    }
}

/// The cities again, whose country only admins read.
#[model(table = "m28b_cities")]
#[derive(Admin)]
pub struct PrivateCity {
    pub id: i64,
    pub name: String,
    pub country_id: i64,
}

#[backroom::resource]
impl ModelResource for PrivateCity {
    fn options(o: &mut Options<Self>) {
        o.slug("private_cities");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(PrivateCity::country_id).read_roles(["admin"]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["scout"], Ops::READ)
    }
}

/// The deliveries again, whose city is scoped by a country column of the city a scout can't read.
#[model(table = "m28b_deliveries")]
#[derive(Admin)]
pub struct ScoutDelivery {
    pub id: i64,
    pub r#ref: String,
    pub country_id: Option<i64>,
    pub city_id: Option<i64>,
    #[belongs_to]
    pub city: BelongsTo<Option<PrivateCity>>,
}

#[backroom::resource]
impl ModelResource for ScoutDelivery {
    fn options(o: &mut Options<Self>) {
        o.slug("scout_deliveries");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(ScoutDelivery::city_id)
            .scoped_by(ScoutDelivery::country_id, PrivateCity::country_id);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["scout"], Ops::READ | Ops::WRITE)
    }
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

const NL: i64 = 1;
const DE: i64 = 2;
const BE: i64 = 3;
const AMSTERDAM: i64 = 1;
const ROTTERDAM: i64 = 2;
const BERLIN: i64 = 3;
/// Active and Dutch.
const ACTIVE: i64 = 1;
const INACTIVE: i64 = 2;
/// Active and German: outside a dispatcher's scope.
const FOREIGN: i64 = 3;
const FRESH: i64 = 1;
const ARCHIVED: i64 = 2;
/// NL, Amsterdam, the active supplier.
const FULL: i64 = 1;
/// NL with no city.
const CITYLESS: i64 = 2;

async fn seed(app: &Application) {
    app.scope(async || {
        let insert = |table: &'static str, rows: Vec<Values>| common::insert_rows(table, rows);
        insert(
            "m28b_countries",
            [(NL, "NL"), (DE, "DE"), (BE, "BE")]
                .into_iter()
                .map(|(id, name)| Values::new().set("id", id).set("name", name.to_owned()))
                .collect(),
        )
        .await?;
        insert(
            "m28b_cities",
            [
                (AMSTERDAM, "Amsterdam", NL),
                (ROTTERDAM, "Rotterdam", NL),
                (BERLIN, "Berlin", DE),
            ]
            .into_iter()
            .map(|(id, name, country)| {
                Values::new()
                    .set("id", id)
                    .set("name", name.to_owned())
                    .set("country_id", country)
            })
            .collect(),
        )
        .await?;
        insert(
            "m28b_suppliers",
            [
                (ACTIVE, "Acme", "NL", true),
                (INACTIVE, "Dormant", "NL", false),
                (FOREIGN, "Bauer", "DE", true),
            ]
            .into_iter()
            .map(|(id, name, country, active)| {
                Values::new()
                    .set("id", id)
                    .set("name", name.to_owned())
                    .set("country", country.to_owned())
                    .set("city", "x".to_owned())
                    .set("active", active)
            })
            .collect(),
        )
        .await?;
        insert(
            "m28b_labels",
            [(FRESH, "fresh", false), (ARCHIVED, "old", true)]
                .into_iter()
                .map(|(id, name, archived)| {
                    Values::new()
                        .set("id", id)
                        .set("name", name.to_owned())
                        .set("archived", archived)
                })
                .collect(),
        )
        .await?;
        insert(
            "m28b_deliveries",
            vec![
                Values::new()
                    .set("id", FULL)
                    .set("ref", "full".to_owned())
                    .set("country_id", NL)
                    .set("city_id", AMSTERDAM)
                    .set("supplier_id", ACTIVE),
                Values::new()
                    .set("id", CITYLESS)
                    .set("ref", "cityless".to_owned())
                    .set("country_id", NL)
                    .set("city_id", None::<i64>)
                    .set("supplier_id", None::<i64>),
            ],
        )
        .await
    })
    .await
    .expect("seed");
}

async fn token(app: &Application, id: &str, roles: &[&str]) -> String {
    common::token(app, id, ActorKind::Human, roles).await
}

async fn patch(app: &Application, token: &str, id: i64, body: Value) -> TestResponse {
    app.patch(format!("{API}/resources/deliveries/records/{id}"))
        .token(token)
        .json(body)
        .await
}

async fn create(app: &Application, token: &str, body: Value) -> TestResponse {
    app.post(format!("{API}/resources/deliveries"))
        .token(token)
        .json(body)
        .await
}

async fn options(app: &Application, token: &str, query: &str) -> TestResponse {
    app.get(format!("{API}/resources/deliveries/options?{query}"))
        .token(token)
        .await
}

/// The option values of a reply.
fn values(response: &TestResponse) -> Vec<Value> {
    response.assert_ok();
    response.json()["data"]
        .as_array()
        .expect("options")
        .iter()
        .map(|option| option["value"].clone())
        .collect()
}

fn fields(response: &TestResponse) -> Value {
    response.json()["error"]["fields"].clone()
}

fn untraced(response: &TestResponse) -> (u16, Value) {
    let mut body = response.json();
    if let Some(error) = body.get_mut("error").and_then(Value::as_object_mut) {
        error.remove("trace_id");
    }
    (response.status().as_u16(), body)
}

async fn stored(app: &Application, id: i64, column: &'static str) -> Option<i64> {
    app.scope(async move || {
        let rows = laravel::db::table("m28b_deliveries")
            .select([column])
            .filter(col("id").eq(id))
            .into_query()
            .select()
            .await?;
        Ok::<_, laravel::Error>(match rows.first() {
            Some(row) => row.try_get::<Option<i64>>(0)?,
            None => None,
        })
    })
    .await
    .expect("stored")
}

async fn links(app: &Application, delivery: i64) -> i64 {
    common::count_sql(
        app,
        format!("SELECT COUNT(*) FROM m28b_delivery_label WHERE delivery_id = {delivery}"),
    )
    .await
}

// --- One predicate for the picker and the write ---------------------------------------------------

/// The picker lists exactly what the write accepts: active suppliers in the actor's scope, and the
/// cities of the controller's country; a `null` controller gives none.
#[laravel::test(app = app)]
async fn the_write_picker_lists_the_eligible_set(app: Application) {
    seed(&app).await;
    let admin = token(&app, "user:admin", &["admin"]).await;
    let dispatcher = token(&app, "user:dispatcher", &["dispatcher"]).await;
    assert_eq!(
        values(&options(&app, &admin, "field=supplier_id&purpose=create").await),
        [json!(ACTIVE), json!(FOREIGN)]
    );
    assert_eq!(
        values(&options(&app, &dispatcher, "field=supplier_id&purpose=create").await),
        [json!(ACTIVE)],
        "the dispatcher's supplier scope"
    );
    // Display options stay the unscoped display list.
    assert_eq!(values(&options(&app, &admin, "field=supplier_id").await).len(), 3);
    assert_eq!(
        values(&options(&app, &admin, "field=city_id&purpose=create&with%5Bcountry_id%5D=1").await),
        [json!(AMSTERDAM), json!(ROTTERDAM)]
    );
    assert_eq!(
        values(
            &options(
                &app,
                &admin,
                &format!("field=city_id&purpose=set&id={FULL}&with%5Bcountry_id%5D=2")
            )
            .await
        ),
        [json!(BERLIN)]
    );
    assert!(values(&options(&app, &admin, "field=city_id&purpose=create&with%5Bcountry_id%5D=").await).is_empty());
    assert!(values(&options(&app, &admin, "field=city_id&purpose=create&with%5Bcountry_id%5D=3").await).is_empty());
    // The exact-key probe answers that one option or nothing, under the same predicate.
    assert_eq!(
        values(&options(&app, &admin, &format!("field=supplier_id&purpose=create&key={ACTIVE}")).await),
        [json!(ACTIVE)]
    );
    assert!(
        values(
            &options(
                &app,
                &admin,
                &format!("field=supplier_id&purpose=create&key={INACTIVE}")
            )
            .await
        )
        .is_empty()
    );
    // An undeclared belongs-to answers the probe by the target's `Get` scope (its write check).
    assert_eq!(
        values(&options(&app, &admin, &format!("field=country_id&purpose=create&key={BE}")).await),
        [json!(BE)]
    );
    options(&app, &admin, "field=country_id&purpose=create")
        .await
        .assert_status(422);
}

/// A wrong combination is `422` naming the argument; a source row outside `Get ∩ Update`
/// is `404`.
#[laravel::test(app = app)]
async fn wrong_options_arguments_are_refused(app: Application) {
    seed(&app).await;
    let admin = token(&app, "user:admin", &["admin"]).await;
    for (query, argument) in [
        (
            "field=city_id&purpose=create&with%5Bcountry_id%5D=abc",
            "with[country_id]",
        ),
        ("field=city_id&purpose=set&with%5Bcountry_id%5D=1", "id"),
        ("field=city_id&purpose=create&id=1&with%5Bcountry_id%5D=1", "id"),
        ("field=city_id&purpose=create", "with"),
        (
            "field=city_id&purpose=create&with%5Bcountry_id%5D=1&with%5Bref%5D=x",
            "with",
        ),
        ("field=supplier_id&purpose=create&key=1&q=Ac", "key"),
        ("field=supplier_id&key=1", "key"),
        ("field=supplier_id&id=1", "id"),
        // An undeclared belongs-to's key probe takes the same arguments: no `with`, an `id` only
        // with `set`.
        ("field=country_id&purpose=create&key=1&with%5Bref%5D=x", "with"),
        ("field=country_id&purpose=create&key=1&id=1", "id"),
        ("field=country_id&purpose=set&key=1", "id"),
    ] {
        let response = options(&app, &admin, query).await;
        response.assert_status(422);
        assert!(
            fields(&response).get(argument).is_some(),
            "{query}: {}",
            response.text()
        );
    }
    options(&app, &admin, "field=city_id&purpose=set&id=99&with%5Bcountry_id%5D=1")
        .await
        .assert_status(404);
}

/// A written key outside the predicate is one `422`, whether the target is hidden, out of
/// the scope clause or mismatched with the controller.
#[laravel::test(app = app)]
async fn a_written_key_outside_the_predicate_is_one_422(app: Application) {
    seed(&app).await;
    let admin = token(&app, "user:admin", &["admin"]).await;
    let dispatcher = token(&app, "user:dispatcher", &["dispatcher"]).await;
    let mut replies = Vec::new();
    for (token, body) in [
        (&dispatcher, json!({ "supplier_id": FOREIGN })),
        (&admin, json!({ "supplier_id": INACTIVE })),
        (&admin, json!({ "city_id": BERLIN })),
    ] {
        let response = patch(&app, token, FULL, body.clone()).await;
        response.assert_status(422);
        let name = body
            .as_object()
            .and_then(|body| body.keys().next())
            .cloned()
            .expect("a key");
        assert_eq!(fields(&response), json!({ name: [INVALID] }), "{body}");
        replies.push(response);
    }
    assert_eq!(stored(&app, FULL, "supplier_id").await, Some(ACTIVE));
    patch(
        &app,
        &dispatcher,
        CITYLESS,
        json!({ "supplier_id": ACTIVE, "city_id": ROTTERDAM }),
    )
    .await
    .assert_ok();
    // On create too, with the controller from the body.
    let response = create(
        &app,
        &admin,
        json!({ "ref": "n", "country_id": DE, "city_id": AMSTERDAM }),
    )
    .await;
    response.assert_status(422);
    assert_eq!(fields(&response), json!({ "city_id": [INVALID] }));
    create(&app, &admin, json!({ "ref": "n", "country_id": DE, "city_id": BERLIN }))
        .await
        .assert_status(201);
}

// --- Retained keys --------------------------------------------------------------------------------

/// Changing the parent while keeping a key the actor can't read is `403` naming only the
/// sent field, the same whether the kept key is `NULL` or set.
#[laravel::test(app = app)]
async fn a_retained_key_needs_its_reads_whatever_it_holds(app: Application) {
    seed(&app).await;
    let clerk = token(&app, "user:clerk", &["clerk"]).await;
    let set = patch(&app, &clerk, FULL, json!({ "country_id": DE })).await;
    let empty = patch(&app, &clerk, CITYLESS, json!({ "country_id": DE })).await;
    assert_eq!(set.status().as_u16(), 403, "{}", set.text());
    assert_eq!(fields(&set), json!({ "country_id": [CONTROLLER] }));
    assert_eq!(untraced(&set), untraced(&empty));
    assert_eq!(stored(&app, FULL, "country_id").await, Some(NL));
    // A body that leaves the parent alone isn't affected.
    patch(&app, &clerk, FULL, json!({ "ref": "renamed" })).await.assert_ok();
}

/// A readable retained key that no longer fits the new parent is `422` on the key; a
/// retained `NULL`, or a new key sent with the parent, passes.
#[laravel::test(app = app)]
async fn a_retained_key_must_fit_the_new_parent(app: Application) {
    seed(&app).await;
    let admin = token(&app, "user:admin", &["admin"]).await;
    let response = patch(&app, &admin, FULL, json!({ "country_id": DE })).await;
    response.assert_status(422);
    assert_eq!(
        fields(&response),
        json!({ "city_id": ["No longer fits Country; choose another."] })
    );
    patch(&app, &admin, CITYLESS, json!({ "country_id": DE }))
        .await
        .assert_ok();
    patch(&app, &admin, FULL, json!({ "country_id": DE, "city_id": BERLIN }))
        .await
        .assert_ok();
    assert_eq!(stored(&app, FULL, "city_id").await, Some(BERLIN));
}

// --- After every hook -----------------------------------------------------------------------------

/// A save hook, or a relation hook on a relation-only write, that moves a declared key out of
/// eligibility rolls back with `422 rule.changed_while_saving`.
#[laravel::test(app = app)]
async fn a_hook_that_moves_a_key_out_of_eligibility_rolls_back(app: Application) {
    seed(&app).await;
    let admin = token(&app, "user:admin", &["admin"]).await;
    let response = patch(&app, &admin, FULL, json!({ "ref": "swap" })).await;
    response.assert_status(422);
    assert_eq!(fields(&response), json!({ "supplier_id": [CHANGED] }));
    assert_eq!(stored(&app, FULL, "supplier_id").await, Some(ACTIVE));
    patch(&app, &admin, FULL, json!({ "ref": "rel-swap" }))
        .await
        .assert_ok();
    let response = patch(&app, &admin, FULL, json!({ "labels": { "add": [FRESH] } })).await;
    response.assert_status(422);
    assert_eq!(fields(&response), json!({ "supplier_id": [CHANGED] }));
    assert_eq!(links(&app, FULL).await, 0, "the link rolled back");
}

// --- many fields ----------------------------------------------------------------------------------

/// A many field's `relatable_scope` joins its eligible set: its write options and its writes.
#[laravel::test(app = app)]
async fn a_many_fields_scope_narrows_its_options_and_writes(app: Application) {
    seed(&app).await;
    let admin = token(&app, "user:admin", &["admin"]).await;
    assert_eq!(
        values(&options(&app, &admin, "field=labels&purpose=attach").await),
        [json!(FRESH)]
    );
    assert_eq!(
        values(&options(&app, &admin, "field=labels").await).len(),
        2,
        "display lists both"
    );
    assert!(values(&options(&app, &admin, &format!("field=labels&purpose=set&key={ARCHIVED}")).await).is_empty());
    let response = patch(&app, &admin, CITYLESS, json!({ "labels": { "add": [ARCHIVED] } })).await;
    response.assert_status(422);
    assert_eq!(links(&app, CITYLESS).await, 0);
    patch(&app, &admin, CITYLESS, json!({ "labels": { "add": [FRESH] } }))
        .await
        .assert_ok();
    assert_eq!(links(&app, CITYLESS).await, 1);
}

/// An `@attach` approval re-plans the eligible set at apply time, so a frozen key that left
/// the scope between the request and the approval is refused.
#[laravel::test(app = app)]
async fn an_attach_approval_rechecks_the_scope_at_apply(app: Application) {
    seed(&app).await;
    let admin = token(&app, "user:admin", &["admin"]).await;
    let bot = common::token(&app, "agent:bot", ActorKind::Agent, &["bot"]).await;
    let requested = app
        .post(format!("{API}/resources/held_deliveries/actions/%40attach.labels"))
        .token(&bot)
        .json(json!({ "target_ids": [CITYLESS.to_string()], "input": { "ids": [FRESH] } }))
        .await;
    assert_eq!(requested.status().as_u16(), 202, "{}", requested.text());
    let approval = requested.json()["approval_id"].as_str().expect("approval").to_owned();
    app.scope(async || {
        laravel::db::table("m28b_labels")
            .filter(col("id").eq(FRESH))
            .update(Values::new().set("archived", true))
            .await
    })
    .await
    .expect("archive");
    let decided = app
        .post(format!("{API}/approvals/{approval}/approve"))
        .token(&admin)
        .json(json!({ "reason": "ok" }))
        .await;
    decided.assert_status(403);
    assert_eq!(decided.json()["error"]["message"], "This request can no longer run.");
    let held = common::count_sql(&app, "SELECT COUNT(*) FROM m28b_held_label".to_owned()).await;
    assert_eq!(held, 0, "nothing attached");
}

// --- published ------------------------------------------------------------------------------------

/// The manifest publishes `x-admin.picker` on declared belongs-to fields, and `create_inline` only
/// to an actor who may create the target.
#[laravel::test(app = app)]
async fn the_picker_and_inline_create_are_published(app: Application) {
    seed(&app).await;
    let field = |schema: &Value, name: &str| {
        schema["resources"]
            .as_array()
            .and_then(|resources| resources.iter().find(|resource| resource["slug"] == "deliveries"))
            .and_then(|resource| resource["fields"].as_array())
            .and_then(|fields| fields.iter().find(|field| field["x-admin"]["name"] == name))
            .cloned()
            .unwrap_or_else(|| panic!("{name}"))
    };
    let admin = token(&app, "user:admin", &["admin"]).await;
    let schema = app.get(format!("{API}/schema")).token(&admin).await.json();
    assert_eq!(
        field(&schema, "city_id")["x-admin"]["picker"],
        json!({ "purpose": "write", "with": ["country_id"] })
    );
    assert_eq!(
        field(&schema, "supplier_id")["x-admin"]["picker"],
        json!({ "purpose": "write", "with": [] })
    );
    assert!(field(&schema, "country_id")["x-admin"].get("picker").is_none());
    assert_eq!(field(&schema, "supplier_id")["x-admin"]["create_inline"], true);
    // A many field names its target (the dialog's form) beside its own `create_inline`.
    assert_eq!(field(&schema, "labels")["x-admin"]["create_inline"], true);
    assert_eq!(field(&schema, "labels")["x-admin"]["many"]["target"], "labels");
    let dispatcher = token(&app, "user:dispatcher", &["dispatcher"]).await;
    let schema = app.get(format!("{API}/schema")).token(&dispatcher).await.json();
    assert!(
        field(&schema, "supplier_id")["x-admin"].get("create_inline").is_none(),
        "the dispatcher can't create suppliers"
    );
    // Whether the viewer may open a record of a resource (links and peeks need it).
    let can_get = |schema: &Value| {
        schema["resources"]
            .as_array()
            .and_then(|resources| resources.iter().find(|resource| resource["slug"] == "countries"))
            .map(|resource| resource["abilities"]["get"].clone())
    };
    assert_eq!(can_get(&schema), Some(json!(true)));
    let lister = token(&app, "user:lister", &["lister"]).await;
    let schema = app.get(format!("{API}/schema")).token(&lister).await.json();
    assert_eq!(can_get(&schema), Some(json!(false)));
    let stocker = token(&app, "user:stocker", &["stocker"]).await;
    let schema = app.get(format!("{API}/schema")).token(&stocker).await.json();
    assert!(
        field(&schema, "supplier_id")["x-admin"].get("create_inline").is_none(),
        "the stocker can't list suppliers"
    );
}

/// MCP and the CLI take the same contract: MCP's `{slug}_options` with `with` and `key`.
#[laravel::test(app = app)]
async fn mcp_options_take_the_write_arguments(app: Application) {
    seed(&app).await;
    let bot = token(&app, "user:mcp", &["admin"]).await;
    let bot_agent = common::agent_of(&app, &bot).await;
    let result = common::mcp_call(
        &app,
        &bot_agent,
        "deliveries_options",
        json!({ "field": "city_id", "purpose": "create", "with": { "country_id": NL } }),
    )
    .await;
    let options: Vec<Value> = result["structuredContent"]["data"]
        .as_array()
        .or_else(|| result["data"].as_array())
        .cloned()
        .unwrap_or_else(|| panic!("{result}"))
        .into_iter()
        .map(|option| option["value"].clone())
        .collect();
    assert_eq!(options, [json!(AMSTERDAM), json!(ROTTERDAM)]);
}

// --- Relation predicates in `relatable_scope` -------------------------------------------------------

/// A `relatable_scope` with a relation predicate narrows a belongs-to field's and a many field's
/// options and writes, planned for the viewer; one who can't read through it has nothing eligible.
#[laravel::test(app = app)]
async fn a_relatable_scope_reads_through_a_relation(app: Application) {
    seed(&app).await;
    app.scope(async || {
        laravel::db::table("m28b_countries")
            .filter(col("id").eq(DE))
            .update(Values::new().set("archived", true))
            .await
    })
    .await
    .expect("archived");
    let admin = token(&app, "user:admin", &["admin"]).await;
    let courier = token(&app, "user:courier", &["courier"]).await;
    let routed = async |token: &str, query: &str| {
        app.get(format!("{API}/resources/routed_deliveries/options?{query}"))
            .token(token)
            .await
    };
    let mut cities = values(&routed(&admin, "field=city_id&purpose=create").await);
    cities.sort_by_key(|value| value.as_i64());
    assert_eq!(cities, [json!(AMSTERDAM), json!(ROTTERDAM)]);
    let mut stops = values(&routed(&admin, "field=stops&purpose=attach").await);
    stops.sort_by_key(|value| value.as_i64());
    assert_eq!(stops, [json!(AMSTERDAM), json!(ROTTERDAM)]);

    let write = async |token: &str, body: Value| {
        app.patch(format!("{API}/resources/routed_deliveries/records/{CITYLESS}"))
            .token(token)
            .json(body)
            .await
    };
    write(&admin, json!({ "city_id": BERLIN })).await.assert_status(422);
    write(&admin, json!({ "city_id": AMSTERDAM })).await.assert_ok();
    write(&admin, json!({ "stops": { "add": [BERLIN] } }))
        .await
        .assert_status(422);
    write(&admin, json!({ "stops": { "add": [ROTTERDAM] } }))
        .await
        .assert_ok();

    // The courier can't read countries: the predicate has no plan for them.
    routed(&courier, "field=city_id&purpose=set&id=2")
        .await
        .assert_status(403);
    let response = write(&courier, json!({ "city_id": ROTTERDAM })).await;
    response.assert_status(422);
    assert_eq!(stored(&app, CITYLESS, "city_id").await, Some(AMSTERDAM));
}

/// The other way round: a body that sends a scoped key and not its parent is checked against
/// the stored parent, so it needs that parent's read; otherwise one `403` naming only the key,
/// whether the key fits or not. The picker isn't published to them.
#[laravel::test(app = app)]
async fn a_scoped_key_sent_alone_needs_its_parents_read(app: Application) {
    seed(&app).await;
    let packer = token(&app, "user:packer", &["packer"]).await;
    let admin = token(&app, "user:admin", &["admin"]).await;
    let write = async |token: &str, city: i64| {
        app.patch(format!("{API}/resources/sealed_deliveries/records/{FULL}"))
            .token(token)
            .json(json!({ "city_id": city }))
            .await
    };
    let fits = write(&packer, ROTTERDAM).await;
    let misfits = write(&packer, BERLIN).await;
    assert_eq!(untraced(&fits), untraced(&misfits));
    fits.assert_status(403);
    let named: Vec<String> = fits.json()["error"]["fields"]
        .as_object()
        .map(|fields| fields.keys().cloned().collect())
        .unwrap_or_default();
    assert_eq!(named, ["city_id"], "{}", fits.json());
    write(&admin, BERLIN).await.assert_status(422);
    write(&admin, ROTTERDAM).await.assert_ok();

    let schema = app.get(format!("{API}/schema")).token(&packer).await.json();
    let city = schema["resources"]
        .as_array()
        .and_then(|resources| resources.iter().find(|res| res["slug"] == "sealed_deliveries"))
        .and_then(|res| res["fields"].as_array())
        .and_then(|fields| fields.iter().find(|field| field["x-admin"]["name"] == "city_id"))
        .cloned()
        .expect("city_id");
    assert!(city["x-admin"].get("picker").is_none(), "{city}");
    // The options say no before reading the arguments.
    app.get(format!(
        "{API}/resources/sealed_deliveries/options?field=city_id&purpose=create&with[nope]=1"
    ))
    .token(&packer)
    .await
    .assert_status(403);
}

/// A `scoped_by` child column the actor can't read is no scope they may use: neither the options
/// nor a write tells which cities lie in which country, and the manifest offers no picker.
#[laravel::test(app = app)]
async fn a_hidden_scoped_by_child_column_is_no_oracle(app: Application) {
    seed(&app).await;
    let scout = token(&app, "user:scout", &["scout"]).await;
    let admin = token(&app, "user:admin", &["admin"]).await;
    let ask = async |token: &str, country: i64| {
        app.get(format!(
            "{API}/resources/scout_deliveries/options?field=city_id&purpose=create&with%5Bcountry_id%5D={country}"
        ))
        .token(token)
        .await
    };
    let dutch = ask(&scout, NL).await;
    let german = ask(&scout, DE).await;
    assert_eq!(untraced(&dutch), untraced(&german));
    dutch.assert_status(403);
    // An admin reads the column, so the scope applies.
    assert_eq!(values(&ask(&admin, NL).await), [json!(AMSTERDAM), json!(ROTTERDAM)]);

    let write = async |city: i64| {
        app.patch(format!("{API}/resources/scout_deliveries/records/{FULL}"))
            .token(&scout)
            .json(json!({ "city_id": city }))
            .await
    };
    let fits = write(ROTTERDAM).await;
    let misfits = write(BERLIN).await;
    assert_eq!(untraced(&fits), untraced(&misfits));
    assert_eq!(stored(&app, FULL, "city_id").await, Some(AMSTERDAM));

    let schema = app.get(format!("{API}/schema")).token(&scout).await.json();
    let city = schema["resources"]
        .as_array()
        .and_then(|resources| resources.iter().find(|res| res["slug"] == "scout_deliveries"))
        .and_then(|res| res["fields"].as_array())
        .and_then(|fields| fields.iter().find(|field| field["x-admin"]["name"] == "city_id"))
        .cloned()
        .expect("city_id");
    assert!(city["x-admin"].get("picker").is_none(), "{city}");
}

/// The options contract names its missing pieces: no `field` is a `422` on `field`, `write` (the
/// manifest's `picker.purpose`) is `create` or `set`, and a bare `with` applies its scope.
#[laravel::test(app = app)]
async fn the_options_contract_reads_the_manifests_words(app: Application) {
    seed(&app).await;
    let admin = token(&app, "user:admin", &["admin"]).await;
    let response = options(&app, &admin, "").await;
    response.assert_status(422);
    assert!(fields(&response).get("field").is_some(), "{}", response.text());
    let written = options(&app, &admin, "field=city_id&purpose=write&with%5Bcountry_id%5D=1").await;
    assert_eq!(values(&written), [json!(AMSTERDAM), json!(ROTTERDAM)]);
    let bare = options(&app, &admin, "field=city_id&with%5Bcountry_id%5D=2").await;
    assert_eq!(values(&bare), [json!(BERLIN)]);
    let set = options(
        &app,
        &admin,
        &format!("field=city_id&purpose=write&id={FULL}&with%5Bcountry_id%5D=1"),
    )
    .await;
    assert_eq!(values(&set), [json!(AMSTERDAM), json!(ROTTERDAM)]);
    let unknown = options(&app, &admin, "field=city_id&purpose=nope").await;
    unknown.assert_status(422);
    assert!(fields(&unknown).get("purpose").is_some(), "{}", unknown.text());
}
