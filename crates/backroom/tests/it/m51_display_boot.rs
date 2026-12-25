//! Display elements at boot: the fields that can't take one are refused with code
//! `extension_reference` and a message naming the field and the fix, one problem per site; a tag
//! can't be both a display and a seam element; an undeclared tag is refused on a web panel and
//! fine on a headless one; `inspect` lists display sites and notes.

use std::cell::Cell;

use backroom::prelude::*;
use backroom::schema::{FieldDef, FieldType, RelationDerived};
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;

use crate::common;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Case {
    Valid,
    File,
    Relation,
    Title,
    KeyWithTitle,
    Editable,
    Width,
    ComputedWidth,
    SharedWithControl,
    SharedWithWidget,
    SharedWithPage,
    SharedWithInput,
    SharedWithListWidget,
    Shell,
}

thread_local! {
    static CASE: Cell<Case> = const { Cell::new(Case::Valid) };
}

fn case() -> Case {
    CASE.get()
}

/// The resources every case's panel discovers.
pub mod rows {
    use backroom::prelude::*;
    use laravel::model::{BelongsTo, model};

    use super::{Case, case};

    #[model(table = "m51_owners")]
    #[derive(Admin)]
    pub struct M51Owner {
        pub id: i64,
        pub name: String,
    }

    #[backroom::resource]
    impl ModelResource for M51Owner {
        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }

    #[model(table = "m51_rows")]
    #[derive(Admin)]
    pub struct M51Row {
        pub id: i64,
        pub title: String,
        pub status: String,
        pub note: Option<String>,
        pub photo: Option<String>,
        pub priority: i64,
        pub owner_id: Option<i64>,
        #[belongs_to]
        pub owner: BelongsTo<Option<M51Owner>>,
    }

    #[backroom::resource]
    impl ModelResource for M51Row {
        fn options(o: &mut Options<Self>) {
            o.title(M51Row::title);
            if case() == Case::SharedWithListWidget {
                o.list_widget(super::shared);
            }
        }

        fn actions() -> Actions<Self> {
            if case() == Case::SharedWithInput {
                actions![flag]
            } else {
                actions![]
            }
        }

        fn fields(f: &mut Fields<Self>) {
            // Everything allowed, whatever the case: a display beside a control, hidden on the index,
            // conditional, copyable and linked.
            f.field(M51Row::note)
                .element("ext-note-input")
                .display_element("ext-note")
                .hide_on_index()
                .copyable()
                .visible_when(field(M51Row::owner_id).is_not_null());
            f.computed(
                "progress",
                (M51Row::status, M51Row::priority),
                |(status, priority): (String, i64)| serde_json::json!({ "status": status, "priority": priority }),
            )
            .display_element(DisplayElement::new("ext-progress").min_width(11.0).grow(2.0));
            match case() {
                Case::Valid | Case::Shell => {
                    f.field(M51Row::status).display_element(if case() == Case::Shell {
                        "ext-tour"
                    } else {
                        "ext-status"
                    });
                }
                Case::File => {
                    f.field(M51Row::photo).image().display_element("ext-status");
                }
                Case::Relation => {
                    f.field(M51Row::owner_id).display_element("ext-status");
                }
                Case::Title => {
                    f.field(M51Row::title).display_element("ext-status");
                }
                Case::KeyWithTitle => {
                    f.field(M51Row::id).display_element("ext-status");
                }
                Case::Editable => {
                    f.field(M51Row::priority)
                        .editable_on_index()
                        .display_element("ext-status");
                }
                Case::Width => {
                    f.field(M51Row::status)
                        .display_element(DisplayElement::new("ext-status").min_width(40.1));
                }
                Case::ComputedWidth => {
                    f.computed("shout", (M51Row::title,), |(title,): (String,)| title.to_uppercase())
                        .display_element(DisplayElement::new("ext-status").grow(11.0));
                }
                Case::SharedWithControl => {
                    f.field(M51Row::status).element("ext-status");
                    f.field(M51Row::priority).display_element("ext-status");
                }
                Case::SharedWithWidget | Case::SharedWithPage | Case::SharedWithInput | Case::SharedWithListWidget => {
                    f.field(M51Row::status).display_element("ext-shared");
                }
            }
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }

    /// Flags a row; its reason's element is also a display element in the shared input case.
    #[backroom::action(mutating, roles("admin"))]
    async fn flag(
        _: Targets<M51Row>,
        #[input(element = "ext-shared")] reason: String,
    ) -> backroom::Result<ActionResponse> {
        let _ = reason;
        Ok(ActionResponse::message("Flagged."))
    }

    pub const MODULE: &str = module_path!();
}

/// A model resource with no title column: its key is its inferred title.
pub mod bare {
    use backroom::prelude::*;
    use laravel::model::model;

    #[model(table = "m51_bare")]
    #[derive(Admin)]
    pub struct M51Bare {
        pub id: i64,
        pub code: i64,
    }

    #[backroom::resource]
    impl ModelResource for M51Bare {
        fn fields(f: &mut Fields<Self>) {
            f.field(M51Bare::id).display_element("ext-status");
            f.field(M51Bare::code);
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }

