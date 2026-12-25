//! Presentation boot errors: each test boots a panel
//! with one bad declaration and asserts boot's message.

use backroom::prelude::*;
use futures::future::BoxFuture;
use laravel::foundation::ApplicationBuilder;
use laravel::model::model;
use laravel::testing::prelude::*;

#[model(table = "m27a_boot_items")]
#[derive(Admin)]
pub struct Item {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Item {
    fn metrics() -> Metrics<Self> {
        metrics![Metric::count("Items")]
    }

    fn actions() -> Actions<Self> {
        actions![touch]
    }
}

#[backroom::widget(roles("admin"))]
async fn one(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(1))
}

#[backroom::widget(roles("admin"))]
async fn two(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(2))
}

fn application(page: Page) -> ApplicationBuilder {
    let panel = BackroomPanel::new("m27a")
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

async fn assert_refused(page: Page, expected: &str) {
    let error = application(page)
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string();
    assert!(error.contains(expected), "expected `{expected}` in: {error}");
}

// --- Tabs --------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_page_with_shared_blocks_and_tabs_boots() {
    let page = Page::new("ops", "Ops")
        .widget(one)
        .tab("first", "First", |tab| tab.widget(two).record::<Item>(1).read_only())
        .tab("second", "Second", |tab| tab.metric::<Item>("items"));
    application(page).create().boot().await.expect("boots");
    let only_tabs = Page::new("ops", "Ops").tab("first", "First", |tab| tab.widget(one));
    application(only_tabs)
        .create()
        .boot()
        .await
        .expect("a page of tabs only boots");
}

#[laravel::test]
async fn a_block_after_a_tab_belongs_in_a_tab() {
    assert_refused(
        Page::new("ops", "Ops")
            .tab("first", "First", |tab| tab.widget(one))
            .widget(two),
        "page `ops`: blocks after a tab belong in a tab",
    )
    .await;
    assert_refused(
        Page::new("ops", "Ops")
            .tab("first", "First", |tab| tab.widget(one))
            .record::<Item>(1)
            .read_only(),
        "blocks after a tab belong in a tab",
    )
    .await;
}

#[laravel::test]
async fn tab_ids_labels_and_contents() {
    assert_refused(
        Page::new("ops", "Ops").tab("first", "First", |tab| tab),
        "page `ops`: tab `first` has no blocks",
    )
    .await;
    assert_refused(
        Page::new("ops", "Ops")
            .tab("first", "First", |tab| tab.widget(one))
            .tab("first", "Again", |tab| tab.widget(two)),
        "tab `first` is declared twice",
    )
    .await;
    for bad in ["", "Tab", "-tab", "a b", &"x".repeat(41)] {
        assert_refused(
            Page::new("ops", "Ops").tab(bad, "Label", |tab| tab.widget(one)),
            "a tab id is 1 to 40",
        )
        .await;
    }
    assert_refused(
        Page::new("ops", "Ops").tab("first", " ", |tab| tab.widget(one)),
        "tab `first` needs a label",
    )
    .await;
}

#[laravel::test]
async fn ids_stay_unique_across_tabs() {
    assert_refused(
        Page::new("ops", "Ops")
            .widget(one)
            .tab("first", "First", |tab| tab.widget(one)),
        "the item `one` is placed twice",
    )
    .await;
    assert_refused(
        Page::new("ops", "Ops")
            .record::<Item>(1)
            .read_only()
            .section_id("main")
            .tab("first", "First", |tab| {
                tab.record::<Item>(2).read_only().section_id("main")
            }),
        "section `main` is declared twice",
    )
    .await;
}

// --- Page-owned actions ------------------------------------------------------------------------------

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct CheckInput {
    /// The parser.
    pub parser: String,
}

async fn parsers(_: &AdminContext) -> backroom::Result<Vec<Choice>> {
    Ok(vec![Choice::new("html", "HTML page")])
}

/// Checks, with a parser to pick.
#[backroom::action(standalone, read_only, roles("admin"), options(parser = parsers))]
async fn check(input: CheckInput) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Checked with {}.", input.parser)))
}

