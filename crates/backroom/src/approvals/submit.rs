//! Submitting an action: dry runs, input options, and `run_action`, which runs it, queues it or
//! freezes it as a pending approval.

use super::*;

/// What a dry run says about the targets.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "What a dry run says about the targets.")
)]
#[non_exhaustive]
pub struct DryTargets {
    /// The records the request names, or (all matching) the records the query selects.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The records the request names or its query selects.")
    )]
    pub matched: u64,
    /// Those the action would run on.
    pub runnable: u64,
    /// The first five runnable records' titles the caller may read.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The first runnable records' titles the caller may read.")
    )]
    pub titles: Vec<String>,
    /// All matching: how many `can_run` would skip, by reason.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "How many would be skipped, by reason.")
    )]
    pub skipped: Vec<crate::runs::SkipCount>,
    /// Whether the request selects all matching records (`target_query`).
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "Whether the request selects all matching records.")
    )]
    pub query: bool,
    /// The most targets the action takes.
    pub max_targets: u64,
    /// An action that skips what it can't run: each target it would skip, with why.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rejected: Vec<crate::runs::SkippedTarget>,
}

/// The approval a dry-run request would wait for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct DryApproval {
    /// The roles that may decide.
    pub by: Vec<String>,
    /// How long the request would wait.
    pub ttl_seconds: u64,
}

/// The owner's confirmation a dry-run request would wait for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "The owner's confirmation a dry-run request would wait for.")
)]
#[non_exhaustive]
pub struct DryConfirmation {
    /// The person who confirms it (`user:42`).
    pub by: String,
    /// How long the request would wait.
    pub ttl_seconds: u64,
}

impl DryConfirmation {
    pub(crate) fn of(checks: &RequestChecks<'_>) -> Option<Self> {
        match (&checks.confirm_by, &checks.policy) {
            (Some(by), ApprovalPolicy::Required { ttl_seconds, .. }) => Some(Self {
                by: by.clone(),
                ttl_seconds: *ttl_seconds,
            }),
            _ => None,
        }
    }
}

/// How a dry-run request would run in the background.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct DryQueued {
    /// The run's timeout.
    pub timeout_seconds: u64,
}

/// What a run sent now without an idempotency key would be told: `200` from
/// `POST /resources/{slug}/actions/{name}/dry-run`. Nothing was audited, stored, or locked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(
        description = "What a run sent now would be told (`backroom::approvals::DryRun`). Nothing was stored.",
        rename = "ActionDryRun"
    )
)]
#[non_exhaustive]
pub struct DryRun {
    /// Always `dry_run`.
    #[cfg_attr(feature = "wire-contract", schemars(with = "String", extend("const" = "dry_run")))]
    pub status: &'static str,
    /// The targets.
    pub targets: DryTargets,
    /// The approval the request would wait for (`None`: it runs without one).
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The approval the request would wait for.")
    )]
    pub approval: Option<DryApproval>,
    /// The confirmation it would wait for instead (at most one of the two is set).
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The owner's confirmation it would wait for instead.")
    )]
    pub confirmation: Option<DryConfirmation>,
    /// How it would run in the background (`None`: during the request).
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "How it would run in the background (`null`: during the request).")
    )]
    pub queued: Option<DryQueued>,
    /// The action's planned changes on the first 100 targets (its pure `preview`), when it
    /// declares one and the caller may read every column it sets.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(
            description = "The planned changes on the first targets, when the action previews them and the caller\nmay read every column they set."
        )
    )]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(with = "Option<Vec<crate::wire::actions::PlannedChange>>")
    )]
    pub changes: Option<Value>,
    /// How many of the columns the action's preview sets the caller may not read (`0`: none, or
    /// no preview). When it isn't `0`, the dry run shows no changes.
    pub changes_hidden: u64,
    /// What a dry run of an action that takes no records checked: `targets` stays empty because
    /// the action picks its own data when it runs, not because it would do nothing.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(
            description = "For an action that takes no records: what the dry run checked, since its `targets` are\nempty."
        )
    )]
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub note: Option<&'static str>,
}

/// [`DryRun::note`] of an action that takes no records.
pub(crate) const STANDALONE_DRY_RUN: &str = "This action takes no records: the dry run checked \
     the request, its input and your access without running it. It finds its own data when it runs, \
     so `targets` says nothing about what it would change.";

