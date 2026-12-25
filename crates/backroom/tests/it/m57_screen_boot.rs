//! Screens at boot: each mode declared once; an index screen's fields are fields a list carries;
//! a create or edit screen claims fields of that mode's form, none of a kind that keeps
//! backroom's own editor, none in the aside, and a panel another form element edits whole or not
//! at all. A screen's tag is declared (tolerated undeclared on a headless panel), not a shell
//! tag, may be lazy, and serves its role only: a create or edit screen may share a form element's
//! tag. `inspect` reports each mode for the actor and the sites in `--extensions`.

use std::cell::Cell;

use backroom::prelude::*;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;

use crate::common;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Case {
    Valid,
    IndexTwice,
    IndexAcrossCalls,
    IndexRepeated,
    IndexUnknown,
    IndexWriteOnly,
    IndexInline,
    CreateHidden,
    CreateFile,
    EditKey,
    EditAside,
    PartialPanel,
    Undeclared,
    Shell,
    IndexAlsoDetail,
    IndexAlsoControl,
    ThreeRoles,
}

thread_local! {
    static CASE: Cell<Case> = const { Cell::new(Case::Valid) };
}

fn case() -> Case {
    CASE.get()
}

pub mod rows {
    use backroom::prelude::*;
    use laravel::model::{BelongsTo, model};

    use super::{Case, case};

    #[model(table = "m57_lines")]
    #[derive(Admin)]
    pub struct M57Line {
        pub id: i64,
        pub row_id: i64,
        pub sku: String,
        #[belongs_to]
        pub row: BelongsTo<M57Row>,
    }

    #[backroom::resource]
    impl ModelResource for M57Line {
        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }

    #[model(table = "m57_rows")]
    #[derive(Admin)]
    pub struct M57Row {
        pub id: i64,
        pub title: String,
        pub status: String,
        pub price: i64,
        pub sale: Option<i64>,
        pub note: Option<String>,
        #[serde(skip)]
        pub secret: Option<laravel::hash::PasswordHash>,
        pub photo: Option<String>,
        pub code: Option<String>,
        pub made: Option<String>,
    }

    #[backroom::resource]
    impl ModelResource for M57Row {
        fn options(o: &mut Options<Self>) {
            o.title(M57Row::title);
            let c = case();
            o.screens(|s| {
                let index_tag = match c {
                    Case::IndexAlsoDetail | Case::ThreeRoles => "ext-review",
                    Case::Undeclared => "ext-nowhere",
                    Case::Shell => "ext-tour",
                    _ => "ext-board",
                };
                let index = s.index(index_tag, (M57Row::title, M57Row::status, "shout"));
                match c {
                    Case::IndexRepeated => {
                        index.optional(M57Row::title);
                    }
                    Case::IndexUnknown => {
                        index.optional("nope");
                    }
                    Case::IndexWriteOnly => {
                        index.optional(M57Row::secret);
                    }
                    Case::IndexInline => {
                        index.optional("lines");
                    }
                    _ => {
                        index.optional(M57Row::note).label("Board");
                    }
                }
                if c == Case::IndexTwice {
                    s.index("ext-other", M57Row::title);
                }
                s.detail("ext-review").label("Review");
                // The create screen shares the Pricing panel's form element tag, and leaves it whole.
                let create = match c {
                    Case::CreateHidden => s.create("ext-pricing", (M57Row::title, M57Row::made)),
                    Case::CreateFile => s.create("ext-pricing", (M57Row::title, M57Row::photo)),
                    _ => s.create("ext-pricing", (M57Row::title, M57Row::status)),
                };
                create.label("Compose");
                match c {
                    Case::EditKey => {
                        s.edit("ext-compose", (M57Row::title, M57Row::id));
                    }
                    Case::EditAside => {
                        s.edit("ext-compose", (M57Row::title, M57Row::code));
                    }
                    Case::PartialPanel => {
                        s.edit("ext-compose", (M57Row::title, M57Row::price));
                    }
                    _ => {
                        s.edit("ext-compose", (M57Row::title, M57Row::price, M57Row::sale));
                    }
                }
            });
            if c == Case::IndexAcrossCalls {
                o.screens(|s| {
                    s.index("ext-other", M57Row::title);
                });
            }
        }

        fn fields(f: &mut Fields<Self>) {
            let c = case();
            f.field(M57Row::title);
            f.field(M57Row::status);
            f.computed("shout", (M57Row::title,), |(title,): (String,)| title.to_uppercase());
            f.field(M57Row::note);
            f.field(M57Row::secret).password();
            f.field(M57Row::photo).image();
            f.field(M57Row::made).hide_on_create();
            f.inline_related("lines", M57Line::row_id).fields(M57Line::sku);
            // On create, `sale` isn't on the form: `price` alone is the whole panel there.
            f.panel("Pricing", |f| {
                f.field(M57Row::price);
                f.field(M57Row::sale).hide_on_create();
            })
            .form_element("ext-pricing");
            f.panel("Side", |f| {
                f.field(M57Row::code);
            })
            .aside();
            if matches!(c, Case::IndexAlsoControl | Case::ThreeRoles) {
                f.field(M57Row::note).element(if c == Case::ThreeRoles {
                    "ext-review"
                } else {
                    "ext-board"
                });
            }
        }

