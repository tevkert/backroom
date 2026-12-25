//! The frozen extensions: the `ops` modules as recorded under `compat/ops/`, and two field
//! elements written for an older backroom, so a check can run yesterday's JavaScript against
//! today's panel.
//!
//! Only the `compat` feature compiles this module. The panel discovers it in frozen mode only,
//! where its Orders resource file, marked for the `main` panel, outranks the unmarked one in
//! `crate::admin` and binds two text fields to the legacy elements.

use backroom::prelude::*;

use crate::models::Order;

/// Each frozen directory with what it embeds. `embed!` takes a literal path, so the macro hands
/// the same literal to both, and a test can see which directory each extension was built from:
/// while a frozen copy has the same bytes as its source, the bytes can't tell them apart.
macro_rules! frozen_dir {
    ($path:literal) => {
        ($path, laravel::embed!($path))
    };
}

/// The frozen directories: the `ops` modules, then the two legacy field elements.
fn roots() -> [(&'static str, laravel::embed::Embedded); 3] {
    [
        frozen_dir!("compat/ops"),
        frozen_dir!("compat/legacy/note"),
        frozen_dir!("compat/legacy/consumer"),
    ]
}

/// The panel with the frozen `ops` extension and the legacy `note` and `consumer` extensions.
/// The legacy ones load eagerly, as an app registered them before lazy modules existed.
pub fn frozen(panel: BackroomPanel) -> BackroomPanel {
    let [(_, ops), (_, note), (_, consumer)] = roots();
    panel
        .extension(crate::admin::ops(ops))
        .extension(
            Extension::new("note", note)
                .abi(1)
                .module("note-field.js")
                .element("note-field"),
        )
        .extension(
            Extension::new("consumer", consumer)
                .abi(1)
                .module("consumer-field.js")
                .element("consumer-field"),
        )
        .discover("order_ops::compat")
}

/// The marker of the panel's own resource files: the panel's id is the default one.
pub struct Frozen;

impl backroom::PanelMarker for Frozen {
    const ID: &'static str = "main";
}

/// Orders as `crate::admin` declares them, with `notes` and `reference` edited by the legacy
/// elements. Every part delegates to the unmarked resource file, so the frozen mode differs from
/// the current one only in those two bindings.
#[backroom::resource]
impl ModelResource<Frozen> for Order {
    fn options(o: &mut Options<Self>) {
        <Order as ModelResource>::options(o);
    }

    fn fields(f: &mut Fields<Self>) {
        <Order as ModelResource>::fields(f);
        f.field(Order::notes).element("note-field");
        f.field(Order::reference).element("consumer-field");
    }

    fn policy() -> Policy<Self> {
        <Order as ModelResource>::policy()
    }

    fn actions() -> Actions<Self> {
        <Order as ModelResource>::actions()
    }

    fn views() -> Views<Self> {
        <Order as ModelResource>::views()
    }

    async fn before_save(ctx: &AdminContext, save: &mut Save<'_, Self>) -> backroom::Result<()> {
        <Order as ModelResource>::before_save(ctx, save).await
    }

    async fn validate(ctx: &AdminContext, write: &Write<'_, Self>) -> backroom::Result<()> {
        <Order as ModelResource>::validate(ctx, write).await
    }
}

#[cfg(test)]
mod tests {
    use super::roots;

    #[test]
    fn the_frozen_extensions_embed_the_compat_directories() {
        let roots = roots();
        let names: Vec<&str> = roots.iter().map(|(name, _)| *name).collect();
        assert_eq!(names, ["compat/ops", "compat/legacy/note", "compat/legacy/consumer"]);
        let files: [&[&str]; 3] = [
            &["pricing.js", "board.js", "review.js", "composer.js", "ops.css"],
            &["note-field.js"],
            &["consumer-field.js"],
        ];
        for ((root, embedded), files) in roots.iter().zip(files) {
            for file in files {
                let on_disk = std::fs::read(format!("{}/{root}/{file}", env!("CARGO_MANIFEST_DIR"))).unwrap();
                assert_eq!(embedded.get(file), Some(on_disk.as_slice()), "{root}/{file}");
            }
        }
    }
}