/// Dry-runs `action_name` on resource `slug`: the run's request checks in
/// [`Mode::DryRun`]. Its errors are the run's (same status and body), never audited.
///
/// # Errors
///
/// The error the run would answer now.
pub async fn dry_run(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    action_name: &str,
    request: ActionRequest,
) -> BackroomResult<DryRun> {
    let anchor = ctx.form_anchor.as_deref();
    let ctx = &ctx.fresh_form();
    let checks = match RequestChecks::evaluate(rt, ctx, slug, action_name, &request, Mode::DryRun, anchor).await? {
        Evaluated::Checked(checks) => *checks,
        Evaluated::Replayed(_) => return Err(BackroomError::Internal("a dry run never replays".into())),
    };
    // --- Dry run: a relation built-in's plan, as `changes[].relations`.
    if crate::relations::builtin::relation_of(checks.builtin).is_some() {
        return Box::pin(crate::relations::builtin::dry_run(rt, ctx, &checks)).await;
    }
    let (res, action) = (checks.res, checks.action);
    // Each upload token resolved read-only (`422` as a run would answer); the preview
    // sees `{ name, type, size }`.
    let input = crate::files::action_upload::describe(rt, ctx, res, action, &checks.request.input).await?;
    let confirmation = DryConfirmation::of(&checks);
    let rows = checks.rows.unwrap_or_default();
    let target_ids = &checks.request.target_ids;
    let shown = target_ids.len().min(MAX_TARGETS);
    let columns = action.preview_columns();
    let readable = |column: &&str| res.field(column).is_some_and(|field| can_read_field(&ctx.actor, field));
    let changes_hidden = columns.iter().filter(|column| !readable(column)).count() as u64;
    // Its keys would be news to an actor that may not read them and only named a query.
    let keys_readable = checks.matched.is_none()
        || checks
            .res
            .field(checks.res.id_field())
            .is_none_or(|key| can_read_field(&ctx.actor, key));
    let changes = if keys_readable {
        planned_changes(
            res,
            action,
            ctx,
            &target_ids[..shown],
            &rows[..shown.min(rows.len())],
            &input,
        )
    } else {
        None
    };
    Ok(DryRun {
        status: "dry_run",
        targets: DryTargets {
            matched: checks
                .matched
                .unwrap_or((target_ids.len() + checks.rejected.len()) as u64),
            runnable: rows.len() as u64,
            titles: readable_titles(res, &ctx.actor, &rows, 5),
            skipped: if checks.rejected.is_empty() {
                checks.skips.clone()
            } else {
                super::view::project_rejected(&checks.rejected, |_| true, true).0
            },
            query: checks.request.target_query.is_some(),
            max_targets: action.max_targets() as u64,
            rejected: checks.rejected.clone(),
        },
        approval: match checks.policy {
            ApprovalPolicy::Required {
                approver_roles,
                ttl_seconds,
            } if checks.confirm_by.is_none() => Some(DryApproval {
                by: approver_roles,
                ttl_seconds,
            }),
            _ => None,
        },
        confirmation,
        queued: checks.queue.map(|spec| DryQueued {
            timeout_seconds: spec.timeout_seconds,
        }),
        changes,
        changes_hidden,
        note: (action.target() == crate::action::ActionTarget::Standalone).then_some(STANDALONE_DRY_RUN),
    })
}

/// The titles of the first `limit` of `rows` whose title field `actor` may read.
fn readable_titles(res: &dyn ErasedResource, actor: &Actor, rows: &[Value], limit: usize) -> Vec<String> {
    let Some(field) = res
        .title_field()
        .and_then(|name| res.field(name))
        .filter(|field| can_read_field(actor, field))
    else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(|row| match row.get(&field.name)? {
            Value::Null => None,
            Value::String(text) => Some(text.clone()),
            other => Some(other.to_string()),
        })
        .take(limit)
        .collect()
}

/// What an option input's values are, by its schema.
#[derive(Clone, Copy)]
enum OptionKind {
    Text,
    Integer,
}

/// The kind of value option input `input` of `action` takes (its own type, or its items'), when
/// its schema says.
fn option_value_kind(action: &dyn ErasedAction, input: &str) -> Option<OptionKind> {
    let schema = action.input_schema().ok()?;
    let property = schema.get("properties")?.get(input)?;
    let kind_of = |schema: &Value| -> Option<OptionKind> {
        let kinds: Vec<&str> = match schema.get("type")? {
            Value::String(kind) => vec![kind.as_str()],
            Value::Array(kinds) => kinds.iter().filter_map(Value::as_str).collect(),
            _ => return None,
        };
        if kinds.contains(&"integer") {
            Some(OptionKind::Integer)
        } else if kinds.contains(&"string") {
            Some(OptionKind::Text)
        } else {
            None
        }
    };
    match property.get("type") {
        Some(Value::String(kind)) if kind == "array" => kind_of(property.get("items")?),
        _ => kind_of(property),
    }
}

