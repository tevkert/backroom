//! Form elements at boot: a binding on an aside, an empty binding and a member whose kind keeps
//! backroom's own editor are refused with code `extension_reference`, one problem per binding; a
//! form element's tag serves nothing else; a lazy tag serves form elements only; an undeclared tag
//! is refused on a web panel and tolerated on a headless one; a panel bound to two tags is a
//! declaration mistake. Lazy modules count with the eager ones, and an extension with no eager
//! module declares only lazy tags. `inspect --extensions` lists the lazy modules and the form sites.

use std::cell::Cell;

use backroom::prelude::*;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;

use crate::common;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Case {
    Valid,
    Aside,
    EmptyHidden,
    EmptyKey,
    EmptyDerived,
    Password,
    File,
    Tags,
    RawJson,
    CreateInline,
    Twice,
    TwiceOnOnePatch,
    SharedWithControl,
    SharedWithDisplay,
    SharedWithPage,
    LazyOnField,
    Undeclared,
    Shell,
    ManyOnly,
    ManyBeside,
    Inline,
    RefusedAndUndeclaredControl,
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
    use laravel::db::Json;
    use laravel::model::{BelongsTo, BelongsToMany, model};

    use super::{Case, case};

    #[model(table = "m56_tags")]
    #[derive(Admin)]
    pub struct M56Tag {
        pub id: i64,
        pub name: String,
    }

    #[backroom::resource]
    impl ModelResource for M56Tag {
        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }

    #[model(table = "m56_lines")]
    #[derive(Admin)]
    pub struct M56Line {
        pub id: i64,
        pub row_id: i64,
        pub sku: String,
    }

    #[backroom::resource]
    impl ModelResource for M56Line {
        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }

    #[model(table = "m56_owners")]
    #[derive(Admin)]
    pub struct M56Owner {
        pub id: i64,
        pub name: String,
    }

    #[backroom::resource]
    impl ModelResource for M56Owner {
        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }

    #[model(table = "m56_rows")]
    #[derive(Admin)]
    pub struct M56Row {
        pub id: i64,
        pub title: String,
        pub status: String,
        pub priority: i64,
        pub note: Option<String>,
        #[serde(skip)]
        pub secret: Option<laravel::hash::PasswordHash>,
        pub photo: Option<String>,
        pub labels: Json<Vec<String>>,
        pub specs: Option<serde_json::Value>,
        pub owner_id: Option<i64>,
        pub summary: Option<String>,
        pub code: Option<String>,
        pub region: Option<String>,
        #[belongs_to]
        pub owner: BelongsTo<Option<M56Owner>>,
        #[belongs_to_many(table = "m56_row_tag")]
        pub tags: BelongsToMany<M56Tag>,
    }

    #[backroom::resource]
    impl ModelResource for M56Row {
        fn options(o: &mut Options<Self>) {
            o.title(M56Row::title);
        }

        fn fields(f: &mut Fields<Self>) {
            let c = case();
            // Accepted whatever the case: scalars, a belongs-to picker and derived values beside
            // them (not members), an untitled group, and a panel whose fields are read-only on edit
            // or writable by another role only.
            f.panel("Main", |f| {
                f.field(M56Row::title);
                f.field(M56Row::priority);
                if c != Case::CreateInline {
                    f.field(M56Row::owner_id);
                }
                f.computed("shout", (M56Row::title,), |(title,): (String,)| title.to_uppercase());
                f.computed(
                    "facts",
                    (M56Row::title,),
                    |(title,): (String,)| serde_json::json!({ "length": title.len() }),
                );
            })
            .form_element("ext-pricing");
            f.group("meta", |f| {
                f.field(M56Row::status);
            })
            .form_element("ext-meta");
            f.panel("Locked", |f| {
                f.field(M56Row::note).read_only();
                f.field(M56Row::region).write_roles(["auditor"]);
            })
            .form_element("ext-locked");
            // The fields a case doesn't pull into its bound panel stay outside every panel.
            if !matches!(c, Case::Password | Case::RefusedAndUndeclaredControl) {
                f.field(M56Row::secret).password();
            }
            if c != Case::File {
                f.field(M56Row::photo).image();
            }
            if c != Case::Tags {
                f.field(M56Row::labels);
            }
            if c != Case::RawJson {
                f.field(M56Row::specs);
            }
            match c {
                Case::SharedWithControl => {
                    f.field(M56Row::code).element("ext-other");
                }
                Case::SharedWithDisplay => {
                    f.field(M56Row::code).display_element("ext-other");
                }
                Case::LazyOnField => {
                    f.field(M56Row::code).element("ext-lazy");
                }
                Case::RefusedAndUndeclaredControl => {
                    f.field(M56Row::code).element("ext-nowhere");
                }
                _ => {
                    f.field(M56Row::code);
                }
            }
            match c {
                Case::Aside => {
                    f.panel("Side", |f| {
                        f.computed("side", (M56Row::title,), |(title,): (String,)| title.len() as i64);
                    })
                    .aside()
                    .form_element("ext-other");
                }
                Case::EmptyHidden => {
                    f.panel("Hidden", |f| {
                        f.computed("hidden_copy", (M56Row::title,), |(title,): (String,)| title);
                        f.field(M56Row::id).hide_on_create().hide_on_update();
                    })
                    .form_element("ext-other");
                }
                Case::EmptyKey => {
                    f.panel("Key", |f| {
                        f.field(M56Row::id);
                    })
                    .form_element("ext-other");
                }
                Case::EmptyDerived => {
                    f.panel("Derived", |f| {
                        f.computed("double", (M56Row::priority,), |(priority,): (i64,)| priority * 2);
                    })
                    .form_element("ext-other");
                }
                Case::Password | Case::File | Case::Tags | Case::RawJson | Case::CreateInline => {
                    f.panel("Other", |f| {
                        match c {
                            Case::Password => {
                                f.field(M56Row::secret).password();
                            }
                            Case::File => {
                                f.field(M56Row::photo).image();
                            }
                            Case::Tags => {
                                f.field(M56Row::labels);
                            }
                            Case::RawJson => {
                                f.field(M56Row::specs);
                            }
                            _ => {
                                f.field(M56Row::owner_id).create_inline();
                            }
                        }
                        f.field(M56Row::summary);
                    })
                    .form_element("ext-other");
                }
                Case::Twice => {
                    f.panel("Other", |f| {
                        f.field(M56Row::summary);
                    })
                    .form_element("ext-other");
                    f.panel("Other", |_| {}).form_element("ext-meta");
                }
                Case::TwiceOnOnePatch => {
                    f.panel("Other", |f| {
                        f.field(M56Row::summary);
                    })
                    .form_element("ext-other")
                    .form_element("ext-meta");
                }
                Case::SharedWithControl | Case::SharedWithDisplay | Case::SharedWithPage => {
                    f.panel("Other", |f| {
                        f.field(M56Row::summary);
                    })
                    .form_element("ext-other");
                }
                Case::Undeclared => {
                    f.panel("Other", |f| {
                        f.field(M56Row::summary);
                    })
                    .form_element("ext-nowhere");
                }
                // A model's many field is read-only as a column, but its picker is on the form.
                Case::ManyOnly => {
                    f.panel("Other", |f| {
                        f.many(M56Row::tags);
                    })
                    .form_element("ext-other");
                }
                Case::ManyBeside => {
                    f.panel("Other", |f| {
                        f.field(M56Row::summary);
                        f.many(M56Row::tags);
                    })
                    .form_element("ext-other");
                }
                Case::Inline => {
                    f.panel("Other", |f| {
                        f.field(M56Row::summary);
                        f.inline_related("lines", M56Line::row_id).fields(M56Line::sku);
                    })
                    .form_element("ext-other");
                }
                Case::RefusedAndUndeclaredControl => {
                    f.panel("Other", |f| {
                        f.field(M56Row::summary);
                        f.field(M56Row::secret).password();
                    })
                    .form_element("ext-nowhere");
                }
                Case::Shell => {
                    f.panel("Other", |f| {
                        f.field(M56Row::summary);
                    })
                    .form_element("ext-tour");
                }
                Case::Valid | Case::LazyOnField => {
                    f.field(M56Row::summary);
                }
            }
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }

    pub const MODULE: &str = module_path!();
}

/// Every tag the module uses: an eager entry, a lazy entry with two tags, and a shell tag.
fn extension() -> Extension {
    Extension::new("ext", laravel::embed!("tests/m56_ext"))
        .abi(1)
        .module("eager.js")
        .lazy_module("pricing.js", ["ext-pricing", "ext-lazy"])
        .element("ext-meta")
        .element("ext-locked")
        .element("ext-other")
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
    BackroomPanel::new("m56")
        .id("main")
        .web_path("/m56")
        .admin_roles(["admin"])
        .discover(rows::MODULE)
}

fn headless() -> BackroomPanel {
    BackroomPanel::new("m56 ops")
        .id("ops")
        .api("/api/m56/v2")
        .admin_roles(["admin"])
        .no_web()
        .discover(rows::MODULE)
}

/// A widget without an element, for the page's board.
#[backroom::widget(roles("admin"))]
pub async fn plain(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(2))
}