/// Takes `check`'s options tool name.
#[backroom::action(standalone, read_only, roles("admin"))]
async fn check_options() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Options."))
}

/// Runs on items.
#[backroom::action(read_only, roles("admin"))]
async fn touch(_items: Targets<Item>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Touched."))
}

mod standalone {
    use backroom::prelude::*;

    /// Shares the record action `touch`'s name.
    #[backroom::action(standalone, read_only, roles("admin"))]
    pub async fn touch() -> backroom::Result<ActionResponse> {
        Ok(ActionResponse::message("Touched."))
    }

    /// Takes the name of a resource `page_ops_action`'s list tool.
    #[backroom::action(standalone, read_only, roles("admin"))]
    pub async fn list() -> backroom::Result<ActionResponse> {
        Ok(ActionResponse::message("Listed."))
    }
}

/// A hand-written action whose name no MCP tool may carry.
struct Spaced;

impl Action for Spaced {
    type Input = NoInput;

    fn name(&self) -> &'static str {
        "check links"
    }
    fn label(&self) -> &'static str {
        "Check links"
    }
    fn description(&self) -> &'static str {
        "Checks the links."
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::ReadOnly
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin"]
    }
    fn target(&self) -> ActionTarget {
        ActionTarget::Standalone
    }
    fn run<'a>(
        &'a self,
        _: &'a AdminContext,
        _: Vec<String>,
        _: NoInput,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async { Ok(ActionResponse::message("Checked.")) })
    }
}

#[laravel::test]
async fn a_page_of_actions_only_boots() {
    application(Page::new("ops", "Ops").standalone_action(check))
        .create()
        .boot()
        .await
        .expect("a page with one page action and no blocks boots");
}

#[laravel::test]
async fn page_actions_are_standalone_and_unique() {
    assert_refused(
        Page::new("ops", "Ops").standalone_action(touch),
        "page `ops`: `.standalone_action(..)` takes a standalone action; `touch` runs on records",
    )
    .await;
    assert_refused(
        Page::new("ops", "Ops")
            .standalone_action(check)
            .standalone_action(check),
        "page `ops`: the page action `check` is declared twice",
    )
    .await;
    assert_refused(
        Page::new("ops", "Ops")
            .action::<Item>("touch")
            .standalone_action(standalone::touch),
        "page `ops`: the page action `touch` has the name of a header action",
    )
    .await;
}

#[laravel::test]
async fn page_action_tool_names_are_checked() {
    assert_refused(
        Page::new("ops", "Ops").standalone_action(Spaced),
        "MCP tool `page_ops_action_check links` of page `ops` isn't 1 to 64",
    )
    .await;
    assert_refused(
        Page::new("o".repeat(40), "Ops").standalone_action(check),
        "isn't 1 to 64",
    )
    .await;
    assert_refused(
        Page::new("ops", "Ops")
            .standalone_action(check)
            .standalone_action(check_options),
        "MCP tool `page_ops_action_check_options`",
    )
    .await;
}

/// A store with no rows, for a resource whose slug alone matters.
struct Empty;

impl ResourceStore for Empty {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default().read_only(true)
    }

    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        _: ListQuery,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<serde_json::Value>, BackroomError>> {
        Box::pin(async { Ok(ListPage::new(Vec::new(), 1, 100, None)) })
    }

    fn get<'a>(
        &'a self,
        _: &'a AdminContext,
        _: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<serde_json::Value>, BackroomError>> {
        Box::pin(async { Ok(None) })
    }
}

/// A resource named `slug`.
struct Legacy(&'static str, Empty);

impl Resource for Legacy {
    type Store = Empty;

    fn slug(&self) -> &'static str {
        self.0
    }
    fn label(&self) -> &'static str {
        self.0
    }
    fn plural_label(&self) -> &'static str {
        self.0
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![FieldDef::new("id", FieldType::Integer)]
    }
    fn store(&self) -> &Self::Store {
        &self.1
    }
    fn access<'a>(&'a self, _: &'a AdminContext, _: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async { Ok(Access::Allow) })
    }
}