/// The message of a request whose computed option value is no longer offered when it runs.
pub(crate) const INPUT_GONE: &str = "An input is no longer valid.";

/// The choices `action` offers `ctx`'s actor for option input `input`: `404` for an
/// input without computed options; more than [`crate::action::MAX_CHOICES`] is the author's bug
/// (`500`, logged).
pub(crate) async fn offered(
    action: &dyn ErasedAction,
    ctx: &AdminContext,
    input: &str,
) -> BackroomResult<Vec<crate::action::Choice>> {
    if !action.option_inputs().contains(&input) {
        return Err(BackroomError::NotFound);
    }
    let choices = action.options(input, ctx).await?;
    if let Some(wanted) = option_value_kind(action, input)
        && let Some(bad) = choices.iter().find(|choice| match wanted {
            OptionKind::Text => !choice.value.is_string(),
            OptionKind::Integer => !(choice.value.is_i64() || choice.value.is_u64()),
        })
    {
        tracing::error!(action = action.name(), input, value = %bad.value, "backroom: an option provider offered a value of the wrong type");
        return Err(BackroomError::Internal(format!(
            "the options of input `{input}` of action `{}` offer the value {}, which isn't {}",
            action.name(),
            bad.value,
            match wanted {
                OptionKind::Text => "a string",
                OptionKind::Integer => "an integer",
            }
        )));
    }
    if choices.len() > crate::action::MAX_CHOICES {
        tracing::error!(
            action = action.name(),
            input,
            count = choices.len(),
            "backroom: an option provider offered more than 200 choices"
        );
        return Err(BackroomError::Internal(format!(
            "the options of input `{input}` of action `{}` offer {} choices; at most {} are allowed",
            action.name(),
            choices.len(),
            crate::action::MAX_CHOICES
        )));
    }
    Ok(choices)
}

/// Checks each computed option input of `input` against what its provider offers `ctx`'s actor
/// now: `422` "Pick one of the offered values." on each field with a value it doesn't
/// offer. `null` (an `Option` left empty) and an empty list pass; a provider is called only for
/// inputs that carry a value.
pub(crate) async fn check_options(action: &dyn ErasedAction, ctx: &AdminContext, input: &Value) -> BackroomResult<()> {
    let mut fields: std::collections::BTreeMap<String, Vec<crate::i18n::Text>> = std::collections::BTreeMap::new();
    for name in action.option_inputs() {
        // Every value is compared, each element of a list too: strings exactly, numbers by value.
        let values: Vec<&Value> = match input.get(*name) {
            None | Some(Value::Null) => continue,
            Some(Value::Array(values)) => values.iter().collect(),
            Some(value) => vec![value],
        };
        if values.is_empty() {
            continue;
        }
        let comparable = |value: &&Value| matches!(value, Value::String(_) | Value::Number(_));
        let choices = if values.iter().all(comparable) {
            offered(action, ctx, name).await?
        } else {
            Vec::new()
        };
        if !values.iter().all(|value| {
            comparable(value)
                && choices
                    .iter()
                    .any(|choice| crate::provider::same_value(&choice.value, value))
        }) {
            fields
                .entry((*name).to_owned())
                .or_default()
                .push("Pick one of the offered values.".into());
        }
    }
    if fields.is_empty() {
        Ok(())
    } else {
        Err(BackroomError::Validation {
            message: crate::i18n::msg!("error.validation_failed"),
            fields,
        })
    }
}

/// [`check_options`] as the requester when deferred work runs (approval, a run's start): a value
/// no longer offered is a refusal (`403` "An input is no longer valid."), not a `422`.
pub(crate) async fn still_offered(action: &dyn ErasedAction, ctx: &AdminContext, input: &Value) -> BackroomResult<()> {
    match check_options(action, ctx, input).await {
        Err(BackroomError::Validation { .. }) => Err(BackroomError::Forbidden(INPUT_GONE.into())),
        other => other,
    }
}

/// The most choices the options endpoint answers.
pub const MAX_OPTIONS_LIMIT: u64 = 200;

