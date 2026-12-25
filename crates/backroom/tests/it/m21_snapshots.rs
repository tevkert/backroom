//! Capability snapshots. `inspect::snapshot` is deterministic, `inspect::diff` names one
//! path per change, and `backroom:inspect --all / --write / --check` follows the snapshot rules.

use std::sync::atomic::{AtomicU32, Ordering};

use crate::common;

use backroom::BackroomPanel;
use backroom::inspect::{self, ActorSpec};
use backroom::prelude::*;
use laravel::testing::prelude::*;
use serde_json::Value;

/// What differs between two panels.
#[derive(Clone, Copy, Default)]
struct Variant {
    notes_for_editors: bool,
    secret_for_editors: bool,
    web_only: bool,
    wide: bool,
    bulk: bool,
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
struct Wide {
    /// A note.
    #[allow(dead_code)]
    note: Option<String>,
}

/// `polish`: its input, target shape and surface rule follow the variant.
struct Polish {
    variant: Variant,
}

macro_rules! polish_body {
    ($input:ty) => {
        type Input = $input;

        fn name(&self) -> &'static str {
            "polish"
        }
        fn label(&self) -> &'static str {
            "Polish"
        }
        fn description(&self) -> &'static str {
            "Polishes."
        }
        fn side_effect(&self) -> SideEffect {
            SideEffect::Mutating
        }
        fn allowed_roles(&self) -> &'static [&'static str] {
            &["editor"]
        }
        fn target(&self) -> ActionTarget {
            if self.variant.bulk {
                ActionTarget::Records
            } else {
                ActionTarget::Single
            }
        }
        fn run<'a>(
            &'a self,
            _ctx: &'a AdminContext,
            _ids: Vec<String>,
            _input: $input,
        ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
            Box::pin(async { Ok(ActionResponse::message("Done.")) })
        }
    };
}

impl Action for Polish {
    polish_body!(NoInput);
}

struct PolishWide {
    variant: Variant,
}

impl Action for PolishWide {
    polish_body!(Wide);
}

struct Gadgets {
    store: ModelStore<common::Article>,
    variant: Variant,
}

fn fields(variant: Variant) -> Vec<FieldDef> {
    let writers: &[&str] = if variant.secret_for_editors {
        &["admin", "editor"]
    } else {
        &["admin"]
    };
    common::article_fields()
        .into_iter()
        .filter(|field| field.name != "related_id")
        .map(|field| match field.name.as_str() {
            "internal_notes" if variant.notes_for_editors => field.read_roles(["admin", "editor"]),
            _ => field,
        })
        // A write-only field, written by its `writers`.
        .chain([FieldDef::new("secret_token", FieldType::Password)
            .nullable()
            .write_roles(writers.iter().copied())])
        .collect()
}

impl Resource for Gadgets {
    type Store = ModelStore<common::Article>;

    fn slug(&self) -> &'static str {
        "gadgets"
    }
    fn label(&self) -> &'static str {
        "Gadget"
    }
    fn plural_label(&self) -> &'static str {
        "Gadgets"
    }
    fn fields(&self) -> Vec<FieldDef> {
        fields(self.variant)
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn actions(&self) -> Vec<std::sync::Arc<dyn ErasedAction>> {
        let variant = self.variant;
        if variant.wide {
            vec![erase_action(PolishWide { variant })]
        } else {
            vec![erase_action(Polish { variant })]
        }
    }
    fn access<'a>(&'a self, ctx: &'a AdminContext, op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        let web_only = self.variant.web_only;
        Box::pin(async move {
            let polish = matches!(&op, Op::Action(name) if name == "polish");
            let member = ctx.actor.has_any_role(&["admin".to_owned(), "editor".to_owned()]);
            let off_web = polish && web_only && ctx.surface != Surface::Web;
            Ok(if member && !off_web {
                Access::Allow
            } else {
                Access::Deny
            })
        })
    }
}

