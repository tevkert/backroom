//! `backroom:inspect --extensions` says who sees each shell element, never `unused`.

use crate::m33_shell_elements;

use laravel::testing::prelude::*;

#[laravel::test(app = m33_shell_elements::app)]
async fn inspect_lists_shell_elements(app: Application) {
    let run = app.command("backroom:inspect --extensions").await;
    run.assert_successful();
    let output = run.output();
    for line in [
        "a (ABI 1): modules a.js",
        "  element a-tour: shell, every viewer\n",
        "  element a-inbox: shell, roles admin, ops\n",
        "  element a-field: unused\n",
        "b (ABI 1): modules a.js",
        "  element b-ops: shell, roles ops\n",
    ] {
        assert!(output.contains(line), "{line:?} in:\n{output}");
    }

    let json = app.command("backroom:inspect --extensions --json").await;
    json.assert_successful();
    let report: serde_json::Value = serde_json::from_str(json.output().trim()).expect("JSON");
    let elements = &report["extensions"][0]["elements"];
    assert_eq!(elements[0]["tag"], "a-tour");
    assert_eq!(elements[0]["shell"], serde_json::json!({ "roles": null }));
    assert_eq!(elements[1]["shell"], serde_json::json!({ "roles": ["admin", "ops"] }));
    assert!(elements[2].get("shell").is_none(), "{elements}");
}
