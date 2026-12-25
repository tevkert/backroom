//! A column's `.tooltip(..)`: on the wire under its hints, trimmed, in the language catalog, and
//! refused at boot when blank or too long.

use crate::common;

use backroom::prelude::*;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;
use serde_json::Value;

const API: &str = "/api/admin/v2";

pub mod live {
    use backroom::prelude::*;
    use laravel::model::{BelongsTo, model};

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
            f.field(Supplier::country)
                .tooltip("  Where the supplier is registered  ")
                .truncate(3);
            f.computed("motto", (Supplier::name,), |(_,): (String,)| None::<String>)
                .tooltip(String::from("Made up from the name"));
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
            f.via("supplier_city", Product::supplier_id, Supplier::city)
                .tooltip("The supplier's city");
        }
    }
}

fn app() -> Application {
    common::configure_with(common::panel().discover(concat!(module_path!(), "::live"))).create()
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

#[laravel::test(app = app)]
async fn a_tooltip_is_on_the_wire_trimmed(app: Application) {
    let token = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let response = app.get(format!("{API}/schema")).token(&token).await;
    response.assert_ok();
    let schema: Value = response.json();
    let country = &field(&schema, "suppliers", "country")["x-admin"]["hints"];
    assert_eq!(country["tooltip"], "Where the supplier is registered", "{country}");
    assert_eq!(country["truncate"], 3, "it sits beside the other hints");
    assert_eq!(
        field(&schema, "suppliers", "motto")["x-admin"]["hints"]["tooltip"],
        "Made up from the name"
    );
    assert_eq!(
        field(&schema, "products", "supplier_city")["x-admin"]["hints"]["tooltip"],
        "The supplier's city"
    );
    let name = field(&schema, "suppliers", "name");
    assert!(name["x-admin"].get("hints").is_none(), "nothing declared: {name}");
}

#[laravel::test(app = app)]
async fn a_tooltip_is_in_the_catalog(app: Application) {
    use laravel::testing::MakesConsoleRequests;

    let exported = common::lang_export(&app, "de").await;
    // Translated, as far as the check can tell.
    let catalog: Value = serde_json::from_str(&exported.to_string().replace("\"\"", "\":count x\"")).expect("JSON");
    for text in [
        "Where the supplier is registered",
        "Made up from the name",
        "The supplier's city",
    ] {
        assert_eq!(catalog[text], ":count x", "{text}");
    }

    // A catalog that lacks one of them is incomplete; the exported one is complete.
    let checked = |catalog: &Value| {
        common::configure_with(
            common::panel()
                .discover(concat!(module_path!(), "::live"))
                .language("de")
                .translations(common::lang(&[("de.json", &catalog.to_string())])),
        )
        .create()
    };
    checked(&catalog)
        .command("backroom:lang:check de --strict")
        .await
        .assert_successful();
    let mut partial = catalog.clone();
    partial
        .as_object_mut()
        .expect("an object")
        .remove("The supplier's city");
    checked(&partial)
        .command("backroom:lang:check de --strict")
        .await
        .assert_exit_code(1);
}

// --- boot checks --------------------------------------------------------------------------------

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
                pub city: String,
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

case!(tip_blank, |f| {
    f.field(Product::name).tooltip("   ");
});
case!(tip_long, |f| {
    f.field(Product::name).tooltip("x".repeat(201));
});
case!(tip_computed, |f| {
    f.computed("shout", (Product::name,), |(name,): (String,)| name.to_uppercase())
        .tooltip("");
});
case!(tip_via, |f| {
    f.via("supplier_city", Product::supplier_id, Supplier::city)
        .tooltip("y".repeat(201));
});
case!(tip_fits, |f| {
    f.field(Product::name).tooltip(format!("  {}  ", "é".repeat(200)));
    f.via("supplier_city", Product::supplier_id, Supplier::city)
        .tooltip("Where it ships from");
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
    BackroomPanel::new("m72d-tooltip").admin_roles(["admin"])
}

macro_rules! here {
    ($case:ident) => {
        concat!(module_path!(), "::", stringify!($case))
    };
}

#[laravel::test]
async fn a_tooltip_takes_1_to_200_characters() {
    const MESSAGE: &str = "`.tooltip(..)` takes 1 to 200 characters (not counting surrounding spaces)";
    for (case, field) in [
        (here!(tip_blank), "name"),
        (here!(tip_long), "name"),
        (here!(tip_computed), "shout"),
        (here!(tip_via), "supplier_city"),
    ] {
        let error = boot_app(panel().discover(case))
            .create()
            .boot()
            .await
            .expect_err("booting should fail")
            .to_string();
        assert!(
            error.contains(&format!("field `{field}`: {MESSAGE}")),
            "{case}: {error}"
        );
    }
    boot_app(panel().discover(here!(tip_fits)))
        .create()
        .boot()
        .await
        .expect("boots");
}