    pub const MODULE: &str = module_path!();
}

/// A widget without an element, for the page's board.
#[backroom::widget(roles("admin"))]
pub async fn plain(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(2))
}

/// A dashboard widget whose element is also a display element in the shared cases.
#[backroom::widget(roles("admin"), element = "ext-shared")]
pub async fn shared(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(1))
}

/// A hand-written resource over `articles` whose `related_title` is relation-derived.
struct Derived {
    store: ModelStore<common::Article>,
    titled: bool,
}

fn derived_fields(titled: bool) -> Vec<FieldDef> {
    let mut fields = common::article_fields();
    if !titled {
        let key = fields.iter_mut().find(|field| field.name == "id").expect("id");
        *key = key.clone().display_element("ext-status");
    }
    let mut via = FieldDef::new("related_title", FieldType::String)
        .nullable()
        .display_element("ext-status");
    via.relation_derived = Some(RelationDerived::Via);
    fields.push(via);
    fields.push(
        FieldDef::new("secret_token", FieldType::Password)
            .nullable()
            .display_element("ext-status"),
    );
    fields
}

impl Resource for Derived {
    type Store = ModelStore<common::Article>;

    fn slug(&self) -> &'static str {
        "m51-derived"
    }
    fn label(&self) -> &'static str {
        "Derived"
    }
    fn plural_label(&self) -> &'static str {
        "Derived"
    }
    fn title_field(&self) -> Option<&'static str> {
        self.titled.then_some("title")
    }
    fn fields(&self) -> Vec<FieldDef> {
        derived_fields(self.titled)
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
}

/// Every tag the module uses, and a shell tag.
fn extension() -> Extension {
    Extension::new("ext", laravel::embed!("tests/m32_ext"))
        .abi(1)
        .module("a.js")
        .element("ext-note-input")
        .element("ext-note")
        .element("ext-progress")
        .element("ext-status")
        .element("ext-shared")
        .shell_element("ext-tour")
}

fn app(panels: Vec<BackroomPanel>) -> ApplicationBuilder {
    common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            for panel in panels {
                providers.add(panel);
            }
        })
}

async fn boot(panels: Vec<BackroomPanel>) -> Result<(), String> {
    app(panels)
        .create()
        .boot()
        .await
        .map(drop)
        .map_err(|error| error.to_string())
}

fn web() -> BackroomPanel {
    BackroomPanel::new("m51")
        .id("main")
        .web_path("/m51")
        .admin_roles(["admin"])
        .discover(rows::MODULE)
}

fn panel_for(case: Case) -> BackroomPanel {
    CASE.set(case);
    let panel = web().extension(extension());
    match case {
        Case::SharedWithWidget => panel.dashboard(|d| d.widget(shared)),
        Case::SharedWithPage => panel.page(Page::new("bench", "Bench").element("ext-shared").widget(plain)),
        _ => panel,
    }
}

async fn refused(case: Case) -> String {
    let error = boot(vec![panel_for(case)]).await.expect_err(&format!("{case:?} boots"));
    assert!(error.contains("main"), "{case:?}: the panel is named: {error}");
    error
}

const ROWS: &str = "resource `m51-rows`";

#[laravel::test]
async fn the_fields_a_display_element_can_take() {
    boot(vec![panel_for(Case::Valid)]).await.expect("valid");
    // With a title field, the key is an ordinary column.
    boot(vec![panel_for(Case::KeyWithTitle)])
        .await
        .expect("the key beside a title");
    for (case, field, why) in [
        (
            Case::File,
            "photo",
            "a file keeps backroom's file cell (image, name and download)",
        ),
        (
            Case::Relation,
            "owner_id",
            "a relation shows its target's title and link; put the element on a computed field instead",
        ),
        (Case::Title, "title", "the title is the record's link in every list"),
        (
            Case::Editable,
            "priority",
            "a list cell edited in place shows its editor; drop `.editable_on_index()` or the display element",
        ),
        (Case::Width, "status", "`min_width` must be 2 to 40 rem"),
        (Case::ComputedWidth, "shout", "`grow` must be 0 to 10"),
    ] {
        let error = refused(case).await;
        let site = format!("display element of field `{field}` of {ROWS}: {why}");
        assert!(error.contains(&site), "{case:?}: {site} in: {error}");
        assert_eq!(
            error.matches("display element of field").count(),
            1,
            "{case:?}: one problem: {error}"
        );
    }
}

