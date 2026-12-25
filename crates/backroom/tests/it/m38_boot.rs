//! Boot problems in belongs-to titles, null placement, `before_save` and action inputs: each case
//! lives in its own module, which its panel discovers alone.

use backroom::prelude::*;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;

/// A resource over `m38_items`' columns whose `fields` is the case's body.
macro_rules! case {
    ($module:ident, |$f:ident| $fields:block) => {
        mod $module {
            #[allow(unused_imports)]
            use backroom::prelude::*;
            use laravel::model::model;

            #[model(table = "m38_items")]
            #[derive(Admin)]
            pub struct Row {
                pub id: i64,
                pub label: String,
                pub rank: Option<i64>,
                pub meta: Option<serde_json::Value>,
            }

            #[backroom::resource]
            impl ModelResource for Row {
                fn fields($f: &mut Fields<Self>) $fields
            }
        }
    };
}

case!(nulls_unsortable, |f| {
    f.field(Row::rank).sortable(false).nulls_last();
});
case!(nulls_never_null, |f| {
    f.field(Row::label).sortable(true).nulls_first();
});
case!(nulls_json_path, |f| {
    f.field(Row::meta)
        .sortable(true)
        .sort_by_path(Row::meta, "a")
        .nulls_last();
});
/// A belongs-to sorted only by its key (a default sort, not declared sortable) on a key that can't
/// be `NULL`.
mod nulls_key_default {
    use backroom::prelude::*;
    use laravel::model::{BelongsTo, model};

    #[model(table = "m38_vendors")]
    #[derive(Admin)]
    pub struct Vendor {
        pub id: i64,
        pub name: String,
        pub region: String,
        pub active: bool,
    }

    #[backroom::resource]
    impl ModelResource for Vendor {}

    #[model(table = "m38_items")]
    #[derive(Admin)]
    pub struct Row {
        pub id: i64,
        pub label: String,
        pub vendor_id: i64,
        #[belongs_to]
        pub vendor: BelongsTo<Vendor>,
    }

    #[backroom::resource]
    impl ModelResource for Row {
        fn options(o: &mut Options<Self>) {
            o.default_sort(Row::vendor_id, Direction::Asc);
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(Row::vendor_id).nulls_last();
        }
    }
}
/// A belongs-to declared sortable whose target has no title sorts by its key: a non-null key
/// can't place `NULL`s.
mod nulls_titleless {
    use backroom::prelude::*;
    use laravel::model::{BelongsTo, model};

    #[model(table = "m38_marks")]
    #[derive(Admin)]
    pub struct Mark {
        pub id: i64,
    }

    #[backroom::resource]
    impl ModelResource for Mark {}

    #[model(table = "m38_items")]
    #[derive(Admin)]
    pub struct Row {
        pub id: i64,
        pub label: String,
        pub vendor_id: i64,
        #[belongs_to]
        pub vendor: BelongsTo<Mark>,
    }

    #[backroom::resource]
    impl ModelResource for Row {
        fn fields(f: &mut Fields<Self>) {
            f.field(Row::vendor_id).sortable(true).nulls_last();
        }
    }
}
case!(nulls_fine, |f| {
    f.field(Row::rank).sortable(true).nulls_last();
    f.field(Row::label).sortable(true);
});

pub(crate) fn boot_app(module: &'static str) -> ApplicationBuilder {
    let panel = BackroomPanel::new("m38-boot").admin_roles(["admin"]).discover(module);
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel);
        })
}

