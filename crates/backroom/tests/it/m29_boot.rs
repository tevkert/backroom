//! Upload inputs that can't hold are boot errors; a deploy that moves an
//! input's or the artifacts' directory while rows are live fails boot.

use backroom::prelude::*;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;

/// An action over `m28b_jobs` whose input struct and `#[backroom::action(..)]` arguments are the
/// case's.
macro_rules! action_case {
    ($module:ident, { $($field:tt)* }, [$($args:tt)*]) => {
        mod $module {
            #[allow(unused_imports)]
            use backroom::prelude::*;
            use laravel::model::model;

            #[model(table = "m28b_jobs")]
            #[derive(Admin)]
            pub struct Row {
                pub id: i64,
                pub title: String,
            }

            // Each case only boots: its fields are declared, never read.
            #[allow(dead_code)]
            #[derive(serde::Deserialize, schemars::JsonSchema)]
            pub struct Input {
                $($field)*
            }

            #[backroom::action(mutating, roles("admin"), standalone(Row), $($args)*)]
            async fn act(input: Input) -> backroom::Result<ActionResponse> {
                let _ = input;
                Ok(ActionResponse::message("ok"))
            }

            #[backroom::resource]
            impl ModelResource for Row {
                fn actions() -> Actions<Self> {
                    actions![act]
                }
            }
        }
    };
}

action_case!(undeclared, { pub file: Upload, }, [human_only]);
action_case!(orphan, { pub note: String, }, [uploads(note = ActionUpload::new(Accept::PDF))]);
action_case!(
    too_many,
    { pub files: Vec<Upload>, },
    [uploads(files = ActionUpload::new(Accept::PDF).max_files(101))]
);
action_case!(
    few_over_many,
    { pub files: Vec<Upload>, },
    [uploads(files = ActionUpload::new(Accept::PDF).max_files(2).min_files(3))]
);
action_case!(
    files_on_single,
    { pub file: Upload, },
    [uploads(file = ActionUpload::new(Accept::PDF).max_files(2))]
);
action_case!(
    huge,
    { pub file: Upload, },
    [uploads(file = ActionUpload::new(Accept::PDF).max_size(3 * GiB))]
);
action_case!(fine, { pub file: Upload, }, [uploads(file = ActionUpload::new(Accept::PDF))]);

fn boot_app(module: &'static str) -> ApplicationBuilder {
    let panel = BackroomPanel::new("m29-boot").admin_roles(["admin"]).discover(module);
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel);
        })
}

/// An action whose artifacts' ledger target (`@<name>#artifact`) can't fit in 128 characters.
mod long_name {
    use backroom::prelude::*;
    use laravel::model::model;

    #[model(table = "m28b_jobs")]
    #[derive(Admin)]
    pub struct Row {
        pub id: i64,
        pub title: String,
    }

    #[backroom::action(read_only, roles("admin"), standalone(Row))]
    async fn export_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa()
    -> backroom::Result<ActionResponse> {
        Ok(ActionResponse::message("ok"))
    }

    #[backroom::resource]
    impl ModelResource for Row {
        fn actions() -> Actions<Self> {
            actions![export_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa]
        }
    }
}

/// Every action's artifact target fits the ledger, uploads or not.
#[laravel::test]
async fn an_action_name_too_long_for_its_artifacts_is_a_boot_error() {
    let error = boot_app(concat!(module_path!(), "::long_name"))
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string();
    assert!(
        error.contains("#artifact` (its artifacts' target) is longer than 128"),
        "{error}"
    );
}

#[laravel::test]
async fn upload_inputs_that_cant_hold_are_boot_errors() {
    for (case, message) in [
        (
            module_path!().to_owned() + "::undeclared",
            "declare it with `uploads(file",
        ),
        (module_path!().to_owned() + "::orphan", "`uploads` names `note`"),
        (module_path!().to_owned() + "::too_many", "upload input `files`"),
        (module_path!().to_owned() + "::few_over_many", "upload input `files`"),
        (module_path!().to_owned() + "::files_on_single", "upload input `file`"),
        (module_path!().to_owned() + "::huge", "upload input `file`"),
    ] {
        let module: &'static str = Box::leak(case.into_boxed_str());
        let error = boot_app(module)
            .create()
            .boot()
            .await
            .expect_err("booting should fail")
            .to_string();
        assert!(error.contains(message), "{module}: {error}");
        assert!(error.contains("act"), "{module} names the action: {error}");
    }
    boot_app(concat!(module_path!(), "::fine"))
        .create()
        .boot()
        .await
        .expect("a declared upload input boots");
}

/// Page actions for one inline form: the same input type, with alike or different uploads.
mod inline_group {
    use backroom::prelude::*;

    // Only booted: the field is declared, never read.
    #[allow(dead_code)]
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    pub struct Sheet {
        pub file: Upload,
    }

    #[backroom::action(standalone, mutating, roles("admin"), uploads(file = ActionUpload::new(Accept::PDF)))]
    pub async fn file_pdf(input: Sheet) -> backroom::Result<ActionResponse> {
        let _ = input;
        Ok(ActionResponse::message("Filed."))
    }

    #[backroom::action(standalone, mutating, roles("admin"), uploads(file = ActionUpload::new(Accept::PDF)))]
    pub async fn check_pdf(input: Sheet) -> backroom::Result<ActionResponse> {
        let _ = input;
        Ok(ActionResponse::message("Checked."))
    }

    #[backroom::action(
        standalone,
        mutating,
        roles("admin"),
        uploads(file = ActionUpload::new(Accept::PDF).max_size(MiB))
    )]
    pub async fn file_small_pdf(input: Sheet) -> backroom::Result<ActionResponse> {
        let _ = input;
        Ok(ActionResponse::message("Filed."))
    }
}

/// One inline form's files go to whichever action is clicked, so the
/// group's actions declare their upload inputs alike.
#[laravel::test]
async fn inline_actions_with_different_upload_inputs_are_a_boot_error() {
    let page = |second: &str| {
        let page = Page::new("intake", "Intake").standalone_action(inline_group::file_pdf);
        let page = match second {
            "check_pdf" => page.standalone_action(inline_group::check_pdf),
            _ => page.standalone_action(inline_group::file_small_pdf),
        };
        page.actions_inline(["file_pdf", second])
    };
    let boot = |page: Page| {
        let panel = BackroomPanel::new("m29-inline").admin_roles(["admin"]).page(page);
        crate::common::with_wire_contract(Application::configure())
            .for_testing(env!("CARGO_MANIFEST_DIR"))
            .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
            .with_providers(|providers| {
                providers.add(panel);
            })
            .create()
    };
    let error = boot(page("file_small_pdf"))
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string();
    assert!(
        error.contains("share one input form; `file_pdf` and `file_small_pdf` declare different upload inputs"),
        "{error}"
    );
    boot(page("check_pdf")).boot().await.expect("alike upload inputs boot");
}
