//! The checks and preview added to an action at registration.

use super::*;

/// Column lists of bound actions, interned once per distinct content (the trait hands out
/// `&'static` slices, and a panel may be built many times in one process).
fn intern(columns: Vec<&'static str>) -> &'static [&'static str] {
    static INTERNED: OnceLock<Mutex<HashSet<&'static [&'static str]>>> = OnceLock::new();
    let mut set = INTERNED
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(found) = set.get(columns.as_slice()) {
        return found;
    }
    let leaked: &'static [&'static str] = Box::leak(columns.into_boxed_slice());
    set.insert(leaked);
    leaked
}

/// `inner`'s columns plus `column`, without a repeat.
fn with_column(inner: &'static [&'static str], column: &'static str) -> &'static [&'static str] {
    let mut columns = inner.to_vec();
    if !columns.contains(&column) {
        columns.push(column);
    }
    intern(columns)
}

/// What the derived checks say about the column, read once at build.
#[derive(Clone, Debug)]
pub(super) struct Presentation {
    /// The field's label.
    pub(super) field: String,
    /// A related record's key has no display meaning on its own.
    relation: bool,
    /// Option labels by value.
    labels: BTreeMap<String, String>,
}

impl Presentation {
    pub(super) fn of(field: Option<&FieldDef>, column: &str) -> Self {
        let Some(field) = field else {
            return Self {
                field: column.to_owned(),
                relation: false,
                labels: BTreeMap::new(),
            };
        };
        let mut labels: BTreeMap<_, _> = field
            .option_labels
            .iter()
            .filter_map(|option| option.label.clone().map(|label| (option.value.clone(), label)))
            .collect();
        if let FieldType::Enum(options) = &field.kind {
            for option in options {
                labels
                    .entry(option.clone())
                    .or_insert_with(|| crate::schema::humanize(option));
            }
        }
        Self {
            field: field.label.clone(),
            relation: matches!(field.kind, FieldType::Relation(_)),
            labels,
        }
    }

    pub(super) fn value(&self, value: &Value) -> String {
        let raw = match value {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        self.labels.get(&raw).cloned().unwrap_or(raw)
    }

    fn labelled(&self, value: &Value) -> bool {
        match value {
            Value::String(text) => self.labels.contains_key(text),
            _ => self.labels.contains_key(&value.to_string()),
        }
    }
}

/// The derived checks of one edge.
struct Derived {
    edge: Edge,
    guard: Arc<dyn Guard>,
    shown: Presentation,
}

impl Derived {
    /// The resolved destination for `actor`: the value, `null`, or the actor's key (`None` when
    /// it has no usable key).
    fn destination(&self, actor: &Actor) -> Option<Value> {
        match self.edge.destination() {
            Endpoint::Value(value) => Some(value.clone()),
            Endpoint::Null => Some(Value::Null),
            Endpoint::Actor => match self.guard.actor_key(actor) {
                ActorKey::Key(key) => Some(key),
                ActorKey::Keyless | ActorKey::Undecodable => None,
            },
        }
    }

    /// The derived refusal of a record whose column holds `value`, for `actor`.
    fn refusal(&self, actor: &Actor, value: &Value) -> Option<Text> {
        let key = match self
            .edge
            .from
            .contains(&Endpoint::Actor)
            .then(|| self.guard.actor_key(actor))
        {
            Some(ActorKey::Key(key)) => Some(key),
            _ => None,
        };
        let matches = |endpoint: &Endpoint| match endpoint {
            Endpoint::Value(source) => source == value,
            Endpoint::Null => value.is_null(),
            Endpoint::Actor => key.as_ref().is_some_and(|key| key == value),
        };
        let field = crate::i18n::app(&self.shown.field);
        if !self.edge.from.iter().any(matches) {
            return Some(if value.is_null() {
                msg!("refusal.transition_empty", field = field)
            } else if self.shown.labelled(value) {
                msg!(
                    "refusal.transition_value",
                    field = field,
                    value = crate::i18n::app(&self.shown.value(value))
                )
            } else if self.edge.from.contains(&Endpoint::Actor) {
                msg!("refusal.transition_other", field = field)
            } else if self.shown.relation || self.edge.involves_actor() {
                msg!("refusal.transition_set", field = field)
            } else {
                msg!("refusal.transition_value", field = field, value = value)
            });
        }
        let destination = self.destination(actor)?;
        if &destination == value {
            if self.edge.destination() == &Endpoint::Actor {
                return Some(msg!("refusal.transition_there_you", field = field));
            }
            return Some(msg!(
                "refusal.transition_there",
                field = field,
                value = crate::i18n::app(&self.shown.value(value))
            ));
        }
        None
    }
}

/// A bound action: the derived checks around the app's own, everything else forwarded.
struct Bound {
    inner: Arc<dyn ErasedAction>,
    column: &'static str,
    key: String,
    derived: Derived,
    can_run_columns: &'static [&'static str],
    preview_columns: &'static [&'static str],
}

