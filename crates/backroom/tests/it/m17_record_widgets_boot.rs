//! The record widget boot errors (and a file column in a widget's
//! `reads(..)`). Each test switches one declaration on (a thread-local read by the resource file;
//! each test runs on its own current-thread runtime) and asserts boot's message.

use std::cell::Cell;

use backroom::prelude::*;
use laravel::foundation::ApplicationBuilder;
use laravel::model::model;
use laravel::testing::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Case {
    Valid,
    DuplicateId,
    RemovedColumn,
    RedactedColumn,
    ComputedColumn,
    FileColumn,
    SpanOverFour,
    NoRoles,
    FileRead,
}

thread_local! {
    static CASE: Cell<Case> = const { Cell::new(Case::Valid) };
}

fn case() -> Case {
    CASE.get()
}

#[model(table = "m17_products")]
#[derive(Admin)]
pub struct Product {
    pub id: i64,
    pub name: String,
    pub status: String,
    pub image: Option<String>,
    pub manual: Option<String>,
    pub sheet: String,
}

#[backroom::resource]
impl ModelResource for Product {
    fn fields(f: &mut Fields<Self>) {
        f.field(Product::image).image().disk("public").public();
        f.field(Product::manual).file(Accept::PDF);
        f.field(Product::sheet).file(Accept::PDF);
        match case() {
            Case::RemovedColumn => f.remove(Product::status),
            Case::RedactedColumn => {
                f.field(Product::status).redact();
            }
            Case::ComputedColumn => {
                f.computed("shout", (Product::name,), |(name,): (String,)| name.to_uppercase());
            }
            _ => {}
        }
    }

    fn options(o: &mut Options<Self>) {
        o.widget(status_card);
        match case() {
            Case::DuplicateId => {
                o.widget(also_status);
            }
            Case::SpanOverFour => {
                o.widget(too_wide);
            }
            Case::FileColumn => {
                o.widget(picture);
            }
            Case::NoRoles => {
                o.widget(Nobody);
            }
            Case::ComputedColumn => {
                o.widget(Shouted);
            }
            _ => {}
        }
    }
}

#[model(table = "m17_suppliers")]
#[derive(Admin)]
pub struct Supplier {
    pub id: i64,
    pub name: String,
    pub contract: Option<String>,
}

#[backroom::resource]
impl ModelResource for Supplier {
    fn fields(f: &mut Fields<Self>) {
        f.field(Supplier::contract).file(Accept::PDF);
    }
}

#[backroom::widget(record(Product::status), roles("admin"))]
pub async fn status_card(_: &AdminContext, _: Picked<'_, Product>, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(1))
}

#[backroom::widget(record(Product::name), id = "status-card", roles("admin"))]
pub async fn also_status(_: &AdminContext, _: Picked<'_, Product>, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(1))
}

#[backroom::widget(record(Product::name), roles("admin"), size(5, 1))]
pub async fn too_wide(_: &AdminContext, _: Picked<'_, Product>, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(1))
}

#[backroom::widget(record(Product::image), roles("admin"))]
pub async fn picture(_: &AdminContext, _: Picked<'_, Product>, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(1))
}

/// A hand-written record widget nobody may see.
pub struct Nobody;

impl RecordWidget for Nobody {
    type Model = Product;

    fn id(&self) -> &'static str {
        "nobody"
    }
    fn title(&self) -> &'static str {
        "Nobody"
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &[]
    }
    fn record(&self) -> Vec<&'static str> {
        vec!["name"]
    }
    fn shape(&self) -> Shape {
        Shape::Value
    }
    fn resolve<'a>(
        &'a self,
        _: &'a AdminContext,
        _: Picked<'a, Product>,
        _: &'a WidgetQuery,
    ) -> BoxFuture<'a, backroom::Result<WidgetData>> {
        Box::pin(async { Ok(ValueCard::count(0).into_widget_data()) })
    }
}

/// A hand-written record widget reading a computed field.
pub struct Shouted;

impl RecordWidget for Shouted {
    type Model = Product;

    fn id(&self) -> &'static str {
        "shouted"
    }
    fn title(&self) -> &'static str {
        "Shouted"
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin"]
    }
    fn record(&self) -> Vec<&'static str> {
        vec!["shout"]
    }
    fn shape(&self) -> Shape {
        Shape::Value
    }
    fn resolve<'a>(
        &'a self,
        _: &'a AdminContext,
        _: Picked<'a, Product>,
        _: &'a WidgetQuery,
    ) -> BoxFuture<'a, backroom::Result<WidgetData>> {
        Box::pin(async { Ok(ValueCard::count(0).into_widget_data()) })
    }
}

/// A dashboard widget reading a file column.
#[backroom::widget(roles("admin"), reads(Supplier::contract))]
pub async fn contracts(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(0))
}

fn panel() -> BackroomPanel {
    let panel = BackroomPanel::new("m17")
        .admin_roles(["admin"])
        .discover(module_path!());
    if case() == Case::FileRead {
        panel.widget(contracts)
    } else {
        panel
    }
}

fn application(panel: BackroomPanel) -> ApplicationBuilder {
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel);
        })
}

async fn boot_error(case: Case) -> String {
    CASE.set(case);
    application(panel())
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

fn assert_message(error: &str, expected: &str) {
    assert!(error.contains(expected), "expected `{expected}` in: {error}");
}

#[laravel::test]
async fn a_valid_record_widget_boots() {
    CASE.set(Case::Valid);
    application(panel()).create().boot().await.expect("boots");
}

#[laravel::test]
async fn ids_are_unique_per_resource() {
    assert_message(
        &boot_error(Case::DuplicateId).await,
        "record widget `products.status-card`: the id is used twice on the resource",
    );
}

#[laravel::test]
async fn record_columns_are_readable_fields() {
    assert_message(
        &boot_error(Case::RemovedColumn).await,
        "record widget `products.status-card`: `record(..)` names `status`, which isn't a field of the resource",
    );
    assert_message(
        &boot_error(Case::RedactedColumn).await,
        "record widget `products.status-card`: `record(..)` names `status`, which is write-only, redacted or computed",
    );
    assert_message(
        &boot_error(Case::ComputedColumn).await,
        "record widget `products.shouted`: `record(..)` names `shout`, which is write-only, redacted or computed",
    );
}

#[laravel::test]
async fn no_widget_receives_a_storage_key() {
    assert_message(
        &boot_error(Case::FileColumn).await,
        "record widget `products.picture`: `record(..)` names the file field `image`",
    );
    assert_message(
        &boot_error(Case::FileRead).await,
        "widget `contracts`: it reads the file field `Supplier.contract`",
    );
}

#[laravel::test]
async fn spans_fit_the_strip_and_the_dashboard_rules_hold() {
    assert_message(
        &boot_error(Case::SpanOverFour).await,
        "record widget `products.too-wide`: its span is over 4 columns",
    );
    assert_message(
        &boot_error(Case::NoRoles).await,
        "record widget `products.nobody`: it has no roles, so nobody could see it",
    );
}
