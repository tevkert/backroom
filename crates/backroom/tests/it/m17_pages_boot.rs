//! The page boot errors. Each test boots a panel with one bad page and
//! asserts boot's message.

use backroom::prelude::*;
use laravel::foundation::ApplicationBuilder;
use laravel::model::{BelongsTo, BelongsToMany, model};
use laravel::testing::prelude::*;

#[model(table = "m17_products")]
#[derive(Admin)]
pub struct Product {
    pub id: i64,
    pub name: String,
    pub status: String,
}

#[backroom::resource]
impl ModelResource for Product {
    fn metrics() -> Metrics<Self> {
        metrics![Metric::count("Products")]
    }

    fn actions() -> Actions<Self> {
        actions![restock, report]
    }
}

/// A record action.
#[backroom::action(mutating, roles("admin"))]
async fn restock(_product: One<Product>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Restocked."))
}

/// A standalone action.
#[backroom::action(read_only, roles("admin"), standalone(Product))]
async fn report() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Reported."))
}

/// A model on a named connection: no `AtomicStore`.
#[model(connection = "analytics", table = "m17_suppliers")]
#[derive(Admin)]
pub struct Vendor {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Vendor {}

/// A gadget whose `parent` relates to another gadget.
#[model(table = "m17_gadgets")]
#[derive(Admin)]
pub struct Gadget {
    pub id: i64,
    pub name: String,
    pub parent: Option<i64>,
    #[belongs_to(foreign_key = "parent")]
    pub up: BelongsTo<Option<Gadget>>,
}

#[backroom::resource]
impl ModelResource for Gadget {}

/// A model without a resource.
#[model(table = "m17_tags")]
pub struct Tag {
    pub id: i64,
    pub name: String,
}

/// A kit whose field-mode many field lists other kits.
#[model(table = "m17_gadgets")]
#[derive(Admin)]
pub struct Kit {
    pub id: i64,
    pub name: String,
    #[belongs_to_many(table = "m17_kit_links", related_join_key = "linked_id")]
    pub links: BelongsToMany<Kit>,
}

#[backroom::resource]
impl ModelResource for Kit {
    fn fields(f: &mut Fields<Self>) {
        f.field(Kit::name);
        f.many(Kit::links).read_only();
    }
}

/// A UUID key.
#[model(table = "m17_documents")]
#[derive(Admin)]
pub struct Document {
    pub id: uuid::Uuid,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Document {}

/// An unsigned 64-bit key.
#[model(table = "m17_counters")]
#[derive(Admin)]
pub struct Counter {
    pub id: u64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Counter {}

/// A text key (an empty one must not boot).
#[model(table = "m17_slugs")]
#[derive(Admin)]
pub struct Slug {
    pub id: String,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Slug {}

/// A resource slugged `pages` (`pages_list`, `pages_get` are its tools).
struct Pages {
    store: ModelStore<Product>,
}

impl Resource for Pages {
    type Store = ModelStore<Product>;

    fn slug(&self) -> &'static str {
        "pages"
    }
    fn label(&self) -> &'static str {
        "Page"
    }
    fn plural_label(&self) -> &'static str {
        "Pages"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![FieldDef::new("id", FieldType::Integer)]
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
}

#[backroom::widget(roles("admin"))]
async fn tile(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(1))
}

#[backroom::widget(roles("admin"), size(3, 2))]
async fn wide(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(1))
}

fn application(page: Page) -> ApplicationBuilder {
    let panel = BackroomPanel::new("m17")
        .admin_roles(["admin"])
        .discover(module_path!())
        .page(page);
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel);
        })
}

async fn boot_error(page: Page) -> String {
    application(page)
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

async fn assert_refused(page: Page, expected: &str) {
    let error = boot_error(page).await;
    assert!(error.contains(expected), "expected `{expected}` in: {error}");
}

#[laravel::test]
async fn a_valid_page_boots() {
    let page = Page::new("ops", "Ops")
        .action::<Product>("report")
        .widget(tile)
        .metric::<Product>("products")
        .record::<Product>(1)
        .section_id("first")
        .record::<Vendor>(1)
        .read_only();
    application(page).create().boot().await.expect("boots");
}

#[laravel::test]
async fn ids_and_contents() {
    assert_refused(Page::new("Ops!", "Ops").widget(tile), "page `Ops!`: an id is").await;
    assert_refused(Page::new("ops", "Ops"), "page `ops` has no section and no action").await;
}

#[laravel::test]
async fn two_pages_with_one_id() {
    let panel = BackroomPanel::new("m17")
        .admin_roles(["admin"])
        .discover(module_path!())
        .page(Page::new("ops", "Ops").widget(tile))
        .page(Page::new("ops", "Other").widget(tile));
    let error = crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel);
        })
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string();
    assert!(error.contains("page `ops` is declared twice"), "{error}");
}

#[laravel::test]
async fn header_actions_are_standalone_actions_of_a_resource() {
    assert_refused(
        Page::new("ops", "Ops").action::<Tag>("report"),
        "page `ops`: `.action::<Tag>(\"report\")`: no resource is backed by `Tag`",
    )
    .await;
    assert_refused(
        Page::new("ops", "Ops").action::<Product>("nope"),
        "page `ops`: `products` has no action `nope`",
    )
    .await;
    assert_refused(
        Page::new("ops", "Ops").action::<Product>("restock"),
        "page `ops`: the action `restock` of `products` isn't standalone",
    )
    .await;
}