/// The choices option input `input` of action `action_name` on resource `slug` offers `ctx`'s
/// actor, whose label or value contains `q` (ignoring case), at most `limit`
/// (1–200). Authorized as the action's availability (`403` for a caller who couldn't run it);
/// `404` for an unknown action or an input without computed options.
///
/// # Errors
///
/// As above, `422` for a `limit` out of range, or the provider's error.
pub async fn action_options(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    action_name: &str,
    input: &str,
    q: Option<&str>,
    limit: u64,
) -> BackroomResult<Vec<crate::action::Choice>> {
    let res = enforce::action_owner(rt, slug)?.as_ref();
    let action = res.action(action_name).ok_or(BackroomError::NotFound)?.as_ref();
    if !(1..=MAX_OPTIONS_LIMIT).contains(&limit) {
        return Err(BackroomError::invalid_field(
            "limit",
            format!("Must be 1 to {MAX_OPTIONS_LIMIT}."),
        ));
    }
    if !action_available(res, action, ctx).await {
        return Err(BackroomError::forbidden());
    }
    let mut choices = offered(action, ctx, input).await?;
    if let Some(q) = q.map(str::trim).filter(|q| !q.is_empty()) {
        let q = q.to_lowercase();
        choices.retain(|choice| {
            choice.label.to_lowercase().contains(&q) || choice.value_text().to_lowercase().contains(&q)
        });
    }
    choices.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
    Ok(choices)
}

/// The input values `action_name` suggests for record `id` of resource `slug` (its `prefill`),
/// checked against its input schema. Authorized as the action itself, on the record the caller
/// would run it on: `403` when the caller couldn't run it (with `can_run`'s reason for this
/// record), `404` for an action without a prefill, a standalone or built-in one, or a record
/// outside the caller's `Get` scope and the action's scope. Reads only: nothing is audited or
/// stored.
///
/// # Errors
///
/// As above, or a `500` naming the key when the prefill breaks the input schema.
pub async fn action_prefill(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    action_name: &str,
    id: &str,
) -> BackroomResult<serde_json::Map<String, Value>> {
    crate::impersonation::gate(ctx, crate::impersonation::Gate::Read)?;
    let res = enforce::action_owner(rt, slug)?.as_ref();
    let action = res.action(action_name).ok_or(BackroomError::NotFound)?.as_ref();
    if !action_available(res, action, ctx).await {
        return Err(BackroomError::forbidden());
    }
    let action_scope = authorize_action(res, action, ctx).await?;
    if !action.has_prefill() || action.target() == ActionTarget::Standalone || action.builtin().is_some() {
        return Err(BackroomError::NotFound);
    }
    // A prefill reads the live record whatever trash mode the request carried: the form opens on
    // a record the action can run on, and a trashed one isn't.
    let live = ctx.with_trashed(crate::context::Trashed::Without);
    let mut row = load_targets(res, &live, &[id.to_owned()], action_scope, false)
        .await?
        .into_iter()
        .next()
        .ok_or(BackroomError::NotFound)?;
    if let Some(reason) = refusal(res, action, ctx, &row) {
        return Err(BackroomError::Forbidden(reason.into()));
    }
    // Another tenant's (legacy) link keys don't reach the hook, as they don't reach a read.
    crate::tenancy::LinkGuard::new(rt, ctx, res)
        .hide(ctx, std::slice::from_mut(&mut row))
        .await?;
    // File columns as a read shows them: the hook never sees a stored key it could copy into the
    // reply. A many field isn't a stored column, so the row holds none to hide.
    crate::files::read_values(ctx, res, std::slice::from_mut(&mut row)).await;
    let shown = match enforce::project(res, &ctx.actor, row) {
        Value::Object(row) => row,
        _ => Row::new(),
    };
    let values = action.prefill(ctx, &shown).await?.into_values();
    checked_prefill(action, values)
}