async fn refused(case: Case) -> String {
    CASE.set(case);
    let mut panel = web().extension(extension());
    if case == Case::SharedWithPage {
        panel = panel.page(Page::new("bench", "Bench").element("ext-other").widget(plain));
    }
    let error = boot(vec![panel]).await.expect_err(&format!("{case:?} boots"));
    assert!(error.contains("main"), "{case:?}: the panel is named: {error}");
    error
}

const OTHER: &str = "form element of panel `Other` of resource `m56-rows`";

#[laravel::test]
async fn the_panels_and_groups_a_form_element_can_edit() {
    CASE.set(Case::Valid);
    boot(vec![web().extension(extension())])
        .await
        .expect("scalars, a picker, a derived value beside them, a group and a read-only panel");
    let error = refused(Case::Aside).await;
    let aside = "form element of panel `Side` of resource `m56-rows`: an aside shows read-only values beside the \
                 form; bind a main panel or group";
    assert!(error.contains(aside), "{aside} in: {error}");
    for (case, panel) in [
        (Case::EmptyHidden, "Hidden"),
        (Case::EmptyKey, "Key"),
        (Case::EmptyDerived, "Derived"),
    ] {
        let error = refused(case).await;
        let empty = format!(
            "form element of panel `{panel}` of resource `m56-rows` holds no field the create or edit form shows; \
             put fields in it or drop `.form_element(..)`"
        );
        assert!(error.contains(&empty), "{case:?}: {empty} in: {error}");
        assert_eq!(error.matches("form element of panel").count(), 1, "{case:?}: {error}");
    }
    for (case, field, why) in [
        (
            Case::Password,
            "secret",
            "a password, which keeps backroom's write-only input",
        ),
        (Case::File, "photo", "a file, which keeps backroom's upload control"),
        (Case::Tags, "labels", "a structured value, which keeps its editor"),
        (Case::RawJson, "specs", "raw JSON, which keeps its text editor"),
        (Case::ManyOnly, "tags", "a many field, which keeps its chips and picker"),
        (
            Case::ManyBeside,
            "tags",
            "a many field, which keeps its chips and picker",
        ),
        (Case::Inline, "lines", "an inline field, whose rows keep their editor"),
        (
            Case::CreateInline,
            "owner_id",
            "a picker with inline create, which stays backroom's in this version (or drop `.create_inline()`)",
        ),
    ] {
        let error = refused(case).await;
        let refusal =
            format!("{OTHER}: field `{field}` is {why}; move it out of the panel or drop `.form_element(..)`");
        assert!(error.contains(&refusal), "{case:?}: {refusal} in: {error}");
        assert_eq!(error.matches(OTHER).count(), 1, "{case:?}: one problem: {error}");
    }
}

