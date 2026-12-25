//! DX polish, second batch: a boolean's `.labels(..)` and `.badge(..)`, a display's
//! `.empty_label(..)` (on columns, computed and via fields), and the panel's `default_policy` for
//! model resources that don't write `fn policy()`.

use crate::common;

use backroom::prelude::*;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

/// Suppliers inherit the panel's policy; products keep their own `human_admins()`, tags shut
/// everyone out, and orders (a derived model, no resource file) inherit too.
pub mod fx {
    use backroom::prelude::*;
    use laravel::model::{BelongsTo, model};

    pub const MODULE: &str = module_path!();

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

    #[backroom::resource]
    impl ModelResource for Supplier {
        fn fields(f: &mut Fields<Self>) {
            f.field(Supplier::active)
                .labels([(true, "Visible"), (false, "Hidden")])
                .badge([(true, Tone::Positive), (false, Tone::Neutral)]);
            f.field(Supplier::secret).empty_label("  Unknown  ");
            f.computed("motto", (Supplier::name,), |(_,): (String,)| None::<String>)
                .empty_label("No motto");
        }
    }

    #[model(table = "m28b_products")]
    #[derive(Admin)]
    pub struct Product {
        pub id: i64,
        pub name: String,
        pub supplier_id: Option<i64>,
        #[belongs_to]
        pub supplier: BelongsTo<Option<Supplier>>,
    }

    #[backroom::resource]
    impl ModelResource for Product {
        fn fields(f: &mut Fields<Self>) {
            f.via("supplier_name", Product::supplier_id, Supplier::name)
                .empty_label("No supplier");
        }

        fn policy() -> Policy<Self> {
            Policy::human_admins()
        }
    }

    #[model(table = "m28b_tags")]
    #[derive(Admin)]
    pub struct Tag {
        pub id: i64,
        pub slug: String,
    }

    #[backroom::resource]
    impl ModelResource for Tag {
        fn policy() -> Policy<Self> {
            Policy::deny_all()
        }
    }

    #[model(table = "m28b_orders")]
    #[derive(Admin)]
    pub struct Order {
        pub id: i64,
        pub r#ref: String,
        pub product_id: Option<i64>,
        #[belongs_to]
        pub product: BelongsTo<Option<Product>>,
    }
}

/// Viewers read everything that doesn't say otherwise.
fn default_policy() -> Policy<()> {
    Policy::human_admins().allow(["viewer"], Ops::READ)
}

fn app() -> Application {
    common::configure_with(common::panel().discover(fx::MODULE).default_policy(default_policy())).create()
}

fn plain_app() -> Application {
    common::configure_with(common::panel().discover(fx::MODULE)).create()
}

async fn admin(app: &Application) -> String {
    common::token(app, "user:admin", ActorKind::Human, &["admin"]).await
}

async fn viewer(app: &Application) -> String {
    common::token(app, "user:viewer", ActorKind::Human, &["viewer"]).await
}

async fn list_status(app: &Application, token: &str, slug: &str) -> u16 {
    app.get(format!("{API}/resources/{slug}"))
        .token(token)
        .await
        .status()
        .as_u16()
}

fn field<'a>(schema: &'a Value, slug: &str, name: &str) -> &'a Value {
    let resource = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == slug)
        .unwrap_or_else(|| panic!("no resource {slug}"));
    resource["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["x-admin"]["name"] == name)
        .unwrap_or_else(|| panic!("no field {name} on {slug}"))
}

// --- the panel's default policy -------------------------------------------------------------------

#[laravel::test(app = app)]
async fn resources_without_a_policy_take_the_panels_default(app: Application) {
    let admin = admin(&app).await;
    let viewer = viewer(&app).await;
    // A resource file without `fn policy()`, and a derived model.
    for slug in ["suppliers", "orders"] {
        assert_eq!(list_status(&app, &admin, slug).await, 200, "admin, {slug}");
        assert_eq!(list_status(&app, &viewer, slug).await, 200, "viewer, {slug}");
    }
    // The default lets viewers read, not write.
    let create = app
        .post(format!("{API}/resources/suppliers"))
        .token(&viewer)
        .json(json!({ "name": "Acme", "country": "FR", "city": "Paris", "active": true }))
        .await;
    create.assert_status(403);
    let created = app
        .post(format!("{API}/resources/suppliers"))
        .token(&admin)
        .json(json!({ "name": "Acme", "country": "FR", "city": "Paris", "active": true }))
        .await;
    created.assert_status(201);
    assert_eq!(
        created.json()["data"]["active"],
        json!(true),
        "labels never change the value"
    );
}

