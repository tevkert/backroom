//! An action declares its revision: the macro's `revision = n` reaches the contract, an action
//! that declares none is at 1, and boot refuses 0.

use laravel::testing::prelude::*;

use crate::common;

pub mod revised {
    use backroom::prelude::*;
    use laravel::model::model;

    #[model(table = "m48_labels")]
    #[derive(Admin)]
    pub struct Revised {
        pub id: i64,
        pub ref_id: i64,
        pub name: String,
    }

    /// Renames the labels, the third meaning of it.
    #[backroom::action(mutating, roles("admin"), revision = 3)]
    async fn relabel(labels: Targets<Revised>) -> backroom::Result<ActionResponse> {
        let _ = labels;
        Ok(ActionResponse::message("Relabelled."))
    }

    /// Renames the labels, as it always has.
    #[backroom::action(mutating, roles("admin"))]
    async fn rename(labels: Targets<Revised>) -> backroom::Result<ActionResponse> {
        let _ = labels;
        Ok(ActionResponse::message("Renamed."))
    }

    #[backroom::resource]
    impl ModelResource for Revised {
        fn options(o: &mut Options<Self>) {
            o.slug("m48_revised");
        }
        fn fields(f: &mut Fields<Self>) {
            f.field(Revised::id);
            f.field(Revised::name);
        }
        fn actions() -> Actions<Self> {
            actions![relabel, rename, crate::m48_fixtures::Tally]
        }
    }
}

pub mod zero {
    use backroom::action::Action;
    use backroom::prelude::*;
    use laravel::model::model;

    #[model(table = "m48_labels")]
    #[derive(Admin)]
    pub struct Zeroed {
        pub id: i64,
        pub ref_id: i64,
        pub name: String,
    }

    /// An action that claims revision 0.
    pub struct Zero;

    impl Action for Zero {
        type Input = NoInput;

        fn name(&self) -> &'static str {
            "zero"
        }
        fn label(&self) -> &'static str {
            "Zero"
        }
        fn description(&self) -> &'static str {
            "Does nothing."
        }
        fn side_effect(&self) -> SideEffect {
            SideEffect::Mutating
        }
        fn allowed_roles(&self) -> &'static [&'static str] {
            &["admin"]
        }
        fn revision(&self) -> u32 {
            0
        }
        fn run<'a>(
            &'a self,
            _: &'a AdminContext,
            _: Vec<String>,
            _: NoInput,
        ) -> futures::future::BoxFuture<'a, Result<ActionResponse, BackroomError>> {
            Box::pin(async { Ok(ActionResponse::default()) })
        }
    }

    impl<M> backroom::action::ModelAction<M> for Zero {}

    #[backroom::resource]
    impl ModelResource for Zeroed {
        fn options(o: &mut Options<Self>) {
            o.slug("m48_zeroed");
        }
        fn fields(f: &mut Fields<Self>) {
            f.field(Zeroed::id);
            f.field(Zeroed::name);
        }
        fn actions() -> Actions<Self> {
            actions![Zero]
        }
    }
}

fn app() -> Application {
    common::configure_with(common::panel().discover(format!("{}::revised", module_path!()))).create()
}

/// The revision `action` on `m48_revised` would freeze now.
async fn revision(app: &Application, action: &'static str) -> serde_json::Value {
    let json = app
        .scope(async move || backroom::testing::contract("main", "m48_revised", action).await)
        .await
        .expect("read")
        .unwrap_or_else(|| panic!("m48_revised has {action}"));
    let contract: serde_json::Value = serde_json::from_str(&json).expect("json");
    contract["revision"].clone()
}

/// The macro's revision reaches the contract; a macro or hand-written action without one is at 1.
#[laravel::test(app = app)]
async fn an_action_freezes_its_declared_revision(app: Application) {
    assert_eq!(revision(&app, "relabel").await, 3);
    assert_eq!(revision(&app, "rename").await, 1);
    assert_eq!(revision(&app, "tally").await, 1);
}

/// Revisions start at 1.
#[tokio::test]
async fn boot_refuses_revision_zero() {
    let panel = common::panel().discover(format!("{}::zero", module_path!()));
    let error = common::configure_with(panel)
        .create()
        .boot()
        .await
        .expect_err("revision 0 fails boot")
        .to_string();
    assert!(error.contains("action `zero`: revision starts at 1, not 0"), "{error}");
}

#[laravel::test(app = app)]
async fn inspect_reports_run_revisions_and_reads_old_reports(app: Application) {
    let cmd = "backroom:inspect m48_revised --kind human --role admin --explain";
    app.command(cmd)
        .await
        .assert_successful()
        .assert_output_contains("[revision 3]");
    let run = app.command(&format!("{cmd} --json")).await;
    run.assert_successful();
    let mut report: serde_json::Value = serde_json::from_str(run.output()).unwrap();
    let mut revisions = Vec::new();
    for decision in report["decisions"].as_array_mut().unwrap() {
        let revision = decision.as_object_mut().unwrap().remove("revision");
        if decision["subject"]["step"] == "run" {
            revisions.push((
                decision["subject"]["action"].as_str().unwrap().to_owned(),
                revision.unwrap(),
            ));
        } else {
            assert!(revision.is_none());
        }
    }
    assert!(revisions.contains(&("relabel".into(), 3.into())), "{revisions:?}");
    assert!(revisions.contains(&("rename".into(), 1.into())));
    let _: backroom::inspect::ExplainReport = serde_json::from_value(report).unwrap();
}