pub(crate) async fn refused(case: &'static str) -> String {
    boot_app(case)
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

/// A null placement needs a sortable field, a sort that can meet a `NULL`, and no JSON path.
#[laravel::test]
async fn a_null_placement_that_cant_apply_is_a_boot_problem() {
    for (case, message) in [
        (
            concat!(module_path!(), "::nulls_unsortable"),
            "field `rank` declares `nulls_first`/`nulls_last` but isn't sortable",
        ),
        (
            concat!(module_path!(), "::nulls_never_null"),
            "field `label` declares `nulls_first`/`nulls_last`, but nothing it sorts by can be `NULL`",
        ),
        (
            concat!(module_path!(), "::nulls_json_path"),
            "field `meta` declares `nulls_first`/`nulls_last` on a JSON-path sort",
        ),
        (
            concat!(module_path!(), "::nulls_key_default"),
            "field `vendor_id` declares `nulls_first`/`nulls_last`, but nothing it sorts by can be `NULL`",
        ),
        (
            concat!(module_path!(), "::nulls_titleless"),
            "field `vendor_id` declares `nulls_first`/`nulls_last`, but nothing it sorts by can be `NULL`",
        ),
    ] {
        let error = refused(case).await;
        assert!(error.contains(message), "{case}: {error}");
    }
    boot_app(concat!(module_path!(), "::nulls_fine"))
        .create()
        .boot()
        .await
        .expect("a placement on a nullable sortable column boots");
}

/// Hand-written actions that skip what they can't run, on each kind of target.
mod skipping {
    use std::sync::Arc;

    use backroom::prelude::*;
    use backroom::{ModelAction, OnRefusal};
    use laravel::model::model;
    use laravel::testing::prelude::*;

    #[model(table = "m38_items")]
    pub struct Item {
        pub id: i64,
        pub label: String,
    }

    #[derive(Clone, Copy)]
    pub struct Skipper {
        pub target: ActionTarget,
        pub reveals: bool,
    }

    impl Action for Skipper {
        type Input = NoInput;

        fn name(&self) -> &'static str {
            "skip"
        }
        fn label(&self) -> &'static str {
            "Skip"
        }
        fn description(&self) -> &'static str {
            "Runs on what it can."
        }
        fn side_effect(&self) -> SideEffect {
            SideEffect::Mutating
        }
        fn allowed_roles(&self) -> &'static [&'static str] {
            &["admin"]
        }
        fn target(&self) -> ActionTarget {
            self.target
        }
        fn reveals(&self) -> bool {
            self.reveals
        }
        fn on_refusal(&self) -> OnRefusal {
            OnRefusal::SkipAndReport
        }
        fn run<'a>(
            &'a self,
            _: &'a AdminContext,
            _: Vec<String>,
            _: NoInput,
        ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
            Box::pin(async { Ok(ActionResponse::message("Done.")) })
        }
    }

    impl ModelAction<Item> for Skipper {}

    struct Items {
        store: ModelStore<Item>,
        action: Arc<dyn ErasedAction>,
    }

    impl Resource for Items {
        type Store = ModelStore<Item>;

        fn slug(&self) -> &'static str {
            "items"
        }
        fn label(&self) -> &'static str {
            "Item"
        }
        fn plural_label(&self) -> &'static str {
            "Items"
        }
        fn fields(&self) -> Vec<FieldDef> {
            fields()
        }
        fn store(&self) -> &Self::Store {
            &self.store
        }
        fn actions(&self) -> Vec<Arc<dyn ErasedAction>> {
            vec![Arc::clone(&self.action)]
        }
    }

    fn fields() -> Vec<FieldDef> {
        vec![
            FieldDef::new("id", FieldType::Integer).read_only(),
            FieldDef::new("label", FieldType::String),
        ]
    }

    pub async fn boot(target: ActionTarget, reveals: bool) -> Result<(), String> {
        let panel = BackroomPanel::new("m38-skip").admin_roles(["admin"]).resource(Items {
            store: ModelStore::<Item>::read_only(fields()),
            action: erase_action(Skipper { target, reveals }),
        });
        crate::common::with_wire_contract(Application::configure())
            .for_testing(env!("CARGO_MANIFEST_DIR"))
            .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
            .with_providers(|providers| {
                providers.add(panel);
            })
            .create()
            .boot()
            .await
            .map(drop)
            .map_err(|error| error.to_string())
    }
}

/// Skipping needs several targets, and a secret goes to a person only when every target passes.
#[laravel::test]
async fn skipping_on_one_target_none_or_a_secret_is_a_boot_problem() {
    for (target, reveals, why) in [
        (ActionTarget::Standalone, false, "has no targets to skip"),
        (ActionTarget::Single, false, "runs on exactly one record"),
        (ActionTarget::Records, true, "reveals a secret"),
    ] {
        let error = skipping::boot(target, reveals).await.expect_err("booting should fail");
        assert!(
            error.contains("`skip`") && error.contains(why) && error.contains("drop `on_refusal = skip_and_report`"),
            "{error}"
        );
    }
    skipping::boot(ActionTarget::Records, false)
        .await
        .expect("skipping on selected records boots");
}