fn panel(variant: Variant) -> BackroomPanel {
    BackroomPanel::new("m21snap").admin_roles(["admin"]).resource(Gadgets {
        store: ModelStore::read_only(fields(variant)),
        variant,
    })
}

fn variant_app(variant: Variant) -> Application {
    common::configure_with(panel(variant)).create()
}

fn app() -> Application {
    variant_app(Variant::default())
}

fn specs(specs: &[&str]) -> Vec<ActorSpec> {
    specs.iter().map(|spec| spec.parse().expect("spec")).collect()
}

async fn snapshot_of(app: &Application, actors: Vec<ActorSpec>) -> Value {
    app.scope(async move || {
        let rt = laravel::resolve::<backroom::PanelRegistry>()
            .await
            .map(|registry| registry.default_panel().clone())
            .expect("panel");
        inspect::snapshot(&rt, &actors).await
    })
    .await
    .expect("snapshot")
}

// --- Stable -----------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_snapshot_is_the_same_bytes_whatever_the_order(app: Application) {
    let one = snapshot_of(&app, specs(&["agent:editor", "human:editor,admin@api"])).await;
    let two = snapshot_of(&app, specs(&["human:admin,editor,admin@api", "agent:editor"])).await;
    assert_eq!(one.to_string(), two.to_string());
    let printed = |flags: &'static str| {
        let app = &app;
        async move {
            let run = app.command(&format!("backroom:inspect --all {flags} --json")).await;
            run.assert_successful();
            run.output().to_owned()
        }
    };
    let first = printed("--actor agent:editor --actor human:editor,admin@api").await;
    let second = printed("--actor human:admin,editor@api --actor agent:editor").await;
    assert_eq!(first, second);
    let parsed: Value = serde_json::from_str(first.trim()).expect("JSON");
    assert_eq!(parsed["actors"][0]["surface"], "mcp", "an agent's default surface");
    assert_eq!(parsed["actors"][1]["roles"], serde_json::json!(["admin", "editor"]));
}

// --- One line per change ------------------------------------------------------------------------

async fn lines(changed: Variant, actor: &str) -> Vec<String> {
    let (before, after) = (variant_app(Variant::default()), variant_app(changed));
    let old = snapshot_of(&before, specs(&[actor])).await;
    let new = snapshot_of(&after, specs(&[actor])).await;
    inspect::diff(&old, &new)
}

#[tokio::test]
async fn each_change_is_one_line_at_its_path() {
    let field = lines(
        Variant {
            notes_for_editors: true,
            ..Variant::default()
        },
        "human:editor",
    )
    .await;
    assert_eq!(field, ["human:editor@web › gadgets › fields › internal_notes: added"]);

    let write_only = lines(
        Variant {
            secret_for_editors: true,
            ..Variant::default()
        },
        "human:editor",
    )
    .await;
    assert_eq!(
        write_only,
        ["human:editor@web › gadgets › fields › secret_token: added"]
    );

    let surface = Variant {
        web_only: true,
        ..Variant::default()
    };
    assert!(
        lines(surface, "human:editor@web").await.is_empty(),
        "unchanged on the web"
    );
    let api = lines(surface, "human:editor@api").await;
    // The action's line, and its MCP tool's (a second exposure).
    assert_eq!(
        api,
        [
            "human:editor@api › gadgets › actions › polish › access: allow → deny",
            "human:editor@api › gadgets › tools › gadgets_action_polish: removed",
        ]
    );

    let wide = lines(
        Variant {
            wide: true,
            ..Variant::default()
        },
        "human:editor",
    )
    .await;
    assert_eq!(wide.len(), 1, "{wide:?}");
    assert!(
        wide[0].starts_with("human:editor@web › gadgets › actions › polish › input: "),
        "{wide:?}"
    );
    assert!(wide[0].contains("note"), "{wide:?}");

    let bulk = lines(
        Variant {
            bulk: true,
            ..Variant::default()
        },
        "human:editor",
    )
    .await;
    assert_eq!(
        bulk,
        ["human:editor@web › gadgets › actions › polish › targets: one → many, up to 100"]
    );
}

