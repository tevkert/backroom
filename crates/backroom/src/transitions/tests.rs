use super::*;
use crate::action::{
    ActionResponse, ActionTarget, ApprovalPolicy, Choice, Freshness, OnRefusal, Placement, Prefill, QueueSpec,
    SideEffect,
};
use crate::action_when::When;
use crate::files::ActionUpload;
use crate::import::ImportStage;
use crate::lifecycle::{Builtin, BuiltinOp};

struct Probe;

impl ErasedAction for Probe {
    fn name(&self) -> &'static str {
        "probe"
    }
    fn label(&self) -> &'static str {
        "Probe"
    }
    fn description(&self) -> &'static str {
        "Probing"
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::Destructive
    }
    fn approval(&self, _: &AdminContext) -> ApprovalPolicy {
        ApprovalPolicy::Required {
            approver_roles: vec!["review".into()],
            ttl_seconds: 3600,
        }
    }
    fn may_require_approval(&self) -> bool {
        true
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["operator"]
    }
    fn input_schema(&self) -> Result<&Value, &crate::schema::profile::ProfileError> {
        Ok(&Value::Bool(true))
    }
    fn target(&self) -> ActionTarget {
        ActionTarget::Single
    }
    fn placement(&self) -> Placement {
        Placement::DETAIL
    }
    fn placement_views(&self) -> &'static [&'static str] {
        &["awaiting_dispatch"]
    }
    fn confirm_text(&self) -> Option<&'static str> {
        Some("Sure?")
    }
    fn confirm_button(&self) -> Option<&'static str> {
        Some("Go")
    }
    fn primary(&self) -> bool {
        true
    }
    fn can_run_columns(&self) -> &'static [&'static str] {
        &["title"]
    }
    fn can_run(&self, _: &AdminContext, row: &Row) -> Option<Refusal> {
        Some(Refusal::new(row["title"].as_str().unwrap().to_owned()))
    }
    fn hide_when_refused(&self) -> bool {
        true
    }
    fn instant(&self) -> bool {
        true
    }
    fn sheet(&self) -> bool {
        true
    }
    fn icon(&self) -> Option<&'static str> {
        Some("box")
    }
    fn preview_columns(&self) -> &'static [&'static str] {
        &["count"]
    }
    fn preview(&self, _: &AdminContext, row: &Row, _: &Value) -> Option<Value> {
        Some(json!({"count":row["count"],"status":"wrong"}))
    }
    fn builtin(&self) -> Option<Builtin> {
        Some(Builtin {
            op: BuiltinOp::Restore,
            event: "restored",
        })
    }
    fn queue(&self) -> Option<QueueSpec> {
        Some(QueueSpec::new().queue("urgent"))
    }
    fn import_stage(&self) -> Option<ImportStage> {
        Some(ImportStage::Check)
    }
    fn max_targets(&self) -> usize {
        37
    }
    fn revision(&self) -> u32 {
        4
    }
    fn option_inputs(&self) -> &'static [&'static str] {
        &["priority"]
    }
    fn input_conditions(&self) -> Vec<(&'static str, When)> {
        vec![("notes", When::input("urgent").eq(true))]
    }
    fn default_all(&self) -> &'static [&'static str] {
        &["products"]
    }
    fn upload_inputs(&self) -> Vec<(&'static str, ActionUpload)> {
        vec![("csv", ActionUpload::new(crate::files::Accept::text(["csv"])))]
    }
    fn input_elements(&self) -> &'static [(&'static str, &'static str)] {
        &[("memo", "note-field")]
    }
    fn options<'a>(&'a self, _: &'a str, _: &'a AdminContext) -> BoxFuture<'a, BackroomResult<Vec<Choice>>> {
        Box::pin(async { Ok(vec![Choice::new("one", "One")]) })
    }
    fn reveals(&self) -> bool {
        true
    }
    fn has_prefill(&self) -> bool {
        true
    }
    fn on_refusal(&self) -> OnRefusal {
        OnRefusal::SkipAndReport
    }
    fn freshness(&self) -> Freshness {
        Freshness::Required
    }
    fn prefill<'a>(&'a self, _: &'a AdminContext, _: &'a Row) -> BoxFuture<'a, BackroomResult<Prefill>> {
        Box::pin(async { Ok(Prefill::new().set("memo", "start")) })
    }
    fn human_only(&self) -> bool {
        true
    }
    fn input_type(&self) -> std::any::TypeId {
        std::any::TypeId::of::<bool>()
    }
    fn run_json<'a>(
        &'a self,
        _: &'a AdminContext,
        ids: Vec<String>,
        input: Value,
    ) -> BoxFuture<'a, BackroomResult<ActionResponse>> {
        Box::pin(async move { Ok(ActionResponse::message("ran").with_data(json!([ids, input]))) })
    }
}

#[test]
fn integer_and_boolean_refusals_preserve_the_current_value_without_choices() {
    let actor = Actor::new("user:pat", crate::ActorKind::Human);
    for (kind, value, expected) in [
        (FieldType::Integer, json!(42), "Not while Status is 42."),
        (FieldType::Bool, json!(false), "Not while Status is false."),
    ] {
        let field = FieldDef::new("status", kind);
        let derived = Derived {
            edge: Edge {
                action: "set_status",
                from: vec![Endpoint::Null],
                to: vec![Endpoint::of(value.clone())],
                problems: vec![],
            },
            guard: Arc::new(TypedGuard {
                column: crate::Approval::resource_slug,
                values: vec![],
            }),
            shown: Presentation::of(Some(&field), "status"),
        };
        let reason = derived.refusal(&actor, &value).unwrap();
        assert_eq!(reason.english(), expected);
        assert_eq!(
            reason.key_json(),
            json!({
                "key":"refusal.transition_value",
                "params":{"field":{"app":"Status"},"value":value}
            })
        );
    }
}