#[laravel::test]
async fn a_panel_bound_twice_is_a_declaration_mistake() {
    for case in [Case::Twice, Case::TwiceOnOnePatch] {
        let error = refused(case).await;
        assert!(
            error.contains(
                "the panel \"Other\" is bound to `ext-other` and to `ext-meta`; keep one `.form_element(..)`"
            ),
            "{case:?}: {error}"
        );
    }
}

#[laravel::test]
async fn a_form_elements_tag_serves_nothing_else() {
    for (case, other) in [
        (
            Case::SharedWithControl,
            "element `ext-other` is the form element of panel `Other` of resource `m56-rows` and also the control \
             of field `code` of resource `m56-rows`; use two tags",
        ),
        (
            Case::SharedWithDisplay,
            "element `ext-other` is the form element of panel `Other` of resource `m56-rows` and also the display \
             element of field `code` of resource `m56-rows`; use two tags",
        ),
        (
            Case::SharedWithPage,
            "element `ext-other` is the form element of panel `Other` of resource `m56-rows` and also the body \
             of page `bench`; use two tags",
        ),
    ] {
        let error = refused(case).await;
        assert!(error.contains(other), "{case:?}: {other} in: {error}");
        assert_eq!(
            error.matches("use two tags").count(),
            1,
            "{case:?}: one problem: {error}"
        );
    }
    let error = refused(Case::LazyOnField).await;
    assert!(
        error.contains(
            "field `code` of resource `m56-rows` uses element `ext-lazy`, which extension `ext` loads lazily; lazy \
             elements serve form elements and screens only, so declare it with `.element(..)` and an eager \
             `.module(..)`"
        ),
        "{error}"
    );
    let error = refused(Case::Shell).await;
    assert!(
        error.contains(&format!(
            "{OTHER} uses element `ext-tour`, which extension `ext` declares as a shell element"
        )),
        "{error}"
    );
}