/// `values` when each names an input property that isn't an upload and fits its schema; else a
/// `500` naming the first key that doesn't.
fn checked_prefill(
    action: &dyn ErasedAction,
    values: serde_json::Map<String, Value>,
) -> BackroomResult<serde_json::Map<String, Value>> {
    let broken = |key: &str, why: &str| {
        tracing::error!(
            action = action.name(),
            key,
            why,
            "backroom: an action's prefill broke its input schema"
        );
        BackroomError::Internal(format!(
            "the prefill of action `{}` sets `{key}`, which {why}",
            action.name()
        ))
    };
    let schema = action
        .input_schema()
        .map_err(|error| BackroomError::Config(format!("action `{}`: {error}", action.name())))?;
    let properties = schema.get("properties").and_then(Value::as_object);
    let uploads = action.upload_inputs();
    for key in values.keys() {
        if properties.is_none_or(|properties| !properties.contains_key(key)) {
            return Err(broken(key, "isn't an input"));
        }
        if uploads.iter().any(|(name, _)| name == key) {
            return Err(broken(key, "is an upload (a person picks the file)"));
        }
    }
    // Each value against its own property: the same schema with nothing required.
    let mut partial = schema.clone();
    if let Some(object) = partial.as_object_mut() {
        object.remove("required");
    }
    for (key, value) in &values {
        let one = Value::Object(std::iter::once((key.clone(), value.clone())).collect());
        if crate::schema::profile::validate(&partial, &one).is_err() {
            return Err(broken(key, "doesn't fit the input's schema"));
        }
    }
    Ok(values)
}

/// Runs (or requests approval for) `action_name` on resource `slug`.
pub async fn run_action(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    action_name: &str,
    request: ActionRequest,
) -> BackroomResult<ActionOutcome> {
    // Boxed, as the calls below are: in debug builds an inline future this size overflows a 2 MB
    // thread stack once a sync queue nests a run inside the request.
    let anchor = ctx.form_anchor.as_deref();
    let ctx = &ctx.fresh_form();
    let checks = match Box::pin(RequestChecks::evaluate(
        rt,
        ctx,
        slug,
        action_name,
        &request,
        Mode::Run,
        anchor,
    ))
    .await?
    {
        Evaluated::Replayed(outcome) => return Ok(*outcome),
        Evaluated::Checked(checks) => *checks,
    };
    // The one charge of every action call against the caller's guardrails, once it is checked and
    // before anything is prepared, claimed or queued.
    let charge = crate::guardrails::admit(rt, ctx, action_cost(slug, &checks)).await?;
    enforce::may_last();
    let outcome = charge.run(Box::pin(dispatch(rt, ctx, checks))).await;
    charge.finish().await;
    outcome
}

/// What a checked action call costs the caller's guardrails at its seam: nothing for a read-only
/// action; otherwise one write, and its runnable targets (at least one), none for an action that
/// takes no records, or an import commit's rows that could be written; and one call of the
/// action's own throttle. A relation built-in's links are charged from its plan.
fn action_cost<'a>(slug: &'a str, checks: &'a RequestChecks<'_>) -> crate::guardrails::Ask<'a> {
    let action = checks.action;
    if action.side_effect() == crate::action::SideEffect::ReadOnly {
        return crate::guardrails::Ask::default();
    }
    let targets = if action.import_stage() == Some(crate::import::ImportStage::Commit) {
        let input = &checks.request.input;
        // The ticket's row count, which the commit holds the file to.
        input
            .get("ticket_v2")
            .or_else(|| input.get("ticket"))
            .and_then(|ticket| ticket.get("rows"))
            .and_then(Value::as_u64)
            .unwrap_or(1)
            .max(1)
    } else if action.target() == crate::action::ActionTarget::Standalone {
        0
    } else {
        checks.request.target_ids.len().max(1) as u64
    };
    crate::guardrails::Ask {
        mutations: 1,
        targets,
        action: action.budget().map(|budget| (slug, action.name(), budget)),
        // The call's ledger identity (the key it claims, a generated one included) and its body:
        // a concurrent duplicate is charged once, the same key with another body as itself.
        key: checks.key.as_deref().map(|key| crate::guardrails::Key {
            slug,
            action: action.name(),
            key,
            request_hash: &checks.request_hash,
        }),
        refusal: false,
        by_model: false,
        write: true,
    }
}

/// [`run_action`] once the call is checked and charged.
async fn dispatch(rt: &PanelRuntime, ctx: &AdminContext, checks: RequestChecks<'_>) -> BackroomResult<ActionOutcome> {
    // --- A relation built-in's plan, no-op branch and admission.
    if crate::relations::builtin::relation_of(checks.builtin).is_some() {
        return Box::pin(crate::relations::builtin::run(rt, ctx, &checks)).await;
    }
    match checks.policy.clone() {
        ApprovalPolicy::None => match checks.queue {
            Some(spec) => Box::pin(crate::runs::enqueue(rt, &checks, spec)).await,
            // Boxed: a direct run is a large future, kept off the caller's stack.
            None => Box::pin(run_now(rt, ctx, &checks)).await,
        },
        ApprovalPolicy::Required {
            approver_roles,
            ttl_seconds,
        } => {
            let RequestChecks {
                res,
                action,
                request,
                key,
                request_hash,
                rows,
                matched,
                confirm_by,
                rejected,
                ..
            } = checks;
            let versions = crate::contract::Versions::of_request(&request);
            let reason = request.reason;
            let pending = Pending {
                res,
                action,
                target_ids: request.target_ids,
                input: request.input,
                rows: rows.unwrap_or_default(),
                approver_roles,
                ttl_seconds,
                confirm_by,
                key: key.unwrap_or_default(),
                request_hash,
                target_query: request.target_query,
                matched,
                rejected,
                relation: None,
                versions,
                reason,
            };
            // Boxed, as the relation path boxes it (its preview block grew the future).
            Box::pin(request_approval(rt, ctx, pending)).await
        }
    }
}