#[test]
fn actor_destination_uses_a_kernel_message_without_an_app_pronoun() {
    let field = FieldDef::new("assignee", FieldType::String);
    let derived = Derived {
        edge: Edge {
            action: "take",
            from: vec![Endpoint::of(json!("pat"))],
            to: vec![Endpoint::Actor],
            problems: vec![],
        },
        guard: Arc::new(TypedGuard {
            column: crate::Approval::resource_slug,
            values: vec![],
        }),
        shown: Presentation::of(Some(&field), "assignee"),
    };
    let actor = Actor::new("user:pat", crate::ActorKind::Human);
    let reason = derived.refusal(&actor, &json!("pat")).unwrap();
    assert_eq!(reason.english(), "Assignee is already you.");
    assert_eq!(
        reason.key_json(),
        json!({
            "key":"refusal.transition_there_you",
            "params":{"field":{"app":"Assignee"}}
        })
    );
}

#[test]
fn combined_columns_are_shared() {
    assert!(std::ptr::eq(
        with_column(&["title"], "status"),
        with_column(&["title", "status"], "status")
    ));
}

#[laravel::test]
async fn the_bound_action_forwards_the_entire_erased_interface() {
    let app = laravel::Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(crate::BackroomPanel::new("main").admin_roles(["admin"]));
        })
        .create();
    let registry = app.resolve::<crate::PanelRegistry>().await;
    let ctx = AdminContext::new(
        Actor::new("user:1", crate::ActorKind::Human),
        crate::Surface::Api,
        registry.default_panel().container().clone(),
        "test",
    );
    let a = Bound {
        inner: Arc::new(Probe),
        key: "id".into(),
        column: "status",
        derived: Derived {
            edge: Edge {
                action: "probe",
                from: vec![Endpoint::of(json!("ready"))],
                to: vec![Endpoint::of(json!("done"))],
                problems: vec![],
            },
            guard: Arc::new(TypedGuard {
                column: crate::Approval::resource_slug,
                values: vec![],
            }),
            shown: Presentation::of(None, "status"),
        },
        can_run_columns: with_column(Probe.can_run_columns(), "status"),
        preview_columns: with_column(Probe.preview_columns(), "status"),
    };
    let row = json!({"id":7,"status":"ready","title":"wait","count":3})
        .as_object()
        .unwrap()
        .clone();
    assert_eq!(a.name(), "probe");
    assert_eq!(a.label(), "Probe");
    assert_eq!(a.description(), "Probing");
    assert_eq!(a.side_effect(), SideEffect::Destructive);
    assert_eq!(a.approval(&ctx), Probe.approval(&ctx));
    assert!(a.may_require_approval());
    assert_eq!(a.allowed_roles(), ["operator"]);
    assert_eq!(a.input_schema().unwrap(), &json!(true));
    assert_eq!(a.target(), ActionTarget::Single);
    assert_eq!(a.placement(), Placement::DETAIL);
    assert_eq!(a.placement_views(), &["awaiting_dispatch"]);
    assert_eq!(a.confirm_text(), Some("Sure?"));
    assert_eq!(a.confirm_button(), Some("Go"));
    assert!(a.primary());
    assert_eq!(a.can_run_columns(), ["title", "status"]);
    assert_eq!(a.can_run(&ctx, &row).unwrap().text().english(), "wait");
    assert!(a.hide_when_refused() && a.instant() && a.sheet());
    assert_eq!(a.icon(), Some("box"));
    assert_eq!(a.preview_columns(), ["count", "status"]);
    assert_eq!(
        a.preview(&ctx, &row, &Value::Null),
        Some(json!({"count":3,"status":"done"}))
    );
    assert_eq!(a.builtin(), Probe.builtin());
    assert_eq!(a.queue(), Probe.queue());
    assert_eq!(a.import_stage(), Some(ImportStage::Check));
    assert_eq!(a.max_targets(), 37);
    assert_eq!(a.revision(), 4);
    assert_eq!(a.option_inputs(), ["priority"]);
    assert_eq!(a.input_conditions()[0].0, "notes");
    assert_eq!(a.default_all(), ["products"]);
    assert_eq!(a.upload_inputs()[0].0, "csv");
    assert_eq!(a.input_elements(), [("memo", "note-field")]);
    assert_eq!(a.options("priority", &ctx).await.unwrap()[0].value_text(), "one");
    assert!(a.reveals() && a.has_prefill());
    assert_eq!(a.on_refusal(), OnRefusal::SkipAndReport);
    assert_eq!(a.freshness(), Freshness::Required);
    assert_eq!(a.prefill(&ctx, &row).await.unwrap().values()["memo"], "start");
    assert!(a.human_only());
    assert_eq!(a.input_type(), std::any::TypeId::of::<bool>());
    assert_eq!(
        a.run_json(&ctx, vec!["7".into()], json!(true)).await.unwrap().data,
        json!([["7"], true])
    );
}
