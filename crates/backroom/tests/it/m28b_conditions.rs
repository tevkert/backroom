//! Conditional writes: `readonly_when`
//! decided by the stored row (a controller flipped in the same PATCH included), `required_when`
//! on create, on a controller change and on a touched field (legacy rows stay editable), the
//! authority rule with no value oracle, the controller-changed check after every hook path (a model `Hooks`
//! field hook, the save hook and a relation hook on a relation-only write), and what the
//! schema and MCP publish. The boot errors are in `m28b_boot`.

use crate::common;

use backroom::prelude::*;
use laravel::db::{Values, col};
use laravel::model::{BelongsToMany, Changes, Hooks, model};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";
const READ_ONLY: &str = "Read-only while Status is one of: Shipped, Delivered.";
const REQUIRED: &str = "This field is required.";
const CHANGED: &str = "The database changed this field while saving, so nothing was saved.";
const CONTROLLER: &str = "You can't change this here: it decides whether another field is used.";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema, laravel::Enum)]
#[serde(rename_all = "snake_case")]
pub enum ShipmentStatus {
    #[schemars(title = "Pending")]
    Pending,
    #[schemars(title = "Shipped")]
    Shipped,
    #[schemars(title = "Delivered")]
    Delivered,
}

#[model(table = "m28b_tags")]
#[derive(Admin)]
pub struct Tag {
    pub id: i64,
    pub slug: String,
}

#[backroom::resource]
impl ModelResource for Tag {}

/// A shipment: the shipping note is read-only once shipped or delivered, the tracking number is
/// required once shipped, and the signature is used when signed and required once delivered.
#[model(table = "m28b_shipments", hooks)]
#[derive(Admin)]
pub struct Shipment {
    pub id: i64,
    pub title: String,
    pub tenant_id: i64,
    pub status: ShipmentStatus,
    pub signed: bool,
    pub shipping_note: Option<String>,
    pub tracking: Option<String>,
    pub signature: Option<String>,
    #[belongs_to_many(table = "m28b_shipment_tag")]
    pub tags: BelongsToMany<Tag>,
}

/// The field hook: a shipment titled `field-note` rewrites its shipping note in the store write.
impl Hooks for Shipment {
    async fn updating(&mut self, _changes: &Changes<Self>) -> laravel::Result<()> {
        if self.title == "field-note" {
            self.shipping_note = Some("rewritten".to_owned());
        }
        Ok(())
    }
}

#[backroom::resource]
impl ModelResource for Shipment {
    fn fields(f: &mut Fields<Self>) {
        f.field(Shipment::title);
        f.field(Shipment::tenant_id).default(1);
        f.field(Shipment::status).default(ShipmentStatus::Pending);
        f.field(Shipment::signed).default(false);
        f.field(Shipment::shipping_note)
            .readonly_when(field(Shipment::status).is_in([ShipmentStatus::Shipped, ShipmentStatus::Delivered]));
        f.field(Shipment::tracking)
            .required_when(field(Shipment::status).eq(ShipmentStatus::Shipped));
        f.field(Shipment::signature)
            .visible_when(field(Shipment::signed).eq(true))
            .required_when(field(Shipment::status).eq(ShipmentStatus::Delivered));
        f.many(Shipment::tags);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }

    /// `user:blind*` writes but never reads; `user:scoped*` reads tenant 1 and writes anywhere.
    async fn access(ctx: &AdminContext, op: Op, decided: Access) -> Result<Access, BackroomError> {
        let id = ctx.actor.id.clone();
        let reading = matches!(op, Op::Get | Op::List);
        if id.starts_with("user:blind") {
            return Ok(if reading { Access::Deny } else { Access::Allow });
        }
        if id.starts_with("user:scoped") {
            return Ok(if reading {
                Access::Scope(FilterExpr::eq("tenant_id", 1_i64))
            } else {
                Access::Allow
            });
        }
        Ok(decided)
    }

