//! `backroom:extension`: an element on the kit and its test, the extension's entry, the kit's
//! synced copy under `_kit/` and a `jsconfig.json`, each in a temporary extensions directory.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::common;
use crate::m47_kit_route::require_kit;
use backroom::prelude::*;
use laravel::testing::prelude::*;

const KIT_FILES: [&str; 5] = ["kit.js", "kit.d.ts", "abi.d.ts", "testing.js", "testing.d.ts"];

fn built(name: &str) -> Vec<u8> {
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("dist/kit/v1").join(name)).expect("built kit file")
}

fn stamp() -> String {
    format!(
        "// backroom-kit-version: {} (managed by backroom:extension; edits are overwritten)\n",
        env!("CARGO_PKG_VERSION")
    )
}

/// Runs `backroom:extension <args> --dir <dir>`.
async fn run(app: &Application, dir: &Path, args: &[&str]) -> laravel::testing::TestCommandResult {
    let mut line: Vec<String> = vec!["backroom:extension".to_owned()];
    line.extend(args.iter().map(|arg| (*arg).to_owned()));
    line.extend(["--dir".to_owned(), dir.display().to_string()]);
    app.command_args(line).await
}

/// Every file under `dir`, relative, with its bytes.
fn snapshot(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let relative = path.strip_prefix(root).expect("under root").display().to_string();
                out.insert(relative, std::fs::read(&path).expect("read"));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

fn names(dir: &Path, sub: &str) -> Vec<String> {
    snapshot(&dir.join(sub)).into_keys().collect()
}

fn read(path: PathBuf) -> String {
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

#[laravel::test(app = common::create)]
async fn each_kind_writes_its_element_and_test_once_creates_the_entry_and_syncs_the_kit(app: Application) {
    require_kit();
    let temp = tempfile::tempdir().expect("tempdir");
    let dir = temp.path();
    let mut entry_created = false;
    for (tag, kind) in [
        ("acme-rating", "field"),
        ("acme-board", "widget"),
        ("acme-desk", "page"),
        ("acme-dock", "shell"),
    ] {
        let result = run(&app, dir, &[tag, "--kind", kind]).await;
        result.assert_successful();
        let output = result.output();
        let element = read(dir.join("acme").join(format!("{tag}.js")));
        assert!(
            element.contains(&format!("defineElement('{tag}', {{\n  seam: '{kind}',")),
            "{element}"
        );
        assert!(element.contains("from '/vendor/backroom/kit/v1/kit.js'"));
        assert!(!element.contains("{{"), "every placeholder filled: {element}");
        let test = read(dir.join("_tests").join(format!("{tag}.test.mjs")));
        assert!(test.contains(&format!("await import('../acme/{tag}.js')")), "{test}");
        assert!(test.contains("from '../_kit/testing.js'"));
        assert!(test.contains(&format!("mount('{tag}', {{")));
        assert!(!test.contains("{{"), "{test}");
        for written in [format!("acme/{tag}.js"), format!("_tests/{tag}.test.mjs")] {
            assert!(
                output.contains(&format!("created   {}", dir.join(&written).display())),
                "lists {written}: {output}"
            );
        }
        let entry = dir.join("acme/acme.js");
        if entry_created {
            // The entry is the author's: its `import` line is printed, not written.
            assert!(
                output.contains(&format!("Add `import './{tag}.js'` to `{}`.", entry.display())),
                "{output}"
            );
            assert_eq!(read(entry), "import './acme-rating.js'\n", "left alone");
            for name in KIT_FILES {
                assert!(
                    output.contains(&format!("unchanged {}", dir.join("_kit").join(name).display())),
                    "{output}"
                );
            }
            assert!(
                output.contains(&format!("kept      {}", dir.join("jsconfig.json").display())),
                "{output}"
            );
        } else {
            assert!(output.contains(&format!("created   {}", entry.display())), "{output}");
            assert_eq!(read(entry), format!("import './{tag}.js'\n"));
            for name in KIT_FILES {
                assert!(
                    output.contains(&format!("created   {}", dir.join("_kit").join(name).display())),
                    "{output}"
                );
            }
            assert!(
                output.contains(&format!("created   {}", dir.join("jsconfig.json").display())),
                "{output}"
            );
            entry_created = true;
        }
    }
    // Five kit files, each the built file under the version stamp.
    assert_eq!(
        names(dir, "_kit"),
        KIT_FILES
            .map(str::to_owned)
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
    );
    for name in KIT_FILES {
        let mut expected = stamp().into_bytes();
        expected.extend(built(name));
        assert!(
            std::fs::read(dir.join("_kit").join(name)).expect("kit file") == expected,
            "{name} is the stamped build"
        );
    }
    let jsconfig: serde_json::Value = serde_json::from_str(&read(dir.join("jsconfig.json"))).expect("jsconfig is JSON");
    assert_eq!(
        jsconfig["compilerOptions"]["paths"]["/vendor/backroom/kit/v1/kit.js"],
        json!(["./_kit/kit.d.ts"])
    );
    assert_eq!(jsconfig["compilerOptions"]["strict"], json!(true));
    assert_eq!(jsconfig["include"], json!(["*/**/*.js"]));
    assert_eq!(
        names(dir, "acme"),
        [
            "acme-board.js",
            "acme-desk.js",
            "acme-dock.js",
            "acme-rating.js",
            "acme.js"
        ]
    );
    assert_eq!(names(dir, "_tests").len(), 4);
}

#[laravel::test(app = common::create)]
async fn an_existing_element_or_test_refuses_the_run_and_nothing_is_written(app: Application) {
    require_kit();
    for existing in ["acme/acme-rating.js", "_tests/acme-rating.test.mjs"] {
        let temp = tempfile::tempdir().expect("tempdir");
        let dir = temp.path();
        let path = dir.join(existing);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(&path, "// mine\n").expect("write");
        let before = snapshot(dir);
        let result = run(&app, dir, &["acme-rating", "--kind", "field"]).await;
        result
            .assert_exit_code(1)
            .assert_error_output_contains(&format!("`{}` already exists.", path.display()));
        assert_eq!(
            snapshot(dir),
            before,
            "{existing}: nothing written, the kit not synced either"
        );
    }
}

#[laravel::test(app = common::create)]
async fn a_bad_name_exits_2_with_the_rule(app: Application) {
    let temp = tempfile::tempdir().expect("tempdir");
    let dir = temp.path();
    for (args, message) in [
        (
            vec!["Acme-x", "--kind", "field"],
            "The tag `Acme-x` must start with a lowercase letter.",
        ),
        (
            vec!["acme", "--kind", "field"],
            "The tag `acme` needs a `-`, as every custom element name does.",
        ),
        (
            vec!["acme-x", "--kind", "field", "--extension", "other"],
            "The tag `acme-x` must start with its extension's id: `other-`.",
        ),
        (
            vec!["acme-x"],
            "Give `--kind field`, `widget`, `page`, `shell`, `display`, `form` or `screen`.",
        ),
        (
            vec!["acme-x", "--kind", "card"],
            "`--kind card` isn't one of `field`, `widget`, `page`, `shell`, `display`, `form` or `screen`.",
        ),
        (
            vec!["acme-x", "--kind", "field", "--extension", "_kit"],
            "The extension id `_kit` isn't valid",
        ),
        (
            vec!["acme-x", "--kind", "field", "--extension", "_tests"],
            "The extension id `_tests` isn't valid",
        ),
        (vec!["--kind", "field"], "Give the element's tag."),
    ] {
        run(&app, dir, &args)
            .await
            .assert_exit_code(2)
            .assert_error_output_contains(message);
    }
    assert!(snapshot(dir).is_empty(), "nothing written");
}

#[laravel::test(app = common::create)]
async fn check_reports_a_stale_kit_and_writes_nothing_while_a_bare_run_syncs_it(app: Application) {
    require_kit();
    let temp = tempfile::tempdir().expect("tempdir");
    let dir = temp.path();
    let check = |app: &Application| {
        let app = app.clone();
        async move { run(&app, dir, &["--check"]).await }
    };
    check(&app)
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("Out of date or missing:");
    assert!(snapshot(dir).is_empty(), "--check writes nothing");

    // Without a tag, the run only syncs `_kit/`.
    let synced = run(&app, dir, &[]).await;
    synced.assert_successful();
    assert!(
        synced
            .output()
            .contains(&format!("created   {}", dir.join("_kit/kit.js").display()))
    );
    assert_eq!(
        names(dir, ""),
        KIT_FILES
            .iter()
            .map(|name| format!("_kit/{name}"))
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
    );
    check(&app)
        .await
        .assert_successful()
        .assert_error_output_contains("is up to date");
    // A tag beside `--check` is ignored: still a check.
    run(&app, dir, &["acme-x", "--kind", "field", "--check"])
        .await
        .assert_successful();
    assert!(!dir.join("acme").exists());

    std::fs::write(dir.join("_kit/abi.d.ts"), "// edited\n").expect("edit");
    let before = snapshot(dir);
    check(&app)
        .await
        .assert_exit_code(1)
        .assert_error_output_contains(&format!(
            "Out of date or missing: {}",
            dir.join("_kit/abi.d.ts").display()
        ))
        .assert_output_contains(&format!(
            "Run `backroom:extension --dir {}` to update it.",
            dir.display()
        ));
    assert_eq!(snapshot(dir), before, "the edit stays");

    std::fs::remove_file(dir.join("_kit/testing.js")).expect("delete");
    check(&app).await.assert_exit_code(1);
    let updated = run(&app, dir, &[]).await;
    updated.assert_successful();
    assert!(
        updated
            .output()
            .contains(&format!("updated   {}", dir.join("_kit/abi.d.ts").display()))
    );
    assert!(
        updated
            .output()
            .contains(&format!("created   {}", dir.join("_kit/testing.js").display()))
    );
    check(&app).await.assert_successful();
}

#[laravel::test(app = common::create)]
async fn jsconfig_is_never_overwritten(app: Application) {
    require_kit();
    let temp = tempfile::tempdir().expect("tempdir");
    let dir = temp.path();
    std::fs::write(dir.join("jsconfig.json"), "{ \"mine\": true }\n").expect("write");
    run(&app, dir, &["acme-rating", "--kind", "field"])
        .await
        .assert_successful();
    assert_eq!(read(dir.join("jsconfig.json")), "{ \"mine\": true }\n");
}

#[laravel::test(app = common::create)]
async fn each_kind_prints_its_registration(app: Application) {
    require_kit();
    let temp = tempfile::tempdir().expect("tempdir");
    let dir = temp.path();
    let tail = "So a new or removed file rebuilds the embed, `build.rs` says:\n    println!(\"cargo::rerun-if-changed=extensions\");\nRun the test (Node 22.15 or later):\n    npm i -D jsdom\n    node --test \"extensions/_tests/*.test.mjs\"\n";
    for (tag, kind, register, seam) in [
        (
            "acme-rating",
            "field",
            "element",
            "Use it for a field:\n    f.field(Model::column).element(\"acme-rating\")\n",
        ),
        (
            "acme-board",
            "widget",
            "element",
            "Use it for a widget:\n    #[backroom::widget(element = \"acme-board\")]\n",
        ),
        (
            "acme-desk",
            "page",
            "element",
            "Use it for a page:\n    Page::new(\"<id>\", \"<title>\").element(\"acme-desk\")\n",
        ),
        ("acme-dock", "shell", "shell_element", ""),
    ] {
        let result = run(&app, dir, &[tag, "--kind", kind]).await;
        result.assert_successful();
        let expected = format!(
            "Register the extension on the panel (or add the element to it):\n    Extension::new(\"acme\", laravel::embed!(\"extensions/acme\")).abi(1).module(\"acme.js\").{register}(\"{tag}\")\n{seam}{tail}"
        );
        assert!(result.output().ends_with(&expected), "{kind}:\n{}", result.output());
    }
}

/// Ids `tests` and `backroom-kit` once shared a directory with the generator's siblings: `_tests/`
/// and `_kit/` can't be an extension's.
#[laravel::test(app = common::create)]
async fn extensions_named_tests_and_backroom_kit_keep_their_own_directories(app: Application) {
    require_kit();
    let temp = tempfile::tempdir().expect("tempdir");
    let dir = temp.path();
    let runs: [&[&str]; 2] = [
        &["tests-board", "--kind", "widget"],
        &["backroom-kit-picker", "--kind", "field", "--extension", "backroom-kit"],
    ];
    for args in runs {
        run(&app, dir, args).await.assert_successful();
    }
    assert_eq!(names(dir, "tests"), ["tests-board.js", "tests.js"]);
    assert_eq!(
        names(dir, "backroom-kit"),
        ["backroom-kit-picker.js", "backroom-kit.js"]
    );
    assert_eq!(
        names(dir, "_tests"),
        ["backroom-kit-picker.test.mjs", "tests-board.test.mjs"]
    );
    assert_eq!(names(dir, "_kit").len(), 5);

    let before = snapshot(dir);
    for args in runs {
        run(&app, dir, args).await.assert_exit_code(1);
    }
    run(&app, dir, &[]).await.assert_successful();
    assert_eq!(snapshot(dir), before, "a second run of each changes nothing anywhere");
}

fn colliding_app() -> Application {
    common::configure_with(
        common::panel()
            .extension(
                Extension::new("tests", laravel::embed!("tests/m47_ext/tests"))
                    .abi(1)
                    .module("tests.js")
                    .element("tests-board"),
            )
            .extension(
                Extension::new("backroom-kit", laravel::embed!("tests/m47_ext/backroom-kit"))
                    .abi(1)
                    .module("backroom-kit.js")
                    .element("backroom-kit-picker"),
            ),
    )
    .create()
}

#[laravel::test(app = colliding_app)]
async fn extensions_with_those_ids_boot_and_serve_only_their_own_files(app: Application) {
    for path in [
        "tests/tests.js",
        "tests/tests-board.js",
        "backroom-kit/backroom-kit.js",
        "backroom-kit/backroom-kit-picker.js",
    ] {
        app.get(format!("/vendor/backroom/ext/main/{path}")).await.assert_ok();
    }
    for path in [
        "tests/_tests/tests-board.test.mjs",
        "backroom-kit/_kit/kit.js",
        "_tests/tests-board.test.mjs",
        "_kit/kit.js",
    ] {
        app.get(format!("/vendor/backroom/ext/main/{path}"))
            .await
            .assert_status(404);
    }
}