#[laravel::test]
async fn an_undeclared_form_element_is_refused_only_on_a_web_panel() {
    let error = refused(Case::Undeclared).await;
    assert!(
        error.contains(&format!(
            "{OTHER} uses element `ext-nowhere`, which no extension on this panel declares; add \
             `.element(\"ext-nowhere\")` or `.lazy_module(.., [\"ext-nowhere\"])` to its `Extension`"
        )),
        "{error}"
    );
    // A binding refused for its fields still leaves its tag's other uses to their own checks.
    let error = refused(Case::RefusedAndUndeclaredControl).await;
    let refusal = format!(
        "{OTHER}: field `secret` is a password, which keeps backroom's write-only input; move it out of the \
         panel or drop `.form_element(..)`"
    );
    assert!(error.contains(&refusal), "{refusal} in: {error}");
    let control = "field `code` of resource `m56-rows` uses element `ext-nowhere`, which no extension on this \
                   panel declares";
    assert!(error.contains(control), "{control} in: {error}");
    CASE.set(Case::Undeclared);
    boot(vec![headless()]).await.expect("headless, nothing declared");
    // The rules that hold whatever the mount still apply there.
    CASE.set(Case::Aside);
    let error = boot(vec![headless()]).await.expect_err("an aside on a headless panel");
    assert!(error.contains("an aside shows read-only values"), "{error}");
}

/// A resource whose layout is built by hand.
struct Built {
    store: ModelStore<common::Article>,
}

fn built_fields() -> Vec<backroom::schema::FieldDef> {
    let mut fields = common::article_fields();
    fields.retain(|field| field.name != "related_id");
    for field in &mut fields {
        let panel = match field.name.as_str() {
            "title" => "Copy",
            "status" => "words",
            "id" => "Keys",
            _ => continue,
        };
        field.panel = Some(panel.to_owned());
    }
    fields
}

impl Resource for Built {
    type Store = ModelStore<common::Article>;

    fn slug(&self) -> &'static str {
        "m56-built"
    }
    fn label(&self) -> &'static str {
        "Built"
    }
    fn plural_label(&self) -> &'static str {
        "Built"
    }
    fn fields(&self) -> Vec<backroom::schema::FieldDef> {
        built_fields()
    }
    fn layout(&self) -> backroom::fields::layout::FormLayout {
        use backroom::fields::layout::{FormLayout, FormPanel};
        FormLayout::new(
            Vec::new(),
            vec![
                FormPanel::new("Copy").form_element("ext-meta"),
                FormPanel::group("words").form_element("ext-locked"),
                FormPanel::new("Keys").form_element("ext-other"),
            ],
        )
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
}