impl Bound {
    /// `row` narrowed to `columns` and the key.
    fn narrowed(&self, row: &Row, columns: &[&str]) -> Row {
        let mut narrowed = Row::new();
        for column in columns {
            if let Some(value) = row.get(*column) {
                narrowed.insert((*column).to_owned(), value.clone());
            }
        }
        if let Some(key) = row.get(&self.key) {
            narrowed.insert(self.key.clone(), key.clone());
        }
        narrowed
    }
}

impl ErasedAction for Bound {
    fn name(&self) -> &'static str {
        self.inner.name()
    }
    fn label(&self) -> &'static str {
        self.inner.label()
    }
    fn description(&self) -> &'static str {
        self.inner.description()
    }
    fn side_effect(&self) -> crate::action::SideEffect {
        self.inner.side_effect()
    }
    fn approval(&self, ctx: &AdminContext) -> crate::ApprovalPolicy {
        self.inner.approval(ctx)
    }
    fn may_require_approval(&self) -> bool {
        self.inner.may_require_approval()
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        self.inner.allowed_roles()
    }
    fn input_schema(&self) -> Result<&Value, &crate::schema::profile::ProfileError> {
        self.inner.input_schema()
    }
    fn target(&self) -> crate::action::ActionTarget {
        self.inner.target()
    }
    fn placement(&self) -> crate::action::Placement {
        self.inner.placement()
    }
    fn placement_views(&self) -> &'static [&'static str] {
        self.inner.placement_views()
    }
    fn confirm_text(&self) -> Option<&'static str> {
        self.inner.confirm_text()
    }
    fn confirm_button(&self) -> Option<&'static str> {
        self.inner.confirm_button()
    }
    fn primary(&self) -> bool {
        self.inner.primary()
    }
    fn can_run_columns(&self) -> &'static [&'static str] {
        self.can_run_columns
    }
    fn can_run(&self, ctx: &AdminContext, row: &Row) -> Option<Refusal> {
        let value = row.get(self.column).unwrap_or(&Value::Null);
        if let Some(text) = self.derived.refusal(&ctx.actor, value) {
            return Some(Refusal::new(text));
        }
        // The app's own check sees only the columns it declared.
        self.inner
            .can_run(ctx, &self.narrowed(row, self.inner.can_run_columns()))
    }
    fn hide_when_refused(&self) -> bool {
        self.inner.hide_when_refused()
    }
    fn instant(&self) -> bool {
        self.inner.instant()
    }
    fn sheet(&self) -> bool {
        self.inner.sheet()
    }
    fn icon(&self) -> Option<&'static str> {
        self.inner.icon()
    }
    fn preview_columns(&self) -> &'static [&'static str] {
        self.preview_columns
    }
    fn preview(&self, ctx: &AdminContext, row: &Row, input: &Value) -> Option<Value> {
        let custom = self
            .inner
            .preview(ctx, &self.narrowed(row, self.inner.preview_columns()), input);
        let mut planned = match custom {
            Some(Value::Object(object)) => object,
            _ => serde_json::Map::new(),
        };
        planned.insert(
            self.column.to_owned(),
            self.derived.destination(&ctx.actor).unwrap_or(Value::Null),
        );
        Some(Value::Object(planned))
    }
    fn builtin(&self) -> Option<crate::lifecycle::Builtin> {
        self.inner.builtin()
    }
    fn queue(&self) -> Option<crate::action::QueueSpec> {
        self.inner.queue()
    }
    fn import_stage(&self) -> Option<crate::import::ImportStage> {
        self.inner.import_stage()
    }
    fn max_targets(&self) -> usize {
        self.inner.max_targets()
    }
    fn revision(&self) -> u32 {
        self.inner.revision()
    }
    fn option_inputs(&self) -> &'static [&'static str] {
        self.inner.option_inputs()
    }
    fn input_conditions(&self) -> Vec<(&'static str, crate::action_when::When)> {
        self.inner.input_conditions()
    }
    fn default_all(&self) -> &'static [&'static str] {
        self.inner.default_all()
    }
    fn upload_inputs(&self) -> Vec<(&'static str, crate::files::ActionUpload)> {
        self.inner.upload_inputs()
    }
    fn input_elements(&self) -> &'static [(&'static str, &'static str)] {
        self.inner.input_elements()
    }
    fn options<'a>(
        &'a self,
        input: &'a str,
        ctx: &'a AdminContext,
    ) -> BoxFuture<'a, Result<Vec<crate::action::Choice>, BackroomError>> {
        self.inner.options(input, ctx)
    }
    fn reveals(&self) -> bool {
        self.inner.reveals()
    }
    fn has_prefill(&self) -> bool {
        self.inner.has_prefill()
    }
    fn on_refusal(&self) -> crate::action::OnRefusal {
        self.inner.on_refusal()
    }
    fn freshness(&self) -> crate::action::Freshness {
        self.inner.freshness()
    }
    fn prefill<'a>(
        &'a self,
        ctx: &'a AdminContext,
        row: &'a Row,
    ) -> BoxFuture<'a, Result<crate::action::Prefill, BackroomError>> {
        self.inner.prefill(ctx, row)
    }
    fn human_only(&self) -> bool {
        self.inner.human_only()
    }
    fn budget(&self) -> Option<crate::ActionBudget> {
        self.inner.budget()
    }
    fn input_type(&self) -> std::any::TypeId {
        self.inner.input_type()
    }
    fn run_json<'a>(
        &'a self,
        ctx: &'a AdminContext,
        target_ids: Vec<String>,
        input: Value,
    ) -> BoxFuture<'a, Result<crate::action::ActionResponse, BackroomError>> {
        self.inner.run_json(ctx, target_ids, input)
    }
}