/// The [`CallKey`](crate::CallKey) of `ctx`'s actor sending `key` to `action` on `slug`.
pub(crate) fn call_key(rt: &PanelRuntime, ctx: &AdminContext, slug: &str, action: &str, key: &str) -> crate::CallKey {
    crate::CallKey::in_panel(rt, slug, action, ctx.actor.kind, ctx.actor.id.clone(), key)
}

pub(crate) const DUPLICATE_KEY: &str = "duplicate idempotency key";

/// What `action` will set on each of `rows` (in `target_ids` order): `[{id, fields: {col: {before,
/// after}}}]` for the planned values that differ from the current ones. `None` without a preview,
/// when the requester can't read every preview column, or when the preview function panics.
fn planned_changes(
    res: &dyn ErasedResource,
    action: &dyn ErasedAction,
    ctx: &AdminContext,
    target_ids: &[String],
    rows: &[Value],
    input: &Value,
) -> Option<Value> {
    let columns = action.preview_columns();
    let readable = |column: &&str| res.field(column).is_some_and(|field| can_read_field(&ctx.actor, field));
    if columns.is_empty() || !columns.iter().all(readable) {
        return None;
    }
    let key = res.id_field();
    let mut changes = Vec::new();
    let mut undeclared = std::collections::BTreeSet::new();
    for (id, row) in target_ids.iter().zip(rows) {
        let Some(row) = row.as_object() else { continue };
        let visible: Row = columns
            .iter()
            .copied()
            .chain([key])
            .filter_map(|column| row.get(column).map(|value| (column.to_owned(), value.clone())))
            .collect();
        let planned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| action.preview(ctx, &visible, input)));
        let planned = match planned {
            Ok(Some(Value::Object(planned))) => planned,
            Ok(_) => continue,
            Err(_) => {
                tracing::error!(
                    action = action.name(),
                    "backroom: an action's preview panicked; no preview stored"
                );
                return None;
            }
        };
        let mut fields = serde_json::Map::new();
        for (column, after) in planned {
            if !columns.contains(&column.as_str()) {
                undeclared.insert(column);
                continue;
            }
            let before = row.get(&column).cloned().unwrap_or(Value::Null);
            if before != after {
                fields.insert(column, json!({ "before": before, "after": after }));
            }
        }
        changes.push(json!({ "id": id, "fields": fields }));
    }
    if !undeclared.is_empty() {
        tracing::warn!(action = action.name(), columns = ?undeclared, "backroom: a preview set undeclared columns; they were dropped");
    }
    (!changes.is_empty()).then_some(Value::Array(changes))
}