    /// The save hook, keyed by the title it writes: `save-note` rewrites the shipping note,
    /// `save-clear` clears the tracking number, `save-status` flips the status controller.
    async fn after_update(_ctx: &AdminContext, _before: &Self, after: &Self) -> backroom::Result<()> {
        let row = || laravel::db::table("m28b_shipments").filter(col("id").eq(after.id));
        match after.title.as_str() {
            "save-note" => {
                row()
                    .update(Values::new().set("shipping_note", "rewritten".to_owned()))
                    .await?;
            }
            "save-clear" => {
                row().update(Values::new().set("tracking", None::<String>)).await?;
            }
            "save-status" => {
                row().update(Values::new().set("status", "pending".to_owned())).await?;
            }
            _ => {}
        }
        Ok(())
    }

    /// The relation hook: a tag attached to `rel-note` rewrites its shipping note.
    async fn after_attach(
        _ctx: &AdminContext,
        parent: &Self,
        _relation: &str,
        _keys: &[Value],
    ) -> backroom::Result<()> {
        if parent.title == "rel-note" {
            laravel::db::table("m28b_shipments")
                .filter(col("id").eq(parent.id))
                .update(Values::new().set("shipping_note", "rewritten".to_owned()))
                .await?;
        }
        Ok(())
    }
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

/// The seeded shipments, by id: tenant, status, shipping note, tracking.
const PENDING: i64 = 1;
const SHIPPED: i64 = 2;
/// Shipped before the rule: no tracking number.
const LEGACY: i64 = 3;
const DELIVERED: i64 = 4;
/// Tenant 2: shipped with tracking, and shipped without.
const AWAY_SET: i64 = 5;
const AWAY_EMPTY: i64 = 6;

/// Seeds the shipments and two tags; returns an admin's token.
async fn setup(app: &Application) -> String {
    app.scope(async || {
        let rows = [
            (PENDING, 1_i64, "pending", Some("fragile"), None),
            (SHIPPED, 1, "shipped", Some("packed"), Some("T-1")),
            (LEGACY, 1, "shipped", Some("packed"), None),
            (DELIVERED, 1, "delivered", Some("left at door"), Some("T-2")),
            (AWAY_SET, 2, "shipped", Some("packed"), Some("T-3")),
            (AWAY_EMPTY, 2, "shipped", Some("packed"), None),
        ]
        .into_iter()
        .map(
            |(id, tenant, status, note, tracking): (i64, i64, &str, Option<&str>, Option<&str>)| {
                Values::new()
                    .set("id", id)
                    .set("title", format!("s{id}"))
                    .set("tenant_id", tenant)
                    .set("status", status.to_owned())
                    .set("signed", false)
                    .set("shipping_note", note.map(str::to_owned))
                    .set("tracking", tracking.map(str::to_owned))
            },
        )
        .collect();
        common::insert_rows("m28b_shipments", rows).await?;
        common::insert_rows(
            "m28b_tags",
            vec![
                Values::new().set("id", 1_i64).set("slug", "one".to_owned()),
                Values::new().set("id", 2_i64).set("slug", "two".to_owned()),
            ],
        )
        .await
    })
    .await
    .expect("seed");
    common::token(app, "user:admin", ActorKind::Human, &["admin"]).await
}

async fn patch(app: &Application, token: &str, id: i64, body: Value) -> TestResponse {
    app.patch(format!("{API}/resources/shipments/records/{id}"))
        .token(token)
        .json(body)
        .await
}

async fn create(app: &Application, token: &str, body: Value) -> TestResponse {
    app.post(format!("{API}/resources/shipments"))
        .token(token)
        .json(body)
        .await
}

/// One shipment as stored: title, status, shipping note, tracking, signature.
async fn stored(app: &Application, id: i64) -> Value {
    app.scope(async move || {
        let rows = laravel::db::table("m28b_shipments")
            .select(["title", "status", "shipping_note", "tracking", "signature"])
            .filter(col("id").eq(id))
            .into_query()
            .select()
            .await?;
        let Some(row) = rows.first() else {
            return Ok::<_, laravel::Error>(Value::Null);
        };
        Ok(json!({
            "title": row.try_get::<String>(0)?,
            "status": row.try_get::<String>(1)?,
            "shipping_note": row.try_get::<Option<String>>(2)?,
            "tracking": row.try_get::<Option<String>>(3)?,
            "signature": row.try_get::<Option<String>>(4)?,
        }))
    })
    .await
    .expect("stored row")
}

async fn links(app: &Application, shipment: i64) -> i64 {
    common::count_sql(
        app,
        format!("SELECT COUNT(*) FROM m28b_shipment_tag WHERE shipment_id = {shipment}"),
    )
    .await
}

fn fields(response: &TestResponse) -> Value {
    response.json()["error"]["fields"].clone()
}

/// A response with its trace id taken out, for byte-identical comparisons.
fn untraced(response: &TestResponse) -> (u16, Value) {
    let mut body = response.json();
    if let Some(error) = body.get_mut("error").and_then(Value::as_object_mut) {
        error.remove("trace_id");
    }
    (response.status().as_u16(), body)
}

fn assert_server_error(response: &TestResponse) {
    response.assert_status(500);
    let error = &response.json()["error"];
    assert_eq!(error["message"], "Server error.", "{}", response.text());
    assert!(error.get("fields").is_none(), "{}", response.text());
}

// --- `readonly_when` ------------------------------------------------------------------------------

/// While the stored row holds the clause, a changed value is `422`; the stored value sent
/// back passes, and so do other fields.
#[laravel::test(app = app)]
async fn a_read_only_field_cant_change_while_the_stored_row_holds(app: Application) {
    let admin = setup(&app).await;
    let response = patch(&app, &admin, SHIPPED, json!({ "shipping_note": "rewrapped" })).await;
    response.assert_status(422);
    assert_eq!(fields(&response), json!({ "shipping_note": [READ_ONLY] }));
    assert_eq!(stored(&app, SHIPPED).await["shipping_note"], "packed");
    // Forms send the stored value back unchanged.
    patch(
        &app,
        &admin,
        SHIPPED,
        json!({ "shipping_note": "packed", "title": "renamed" }),
    )
    .await
    .assert_ok();
    assert_eq!(stored(&app, SHIPPED).await["title"], "renamed");
    // While the clause doesn't hold, it is an ordinary field.
    patch(&app, &admin, PENDING, json!({ "shipping_note": "very fragile" }))
        .await
        .assert_ok();
    assert_eq!(stored(&app, PENDING).await["shipping_note"], "very fragile");
}

/// Row 18, the design's named case: a PATCH can't flip the controller and edit the dependent in
/// one request; the stored row decides. Shipping a pending order and setting its note in one PATCH
/// passes, since the stored row is pending.
#[laravel::test(app = app)]
async fn the_stored_row_decides_a_controller_flip_in_the_same_patch(app: Application) {
    let admin = setup(&app).await;
    let response = patch(
        &app,
        &admin,
        SHIPPED,
        json!({ "status": "pending", "shipping_note": "rewrapped" }),
    )
    .await;
    response.assert_status(422);
    assert_eq!(fields(&response), json!({ "shipping_note": [READ_ONLY] }));
    assert_eq!(stored(&app, SHIPPED).await["status"], "shipped");
    patch(
        &app,
        &admin,
        PENDING,
        json!({ "status": "shipped", "tracking": "T-9", "shipping_note": "sealed" }),
    )
    .await
    .assert_ok();
    let row = stored(&app, PENDING).await;
    assert_eq!(
        (&row["status"], &row["shipping_note"]),
        (&json!("shipped"), &json!("sealed"))
    );
}

/// Row 18 on create: while the clause holds on the new row, only the field's default goes in.
#[laravel::test(app = app)]
async fn a_create_takes_only_the_default_while_the_clause_holds(app: Application) {
    let admin = setup(&app).await;
    let response = create(
        &app,
        &admin,
        json!({ "title": "new", "status": "shipped", "tracking": "T-7", "shipping_note": "sealed" }),
    )
    .await;
    response.assert_status(422);
    assert_eq!(fields(&response), json!({ "shipping_note": [READ_ONLY] }));
    create(
        &app,
        &admin,
        json!({ "title": "new", "status": "shipped", "tracking": "T-7", "shipping_note": null }),
    )
    .await
    .assert_status(201);
    create(&app, &admin, json!({ "title": "new", "shipping_note": "sealed" }))
        .await
        .assert_status(201);
}

// --- Authority, no oracle -------------------------------------------------------------------------

/// Row 19, the design's named case: an actor who can't read the controllers gets the same `403`
/// for a read-only field whether the stored row holds the clause or not, naming only what it sent.
#[laravel::test(app = app)]
async fn a_read_only_field_needs_its_controllers_read_whatever_they_hold(app: Application) {
    let _ = setup(&app).await;
    let blind = common::token(&app, "user:blind", ActorKind::Human, &["admin"]).await;
    let held = patch(&app, &blind, SHIPPED, json!({ "shipping_note": "x" })).await;
    let free = patch(&app, &blind, PENDING, json!({ "shipping_note": "x" })).await;
    held.assert_status(403);
    assert_eq!(fields(&held), json!({ "shipping_note": [CONTROLLER] }));
    assert_eq!(untraced(&held), untraced(&free));
    // Even with every controller in the body.
    let both = patch(
        &app,
        &blind,
        PENDING,
        json!({ "status": "pending", "shipping_note": "x" }),
    )
    .await;
    both.assert_status(403);
    assert_eq!(
        fields(&both),
        json!({ "shipping_note": [CONTROLLER], "status": [CONTROLLER] })
    );
    assert_eq!(stored(&app, PENDING).await["shipping_note"], "fragile");
    // A write that touches no condition is unaffected.
    patch(&app, &blind, PENDING, json!({ "title": "renamed" }))
        .await
        .assert_ok();
}

/// Rows 19 and 20 outside `Get`: a row the actor can't read answers `404`, the same for an empty
/// or a set dependent; a row it reads takes the write.
#[laravel::test(app = app)]
async fn condition_writes_outside_get_answer_404_alike(app: Application) {
    let _ = setup(&app).await;
    let scoped = common::token(&app, "user:scoped", ActorKind::Human, &["admin"]).await;
    for body in [
        json!({ "status": "delivered" }),
        json!({ "tracking": "T-8" }),
        json!({ "shipping_note": "x" }),
    ] {
        let set = patch(&app, &scoped, AWAY_SET, body.clone()).await;
        let empty = patch(&app, &scoped, AWAY_EMPTY, body.clone()).await;
        set.assert_status(404);
        assert_eq!(untraced(&set), untraced(&empty), "{body}");
    }
    patch(&app, &scoped, SHIPPED, json!({ "tracking": "T-8" }))
        .await
        .assert_ok();
}

/// Touching a `required_when` field or a controller of it without the reads is the same
/// `403` whether the retained dependent is empty or set, naming only the sent fields.
#[laravel::test(app = app)]
async fn a_required_dependent_cant_be_probed_through_its_controller(app: Application) {
    let _ = setup(&app).await;
    let blind = common::token(&app, "user:blind", ActorKind::Human, &["admin"]).await;
    // `LEGACY` has no tracking number and `SHIPPED` has one; both are shipped.
    let empty = patch(&app, &blind, LEGACY, json!({ "status": "shipped" })).await;
    let set = patch(&app, &blind, SHIPPED, json!({ "status": "shipped" })).await;
    empty.assert_status(403);
    assert_eq!(fields(&empty), json!({ "status": [CONTROLLER] }));
    assert_eq!(untraced(&empty), untraced(&set));
    let empty = patch(&app, &blind, LEGACY, json!({ "tracking": "T-8" })).await;
    let set = patch(&app, &blind, SHIPPED, json!({ "tracking": "T-8" })).await;
    empty.assert_status(403);
    assert_eq!(fields(&empty), json!({ "tracking": [CONTROLLER] }));
    assert_eq!(untraced(&empty), untraced(&set));
}

// --- `required_when` ------------------------------------------------------------------------------

/// A required dependent left empty while the clause holds on the effective row is `422`,
/// on create, on a controller change, and on a touched field (`""` counts as empty).
#[laravel::test(app = app)]
async fn a_required_dependent_needs_a_value_when_triggered(app: Application) {
    let admin = setup(&app).await;
    let response = create(&app, &admin, json!({ "title": "new", "status": "shipped" })).await;
    response.assert_status(422);
    assert_eq!(fields(&response), json!({ "tracking": [REQUIRED] }));
    let response = patch(&app, &admin, PENDING, json!({ "status": "shipped" })).await;
    response.assert_status(422);
    assert_eq!(fields(&response), json!({ "tracking": [REQUIRED] }));
    assert_eq!(stored(&app, PENDING).await["status"], "pending");
    let response = patch(&app, &admin, SHIPPED, json!({ "tracking": "" })).await;
    response.assert_status(422);
    assert_eq!(fields(&response), json!({ "tracking": [REQUIRED] }));
    patch(&app, &admin, PENDING, json!({ "status": "shipped", "tracking": "T-9" }))
        .await
        .assert_ok();
    // Leaving the clause drops the requirement.
    patch(&app, &admin, SHIPPED, json!({ "status": "pending", "tracking": null }))
        .await
        .assert_ok();
}

/// Row 21, legacy rows: a row saved before the rule stays editable on unrelated fields, and
/// sending its unchanged controller doesn't trigger the rule.
#[laravel::test(app = app)]
async fn a_legacy_row_stays_editable(app: Application) {
    let admin = setup(&app).await;
    patch(&app, &admin, LEGACY, json!({ "title": "renamed" }))
        .await
        .assert_ok();
    patch(&app, &admin, LEGACY, json!({ "status": "shipped", "title": "again" }))
        .await
        .assert_ok();
    assert_eq!(stored(&app, LEGACY).await["tracking"], Value::Null);
}

/// Row 21 with `visible_when`: the signature is required once delivered only while it is used.
#[laravel::test(app = app)]
async fn a_required_dependent_with_visible_when_needs_both(app: Application) {
    let admin = setup(&app).await;
    patch(&app, &admin, SHIPPED, json!({ "status": "delivered" }))
        .await
        .assert_ok();
    let response = patch(&app, &admin, SHIPPED, json!({ "signed": true, "signature": null })).await;
    response.assert_status(422);
    assert_eq!(fields(&response), json!({ "signature": [REQUIRED] }));
    patch(&app, &admin, SHIPPED, json!({ "signed": true, "signature": "J. Doe" }))
        .await
        .assert_ok();
    assert_eq!(stored(&app, SHIPPED).await["signature"], "J. Doe");
}

// --- The controller-changed check after every hook ------------------------------------------------

/// Row 23, the field hook: a model hook that rewrites a protected read-only dependent in the store
/// write rolls back with `422` keyed on it, whether the body sent it unchanged or omitted it.
#[laravel::test(app = app)]
async fn a_field_hook_that_rewrites_a_read_only_dependent_rolls_back(app: Application) {
    let admin = setup(&app).await;
    for body in [
        json!({ "title": "field-note" }),
        json!({ "title": "field-note", "shipping_note": "packed" }),
    ] {
        let response = patch(&app, &admin, SHIPPED, body.clone()).await;
        response.assert_status(422);
        assert_eq!(fields(&response), json!({ "shipping_note": [CHANGED] }), "{body}");
        let row = stored(&app, SHIPPED).await;
        assert_eq!((&row["title"], &row["shipping_note"]), (&json!("s2"), &json!("packed")));
    }
    // While the clause doesn't hold, the hook's change commits.
    patch(&app, &admin, PENDING, json!({ "title": "field-note" }))
        .await
        .assert_ok();
    assert_eq!(stored(&app, PENDING).await["shipping_note"], "rewritten");
}

/// Row 23, the save hook: rewriting a read-only dependent or clearing a required dependent the
/// request found set rolls back with `422`; flipping a controller is an internal error.
#[laravel::test(app = app)]
async fn a_save_hook_that_undoes_a_condition_rolls_back(app: Application) {
    let admin = setup(&app).await;
    let response = patch(&app, &admin, SHIPPED, json!({ "title": "save-note" })).await;
    response.assert_status(422);
    assert_eq!(fields(&response), json!({ "shipping_note": [CHANGED] }));
    let response = patch(
        &app,
        &admin,
        SHIPPED,
        json!({ "title": "save-clear", "tracking": "T-4" }),
    )
    .await;
    response.assert_status(422);
    assert_eq!(fields(&response), json!({ "tracking": [CHANGED] }));
    assert_server_error(&patch(&app, &admin, SHIPPED, json!({ "title": "save-status" })).await);
    let row = stored(&app, SHIPPED).await;
    assert_eq!(
        row,
        json!({ "title": "s2", "status": "shipped", "shipping_note": "packed", "tracking": "T-1", "signature": null })
    );
    // A legacy empty dependent the request didn't trigger isn't checked.
    patch(&app, &admin, LEGACY, json!({ "title": "save-clear" }))
        .await
        .assert_ok();
}

/// Row 23, the relation hook on a relation-only write: a hook that rewrites a read-only dependent
/// rolls back the write and its links.
#[laravel::test(app = app)]
async fn a_relation_hook_on_a_relation_only_write_rolls_back(app: Application) {
    let admin = setup(&app).await;
    patch(&app, &admin, SHIPPED, json!({ "title": "rel-note" }))
        .await
        .assert_ok();
    let response = patch(&app, &admin, SHIPPED, json!({ "tags": { "add": [1] } })).await;
    response.assert_status(422);
    assert_eq!(fields(&response), json!({ "shipping_note": [CHANGED] }));
    assert_eq!(links(&app, SHIPPED).await, 0, "the links rolled back");
    assert_eq!(stored(&app, SHIPPED).await["shipping_note"], "packed");
    // Without the clause, the same write commits.
    patch(&app, &admin, PENDING, json!({ "title": "rel-note" }))
        .await
        .assert_ok();
    patch(&app, &admin, PENDING, json!({ "tags": { "add": [1] } }))
        .await
        .assert_ok();
    assert_eq!(links(&app, PENDING).await, 1);
}

// --- published ------------------------------------------------------------------------------------

/// The schema publishes both clauses under `x-admin` and keeps the field out of `required`;
/// descriptions carry the sentences, on the schema and in MCP's tools.
#[laravel::test(app = app)]
async fn the_write_conditions_are_published(app: Application) {
    let admin = setup(&app).await;
    let schema = app.get(format!("{API}/schema")).token(&admin).await.json();
    let shipments = schema["resources"]
        .as_array()
        .and_then(|resources| resources.iter().find(|resource| resource["slug"] == "shipments"))
        .cloned()
        .expect("shipments");
    let field = |name: &str| {
        shipments["fields"]
            .as_array()
            .and_then(|fields| fields.iter().find(|field| field["x-admin"]["name"] == name))
            .cloned()
            .unwrap_or_else(|| panic!("{name}"))
    };
    let note = field("shipping_note");
    assert_eq!(
        note["x-admin"]["readonly_when"],
        json!({ "op": "in", "col": "status", "vals": ["shipped", "delivered"] })
    );
    assert_eq!(note["description"], READ_ONLY);
    let tracking = field("tracking");
    assert_eq!(
        tracking["x-admin"]["required_when"],
        json!({ "op": "eq", "col": "status", "val": "shipped" })
    );
    assert_eq!(tracking["x-admin"]["required"], false);
    assert_eq!(tracking["description"], "Required when Status is Shipped.");
    assert_eq!(
        field("signature")["description"],
        "Only used when Signed is Yes. Required when Status is Delivered."
    );
    let bot = common::token(&app, "agent:bot", ActorKind::Agent, &["admin"]).await;
    let tools = common::mcp_tools(&app, &bot).await;
    let create = tools
        .iter()
        .find(|tool| tool["name"] == "shipments_create")
        .expect("shipments_create");
    let input = &create["inputSchema"];
    assert_eq!(
        input["properties"]["tracking"]["description"],
        "Required when Status is Shipped."
    );
    assert!(
        !input["required"]
            .as_array()
            .is_some_and(|required| required.contains(&json!("tracking"))),
        "{input}"
    );
}

#[laravel::test(app = app)]
async fn condition_gates_treat_equal_and_changed_submissions_alike(app: Application) {
    let _ = setup(&app).await;
    for (actor, id, code) in [("user:blind-pair", SHIPPED, 403), ("user:scoped-pair", AWAY_SET, 404)] {
        let token = common::token(&app, actor, ActorKind::Human, &["admin"]).await;
        for suffix in ["/dry-run", ""] {
            for (field, same, other) in [
                ("shipping_note", "packed", "changed"),
                ("status", "shipped", "delivered"),
            ] {
                let send = |value: &str| {
                    app.patch(format!("{API}/resources/shipments/records/{id}{suffix}"))
                        .token(&token)
                        .json(json!({(field):value}))
                };
                let equal = send(same).await;
                let changed = send(other).await;
                equal.assert_status(code);
                assert_eq!(untraced(&equal), untraced(&changed));
            }
        }
        let row = stored(&app, id).await;
        assert_eq!(row["shipping_note"], "packed");
        assert_eq!(row["status"], "shipped");
    }
}