/// `actions` with each bound one wrapped in [`Bound`]. `fields` are the resource's, `key` its key
/// column.
pub(crate) fn bind(
    actions: Vec<Arc<dyn ErasedAction>>,
    transitions: &[Transition],
    fields: &[FieldDef],
    key: &str,
) -> Vec<Arc<dyn ErasedAction>> {
    actions
        .into_iter()
        .map(|action| {
            let found = transitions.iter().find_map(|transition| {
                transition
                    .edges
                    .iter()
                    .find(|edge| edge.action == action.name())
                    .map(|edge| (transition, edge))
            });
            match found {
                Some((transition, edge)) if action.builtin().is_none() => {
                    let column = transition.column;
                    let can_run_columns = with_column(action.can_run_columns(), column);
                    let preview_columns = with_column(action.preview_columns(), column);
                    Arc::new(Bound {
                        column,
                        key: key.to_owned(),
                        derived: Derived {
                            edge: edge.clone(),
                            guard: Arc::clone(&transition.guard),
                            shown: Presentation::of(fields.iter().find(|field| field.name == column), column),
                        },
                        can_run_columns,
                        preview_columns,
                        inner: action,
                    }) as Arc<dyn ErasedAction>
                }
                _ => action,
            }
        })
        .collect()
}

/// The derived refusal of `row` for a bound `action`, for `actor` (`None` when it may run, or
/// the action isn't bound).
pub(crate) fn derived_refusal(res: &dyn ErasedResource, action: &str, actor: &Actor, row: &Value) -> Option<Text> {
    let (transition, edge) = bound(res, action)?;
    let derived = Derived {
        edge: edge.clone(),
        guard: Arc::clone(&transition.guard),
        shown: Presentation::of(res.field(transition.column), transition.column),
    };
    derived.refusal(actor, row.get(transition.column).unwrap_or(&Value::Null))
}

// --- Availability --------------------------------------------------------------------------

/// Why `actor` can't use bound `action` at all: an edge that names the actor needs a user key
/// that decodes as the column's type and that the field accepts.
pub(crate) fn unusable(res: &dyn ErasedResource, action: &str, actor: &Actor) -> Option<Text> {
    let (transition, edge) = bound(res, action)?;
    if !edge.involves_actor() {
        return None;
    }
    let refused = || Some(msg!("refusal.no_actor_key"));
    let ActorKey::Key(key) = transition.guard.actor_key(actor) else {
        return refused();
    };
    match res.field(transition.column) {
        Some(field) if crate::security::enforce::check_value(field, crate::schema::WriteOp::Update, &key).is_ok() => {
            None
        }
        _ => refused(),
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
