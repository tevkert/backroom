//! The two kernel import actions, `@import_check` and `@import`: queued actions the kernel owns,
//! marked by `ErasedAction::import_stage`. They go through the ordinary queued path (request
//! checks, approval, hand-off, start checks, artifacts) with the import's own steps hooked in.

use std::sync::Arc;

use futures::future::BoxFuture;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use super::config::{CHECK, COMMIT, FILE_INPUT, ImportConfig, ImportStage};
use crate::action::{ActionResponse, ActionTarget, ApprovalPolicy, ErasedAction, Placement, QueueSpec, SideEffect};
use crate::context::{AdminContext, BackroomError};
use crate::files::{Accept, ActionUpload, Upload};
use crate::resource::Row;
use crate::schema::profile::{ProfileError, RawJson};

/// The check's input as declared (the mode and format lists are narrowed to the declaration).
#[derive(Deserialize, JsonSchema)]
#[allow(dead_code)]
struct CheckInput {
    /// The file to import.
    file: Upload,
    /// How rows become records.
    mode: Option<ModeInput>,
    /// The file's format (by default from its name's extension).
    format: Option<FormatInput>,
    /// The CSV delimiter (default `,`).
    delimiter: Option<DelimiterInput>,
    /// Header → field name, for headers that aren't field names.
    columns: Option<RawJson>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum ModeInput {
    Create,
    Update,
    Upsert,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum FormatInput {
    Csv,
    Jsonl,
}

#[derive(Deserialize, JsonSchema)]
enum DelimiterInput {
    #[serde(rename = ",")]
    Comma,
    #[serde(rename = ";")]
    Semicolon,
    #[serde(rename = "\t")]
    Tab,
}

/// The commit's input: the check run.
#[derive(Deserialize, JsonSchema)]
#[allow(dead_code)]
struct CommitInput {
    /// The id of the succeeded `@import_check` run to commit.
    check: String,
}

/// A kernel import action of one resource.
pub(crate) struct ImportAction {
    pub(crate) stage: ImportStage,
    pub(crate) config: Arc<ImportConfig>,
    schema: Result<Value, ProfileError>,
    description: &'static str,
}

/// The two kernel import actions of a resource that declares `config`: append them to a custom
/// resource's `actions()` (a model resource gets them from `o.import(..)`).
pub fn actions(config: &ImportConfig) -> Vec<Arc<dyn ErasedAction>> {
    let config = Arc::new(config.clone());
    [ImportStage::Check, ImportStage::Commit]
        .into_iter()
        .map(|stage| Arc::new(ImportAction::new(stage, Arc::clone(&config))) as Arc<dyn ErasedAction>)
        .collect()
}

impl ImportAction {
    fn new(stage: ImportStage, config: Arc<ImportConfig>) -> Self {
        let (schema, description) = match stage {
            ImportStage::Check => (check_schema(&config), check_description(&config)),
            ImportStage::Commit => (
                crate::schema::profile::input_schema::<CommitInput>(),
                "Commits a succeeded import check: writes its file's rows through the same rules as single \
                 writes, in chunks. Takes the check's run id. A commit may wait for approval. Commit only what \
                 the check's report says."
                    .to_owned(),
            ),
        };
        Self {
            stage,
            config,
            schema,
            // One per declaring resource, built once at registration.
            description: Box::leak(description.into_boxed_str()),
        }
    }

    fn uploads(&self) -> Vec<(&'static str, ActionUpload)> {
        match self.stage {
            ImportStage::Check => {
                let extensions: Vec<&str> = self
                    .config
                    .formats
                    .list()
                    .into_iter()
                    .map(|format| format.as_str())
                    .collect();
                vec![(
                    FILE_INPUT,
                    ActionUpload::new(Accept::text(extensions)).max_size(self.config.max_size),
                )]
            }
            ImportStage::Commit => Vec::new(),
        }
    }
}

fn check_description(config: &ImportConfig) -> String {
    let modes: Vec<&str> = config.modes.list().into_iter().map(|mode| mode.as_str()).collect();
    let mut text = format!(
        "Checks a CSV or JSONL file for import without writing anything. Two steps: check, read the report \
         (`result.data` of the run), then commit with the check's run id. Modes: {}. At most {} rows",
        modes.join(", "),
        config.max_rows
    );
    if !config.human_only {
        text.push_str(&format!(" ({} for agents)", config.agent_rows()));
    }
    text.push('.');
    if let Some(column) = config.match_on.as_deref().filter(|_| config.modes.matches()) {
        text.push_str(&format!(" Updates match rows on `{column}`."));
    } else if config.modes.matches() {
        text.push_str(" Updates match rows on the key.");
    }
    text
}

/// The check's input schema: the declared modes and formats only; `mode` is required when more
/// than one is declared.
fn check_schema(config: &ImportConfig) -> Result<Value, ProfileError> {
    let mut schema = crate::schema::profile::input_schema::<CheckInput>()?;
    let modes: Vec<Value> = config
        .modes
        .list()
        .into_iter()
        .map(|mode| json!(mode.as_str()))
        .collect();
    let formats: Vec<Value> = config
        .formats
        .list()
        .into_iter()
        .map(|format| json!(format.as_str()))
        .collect();
    if let Some(properties) = schema.get_mut("properties").and_then(Value::as_object_mut) {
        if let Some(mode) = properties.get_mut("mode") {
            narrow(mode, &modes, modes.len() > 1);
        }
        if let Some(format) = properties.get_mut("format") {
            narrow(format, &formats, false);
        }
    }
    if modes.len() > 1
        && let Some(required) = schema.get_mut("required").and_then(Value::as_array_mut)
    {
        required.push(json!("mode"));
    }
    let uploads = vec![(
        FILE_INPUT,
        ActionUpload::new(Accept::text(
            config
                .formats
                .list()
                .into_iter()
                .map(|format| format.as_str())
                .collect::<Vec<_>>(),
        ))
        .max_size(config.max_size),
    )];
    crate::files::action_upload::mark_uploads(&mut schema, CHECK, &uploads);
    Ok(schema)
}

/// Narrows an optional string enum property to `values`; `required` makes it a plain string.
fn narrow(property: &mut Value, values: &[Value], required: bool) {
    let nullable = !required && property.get("type").is_some_and(Value::is_array);
    property["type"] = if nullable {
        json!(["string", "null"])
    } else {
        json!("string")
    };
    let mut members = values.to_vec();
    if nullable {
        members.push(Value::Null);
    }
    property["enum"] = Value::Array(members);
}

impl ErasedAction for ImportAction {
    fn name(&self) -> &'static str {
        match self.stage {
            ImportStage::Check => CHECK,
            ImportStage::Commit => COMMIT,
        }
    }

    fn label(&self) -> &'static str {
        match self.stage {
            ImportStage::Check => "Import…",
            ImportStage::Commit => "Commit import",
        }
    }