        fn policy() -> Policy<Self> {
            Policy::admins().allow(["viewer"], Ops::READ)
        }
    }

    /// A screen claims up to 24 typed columns at once.
    #[allow(dead_code)]
    fn wide(s: &mut backroom::model_resource::Screens<M57Row>) {
        use M57Row as W;
        s.create(
            "ext-wide",
            (
                W::title,
                W::title,
                W::title,
                W::title,
                W::title,
                W::title,
                W::title,
                W::title,
                W::title,
                W::title,
                W::title,
                W::title,
                W::title,
                W::title,
                W::title,
                W::title,
                W::title,
                W::title,
                W::title,
                W::title,
                W::title,
                W::title,
                W::title,
                W::title,
            ),
        );
    }

    pub const MODULE: &str = module_path!();
}

/// An eager entry with the detail and edit tags, a lazy one with the index and create tags.
fn extension() -> Extension {
    Extension::new("ext", laravel::embed!("tests/m57_ext"))
        .abi(1)
        .module("eager.js")
        .lazy_module("screens.js", ["ext-board", "ext-pricing"])
        .element("ext-review")
        .element("ext-compose")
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
    BackroomPanel::new("m57")
        .id("main")
        .web_path("/m57")
        .admin_roles(["admin"])
        .discover(rows::MODULE)
}

fn headless() -> BackroomPanel {
    BackroomPanel::new("m57 ops")
        .id("ops")
        .api("/api/m57/v2")
        .admin_roles(["admin"])
        .no_web()
        .discover(rows::MODULE)
}

async fn refused(case: Case) -> String {
    CASE.set(case);
    let error = boot(vec![web().extension(extension())])
        .await
        .expect_err(&format!("{case:?} boots"));
    assert!(error.contains("main"), "{case:?}: the panel is named: {error}");
    error
}

const INDEX: &str = "index screen of resource `m57-rows`";
const CREATE: &str = "create screen of resource `m57-rows`";
const EDIT: &str = "edit screen of resource `m57-rows`";

#[laravel::test]
async fn screens_name_fields_of_their_mode() {
    CASE.set(Case::Valid);
    boot(vec![web().extension(extension())])
        .await
        .expect("an index of list fields, a detail, a create sharing a form element's tag, a whole panel on edit");
    for (case, problem) in [
        (
            Case::IndexTwice,
            format!("{INDEX} is declared twice (`ext-board`, then `ext-other`); keep one `s.index(..)`"),
        ),
        (
            Case::IndexAcrossCalls,
            format!("{INDEX} is declared twice (`ext-board`, then `ext-other`); keep one `s.index(..)`"),
        ),
        (Case::IndexRepeated, format!("{INDEX} names `title` twice")),
        (
            Case::IndexUnknown,
            format!("{INDEX}: `nope` isn't a field of the resource"),
        ),
        (
            Case::IndexWriteOnly,
            format!(
                "{INDEX}: `secret` is a write-only field, which a list doesn't carry; draw it from the record page"
            ),
        ),
        (
            Case::IndexInline,
            format!("{INDEX}: `lines` is an inline field, which a list doesn't carry; draw it from the record page"),
        ),
        (
            Case::CreateHidden,
            format!("{CREATE}: `made` isn't on the create form (hidden on create); drop it from the claim"),
        ),
        (
            Case::CreateFile,
            format!(
                "{CREATE}: field `photo` is a file, which keeps backroom's upload control; leave it out of the claim \
                 and it renders below the screen"
            ),
        ),
        (
            Case::EditKey,
            format!("{EDIT}: `id` isn't on the edit form (the key); drop it from the claim"),
        ),
        (
            Case::EditAside,
            format!(
                "{EDIT}: `code` is in the aside, which shows read-only values beside the form; leave it out of the \
                 claim"
            ),
        ),
        (
            Case::PartialPanel,
            format!(
                "{EDIT} claims `price` but not `sale` of the panel \"Pricing\", which `ext-pricing` edits; claim all \
                 of its fields or none"
            ),
        ),
    ] {
        let error = refused(case).await;
        assert!(error.contains(&problem), "{case:?}: {problem} in: {error}");
        assert_eq!(
            error.matches("screen of resource").count(),
            1,
            "{case:?}: one problem: {error}"
        );
    }
}