#[laravel::test(app = app)]
async fn a_resources_own_policy_wins_over_the_panels_default(app: Application) {
    let admin = admin(&app).await;
    let viewer = viewer(&app).await;
    // `fn policy() { Policy::human_admins() }`: still admin-only.
    assert_eq!(list_status(&app, &admin, "products").await, 200);
    assert_eq!(list_status(&app, &viewer, "products").await, 403);
    // `Policy::deny_all()`: nobody, admins included.
    assert_eq!(list_status(&app, &admin, "tags").await, 403);
    assert_eq!(list_status(&app, &viewer, "tags").await, 403);
    // Hand-written resources decide in `access`, whatever the default says.
    assert_eq!(list_status(&app, &viewer, "articles").await, 403);
}

#[laravel::test(app = plain_app)]
async fn without_a_default_policy_only_human_admins_get_in(app: Application) {
    let admin = admin(&app).await;
    let viewer = viewer(&app).await;
    for slug in ["suppliers", "orders", "products"] {
        assert_eq!(list_status(&app, &admin, slug).await, 200, "admin, {slug}");
        assert_eq!(list_status(&app, &viewer, slug).await, 403, "viewer, {slug}");
    }
}

// --- boolean labels and badges, empty labels: the wire and the catalog --------------------------

#[laravel::test(app = app)]
async fn boolean_labels_and_empty_labels_are_on_the_wire(app: Application) {
    let token = admin(&app).await;
    let response = app.get(format!("{API}/schema")).token(&token).await;
    response.assert_ok();
    let schema: Value = response.json();

    let active = field(&schema, "suppliers", "active");
    assert_eq!(
        active["oneOf"],
        json!([{ "const": true, "title": "Visible" }, { "const": false, "title": "Hidden" }]),
        "{active}"
    );
    assert_eq!(
        active["x-admin"]["display"],
        json!({ "type": "badge", "tones": [[true, "positive"], [false, "neutral"]] })
    );
    assert_eq!(
        field(&schema, "suppliers", "secret")["x-admin"]["hints"],
        json!({ "empty_label": "Unknown" }),
        "trimmed"
    );
    assert_eq!(
        field(&schema, "suppliers", "motto")["x-admin"]["hints"]["empty_label"],
        "No motto"
    );
    assert_eq!(
        field(&schema, "products", "supplier_name")["x-admin"]["hints"]["empty_label"],
        "No supplier"
    );
    // Nothing declared, nothing on the wire.
    let name = field(&schema, "suppliers", "name");
    assert!(name["x-admin"].get("hints").is_none(), "{name}");
    let plain = field(&schema, "orders", "ref");
    assert!(plain.get("oneOf").is_none(), "{plain}");
}

#[laravel::test(app = app)]
async fn boolean_labels_and_empty_labels_are_in_the_catalog(app: Application) {
    let texts = common::lang_export(&app, "de").await;
    for text in ["Visible", "Hidden", "Unknown", "No motto", "No supplier"] {
        assert_eq!(texts[text], "", "{text}: {texts}");
    }
}

// --- boot checks ------------------------------------------------------------------------------------

/// A supplier resource whose `fields` are the case's, alone in its module.
macro_rules! case {
    ($module:ident, |$f:ident| $fields:block) => {
        mod $module {
            #[allow(unused_imports)]
            use backroom::prelude::*;
            use laravel::model::{BelongsTo, model};

            #[model(table = "m28b_suppliers")]
            #[derive(Admin)]
            pub struct Supplier {
                pub id: i64,
                pub name: String,
                pub active: bool,
                pub secret: Option<String>,
            }

            #[model(table = "m28b_products")]
            #[derive(Admin)]
            pub struct Product {
                pub id: i64,
                pub name: String,
                pub supplier_id: Option<i64>,
                #[belongs_to]
                pub supplier: BelongsTo<Option<Supplier>>,
            }

            #[backroom::resource]
            impl ModelResource for Product {
                #[allow(unused_variables)]
                fn fields($f: &mut Fields<Self>) $fields
            }
        }
    };
}

