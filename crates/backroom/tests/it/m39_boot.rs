//! Boot rules of an import declaration, collected all at once, and the public builders apps use.

use std::time::Duration;

use backroom::WriteOrigin;
use backroom::import::{ImportConfig, ImportModes};
use backroom::prelude::*;
use laravel::testing::prelude::*;

use crate::common;

/// The boot error of a panel discovering `module` (on top of the common panel).
async fn boot_error(module: &str) -> String {
    common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(common::panel().discover(module));
        })
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

/// One resource breaking every rule it can at once.
pub mod broken {
    use super::*;
    use laravel::model::model;

    /// This module's path, for `.discover(..)`.
    pub const MODULE: &str = module_path!();

    #[model(table = "m39_orders")]
    #[derive(Admin)]
    pub struct BrokenOrder {
        pub id: i64,
        pub number: String,
        pub status: String,
        pub quantity: i64,
        pub region: String,
    }

    #[backroom::resource]
    impl ModelResource for BrokenOrder {
        fn options(o: &mut Options<Self>) {
            o.slug("broken_orders");
            o.import(|i| {
                i.modes(ImportModes::UPSERT)
                    .match_on(BrokenOrder::status)
                    .columns((BrokenOrder::number, BrokenOrder::quantity))
                    .roles(["admin"])
                    .max_rows(2)
                    .chunk(5)
                    .max_errors(0)
                    .max_denied(0)
                    .approval_above(3, Vec::<String>::new())
                    .check_ttl(Duration::from_secs(10))
                    .after_import_timeout(Duration::from_secs(0))
                    .agents_max_rows(5);
            });
        }

        fn fields(f: &mut Fields<Self>) {
            f.human_only((BrokenOrder::status, BrokenOrder::number));
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }

        fn actions() -> Actions<Self> {
            actions![import_check]
        }
    }

    /// Shares its name with the check.
    #[backroom::action(mutating, roles("admin"))]
    async fn import_check(_order: One<BrokenOrder>) -> backroom::Result<ActionResponse> {
        Ok(ActionResponse::message("Clash."))
    }
}

/// A resource matched on its generated key, which `columns` can't list, whose agents may import
/// no row at all.
pub mod keyed {
    use super::*;
    use laravel::model::model;

    /// This module's path, for `.discover(..)`.
    pub const MODULE: &str = module_path!();

    #[model(table = "m39_orders")]
    #[derive(Admin)]
    pub struct KeyColumnsOrder {
        pub id: i64,
        pub number: String,
        pub status: String,
        pub quantity: i64,
        pub region: String,
    }

    #[backroom::resource]
    impl ModelResource for KeyColumnsOrder {
        fn options(o: &mut Options<Self>) {
            o.slug("key_columns_orders");
            o.import(|i| {
                i.modes(ImportModes::UPDATE | ImportModes::UPSERT)
                    .match_on(KeyColumnsOrder::id)
                    .columns((KeyColumnsOrder::status, KeyColumnsOrder::quantity))
                    .roles(["admin"])
                    .agents_max_rows(0);
            });
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }
}

/// A hand-written resource that declares an import without its two kernel actions.
pub mod custom {
    use super::*;

    pub struct Bare {
        store: ModelStore<common::Article>,
    }

    impl Resource for Bare {
        type Store = ModelStore<common::Article>;

        fn slug(&self) -> &'static str {
            "bare_imports"
        }
        fn label(&self) -> &'static str {
            "Bare"
        }
        fn plural_label(&self) -> &'static str {
            "Bares"
        }
        fn fields(&self) -> Vec<FieldDef> {
            vec![
                FieldDef::new("id", FieldType::Integer),
                FieldDef::new("title", FieldType::String),
            ]
        }
        fn store(&self) -> &Self::Store {
            &self.store
        }
        fn import_config(&self) -> Option<ImportConfig> {
            let mut config = ImportConfig::new();
            config.modes(ImportModes::CREATE);
            Some(config)
        }
    }

    pub fn panel() -> BackroomPanel {
        common::panel().resource(Bare {
            store: ModelStore::read_only(vec![
                FieldDef::new("id", FieldType::Integer),
                FieldDef::new("title", FieldType::String),
            ]),
        })
    }
}

#[tokio::test]
async fn every_broken_rule_is_reported_at_once() {
    let error = boot_error(broken::MODULE).await;
    for expected in [
        "resource `broken_orders`",
        "`match_on` names `status`, which must be the key or a filterable field with a `unique` rule",
        "`columns` must include the match column `status`",
        "`approval_above` needs at least one approver role",
        "`approval_above(3, ..)` must be 1 to `max_rows` (2)",
        "agents may import, but the match column `status` is hidden from them",
        "agents may import, but the column `number` is hidden from them",
        "`agents_max_rows` (5) is more than `max_rows` (2)",
        "the action `import_check` shares its name with a kernel import action",
        "`chunk` is 5; use 10 to 1000",
        "`max_errors` must be at least 1",
        "`max_denied` must be at least 1",
        "`check_ttl` is 10 s",
        "`after_import_timeout` is 0 s",
    ] {
        assert!(error.contains(expected), "{expected}\n---\n{error}");
    }
}

#[tokio::test]
async fn a_generated_key_matches_without_being_a_column_and_agents_need_a_row() {
    let error = boot_error(keyed::MODULE).await;
    assert!(error.contains("`agents_max_rows` is 0; use at least 1"), "{error}");
    assert!(!error.contains("must include the match column"), "{error}");
    assert!(!error.contains("`columns` names"), "{error}");
}

#[tokio::test]
async fn a_custom_resource_must_append_the_kernel_actions() {
    let error = common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(custom::panel());
        })
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string();
    for expected in [
        "resource `bare_imports`",
        "lacks the kernel action `@import_check`",
        "lacks the kernel action `@import`",
        "needs an atomic store",
    ] {
        assert!(error.contains(expected), "{expected}\n---\n{error}");
    }
}

#[test]
fn the_public_builders_compose_outside_the_crate() {
    let mut config = ImportConfig::new();
    config
        .formats(backroom::import::ImportFormats::CSV | backroom::import::ImportFormats::JSONL)
        .modes(ImportModes::CREATE | ImportModes::UPDATE | ImportModes::UPSERT)
        .max_rows(10)
        .max_size(1024)
        .chunk(10)
        .max_errors(3)
        .max_denied(2)
        .approval_above(5, ["admin"])
        .roles(["admin"])
        .check_ttl(Duration::from_secs(600))
        .after_import(|_ctx, _summary| async { Ok(()) })
        .after_import_timeout(Duration::from_secs(5))
        .agents_max_rows(5);
    let summary = backroom::import::ImportSummary::new(
        "check",
        backroom::import::ImportFormat::Csv,
        backroom::import::ImportMode::Upsert,
    );
    assert_eq!(summary.kind, "import");
    let origin = WriteOrigin::Import {
        run_id: "run".to_owned(),
        record: 1,
    };
    let described = match &origin {
        WriteOrigin::Direct => "direct",
        WriteOrigin::Action { .. } => "action",
        WriteOrigin::Import { .. } => "import",
        _ => "other",
    };
    assert_eq!(described, "import");
}