#[laravel::test]
async fn a_screens_tag_is_declared_and_serves_its_role_only() {
    let error = refused(Case::Undeclared).await;
    assert!(
        error.contains(&format!(
            "{INDEX} uses element `ext-nowhere`, which no extension on this panel declares; add \
             `.element(\"ext-nowhere\")` or `.lazy_module(.., [\"ext-nowhere\"])` to its `Extension`"
        )),
        "{error}"
    );
    CASE.set(Case::Undeclared);
    boot(vec![headless()]).await.expect("headless, nothing declared");
    let error = refused(Case::Shell).await;
    assert!(
        error.contains(&format!(
            "{INDEX} uses element `ext-tour`, which extension `ext` declares as a shell element"
        )),
        "{error}"
    );
    for (case, problem) in [
        (
            Case::IndexAlsoDetail,
            "element `ext-review` is the index screen of resource `m57-rows` and also the detail screen of resource \
             `m57-rows`; use two tags",
        ),
        (
            Case::IndexAlsoControl,
            "element `ext-board` is the index screen of resource `m57-rows` and also the control of field `note` of \
             resource `m57-rows`; use two tags",
        ),
        // Three roles, one problem, naming the first other use.
        (
            Case::ThreeRoles,
            "element `ext-review` is the index screen of resource `m57-rows` and also the control of field `note` of \
             resource `m57-rows`; use two tags",
        ),
    ] {
        let error = refused(case).await;
        assert!(error.contains(problem), "{case:?}: {problem} in: {error}");
        assert_eq!(
            error.matches("use two tags").count(),
            1,
            "{case:?}: one problem: {error}"
        );
    }
}

fn inspect_app() -> Application {
    CASE.set(Case::Valid);
    app(vec![web().extension(extension())]).create()
}

#[laravel::test(app = inspect_app)]
async fn inspect_reports_each_mode_for_the_actor(app: Application) {
    let run = app.command("backroom:inspect --extensions").await;
    run.assert_successful();
    let output = run.output();
    for line in [
        "  element ext-board: screen m57-rows.index\n",
        "  element ext-review: screen m57-rows.detail\n",
        "  element ext-pricing: form m57-rows.Pricing, screen m57-rows.create\n",
        "  element ext-compose: screen m57-rows.edit\n",
    ] {
        assert!(output.contains(line), "{line:?} in:\n{output}");
    }

    let admin = app
        .command("backroom:inspect m57-rows --kind human --role admin --json")
        .await;
    admin.assert_successful();
    let report: serde_json::Value = serde_json::from_str(admin.output()).expect("json");
    assert_eq!(
        report["screens"],
        serde_json::json!({
            "index": { "tag": "ext-board", "label": "Board", "fields": ["title", "status", "shout", "note"] },
            "detail": { "tag": "ext-review", "label": "Review" },
            "create": {
                "tag": "ext-pricing",
                "label": "Compose",
                "fields": ["title", "status"],
                "native": ["note", "secret", "photo", "price", "code", "lines"],
            },
            "edit": {
                "tag": "ext-compose",
                "fields": ["title", "price", "sale"],
                "native": ["status", "note", "secret", "photo", "made", "code", "lines"],
            },
        })
    );
    let viewer = app
        .command("backroom:inspect m57-rows --kind human --role viewer --json")
        .await;
    viewer.assert_successful();
    let report: serde_json::Value = serde_json::from_str(viewer.output()).expect("json");
    assert_eq!(
        report["screens"]["create"],
        serde_json::json!({ "omitted": "this actor may not create" })
    );
    assert_eq!(
        report["screens"]["edit"],
        serde_json::json!({ "omitted": "this actor may not update" })
    );
    assert_eq!(report["screens"]["detail"]["tag"], "ext-review");

    let text = app.command("backroom:inspect m57-rows --kind human --role admin").await;
    let output = text.output();
    for line in [
        "Screens\n",
        "  index ext-board: title, status, shout, note\n",
        "  create ext-pricing: title, status; native: note, secret, photo, price, code, lines\n",
    ] {
        assert!(output.contains(line), "{line:?} in:\n{output}");
    }
}

fn headless_app() -> Application {
    CASE.set(Case::Valid);
    app(vec![headless().extension(extension())]).create()
}

#[laravel::test(app = headless_app)]
async fn a_headless_panel_gets_no_screens(app: Application) {
    let run = app
        .command("backroom:inspect m57-rows --kind human --role admin --json --panel ops")
        .await;
    run.assert_successful();
    let report: serde_json::Value = serde_json::from_str(run.output()).expect("json");
    for mode in ["index", "detail", "create", "edit"] {
        assert_eq!(
            report["screens"][mode],
            serde_json::json!({ "omitted": "headless panel" }),
            "{mode}"
        );
    }
}