case!(empty_blank, |f| {
    f.field(Product::name).empty_label("   ");
});
case!(empty_long, |f| {
    f.field(Product::name).empty_label("x".repeat(41));
});
case!(empty_computed, |f| {
    f.computed("shout", (Product::name,), |(name,): (String,)| name.to_uppercase())
        .empty_label("");
});
case!(empty_via, |f| {
    f.via("supplier_name", Product::supplier_id, Supplier::name)
        .empty_label("y".repeat(41));
});
case!(empty_fits, |f| {
    f.field(Product::name).empty_label(format!("  {}  ", "é".repeat(40)));
    f.via("supplier_name", Product::supplier_id, Supplier::name)
        .empty_label("Nobody");
});
case!(badge_twice, |f| {
    f.via("supplier_active", Product::supplier_id, Supplier::active)
        .badge([(true, Tone::Positive), (true, Tone::Critical)]);
});
case!(badge_text_key, |f| {
    f.via("supplier_active", Product::supplier_id, Supplier::active)
        .badge([("yes", Tone::Positive)]);
});
case!(badge_bool, |f| {
    f.via("supplier_active", Product::supplier_id, Supplier::active)
        .badge([(true, Tone::Positive), (false, Tone::Critical)]);
});

fn boot_app(panel: BackroomPanel) -> ApplicationBuilder {
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel);
        })
}

fn panel() -> BackroomPanel {
    BackroomPanel::new("dx-batch2").admin_roles(["admin"])
}

async fn refused(panel: BackroomPanel) -> String {
    boot_app(panel)
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

async fn boots(panel: BackroomPanel) {
    boot_app(panel).create().boot().await.expect("boots");
}

macro_rules! here {
    ($case:ident) => {
        concat!(module_path!(), "::", stringify!($case))
    };
}

#[laravel::test]
async fn an_empty_label_takes_1_to_40_characters() {
    const MESSAGE: &str = "`.empty_label(..)` takes 1 to 40 characters (not counting surrounding spaces)";
    for (case, field) in [
        (here!(empty_blank), "name"),
        (here!(empty_long), "name"),
        (here!(empty_computed), "shout"),
        (here!(empty_via), "supplier_name"),
    ] {
        let error = refused(panel().discover(case)).await;
        assert!(
            error.contains(&format!("field `{field}`: {MESSAGE}")),
            "{case}: {error}"
        );
    }
    boots(panel().discover(here!(empty_fits))).await;
}

#[laravel::test]
async fn default_policy_static_scope_unknown_column_is_a_boot_error() {
    let error = refused(
        panel()
            .default_policy(Policy::human_admins().scope(
                ["viewer"],
                Ops::READ,
                Clause::from_expr(FilterExpr::eq("no_such_col", "x")),
            ))
            .discover(here!(empty_fits)),
    )
    .await;
    assert!(
        error.contains("policy: `no_such_col` isn't a field of this resource"),
        "{error}"
    );
}

#[test]
fn hand_written_empty_label_is_trimmed_when_serialized() {
    let mut field = FieldDef::new("owner", FieldType::String).nullable();
    field.hints.empty_label = Some("  Guest  ".to_owned());
    let schema = field.json_schema();
    assert_eq!(schema["x-admin"]["hints"]["empty_label"], "Guest");
}

#[laravel::test]
async fn a_boolean_badge_names_true_and_false_once_each() {
    const MESSAGE: &str = "field `supplier_active`: a boolean's badge tones name `true` and `false`, each at most once";
    for case in [here!(badge_twice), here!(badge_text_key)] {
        let error = refused(panel().discover(case)).await;
        assert!(error.contains(MESSAGE), "{case}: {error}");
    }
    boots(panel().discover(here!(badge_bool))).await;
}

#[laravel::test]
async fn a_broken_default_policy_is_a_boot_error() {
    let broken = Policy::<()>::none().scope(["viewer"], Ops::READ, Clause::all());
    let error = refused(panel().default_policy(broken)).await;
    assert!(
        error.contains("default_policy: a bare `Clause::all()` can't be a policy scope"),
        "{error}"
    );
    boots(panel().default_policy(default_policy())).await;
}