pub(super) async fn request_approval(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    pending: Pending<'_>,
) -> BackroomResult<ActionOutcome> {
    let (key, request_hash) = (pending.key.clone(), pending.request_hash.clone());
    let slug = pending.res.slug();
    let name = pending.action.name();
    let now = crate::clock::timestamp();
    let ttl = i64::try_from(pending.ttl_seconds).unwrap_or(i64::MAX).min(366 * 86_400);
    let expires_at = now
        .checked_add(laravel::time::SignedDuration::from_secs(ttl))
        .map_err(|error| BackroomError::Internal(error.to_string()))?;
    #[cfg(feature = "testing")]
    crate::testing::claim_point().await;
    // The upload tokens resolved read-only; the preview and the stored `diff_preview`
    // see `{ name, type, size }`, never a token or a file id.
    let described =
        match crate::files::action_upload::describe(rt, ctx, pending.res, pending.action, &pending.input).await {
            Ok(described) => described,
            // Review (N, A m-4): a same-key copy that already claimed the key consumed these tokens;
            // this request answers as its replay (or `409` while it is in flight), not `422`.
            Err(error) => {
                let ledger = LedgerKey::of(ctx, slug, name, &key);
                return match ledger_find(&ledger).await? {
                    Some(_) => lost_claim(ctx, &ledger, &request_hash).await,
                    None => Err(error),
                };
            }
        };
    // Snapshots and planned changes of the first 100 targets only (all matching: plus the totals).
    let shown = pending.rows.len().min(MAX_TARGETS);
    let mut preview = json!({
        "targets": pending.rows[..shown].iter().map(|row| audit::redact(pending.res.fields(), row)).collect::<Vec<_>>(),
        "input": described,
    });
    if let Some(matched) = pending.matched {
        preview["targets_total"] = json!(pending.target_ids.len());
        preview["matched"] = json!(matched);
    }
    // Frozen out at the request: kept for the decision and the view (which projects them).
    if !pending.rejected.is_empty() {
        let mut rejected = pending.rejected.clone();
        rejected.truncate(MAX_TARGETS);
        preview["rejected"] = json!(rejected);
        preview["matched"] = json!(pending.target_ids.len() + pending.rejected.len());
    }
    if let Some(changes) = planned_changes(
        pending.res,
        pending.action,
        ctx,
        &pending.target_ids[..shown.min(pending.target_ids.len())],
        &pending.rows[..shown],
        &described,
    ) {
        preview["changes"] = changes;
        preview["changes_columns"] = json!(pending.action.preview_columns());
    }
    // File values in the snapshot are projections, never keys.
    crate::files::project_preview(pending.res.fields(), &mut preview);
    let query_mode = pending.target_query.is_some();
    let title = match pending.rows.as_slice() {
        [only] if !query_mode => audit::safe_title(rt, pending.res, only),
        _ => None,
    };
    let target_query = pending
        .target_query
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(|error| BackroomError::Internal(error.to_string()))?;
    let id = laravel::str::uuid7().to_string();
    let target_etag = target_hash(pending.res, &pending.rows);
    // --- A relation request's etag covers its frozen delta; its preview shows the keys
    // --- (projected per viewer by `relations::approval::present`), never the raw input.
    let target_etag = match &pending.relation {
        Some(frozen) => frozen.etag(&target_etag),
        None => target_etag,
    };
    // An import commit's approver sees counts, columns and the file, never a row or the ticket.
    if pending.action.import_stage() == Some(crate::import::ImportStage::Commit)
        && let Some(object) = preview.as_object_mut()
    {
        object.clear();
        if let Ok((check, ticket)) = crate::import::request::Ticket::of_input(&pending.input) {
            object.insert("import".to_owned(), json!(ticket.preview(&check)));
        }
    }
    if let (Some(frozen), Some(object)) = (&pending.relation, preview.as_object_mut()) {
        object.remove("input");
        object.insert("relations".to_owned(), frozen.preview());
    }
    // Per-target hashes, frozen for the chunk fence of the run this approval may hand off to.
    let target_hashes: std::collections::BTreeMap<&String, String> = pending
        .target_ids
        .iter()
        .zip(&pending.rows)
        .map(|(id, row)| (id, target_hash(pending.res, std::slice::from_ref(row))))
        .collect();
    let target_hashes = (!target_hashes.is_empty())
        .then(|| serde_json::to_string(&target_hashes).ok())
        .flatten();
    let ledger = LedgerKey::of(ctx, slug, name, &key);
    let confirm_by = pending.confirm_by.clone();
    let approver_roles = pending.approver_roles.clone();
    let inserted = transaction(Some(None), async || {
        // The claim point: a concurrent request with this key (on any path) wins or loses here.
        if ledger_claim(&ledger, &request_hash, &Receipt::Approval(id.clone()), None)
            .await?
            .is_none()
        {
            return Err(BackroomError::Conflict(DUPLICATE_KEY.into()));
        }
        // The input files, bound to the approval after the key's claim (a rollback
        // leaves them `ready`).
        let mut input = pending.input.clone();
        crate::files::action_upload::consume(
            rt,
            ctx,
            pending.res,
            pending.action,
            &mut input,
            &crate::files::action_upload::approval_key(&id),
            None,
        )
        .await?;
        // A commit's approval holds its check's file for as long as it is pending.
        if pending.action.import_stage() == Some(crate::import::ImportStage::Commit) {
            crate::import::claim_commit(
                rt.id(),
                pending.res,
                &input,
                &crate::files::action_upload::approval_key(&id),
                false,
            )
            .await?;
        }
        let created = create!(Approval {
            id: id.clone(),
            idempotency_key: key.clone(),
            request_hash: request_hash.clone(),
            resource_slug: slug.to_owned(),
            action_name: name.to_owned(),
            side_effect: pending.action.side_effect(),
            target_ids: Json(pending.target_ids.clone()),
            target_etag: target_etag.clone(),
            input,
            diff_preview: Some(preview.clone()),
            approver_roles: Json(pending.approver_roles.clone()),
            status: ApprovalStatus::Pending,
            requested_by_id: ctx.actor.id.clone(),
            requested_by_kind: ctx.actor.kind,
            requested_roles: Json(ctx.actor.roles.clone()),
            requested_token_id: ctx.actor.token_id.clone(),
            approved_by_id: None::<String>,
            decision_reason: None::<String>,
            result: None::<Value>,
            expires_at,
            decided_at: None::<Timestamp>,
            created_at: now,
            surface: Some(ctx.surface),
            trace_id: Some(ctx.trace_id.chars().take(64).collect::<String>()),
            target_hashes_json: target_hashes.clone(),
            target_query: target_query.clone(),
            locale: Some(ctx.locale().to_owned()),
            tenant: rt.tenant_of(ctx).record_tenant(),
            on_behalf_of: ctx.actor.on_behalf_of.clone(),
            confirm_by_id: pending.confirm_by.clone(),
            panel: ctx.panel().to_owned(),
            contract_json: Some(
                crate::contract::Contract::requested(pending.res, pending.action, pending.versions).json(),
            ),
            request_reason: pending.reason.clone(),
        })
        .await
        .map_err(|error| {
            if db::is_unique_violation(&error) {
                BackroomError::Conflict(DUPLICATE_KEY.into())
            } else {
                BackroomError::from_laravel(error)
            }
        })?;
        let entry = AuditEntry::new("approval.requested", Outcome::PendingApproval)
            .resource(slug)
            .action(name)
            .record(id.clone());
        // All matching: counts only, no ids.
        let entry = if query_mode {
            entry.before(json!({ "target_count": pending.target_ids.len(), "has_query": true }))
        } else {
            entry
                .single_target(&pending.target_ids)
                .title(title.clone())
                .before(json!({ "target_ids": pending.target_ids }))
        };
        // That there is a reason, not its words: more people read the log than the request.
        let entry = if pending.reason.is_some() {
            entry.after(json!({ "has_reason": true }))
        } else {
            entry
        };
        audit::record(ctx, entry).await?;
        // The approvers' notice, in this transaction.
        crate::notify::approval_requested(rt, &created).await
    })
    .await;
    match inserted {
        Ok(()) => Ok(ActionOutcome::PendingApproval(ApprovalReceipt {
            status: "pending_approval".into(),
            approval_id: id,
            expires_at,
            confirm_by,
            approver_roles,
            run_id: None,
            run: None,
        })),
        // A concurrent copy won the claim, on whatever path it took: its receipt is the answer.
        Err(BackroomError::Conflict(message)) if message == DUPLICATE_KEY => {
            lost_claim(ctx, &ledger, &request_hash).await
        }
        Err(error) => Err(error),
    }
}

