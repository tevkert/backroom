//! `backroom:extension`'s form element and screen starters, its usage errors, and how `--types`
//! picks its panel, compares with `--check` and leaves every other file alone.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::common;
use crate::m58_types::{self, snapshot, types};
use backroom::prelude::*;
use laravel::testing::prelude::*;

/// Runs `backroom:extension <args> --dir <dir>`.
async fn run(app: &Application, dir: &Path, args: &[&str]) -> laravel::testing::TestCommandResult {
    let mut line: Vec<String> = vec!["backroom:extension".to_owned()];
    line.extend(args.iter().map(|arg| (*arg).to_owned()));
    line.extend(["--dir".to_owned(), dir.display().to_string()]);
    app.command_args(line).await
}

/// A placeholder the generator left (JSDoc's `{{ a: T }}` object types aren't one).
fn unfilled(text: &str) -> Option<&'static str> {
    [
        "{{tag}}",
        "{{id}}",
        "{{class}}",
        "{{kind}}",
        "{{what}}",
        "{{alias}}",
        "{{binding}}",
    ]
    .into_iter()
    .find(|placeholder| text.contains(placeholder))
}

/// What a run printed, on stdout and stderr.
fn all(result: &laravel::testing::TestCommandResult) -> String {
    format!("{}{}", result.output(), result.error_output())
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// `kinds` again on `portal`, with two fields, and a resource only `portal` serves.
pub mod portal {
    use crate::m58_types::kinds::M58Kind;
    use backroom::prelude::*;
    use laravel::model::model;

    pub const MODULE: &str = module_path!();

    pub struct Portal;

    impl backroom::PanelMarker for Portal {
        const ID: &'static str = "portal";
    }

    #[backroom::resource]
    impl ModelResource<Portal> for M58Kind {
        fn options(o: &mut Options<Self>) {
            o.slug("kinds");
        }

        fn fields(f: &mut Fields<Self>) {
            f.only((M58Kind::name, M58Kind::qty));
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }

    #[model(table = "m58_desks")]
    #[derive(Admin)]
    pub struct M58Desk {
        pub id: i64,
        pub topic: String,
    }

    #[backroom::resource]
    impl ModelResource for M58Desk {
        fn options(o: &mut Options<Self>) {
            o.slug("desks");
        }
    }
}

/// `main` (every types fixture), `portal` and a panel with no browser mount.
fn panels() -> Application {
    common::configure_panels(vec![
        m58_types::one_panel(),
        BackroomPanel::new("Portal")
            .id("portal")
            .web_path("/portal")
            .admin_roles(["admin"])
            .discover(portal::MODULE),
        BackroomPanel::new("Api").id("api").no_web().admin_roles(["admin"]),
    ])
    .create()
}

/// One panel, with no browser mount.
fn headless() -> Application {
    common::configure_panels(vec![BackroomPanel::new("Api").no_web().admin_roles(["admin"])]).create()
}

fn one_panel() -> Application {
    common::configure_with(m58_types::one_panel()).create()
}

/// The kit sync, its check and a starter don't read the panels: they need no `--panel` with
/// several panels, or with no browser mount at all.
async fn kit_and_starters_need_no_panel(app: &Application) {
    let temp = tempfile::tempdir().expect("tempdir");
    let dir = temp.path();
    run(app, dir, &[]).await.assert_successful();
    run(app, dir, &["--check"]).await.assert_successful();
    run(app, dir, &["acme-rating", "--kind", "field"])
        .await
        .assert_successful();
    run(app, dir, &["acme-pricing", "--kind", "form"])
        .await
        .assert_successful();
    run(app, dir, &["acme-board", "--kind", "screen", "--mode", "index"])
        .await
        .assert_successful();
}

#[laravel::test(app = panels)]
async fn the_kit_and_starters_need_no_panel_in_a_multi_panel_app(app: Application) {
    kit_and_starters_need_no_panel(&app).await;
}

#[laravel::test(app = headless)]
async fn the_kit_and_starters_need_no_panel_in_a_headless_app(app: Application) {
    kit_and_starters_need_no_panel(&app).await;
}

#[laravel::test(app = one_panel)]
async fn form_and_screen_starters_are_lazy_entries_of_their_own(app: Application) {
    let temp = tempfile::tempdir().expect("tempdir");
    let dir = temp.path();
    for (tag, args, call, alias, registration) in [
        (
            "shop-pricing",
            vec!["--kind", "form"],
            "defineFormElement('shop-pricing', spec)",
            "BindingSpecs['<panel or group>']",
            vec![
                "    f.panel(\"Pricing\", |f| { f.field(Model::price); }).form_element(\"shop-pricing\")",
                "    f.group(\"prices\", |f| { f.field(Model::price); }).form_element(\"shop-pricing\")",
            ],
        ),
        (
            "shop-board",
            vec!["--kind", "screen", "--mode", "index"],
            "defineScreen('shop-board', spec)",
            "IndexSpec",
            vec!["    o.screens(|s| { s.index(\"shop-board\", (Model::a, Model::b)); });"],
        ),
        (
            "shop-review",
            vec!["--kind", "screen", "--mode", "detail"],
            "defineScreen('shop-review', spec)",
            "DetailSpec",
            vec!["    o.screens(|s| { s.detail(\"shop-review\"); });"],
        ),
        (
            "shop-compose",
            vec!["--kind", "screen", "--mode", "form"],
            "defineFormElement('shop-compose', spec)",
            "FormSpec",
            vec![
                "    o.screens(|s| { s.create(\"shop-compose\", (Model::a, Model::b)); s.edit(\"shop-compose\", (Model::a, Model::b)); });",
            ],
        ),
    ] {
        let mut line = vec![tag];
        line.extend(args.iter().copied());
        let result = run(&app, dir, &line).await;
        result.assert_successful();
        let output = all(&result);
        let element = read(&dir.join("shop").join(format!("{tag}.js")));
        assert!(element.contains(call), "{element}");
        assert!(element.contains("from '/vendor/backroom/kit/v1/kit.js'"), "{element}");
        assert!(unfilled(&element).is_none(), "every placeholder filled: {element}");
        // The instruction names the kit's typedef right above it and gives the line that replaces it.
        let lines: Vec<&str> = element.lines().collect();
        let at = lines
            .iter()
            .position(|line| line.ends_with(", replace the typedef above with:"))
            .unwrap_or_else(|| panic!("{tag} says which typedef to replace: {element}"));
        assert!(
            lines[at - 1].starts_with("/** @typedef {import('/vendor/backroom/kit/v1/kit.js')")
                && lines[at - 1].ends_with("} Spec */"),
            "{tag}: {}",
            lines[at - 1]
        );
        assert_eq!(
            lines[at + 1],
            format!("// /** @typedef {{import('../_types/<panel>/<resource>.js').{alias}}} Spec */"),
            "{tag}"
        );
        let test = read(&dir.join("_tests").join(format!("{tag}.test.mjs")));
        assert!(test.contains(&format!("await import('../shop/{tag}.js')")), "{test}");
        assert!(test.contains("scenario"), "the four states: {test}");
        assert!(unfilled(&test).is_none(), "{test}");
        // No entry module: the element file is its own lazy entry.
        assert!(!dir.join("shop/shop.js").exists(), "no eager entry for {tag}");
        assert!(!output.contains("Add `import"), "{output}");
        for wanted in [
            format!(
                "    Extension::new(\"shop\", laravel::embed!(\"extensions/shop\")).abi(1).lazy_module(\"{tag}.js\", [\"{tag}\"])"
            ),
            format!("    .lazy_module(\"shop-forms.js\", [\"{tag}\", \"shop-other\"])"),
            "An extension with only lazy modules declares no `.element(..)`.".to_owned(),
            "    println!(\"cargo::rerun-if-changed=extensions\");".to_owned(),
            "    npm i -D jsdom".to_owned(),
            "    node --test \"extensions/_tests/*.test.mjs\"".to_owned(),
            "    backroom:extension --types <resource>".to_owned(),
        ]
        .into_iter()
        .chain(registration.iter().map(|line| (*line).to_owned()))
        {
            assert!(output.contains(&wanted), "{tag} prints `{wanted}`:\n{output}");
        }

        // Written once: a second run refuses and writes nothing.
        let before = snapshot(dir);
        let again = run(&app, dir, &line).await;
        again.assert_exit_code(1);
        assert_eq!(snapshot(dir), before, "nothing written");
    }
    assert!(dir.join("jsconfig.json").exists());
    for name in ["kit.js", "kit.d.ts", "abi.d.ts", "testing.js", "testing.d.ts"] {
        assert!(dir.join("_kit").join(name).exists(), "{name} synced");
    }

    // With an eager entry there, the form or screen starter says not to import it.
    run(&app, dir, &["shop-rating", "--kind", "field"])
        .await
        .assert_successful();
    assert_eq!(read(&dir.join("shop/shop.js")), "import './shop-rating.js'\n");
    let result = run(&app, dir, &["shop-sheet", "--kind", "screen", "--mode", "detail"]).await;
    result.assert_successful();
    let entry = dir.join("shop/shop.js");
    assert!(
        all(&result).contains(&format!(
            "Don't import `shop-sheet.js` from `{}`: it's a lazy entry of its own.",
            entry.display()
        )),
        "{}",
        all(&result)
    );
    assert_eq!(read(&entry), "import './shop-rating.js'\n", "the entry is left alone");
}

#[laravel::test(app = one_panel)]
async fn usage_errors_exit_2_and_write_nothing(app: Application) {
    let temp = tempfile::tempdir().expect("tempdir");
    let dir = temp.path();
    let cases: Vec<(Vec<&str>, &str)> = vec![
        (
            vec!["shop-x", "--kind", "screen"],
            "Give `--mode index`, `detail` or `form`.",
        ),
        (
            vec!["shop-x", "--kind", "field", "--mode", "index"],
            "`--mode` goes with `--kind screen`.",
        ),
        (
            vec!["shop-x", "--kind", "form", "--mode", "form"],
            "`--mode` goes with `--kind screen`.",
        ),
        (
            vec!["shop-x", "--kind", "screen", "--mode", "board"],
            "`--mode board` isn't one of `index`, `detail` or `form`.",
        ),
        (vec!["--mode", "index"], "Give the element's tag."),
        (vec!["--panel", "main"], "`--panel` goes with `--types`."),
        (
            vec!["shop-x", "--kind", "form", "--panel", "main"],
            "`--panel` goes with `--types`.",
        ),
    ];
    let mut cases = cases;
    for extra in [
        vec!["shop-x"],
        vec!["--kind", "form"],
        vec!["--mode", "index"],
        vec!["--extension", "shop"],
    ] {
        for check in [false, true] {
            let mut line = vec!["--types", "kinds"];
            line.extend(extra.iter().copied());
            if check {
                line.push("--check");
            }
            cases.push((
                line,
                "`--types` writes types only; generate the element in another run.",
            ));
        }
    }
    for (args, message) in cases {
        let result = run(&app, dir, &args).await;
        result.assert_exit_code(2);
        assert!(all(&result).contains(message), "{args:?}: {}", all(&result));
        assert!(snapshot(dir).is_empty(), "{args:?} wrote nothing");
    }
}

#[laravel::test(app = panels)]
async fn types_read_the_panel_named_and_need_one_with_several(app: Application) {
    let temp = tempfile::tempdir().expect("tempdir");
    let dir = temp.path();
    for (args, message) in [
        (
            vec!["kinds"],
            "This app has panels `api`, `main`, `portal`: give `--panel` (types differ by panel).",
        ),
        (
            vec!["kinds", "--panel", "desk"],
            "No panel `desk`; the panels are: api, main, portal.",
        ),
        (
            vec!["kinds", "--panel", "api"],
            "Panel `api` serves no SPA, so no extension runs there.",
        ),
        (vec!["nope", "--panel", "main"], "Panel `main` has no resource `nope`."),
        (
            vec!["desks", "--panel", "main"],
            "Panel `main` has no resource `desks`.",
        ),
        (
            vec!["makers", "--panel", "portal"],
            "Panel `portal` has no resource `makers`.",
        ),
    ] {
        let result = types(&app, dir, &args).await;
        result.assert_exit_code(2);
        assert!(all(&result).contains(message), "{args:?}: {}", all(&result));
        assert!(snapshot(dir).is_empty(), "{args:?} wrote nothing");
    }

    // Each panel's own declarations, under its own id.
    types(&app, dir, &["kinds", "--panel", "portal"])
        .await
        .assert_successful();
    let portal = read(&dir.join("_types/portal/kinds.d.ts"));
    assert!(
        portal.starts_with("// backroom:extension --types kinds --panel portal (ABI 1)."),
        "{portal}"
    );
    assert!(portal.contains("readonly \"qty\""), "{portal}");
    assert!(
        !portal.contains("readonly \"ratio\""),
        "portal's impl has two fields: {portal}"
    );
    types(&app, dir, &["kinds", "--panel", "main"])
        .await
        .assert_successful();
    assert!(read(&dir.join("_types/main/kinds.d.ts")).contains("readonly \"ratio\""));
    types(&app, dir, &["desks", "--panel", "portal"])
        .await
        .assert_successful();
}

#[laravel::test(app = one_panel)]
async fn one_panel_writes_the_same_file_with_or_without_its_id(app: Application) {
    let temp = tempfile::tempdir().expect("tempdir");
    let dir = temp.path();
    types(&app, dir, &["orders"]).await.assert_successful();
    let without = snapshot(dir);
    types(&app, dir, &["orders", "--panel", "main"])
        .await
        .assert_successful();
    assert_eq!(snapshot(dir), without);
    assert_eq!(without.keys().collect::<Vec<_>>(), ["_types/main/orders.d.ts"]);
    let text = String::from_utf8(without["_types/main/orders.d.ts"].clone()).expect("utf-8");
    assert!(
        text.starts_with("// backroom:extension --types orders --panel main (ABI 1)."),
        "{text}"
    );
    types(&app, dir, &["orders", "--panel", "nope"])
        .await
        .assert_exit_code(2);
}

#[laravel::test(app = one_panel)]
async fn check_compares_and_writes_nothing(app: Application) {
    let temp = tempfile::tempdir().expect("tempdir");
    let dir = temp.path();
    let path = dir.join("_types/main/orders.d.ts");

    // Missing: exit 1, the update command (with `--dir`, quoted when it needs it), nothing written.
    let spaced = dir.join("with space");
    for (at, shown) in [
        (dir.to_path_buf(), format!(" --dir {}", dir.display())),
        (spaced.clone(), format!(" --dir '{}'", spaced.display())),
    ] {
        let result = types(&app, &at, &["orders", "--check"]).await;
        result.assert_exit_code(1);
        assert!(all(&result).contains("Out of date or missing: "), "{}", all(&result));
        assert!(
            all(&result).contains(&format!(
                "Run `backroom:extension --types orders --panel main{shown}` to update it."
            )),
            "{}",
            all(&result)
        );
        assert!(snapshot(dir).is_empty(), "nothing written");
    }

    // Current: exit 0 whatever `_kit/` holds (here, nothing), nothing written.
    types(&app, dir, &["orders"]).await.assert_successful();
    let written = snapshot(dir);
    let result = types(&app, dir, &["orders", "--check"]).await;
    result.assert_successful();
    assert_eq!(snapshot(dir), written);

    // Changed: exit 1, left as it was.
    let text = read(&path);
    std::fs::write(&path, text.replace("\"quantity\"", "\"quantity2\"")).expect("edit");
    let edited = snapshot(dir);
    types(&app, dir, &["orders", "--check"]).await.assert_exit_code(1);
    assert_eq!(snapshot(dir), edited, "the edit stays");

    // A file another backroom version wrote from the same declarations is current: the header
    // records the ABI, never the crate's version.
    std::fs::write(&path, &text).expect("restore");
    assert!(!text.contains(env!("CARGO_PKG_VERSION")), "{text}");
    types(&app, dir, &["orders", "--check"]).await.assert_successful();
}

#[laravel::test(app = one_panel)]
async fn types_touch_only_their_own_file(app: Application) {
    let temp = tempfile::tempdir().expect("tempdir");
    let dir = temp.path();
    // An app with an element, its test, an entry, a config and an older kit.
    run(&app, dir, &["kinds-rating", "--kind", "field"])
        .await
        .assert_successful();
    let kit = dir.join("_kit/kit.js");
    std::fs::write(&kit, "// an older kit\n").expect("age the kit");
    let before = snapshot(dir);

    let result = types(&app, dir, &["kinds"]).await;
    result.assert_successful();
    let path = dir.join("_types/main/kinds.d.ts");
    let mut after = snapshot(dir);
    after.remove("_types/main/kinds.d.ts");
    assert_eq!(after, before, "nothing but the types file");
    assert!(
        all(&result).contains(&format!(
            "Run `backroom:extension --dir {}` to refresh `_kit/`: the types import its declarations.",
            dir.display()
        )),
        "{}",
        all(&result)
    );
    // `--check` on the types doesn't look at `_kit/`.
    types(&app, dir, &["kinds", "--check"]).await.assert_successful();

    // A hand edit is overwritten by the next run.
    let text = read(&path);
    std::fs::write(&path, "// mine\n").expect("edit");
    let again = types(&app, dir, &["kinds"]).await;
    again.assert_successful();
    assert_eq!(read(&path), text);
    assert!(
        all(&again).contains(&format!("updated   {}", path.display())),
        "{}",
        all(&again)
    );
    let same = types(&app, dir, &["kinds"]).await;
    assert!(
        all(&same).contains(&format!("unchanged {}", path.display())),
        "{}",
        all(&same)
    );

    // With no `_kit/` at all, the same hint.
    let bare = tempfile::tempdir().expect("tempdir");
    let result = types(&app, bare.path(), &["kinds"]).await;
    result.assert_successful();
    assert!(all(&result).contains("to refresh `_kit/`"), "{}", all(&result));
    assert_eq!(
        snapshot(bare.path()).keys().collect::<Vec<_>>(),
        ["_types/main/kinds.d.ts"],
        "no `_kit/` written"
    );
}

/// The fixture's options providers, action options, `can_run` and one computed closure panic
/// when called; the run issues no query.
#[laravel::test(app = one_panel)]
async fn the_types_run_asks_nothing_and_queries_nothing(app: Application) {
    let counting = Arc::new(AtomicBool::new(false));
    let queries = Arc::new(AtomicUsize::new(0));
    let (on, count) = (Arc::clone(&counting), Arc::clone(&queries));
    app.scope(async move || {
        laravel::db::listen(move |_| {
            if on.load(Ordering::SeqCst) {
                count.fetch_add(1, Ordering::SeqCst);
            }
        });
    })
    .await;
    let temp = tempfile::tempdir().expect("tempdir");
    counting.store(true, Ordering::SeqCst);
    for slug in ["kinds", "orders"] {
        types(&app, temp.path(), &[slug]).await.assert_successful();
    }
    counting.store(false, Ordering::SeqCst);
    assert_eq!(queries.load(Ordering::SeqCst), 0, "no query during the runs");
}