    fn description(&self) -> &'static str {
        self.description
    }

    fn side_effect(&self) -> SideEffect {
        match self.stage {
            ImportStage::Check => SideEffect::ReadOnly,
            ImportStage::Commit => SideEffect::Mutating,
        }
    }

    /// The commit's policy is decided per request, on the check's counts; the action has none of
    /// its own.
    fn approval(&self, _: &AdminContext) -> ApprovalPolicy {
        ApprovalPolicy::None
    }

    fn may_require_approval(&self) -> bool {
        self.stage == ImportStage::Commit && self.config.approval_above.is_some()
    }

    /// The import's own roles are checked by its authorization branch.
    fn allowed_roles(&self) -> &'static [&'static str] {
        &[]
    }

    fn input_schema(&self) -> Result<&Value, &ProfileError> {
        self.schema.as_ref()
    }

    fn target(&self) -> ActionTarget {
        ActionTarget::Standalone
    }

    fn placement(&self) -> Placement {
        match self.stage {
            ImportStage::Check => Placement::INDEX,
            // Reached from a check run, the CLI and MCP.
            ImportStage::Commit => Placement::default(),
        }
    }

    fn confirm_text(&self) -> Option<&'static str> {
        None
    }

    fn confirm_button(&self) -> Option<&'static str> {
        None
    }

    fn primary(&self) -> bool {
        false
    }

    fn can_run_columns(&self) -> &'static [&'static str] {
        &[]
    }

    fn can_run(&self, _: &AdminContext, _: &Row) -> Option<crate::action::Refusal> {
        None
    }

    fn preview_columns(&self) -> &'static [&'static str] {
        &[]
    }

    fn preview(&self, _: &AdminContext, _: &Row, _: &Value) -> Option<Value> {
        None
    }

    fn queue(&self) -> Option<QueueSpec> {
        Some(self.config.queue_spec())
    }

    fn upload_inputs(&self) -> Vec<(&'static str, ActionUpload)> {
        self.uploads()
    }

    fn human_only(&self) -> bool {
        self.config.human_only
    }

    fn import_stage(&self) -> Option<ImportStage> {
        Some(self.stage)
    }

    fn run_json<'a>(
        &'a self,
        ctx: &'a AdminContext,
        _: Vec<String>,
        input: Value,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async move {
            match self.stage {
                ImportStage::Check => Box::pin(super::check::run(ctx, &self.config, input)).await,
                ImportStage::Commit => Box::pin(super::commit::run(ctx, &self.config, input)).await,
            }
        })
    }
}