#[laravel::test]
async fn a_hand_built_layout_meets_the_same_rules() {
    let panel = BackroomPanel::new("m56")
        .id("main")
        .web_path("/m56")
        .admin_roles(["admin"])
        .resource(Built {
            store: ModelStore::read_only(built_fields()),
        })
        .extension(extension());
    let error = boot(vec![panel]).await.expect_err("the key alone");
    assert!(
        error.contains(
            "form element of panel `Keys` of resource `m56-built` holds no field the create or edit form shows"
        ),
        "{error}"
    );
    assert!(!error.contains("panel `Copy`"), "{error}");
    assert!(!error.contains("group `words`"), "{error}");
}

fn ext(build: impl FnOnce(Extension) -> Extension) -> Extension {
    build(Extension::new("ext", laravel::embed!("tests/m56_ext")).abi(1))
}

async fn extension_refused(extension: Extension) -> String {
    CASE.set(Case::Valid);
    let panel = BackroomPanel::new("m56")
        .id("main")
        .web_path("/m56")
        .admin_roles(["admin"])
        .extension(extension);
    boot(vec![panel]).await.expect_err("refused")
}

#[laravel::test]
async fn lazy_modules_count_with_eager_ones_and_declare_their_tags() {
    // Without bindings, an extension of lazy entries alone boots.
    CASE.set(Case::Valid);
    let lazy_only = ext(|e| e.lazy_module("pricing.js", ["ext-pricing"]));
    boot(vec![
        BackroomPanel::new("m56")
            .id("main")
            .web_path("/m56")
            .admin_roles(["admin"])
            .extension(lazy_only),
    ])
    .await
    .expect("lazy entries alone");
    for (extension, problem) in [
        (
            ext(|e| {
                e.module("eager.js")
                    .module("other.js")
                    .module("pricing.js")
                    .lazy_module("other.js", ["ext-a"])
                    .lazy_module("eager.js", ["ext-b"])
            }),
            "extension `ext`: at most 4 modules, eager and lazy together",
        ),
        (
            ext(|e| e.lazy_module("pricing.js", ["ext-pricing"]).element("ext-plain")),
            "extension `ext` declares element `ext-plain` but has no eager module to define it; add an eager \
             `.module(..)` or declare it in `.lazy_module(..)`",
        ),
        (
            ext(|e| e.lazy_module("pricing.js", ["ext-pricing"]).shell_element("ext-tour")),
            "extension `ext` declares element `ext-tour` but has no eager module to define it",
        ),
        (
            ext(|e| {
                e.lazy_module("pricing.js", ["ext-pricing"])
                    .shell_element_for("ext-tour", ["admin"])
            }),
            "extension `ext` declares element `ext-tour` but has no eager module to define it",
        ),
        (
            ext(|e| e.module("eager.js").lazy_module("missing.js", ["ext-pricing"])),
            "extension `ext`: module `missing.js` isn't in its embedded files",
        ),
        (
            ext(|e| e.module("eager.js").lazy_module("pricing.css", ["ext-pricing"])),
            "extension `ext`: module `pricing.css` must end in `.js` or `.mjs`",
        ),
        (
            ext(|e| e.module("pricing.js").lazy_module("pricing.js", ["ext-pricing"])),
            "extension `ext`: `pricing.js` is listed twice",
        ),
        (
            ext(|e| {
                e.module("eager.js")
                    .element("ext-pricing")
                    .lazy_module("pricing.js", ["ext-pricing"])
            }),
            "extension `ext`: element `ext-pricing` is declared twice",
        ),
        (
            ext(|e| {
                e.module("eager.js")
                    .element("ext-a")
                    .lazy_module("pricing.js", Vec::<String>::new())
            }),
            "extension `ext`: lazy module `pricing.js` declares no element; name the elements it defines",
        ),
        (
            ext(|e| e.module("eager.js").lazy_module("pricing.js", ["shop-pricing"])),
            "extension `ext`: element `shop-pricing` must start with `ext-`",
        ),
        (
            ext(|e| e),
            "extension `ext`: add an entry module with `.module(\"ext.js\")` or `.lazy_module(..)`",
        ),
    ] {
        let error = extension_refused(extension).await;
        assert!(error.contains(problem), "{problem} in: {error}");
    }
}

fn inspect_app() -> Application {
    CASE.set(Case::Valid);
    app(vec![web().extension(extension())]).create()
}

