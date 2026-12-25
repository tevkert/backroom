//! An extension that can't load, or an element reference nothing declares,
//! is a boot error naming the panel and the site; the same extension may serve two panels; a declared
//! element nothing uses boots.

use backroom::prelude::*;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;

/// The fixture extension `ext` (`tests/m32_ext`), declaring `ext-a-field`.
pub fn ext() -> Extension {
    Extension::new("ext", laravel::embed!("tests/m32_ext"))
        .abi(1)
        .module("a.js")
        .stylesheet("a.css")
        .element("ext-a-field")
}

fn boot_app(panels: Vec<BackroomPanel>) -> ApplicationBuilder {
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            for panel in panels {
                providers.add(panel);
            }
        })
}

fn panel(id: &str) -> BackroomPanel {
    BackroomPanel::new(format!("m32 {id}"))
        .id(id)
        .web_path(format!("/{id}"))
        .admin_roles(["admin"])
}

async fn boot_error(panels: Vec<BackroomPanel>) -> String {
    boot_app(panels)
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

/// Rows 1–4 through boot: each names the panel and the extension (the rule texts are unit-tested in
/// `extension.rs`).
#[laravel::test]
async fn extensions_that_cant_load_are_boot_errors() {
    let cases = [
        (
            ext().module("missing.js"),
            "module `missing.js` isn't in its embedded files",
        ),
        (
            ext().module(".hidden.js"),
            "module `.hidden.js` must be a plain relative path",
        ),
        (ext().module("my a.js"), "may use only letters, digits"),
        (ext().module("img.png"), "must end in `.js` or `.mjs`"),
        (ext().element("map-x"), "must start with `ext-`"),
        (ext().abi(2), "ABI 2 isn't supported"),
        (
            Extension::new("Ext", laravel::embed!("tests/m32_ext")).abi(1),
            "an id is 1 to 32",
        ),
    ];
    for (extension, message) in cases {
        let error = boot_error(vec![panel("main").extension(extension)]).await;
        assert!(error.contains(message), "{message}: {error}");
        assert!(error.contains("main"), "the panel is named: {error}");
    }
    let error = boot_error(vec![panel("main").extension(ext()).extension(ext())]).await;
    assert!(error.contains("extension `ext` is registered twice"), "{error}");
}

/// `ext` and `ext-a` may both declare `ext-a-field`; boot refuses it.
#[laravel::test]
async fn a_tag_two_extensions_declare_is_a_boot_error() {
    let other = Extension::new("ext-a", laravel::embed!("tests/m32_ext"))
        .abi(1)
        .module("a.js")
        .element("ext-a-field");
    let error = boot_error(vec![panel("main").extension(ext()).extension(other)]).await;
    assert!(
        error.contains("element `ext-a-field` is declared by extensions `ext` and `ext-a`"),
        "{error}"
    );
}

/// The same extension on two panels boots; each serves and checks its own copy. A declared element
/// nothing references isn't an error.
#[laravel::test]
async fn one_extension_on_two_panels_boots() {
    boot_app(vec![panel("main").extension(ext()), panel("ops").extension(ext())])
        .create()
        .boot()
        .await
        .expect("both panels boot");
}