#[laravel::test]
async fn the_key_is_refused_without_a_title_and_hand_written_fields_are_checked() {
    let panel = || {
        BackroomPanel::new("m51")
            .id("main")
            .web_path("/m51")
            .admin_roles(["admin"])
    };
    // A model resource with no title column takes its key as its title.
    let error = boot(vec![panel().discover(bare::MODULE).extension(extension())])
        .await
        .expect_err("the key as the inferred title");
    assert!(
        error.contains("display element of field `id` of resource `m51-bares`: the title is the record's link"),
        "{error}"
    );
    // A hand-written resource with no title field: the key is the title.
    let derived = |titled: bool| Derived {
        store: ModelStore::read_only(derived_fields(titled)),
        titled,
    };
    let error = boot(vec![panel().resource(derived(false)).extension(extension())])
        .await
        .expect_err("the key without a title");
    assert!(
        error.contains(
            "display element of field `id` of resource `m51-derived`: without a title field, the key is the record's \
             link in every list; set a title field or drop `.display_element(..)`"
        ),
        "{error}"
    );

    let error = boot(vec![panel().resource(derived(true)).extension(extension())])
        .await
        .expect_err("hand-written");
    assert!(
        !error.contains("field `id`"),
        "the key beside a title is allowed: {error}"
    );
    for (field, why) in [
        (
            "related_title",
            "a relation-derived value isn't supported yet; use a computed field",
        ),
        (
            "secret_token",
            "a write-only field (a password) is never shown; drop `.display_element(..)`",
        ),
    ] {
        let site = format!("display element of field `{field}` of resource `m51-derived`: {why}");
        assert!(error.contains(&site), "{site} in: {error}");
    }
}

#[laravel::test]
async fn a_tag_is_a_display_or_a_seam_element_never_both() {
    for (case, other) in [
        (
            Case::SharedWithControl,
            "element `ext-status` is used as the display element of field `priority` of resource `m51-rows` and as the \
             control of field `status` of resource `m51-rows`; use two tags",
        ),
        (
            Case::SharedWithWidget,
            "element `ext-shared` is used as the display element of field `status` of resource `m51-rows` and as the \
             element of widget `shared`; use two tags",
        ),
        (
            Case::SharedWithPage,
            "element `ext-shared` is used as the display element of field `status` of resource `m51-rows` and as the \
             element of page `bench`; use two tags",
        ),
        (
            Case::SharedWithInput,
            "element `ext-shared` is used as the display element of field `status` of resource `m51-rows` and as the \
             element of input `reason` of action `flag` of `m51-rows`; use two tags",
        ),
        (
            Case::SharedWithListWidget,
            "element `ext-shared` is used as the display element of field `status` of resource `m51-rows` and as the \
             element of list widget `shared` of resource `m51-rows`; use two tags",
        ),
    ] {
        let error = refused(case).await;
        assert!(error.contains(other), "{case:?}: {other} in: {error}");
        assert_eq!(error.matches("use two tags").count(), 1, "{case:?}: {error}");
    }
    // A shell tag can't be a display element either.
    let error = refused(Case::Shell).await;
    assert!(
        error.contains(
            "display element of field `status` of resource `m51-rows` uses element `ext-tour`, which extension `ext` \
             declares as a shell element"
        ),
        "{error}"
    );
}

#[laravel::test]
async fn an_undeclared_display_tag_is_refused_only_on_a_web_panel() {
    CASE.set(Case::Valid);
    let declaring_all_but_progress = Extension::new("ext", laravel::embed!("tests/m32_ext"))
        .abi(1)
        .module("a.js")
        .element("ext-note-input")
        .element("ext-note")
        .element("ext-status");
    let error = boot(vec![web().extension(declaring_all_but_progress)])
        .await
        .expect_err("undeclared");
    assert!(
        error.contains(
            "display element of field `progress` of resource `m51-rows` uses element `ext-progress`, which no extension \
             on this panel declares; add `.element(\"ext-progress\")` to its `Extension`"
        ),
        "{error}"
    );
    // Headless: nothing renders the tag, so it needn't be declared.
    let headless = || {
        BackroomPanel::new("m51 ops")
            .id("ops")
            .api("/api/m51/v2")
            .admin_roles(["admin"])
            .no_web()
            .discover(rows::MODULE)
    };
    boot(vec![headless()]).await.expect("headless, nothing declared");
    // The rules that hold whatever the mount still apply there.
    CASE.set(Case::Title);
    let error = boot(vec![headless()]).await.expect_err("a title on a headless panel");
    assert!(
        error.contains("the title is the record's link in every list"),
        "{error}"
    );
    CASE.set(Case::SharedWithControl);
    let error = boot(vec![headless()])
        .await
        .expect_err("a shared tag on a headless panel");
    assert!(error.contains("use two tags"), "{error}");
}

fn inspect_app() -> Application {
    CASE.set(Case::Valid);
    app(vec![panel_for(Case::Valid)]).create()
}

#[laravel::test(app = inspect_app)]
async fn inspect_lists_display_sites_and_notes(app: Application) {
    let run = app.command("backroom:inspect --extensions").await;
    run.assert_successful();
    let output = run.output();
    for line in [
        "  element ext-note-input: field m51-rows.note\n",
        "  element ext-note: display m51-rows.note\n",
        "  element ext-progress: display m51-rows.progress\n",
        "  element ext-status: display m51-rows.status\n",
    ] {
        assert!(output.contains(line), "{line:?} in:\n{output}");
    }
    app.command("backroom:inspect m51-rows --kind human --role admin")
        .await
        .assert_successful()
        .assert_output_contains("`note`: element ext-note-input")
        .assert_output_contains("`note`: display_element ext-note")
        .assert_output_contains("`progress`: display_element ext-progress");
}