#[laravel::test(app = inspect_app)]
async fn inspect_lists_lazy_modules_and_form_sites(app: Application) {
    let run = app.command("backroom:inspect --extensions").await;
    run.assert_successful();
    let output = run.output();
    for line in [
        "ext (ABI 1): modules eager.js; lazy pricing.js: ext-pricing, ext-lazy\n",
        "  element ext-pricing: form m56-rows.Main\n",
        "  element ext-meta: form m56-rows.meta\n",
        "  element ext-locked: form m56-rows.Locked\n",
        "  element ext-lazy: unused\n",
    ] {
        assert!(output.contains(line), "{line:?} in:\n{output}");
    }
    let json = app.command("backroom:inspect --extensions --json").await;
    json.assert_successful();
    let report: serde_json::Value = serde_json::from_str(json.output()).expect("json");
    let extension = &report["extensions"][0];
    assert_eq!(
        extension["lazy_modules"],
        serde_json::json!([{ "path": "pricing.js", "elements": ["ext-pricing", "ext-lazy"] }])
    );
    let pricing = extension["elements"]
        .as_array()
        .expect("elements")
        .iter()
        .find(|element| element["tag"] == "ext-pricing")
        .expect("ext-pricing");
    assert_eq!(pricing["lazy"], "pricing.js");
    assert_eq!(pricing["uses"], serde_json::json!(["form m56-rows.Main"]));
    let meta = extension["elements"]
        .as_array()
        .expect("elements")
        .iter()
        .find(|element| element["tag"] == "ext-meta")
        .expect("ext-meta");
    assert!(meta.get("lazy").is_none(), "{meta}");
}

fn eager_inspect_app() -> Application {
    CASE.set(Case::Valid);
    let eager = Extension::new("ext", laravel::embed!("tests/m56_ext"))
        .abi(1)
        .module("eager.js")
        .element("ext-pricing")
        .element("ext-meta")
        .element("ext-locked")
        .stylesheet("pricing.css");
    app(vec![web().extension(eager)]).create()
}

#[laravel::test(app = eager_inspect_app)]
async fn an_extension_without_lazy_modules_reports_as_before(app: Application) {
    let run = app.command("backroom:inspect --extensions").await;
    run.assert_successful();
    assert!(
        run.output()
            .contains("ext (ABI 1): modules eager.js; stylesheets pricing.css\n"),
        "{}",
        run.output()
    );
    let json = app.command("backroom:inspect --extensions --json").await;
    let report: serde_json::Value = serde_json::from_str(json.output()).expect("json");
    assert!(report["extensions"][0].get("lazy_modules").is_none(), "{report}");
}

fn lazy_only_inspect_app() -> Application {
    CASE.set(Case::Valid);
    let lazy = Extension::new("ext", laravel::embed!("tests/m56_ext"))
        .abi(1)
        .lazy_module("pricing.js", ["ext-pricing"])
        .lazy_module("other.js", ["ext-meta", "ext-locked"]);
    app(vec![web().extension(lazy)]).create()
}

#[laravel::test(app = lazy_only_inspect_app)]
async fn a_lazy_only_extension_prints_no_bare_modules(app: Application) {
    let run = app.command("backroom:inspect --extensions").await;
    run.assert_successful();
    assert!(
        run.output()
            .contains("ext (ABI 1): lazy pricing.js: ext-pricing; lazy other.js: ext-meta, ext-locked\n"),
        "{}",
        run.output()
    );
    assert!(
        !run.output().contains("modules \n") && !run.output().contains("modules ;"),
        "{}",
        run.output()
    );
}

/// How [`Shaped`] lays out its fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    /// A top-level bound panel with an empty name.
    EmptyName,
    /// A bound panel whose fields name two tabs of their own.
    SplitTabs,
    /// The same panel with its fields on one tab, its own: valid.
    OneTab,
    /// Fields on two tabs that never share a form (one only on create, one only on edit): valid.
    ByMode,
    /// The same, with the edit form showing both: refused.
    EditSplit,
}

thread_local! {
    static SHAPE: Cell<Shape> = const { Cell::new(Shape::OneTab) };
}