#[laravel::test]
async fn board_items_follow_the_dashboard_rules() {
    assert_refused(
        Page::new("ops", "Ops").metric::<Product>("nope"),
        "page `ops`: `products` has no metric `nope`",
    )
    .await;
    assert_refused(
        Page::new("ops", "Ops").widget(tile).record::<Product>(1).widget(tile),
        "page `ops`: the item `tile` is placed twice",
    )
    .await;
    assert_refused(
        Page::new("ops", "Ops").span(2).widget(tile),
        "page `ops`: `.span(..)` needs an item before it",
    )
    .await;
    assert_refused(
        Page::new("ops", "Ops").columns(2).widget(wide),
        "page `ops`: widget `wide`:",
    )
    .await;
    assert_refused(
        Page::new("ops", "Ops").widget(tile).rows(13),
        "page `ops`: widget `tile`:",
    )
    .await;
}

#[laravel::test]
async fn record_sections() {
    assert_refused(
        Page::new("ops", "Ops").record::<Tag>(1),
        "page `ops`: `.record::<Tag>(..)`: no resource is backed by `Tag`",
    )
    .await;
    assert_refused(
        Page::new("ops", "Ops").record::<Product>("abc"),
        "page `ops`: section `record-1`: `abc` isn't a key of `products`",
    )
    .await;
    assert_refused(
        Page::new("ops", "Ops").record::<Product>(1).section_id("Bad_Id"),
        "page `ops`: a section id is 1 to 40 of `a-z`, `0-9` and `-` (got `Bad_Id`)",
    )
    .await;
    assert_refused(
        Page::new("ops", "Ops")
            .record::<Product>(1)
            .section_id("one")
            .record::<Product>(2)
            .section_id("one"),
        "page `ops`: section `one` is declared twice",
    )
    .await;
    assert_refused(
        Page::new("ops", "Ops").section_id("one").record::<Product>(1),
        "page `ops`: `.section_id(..)` needs a record section or an action group before it",
    )
    .await;
    assert_refused(
        Page::new("ops", "Ops").read_only().record::<Product>(1),
        "page `ops`: `.read_only()` needs a record section before it",
    )
    .await;
    assert_refused(
        Page::new("ops", "Ops").record::<Vendor>(1),
        "page `ops`: section `record-1`: `vendors` has no AtomicStore",
    )
    .await;
    assert_refused(
        Page::new("ops", "Ops").record::<Gadget>(1).read_only(),
        "page `ops`: section `record-1`: `gadgets` has a relation field to itself (`parent`)",
    )
    .await;
}

// --- regressions ---------------------------------------------------------------------------------------

/// A field-mode many field whose target is the section's own resource is refused too.
#[laravel::test]
async fn a_self_referencing_many_field_is_refused_in_a_section() {
    assert_refused(
        Page::new("ops", "Ops").record::<Kit>(1).read_only(),
        "page `ops`: section `record-1`: `kits` has a relation field to itself (`links`)",
    )
    .await;
    assert_refused(
        Page::new("ops", "Ops").record::<Kit>(1),
        "page `ops`: section `record-1`: `kits` has a relation field to itself (`links`)",
    )
    .await;
}

/// The belongs-to case, editable as well as read-only.
#[laravel::test]
async fn a_self_referencing_relation_field_is_refused_in_a_section() {
    assert_refused(
        Page::new("ops", "Ops").record::<Gadget>(1),
        "page `ops`: section `record-1`: `gadgets` has a relation field to itself (`parent`)",
    )
    .await;
}

/// `Page::settings` on a store that can't update (a named connection's model).
#[laravel::test]
async fn settings_on_a_store_that_cant_update_fail_boot() {
    assert_refused(
        Page::settings::<Vendor>(1),
        "page `vendors`: `Page::settings` needs a store that updates; `vendors`'s doesn't",
    )
    .await;
}

/// The bound key is checked by the store's own key decoder.
#[laravel::test]
async fn section_keys_are_checked_by_the_stores_decoder() {
    assert_refused(
        Page::new("ops", "Ops").record::<Document>("0198c0de-7b1a-7c00-8000-00000000000g"),
        "page `ops`: section `record-1`: `0198c0de-7b1a-7c00-8000-00000000000g` isn't a key of `documents`",
    )
    .await;
    assert_refused(
        Page::new("ops", "Ops").record::<Counter>("-1"),
        "page `ops`: section `record-1`: `-1` isn't a key of `counters`",
    )
    .await;
    // An empty text key parses as `String` but names no record.
    assert_refused(
        Page::new("ops", "Ops").record::<Slug>(""),
        "page `ops`: section `record-1`: `` isn't a key of `slugs`",
    )
    .await;
    let page = Page::new("ops", "Ops")
        .record::<Document>("0198c0de-7b1a-7c00-8000-000000000001")
        .section_id("doc")
        .record::<Counter>(u64::MAX)
        .section_id("big");
    application(page)
        .create()
        .boot()
        .await
        .expect("a UUID and a key above i64::MAX boot");
}

/// A resource slugged `pages` collides with the page tools at boot.
#[laravel::test]
async fn a_resource_slugged_pages_collides_with_the_page_tools() {
    let panel = BackroomPanel::new("m17")
        .admin_roles(["admin"])
        .discover(module_path!())
        .resource(Pages {
            store: ModelStore::<Product>::read_only(vec![FieldDef::new("id", FieldType::Integer)]),
        });
    let error = crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel);
        })
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string();
    assert!(
        error.contains("MCP tool `pages_list` of resource `pages` collides with `built-in tools`")
            || error.contains("MCP tool `pages_get` of resource `pages` collides with `built-in tools`"),
        "{error}"
    );
}