/// `page.` is reserved, ignoring case; a resource whose tools take a page action's name
/// collides.
#[laravel::test]
async fn the_page_prefix_is_reserved() {
    for slug in ["page.legacy", "Page.Legacy"] {
        let error = crate::common::with_wire_contract(Application::configure())
            .for_testing(env!("CARGO_MANIFEST_DIR"))
            .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
            .with_providers(move |providers| {
                providers.add(
                    BackroomPanel::new("m27a")
                        .admin_roles(["admin"])
                        .discover(module_path!())
                        .resource(Legacy(slug, Empty)),
                );
            })
            .create()
            .boot()
            .await
            .expect_err("a reserved slug fails")
            .to_string();
        assert!(
            error.contains(&format!(
                "resource `{slug}`: slugs starting with `page.` are reserved for page actions; rename it"
            )),
            "{error}"
        );
    }
    let error = crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(
                BackroomPanel::new("m27a")
                    .admin_roles(["admin"])
                    .discover(module_path!())
                    .resource(Legacy("page_ops_action", Empty))
                    .page(Page::new("ops", "Ops").standalone_action(standalone::list)),
            );
        })
        .create()
        .boot()
        .await
        .expect_err("a colliding tool fails")
        .to_string();
    assert!(
        error.contains("MCP tool `page_ops_action_list` of resource `page.ops` collides with `page_ops_action`"),
        "{error}"
    );
}

// --- Action groups --------------------------------------------------------------------------------------

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct NoteInput {
    /// A note.
    pub note: String,
}

/// Takes a note.
#[backroom::action(standalone, read_only, roles("admin"))]
async fn noted(input: NoteInput) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(input.note))
}

/// Takes a parser, as `check` does, with no options.
#[backroom::action(standalone, read_only, roles("admin"))]
async fn unpicked(input: CheckInput) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(input.parser))
}

#[laravel::test]
async fn action_groups_are_checked() {
    let ops = || {
        Page::new("ops", "Ops")
            .standalone_action(check)
            .standalone_action(noted)
    };
    application(ops().action_group("Tools", ["check", "noted"]).section_id("tools"))
        .create()
        .boot()
        .await
        .expect("a group of page actions boots");
    assert_refused(
        ops().action_group("Tools", ["nope"]),
        "page `ops`: the action group `actions-1`: the page has no action `nope`",
    )
    .await;
    assert_refused(
        ops().action_group(" ", ["check"]),
        "the action group `actions-1` needs a label",
    )
    .await;
    assert_refused(
        ops().action_group("Tools", Vec::<String>::new()),
        "the action group `actions-1` has no action",
    )
    .await;
    assert_refused(
        ops().action_group("Tools", ["check", "check"]),
        "the action group `actions-1` names `check` twice",
    )
    .await;
    assert_refused(
        Page::new("ops", "Ops").action_group_of::<Item>("Tools", ["touch"]),
        "the action group `actions-1`: the action `touch` of `items` isn't standalone",
    )
    .await;
    assert_refused(
        ops().actions_inline(["check", "noted"]),
        "the inline actions `actions-1` share one input form; `check` and `noted` take different inputs",
    )
    .await;
    assert_refused(
        ops().standalone_action(unpicked).actions_inline(["check", "unpicked"]),
        "`check` and `unpicked` have different option inputs",
    )
    .await;
    assert_refused(
        ops()
            .record::<Item>(1)
            .read_only()
            .section_id("tools")
            .action_group("Tools", ["check"])
            .section_id("tools"),
        "section `tools` is declared twice",
    )
    .await;
}

// --- Page badges ----------------------------------------------------------------------------------------

#[laravel::test]
async fn a_page_badge_names_a_real_view() {
    application(Page::new("ops", "Ops").widget(one).badge::<Item>(Tone::Warning))
        .create()
        .boot()
        .await
        .expect("a badge boots");
    assert_refused(
        Page::new("ops", "Ops")
            .widget(one)
            .badge_view::<Item>("nope", Tone::Info),
        "page `ops`: `.badge_view(..)`: `items` has no view `nope`",
    )
    .await;
}