// --- Actor specs --------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn actor_specs_refuse_duplicates_empty_lists_and_odd_roles(app: Application) {
    let rt = || async {
        laravel::resolve::<backroom::PanelRegistry>()
            .await
            .map(|registry| registry.default_panel().clone())
            .expect("panel")
    };
    let (duplicate, empty) = app
        .scope(async move || {
            let rt = rt().await;
            let duplicate = inspect::snapshot(&rt, &specs(&["human:a,b", "human:b,a@web"])).await;
            let empty = inspect::snapshot(&rt, &[]).await;
            Ok::<_, BackroomError>((duplicate.is_err(), empty.is_err()))
        })
        .await
        .expect("scope");
    assert!(duplicate && empty);
    for flags in [
        "--actor human:a --actor human:a@web",
        "--actor human:a:b",
        "--actor human:a@nowhere",
    ] {
        app.command(&format!("backroom:inspect --all {flags}"))
            .await
            .assert_exit_code(2);
    }
    assert_eq!("human:ro".parse::<ActorSpec>().expect("spec").roles(), ["ro"]);
    assert!("human::ro".parse::<ActorSpec>().expect("spec").read_only());
}

// --- The command --------------------------------------------------------------------------------

fn temp_file(name: &str) -> std::path::PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("br_m21_{}_{n}_{name}", std::process::id()))
}

#[laravel::test(app = app)]
async fn write_then_check_and_its_exit_codes(app: Application) {
    let file = temp_file("capabilities.json");
    let path = file.display().to_string();
    app.command(&format!(
        "backroom:inspect --all --actor agent:editor --actor human:editor --write {path}"
    ))
    .await
    .assert_successful();
    app.command(&format!("backroom:inspect --check {path}"))
        .await
        .assert_exit_code(0)
        .assert_output_contains("No capability changes for 2 actors.");

    // Someone's grant changed: the stored file says the editor couldn't export.
    let mut stored: Value = serde_json::from_str(&std::fs::read_to_string(&file).expect("read")).expect("JSON");
    stored["actors"][1]["resources"]["gadgets"]["operations"]["export"] = "deny".into();
    std::fs::write(&file, serde_json::to_string_pretty(&stored).expect("JSON")).expect("write");
    app.command(&format!("backroom:inspect --check {path}"))
        .await
        .assert_exit_code(1)
        .assert_output_contains("human:editor@web › gadgets › operations › export: deny → allow")
        .assert_output_contains(&format!(
            "backroom:inspect --all --actor agent:editor@mcp --actor human:editor@web --write={path}"
        ));

    stored["version"] = 1.into();
    std::fs::write(&file, stored.to_string()).expect("write");
    app.command(&format!("backroom:inspect --check {path}"))
        .await
        .assert_exit_code(2);
    std::fs::write(&file, "not json").expect("write");
    app.command(&format!("backroom:inspect --check {path}"))
        .await
        .assert_exit_code(2);
    let _ = std::fs::remove_file(&file);
    app.command(&format!("backroom:inspect --check {path}"))
        .await
        .assert_exit_code(2);
}

#[laravel::test(app = app)]
async fn each_argument_rule_is_exit_2(app: Application) {
    for args in [
        "",
        "gadgets --all --actor human:editor",
        "--all",
        "gadgets --write out.json --kind human",
        "--check missing.json --actor human:editor",
        "--check missing.json --kind agent",
        "--check missing.json --write out.json",
        "gadgets --actor human:editor --kind human",
        "--all --actor human:editor --kind human",
    ] {
        let run = app.command(&format!("backroom:inspect {args}")).await;
        assert_eq!(run.exit_code(), 2, "`{args}`: {}", run.output());
    }
    app.command("backroom:inspect --all --actor human:editor")
        .await
        .assert_successful()
        .assert_output_contains("human:editor@web");
}