// --- A relation request that waits ----------------------------------------------------------------

/// Asks for approval of a relation built-in's actionable delta (`frozen`) on its parent (`rows`,
/// as `RequestChecks` loaded it): the request path, with the frozen delta as the stored input,
/// the frozen etag, and the `approval:<id>` claim in the transaction that inserts the row.
///
/// # Errors
///
/// As [`run_action`]'s approval path.
pub(crate) async fn request_relation_approval(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    checks: &RequestChecks<'_>,
    rows: Vec<Value>,
    frozen: crate::relations::approval::Frozen,
    approver_roles: Vec<String>,
    ttl_seconds: u64,
) -> BackroomResult<ActionOutcome> {
    let pending = Pending {
        res: checks.res,
        action: checks.action,
        target_ids: checks.request.target_ids.clone(),
        input: frozen.input(),
        rows,
        approver_roles,
        ttl_seconds,
        confirm_by: checks.confirm_by.clone(),
        key: checks.key.clone().unwrap_or_default(),
        request_hash: checks.request_hash.clone(),
        target_query: None,
        matched: None,
        rejected: Vec::new(),
        relation: Some(frozen),
        versions: crate::contract::Versions::of_request(&checks.request),
        reason: checks.request.reason.clone(),
    };
    request_approval(rt, ctx, pending).await
}
