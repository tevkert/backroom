//! `backroom:inspect --extensions` lists each extension and one line per declared element
//! with its sites (`unused` when none); a resource's field lines note their element.

use crate::common;
use crate::m32_manifest;

use laravel::testing::prelude::*;

#[laravel::test(app = m32_manifest::app)]
async fn inspect_lists_each_element_and_its_sites(app: Application) {
    let run = app.command("backroom:inspect --extensions").await;
    run.assert_successful();
    let output = run.output();
    for line in [
        "Extensions of panel `main`",
        "ext (ABI 1): modules a.js; stylesheets a.css",
        "  element ext-a-field: field m32-shops.shop_name\n",
        "  element ext-shout: field m32-shops.shout\n",
        "  element ext-location: action m32-shops.relocate.location\n",
        "  element ext-reason: action m32-shops.hold.reason\n",
        "  element ext-files: action m32-shops.attach.files\n",
        "  element ext-strip: widget strip, page widget bench.strip\n",
        "  element ext-tile: record widget m32-shops.shop-tile\n",
        "  element ext-list: list widget m32-shops.shop-count\n",
        "  element ext-page: page bench\n",
        "  element ext-unused: unused\n",
    ] {
        assert!(output.contains(line), "{line:?} in:\n{output}");
    }

    let json = app.command("backroom:inspect --extensions --json").await;
    json.assert_successful();
    let report: serde_json::Value = serde_json::from_str(json.output().trim()).expect("JSON");
    assert_eq!(report["extensions"][0]["id"], "ext");
    assert_eq!(report["extensions"][0]["abi"], 1);
    let unused = report["extensions"][0]["elements"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|element| element["tag"] == "ext-unused")
        .expect("ext-unused");
    assert_eq!(unused["uses"], serde_json::json!([]));

    app.command("backroom:inspect m32-shops --kind human --role admin")
        .await
        .assert_successful()
        .assert_output_contains("`shop_name`: element ext-a-field")
        .assert_output_contains("`shout`: element ext-shout");

    // `--extensions` is a mode of its own.
    for args in [
        "m32-shops --extensions",
        "--extensions --all --actor human:admin",
        "--extensions --kind human",
    ] {
        let run = app.command(&format!("backroom:inspect {args}")).await;
        assert_eq!(run.exit_code(), 2, "`{args}`: {}", run.output());
    }
}

fn plain_app() -> Application {
    common::configure_with(common::panel()).create()
}

#[laravel::test(app = plain_app)]
async fn a_panel_without_extensions_says_so(app: Application) {
    app.command("backroom:inspect --extensions")
        .await
        .assert_successful()
        .assert_output_contains("Extensions of panel `main`\n  none");
}
