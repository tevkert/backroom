//! `backroom:extension <tag> --kind display`: a display element on the kit and its test, the
//! registration lines for a field and a computed field, and an existing file left alone.

use std::path::Path;

use crate::common;
use laravel::testing::prelude::*;

fn require_kit() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    assert!(
        dir.join("dist/kit/v1/kit.js").exists(),
        "the extension kit isn't built: run `npm run build` in ui/ before these tests"
    );
}

async fn run(app: &Application, dir: &Path, args: &[&str]) -> laravel::testing::TestCommandResult {
    let mut line: Vec<String> = vec!["backroom:extension".to_owned()];
    line.extend(args.iter().map(|arg| (*arg).to_owned()));
    line.extend(["--dir".to_owned(), dir.display().to_string()]);
    app.command_args(line).await
}

#[laravel::test(app = common::create)]
async fn the_display_kind_writes_a_display_element_and_its_test(app: Application) {
    require_kit();
    let temp = tempfile::tempdir().expect("tempdir");
    let dir = temp.path();
    let result = run(&app, dir, &["acme-timeline", "--kind", "display"]).await;
    result.assert_successful();
    let output = result.output();
    let element = std::fs::read_to_string(dir.join("acme/acme-timeline.js")).expect("element");
    assert!(element.contains("defineDisplay('acme-timeline', {"), "{element}");
    assert!(element.contains("import { defineDisplay, h } from '/vendor/backroom/kit/v1/kit.js'"));
    assert!(!element.contains("seam:") && !element.contains("{{"), "{element}");
    let test = std::fs::read_to_string(dir.join("_tests/acme-timeline.test.mjs")).expect("test");
    assert!(test.contains("await import('../acme/acme-timeline.js')"), "{test}");
    assert!(test.contains("mountDisplay('acme-timeline', {"), "{test}");
    assert!(!test.contains("{{"), "{test}");
    for line in [
        ".element(\"acme-timeline\")",
        "f.field(Model::column).display_element(\"acme-timeline\")",
        "f.computed(\"name\", (Model::column,), compute).display_element(\"acme-timeline\")",
    ] {
        assert!(output.contains(line), "{line} in: {output}");
    }
    assert!(!output.contains("shell_element"), "{output}");

    // Never rewritten: the element is the author's.
    std::fs::write(dir.join("acme/acme-timeline.js"), "// mine\n").expect("edit");
    let again = run(&app, dir, &["acme-timeline", "--kind", "display"]).await;
    assert_ne!(again.exit_code(), 0, "{}", again.output());
    assert_eq!(
        std::fs::read_to_string(dir.join("acme/acme-timeline.js")).expect("element"),
        "// mine\n"
    );
}