/// A resource whose hand-built layout is [`SHAPE`]'s.
struct Shaped {
    store: ModelStore<common::Article>,
}

fn shaped_fields() -> Vec<backroom::schema::FieldDef> {
    let mut fields = common::article_fields();
    fields.retain(|field| field.name != "related_id");
    for field in &mut fields {
        match (SHAPE.get(), field.name.as_str()) {
            (Shape::EmptyName, "title" | "status") => field.panel = Some(String::new()),
            (Shape::SplitTabs | Shape::OneTab | Shape::ByMode | Shape::EditSplit, "title") => {
                field.panel = Some("Copy".to_owned());
                field.tab = Some("main".to_owned());
            }
            (Shape::SplitTabs, "status") => {
                field.panel = Some("Copy".to_owned());
                field.tab = Some("audit".to_owned());
            }
            (Shape::OneTab, "status") => {
                field.panel = Some("Copy".to_owned());
                field.tab = Some("main".to_owned());
            }
            (Shape::ByMode | Shape::EditSplit, "status") => {
                field.panel = Some("Copy".to_owned());
                field.tab = Some("audit".to_owned());
                field.hide_on_create = true;
            }
            _ => {}
        }
        if SHAPE.get() == Shape::ByMode && field.name == "title" {
            field.hide_on_update = true;
        }
    }
    fields
}

impl Resource for Shaped {
    type Store = ModelStore<common::Article>;

    fn slug(&self) -> &'static str {
        "m56-shaped"
    }
    fn label(&self) -> &'static str {
        "Shaped"
    }
    fn plural_label(&self) -> &'static str {
        "Shaped"
    }
    fn fields(&self) -> Vec<backroom::schema::FieldDef> {
        shaped_fields()
    }
    fn layout(&self) -> backroom::fields::layout::FormLayout {
        use backroom::fields::layout::{FormLayout, FormPanel, FormTab};
        match SHAPE.get() {
            Shape::EmptyName => FormLayout::new(Vec::new(), vec![FormPanel::new("").form_element("ext-meta")]),
            Shape::SplitTabs | Shape::OneTab | Shape::ByMode | Shape::EditSplit => FormLayout::new(
                vec![FormTab::new("main", "Main"), FormTab::new("audit", "Audit")],
                vec![FormPanel::new("Copy").form_element("ext-meta")],
            ),
        }
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
}

async fn boot_shaped(shape: Shape) -> Result<(), String> {
    SHAPE.set(shape);
    let panel = BackroomPanel::new("m56")
        .id("main")
        .web_path("/m56")
        .admin_roles(["admin"])
        .resource(Shaped {
            store: ModelStore::read_only(shaped_fields()),
        })
        .extension(extension());
    boot(vec![panel]).await
}

#[laravel::test]
async fn a_bound_panel_with_an_empty_name_is_refused() {
    let error = boot_shaped(Shape::EmptyName).await.expect_err("an empty name");
    assert!(
        error.contains(
            "form element of panel `` of resource `m56-shaped`: a panel with an empty name draws its fields in the \
             untitled card, which no element binds; name the panel, or bind an untitled group (`f.group(\"key\", \
             ..)`, `FormPanel::group(\"key\")`)"
        ),
        "{error}"
    );
}

#[laravel::test]
async fn a_bound_panel_split_across_tabs_is_refused() {
    let error = boot_shaped(Shape::SplitTabs).await.expect_err("two tabs");
    assert!(
        error.contains(
            "form element of panel `Copy` of resource `m56-shaped`: on the create form its fields are on the tab \
             \"Main\" and on the tab \"Audit\", and one element edits them in one place; drop the fields' own tabs, \
             or split the panel"
        ),
        "{error}"
    );
    let error = boot_shaped(Shape::EditSplit).await.expect_err("two tabs on edit");
    assert!(
        error.contains("on the edit form its fields are on the tab \"Main\" and on the tab \"Audit\""),
        "{error}"
    );
    boot_shaped(Shape::OneTab).await.expect("one tab boots");
}

#[laravel::test]
async fn a_bound_panel_whose_tabs_never_share_a_form_boots() {
    boot_shaped(Shape::ByMode)
        .await
        .expect("each form shows one tab's members");
}
