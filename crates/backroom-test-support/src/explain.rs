//! The parity property of `inspect --explain`: every decision it explains grants exactly when the
//! code requests run grants, and every subject it should explain is there.
//!
//! Each answer here comes from the untraced entry points (public, or through
//! `backroom::testing::explain`), never from the explanation, so a condition added to an entry
//! point outside its traced body shows up as a difference.

use std::collections::BTreeSet;

use backroom::context::{Actor, AdminContext, BackroomError, Surface};
use backroom::inspect::{ExplainDecision, ExplainRequest, Verdict};
use backroom::schema::{FieldType, ManyMode};
use backroom::security::Op;
use backroom::security::enforce;
use backroom::testing::explain as bridge;
use backroom::{ErasedResource, PanelRuntime};
use serde_json::{Value, json};

/// One explanation to check: whose, on which surface, against which record.
#[derive(Clone, Debug)]
pub struct Case {
    pub actor: Actor,
    pub hypothetical: bool,
    pub surface: Surface,
    pub record: Option<String>,
}

impl Case {
    fn context(&self, rt: &PanelRuntime) -> AdminContext {
        let ctx = rt.context(self.actor.clone(), self.surface, "parity");
        if self.hypothetical {
            bridge::hypothetical(ctx)
        } else {
            ctx
        }
    }

    fn request(&self) -> ExplainRequest {
        let request = if self.hypothetical {
            ExplainRequest::hypothetical(self.actor.clone())
        } else {
            ExplainRequest::new(self.actor.clone())
        };
        let request = request.on(self.surface);
        match &self.record {
            Some(id) => request.record(id.clone()),
            None => request,
        }
    }

    fn name(&self, slug: &str) -> String {
        let mut roles = self.actor.roles.clone();
        roles.sort();
        format!(
            "{slug} as {}{} {:?} [{}] (mode {:?}){} on {}",
            if self.hypothetical { "hypothetical " } else { "" },
            self.actor.id,
            self.actor.kind,
            roles.join(", "),
            self.actor.access_mode,
            self.record
                .as_deref()
                .map(|id| format!(" record {id}"))
                .unwrap_or_default(),
            self.surface.as_str()
        )
    }
}

/// A subject as a comparable key, whatever order its JSON keys come in.
fn key(subject: &Value) -> String {
    let mut pairs: Vec<String> = subject
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, value)| {
            format!(
                "{name}={}",
                value.as_str().map_or_else(|| value.to_string(), str::to_owned)
            )
        })
        .collect();
    pairs.sort();
    pairs.join(" ")
}

fn subject_of(decision: &ExplainDecision) -> Value {
    serde_json::to_value(&decision.subject).expect("a subject serializes")
}

/// A decision's text for a failure line: its verdict, reason and checks.
fn shown(decision: &ExplainDecision) -> String {
    let checks: Vec<String> = decision
        .checks
        .iter()
        .map(|check| format!("{:?} {:?}: {}", check.kind, check.verdict, check.detail))
        .collect();
    format!(
        "{:?} (reason {:?}) [{}]",
        decision.verdict,
        decision.reason,
        checks.join(" | ")
    )
}

/// What the real code answers for one subject: whether it grants, and whether the grant is
/// conditional (`None`: the explanation's verdict isn't compared, only that it grants).
struct Real {
    grants: bool,
    conditional: Option<bool>,
}

fn real(grants: bool, conditional: bool) -> Real {
    Real {
        grants,
        conditional: Some(grants && conditional),
    }
}

/// Checks the explanation of `slug` for `case`; returns one line per difference (empty: parity
/// holds).
///
/// # Panics
///
/// When the explanation fails where the real code doesn't.
pub async fn check(rt: &PanelRuntime, slug: &str, case: &Case) -> Vec<String> {
    let name = case.name(slug);
    let report = match backroom::inspect::explain(rt, slug, &case.request()).await {
        Ok(report) => report,
        Err(error) => return vec![format!("{name}: explain failed: {error}")],
    };
    crate::wire::assert_wire_value("ExplainReport", &serde_json::to_value(&report).expect("report JSON"));
    let mut failures = Vec::new();
    let ctx = case.context(rt);
    let res = rt.resource(slug).expect("resource").as_ref();

    let expected = expected_subjects(rt, &ctx, res, case.surface).await;
    let emitted: BTreeSet<String> = report
        .decisions
        .iter()
        .map(|decision| key(&subject_of(decision)))
        .collect();
    let expected_keys: BTreeSet<String> = expected.iter().map(key).collect();
    for missing in expected_keys.difference(&emitted) {
        failures.push(format!("{name}: missing subject {missing}"));
    }
    for extra in emitted.difference(&expected_keys) {
        failures.push(format!("{name}: unexpected subject {extra}"));
    }
    if emitted.len() != report.decisions.len() {
        failures.push(format!("{name}: a subject is decided twice"));
    }

    for decision in &report.decisions {
        if decision.verdict != Verdict::Allowed && decision.reason.is_none() {
            failures.push(format!(
                "{name}: {} has no reason: {}",
                key(&subject_of(decision)),
                shown(decision)
            ));
        }
        if let Some(reason) = decision.reason
            && reason as usize >= decision.checks.len()
        {
            failures.push(format!(
                "{name}: {} names a reason it lacks",
                key(&subject_of(decision))
            ));
        }
        if decision.checks.iter().any(|check| check.detail.trim().is_empty()) {
            failures.push(format!(
                "{name}: {} has a check without a detail",
                key(&subject_of(decision))
            ));
        }
        if let Some(line) = compare(rt, &ctx, res, case, decision).await {
            failures.push(format!("{name}: {line}"));
        }
    }
    // The create tool and the create operation are one gate seen twice: an MCP client gets
    // `{slug}_create` exactly when the actor may create.
    let create_tool = format!("{}_create", slug.replace(['-', '.'], "_"));
    let find = |wanted: Value| {
        report
            .decisions
            .iter()
            .find(|decision| key(&subject_of(decision)) == key(&wanted))
    };
    if let (Some(tool), Some(create)) = (
        find(json!({ "kind": "tool", "tool": create_tool })),
        find(json!({ "kind": "operation", "op": "create" })),
    ) && tool.verdict.grants() != create.verdict.grants()
    {
        failures.push(format!(
            "{name}: tool {create_tool} {} but create {}",
            shown(tool),
            shown(create)
        ));
    }
    failures
}

/// The subjects the explanation should hold, computed from the resource and the real answers.
async fn expected_subjects(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    surface: Surface,
) -> Vec<Value> {
    let slug = res.slug();
    let mut subjects = Vec::new();
    let page = res.page_owner().is_some();
    if !page {
        for op in [
            "list",
            "get",
            "create",
            "update",
            "delete",
            "duplicate",
            "export",
            "restore",
            "force_delete",
        ] {
            subjects.push(json!({ "kind": "operation", "op": op }));
        }
        for field in res.fields() {
            let reads = bridge::field_reads(rt, ctx, slug, &field.name).await;
            let (create, update) = bridge::write_flags(rt, ctx, slug, &field.name).await;
            let included = if field.is_relation_derived() {
                reads
            } else {
                reads || create || update
            };
            if included {
                for access in ["read", "create", "update"] {
                    subjects.push(json!({ "kind": "field", "field": field.name, "access": access }));
                }
            }
        }
    }
    for action in res.actions() {
        for step in ["advertised", "run"] {
            subjects.push(json!({ "kind": "action", "action": action.name(), "step": step }));
        }
    }
    if !page {
        for field in res.fields() {
            if let FieldType::Many(many) = &field.kind {
                match many.mode {
                    ManyMode::Field => {
                        for op in ["create", "set", "attach"] {
                            subjects.push(json!({ "kind": "relation", "field": field.name, "op": op }));
                        }
                    }
                    ManyMode::Tab => subjects.push(json!({ "kind": "related", "tab": format!("many.{}", field.name) })),
                }
            }
        }
        for list in res.related() {
            subjects.push(json!({ "kind": "related", "tab": list.key() }));
        }
    }
    if surface == Surface::Mcp {
        for tool in bridge::registry(rt, slug) {
            subjects.push(json!({ "kind": "tool", "tool": tool }));
        }
    }
    subjects
}

/// The real answer for `decision`'s subject, compared with its verdict.
async fn compare(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    case: &Case,
    decision: &ExplainDecision,
) -> Option<String> {
    let subject = subject_of(decision);
    let text = |field: &str| subject[field].as_str().unwrap_or_default().to_owned();
    let slug = res.slug();
    let record = case.record.as_deref();

    // A hypothetical actor's record decision after an `access` hook is evidence only: it must be
    // conditional, controlled by the hook, and isn't compared with a replay of the same hook.
    let hypothetical_hook = decision.checks.iter().position(|check| {
        check.kind == backroom::inspect::CheckKind::AccessHook && check.detail.contains("for a hypothetical actor")
    });
    if let Some(index) = hypothetical_hook {
        if !(case.hypothetical && record.is_some()) {
            return Some(format!(
                "{}: a hypothetical hook check outside hypothetical record mode",
                key(&subject)
            ));
        }
        if decision.verdict != Verdict::Conditional || decision.reason != u32::try_from(index).ok() {
            return Some(format!(
                "{}: a hypothetical hook answer must leave it conditional under the hook: {}",
                key(&subject),
                shown(decision)
            ));
        }
        return None;
    }

    // A hypothetical actor's record decision the real path can't resolve for nobody in
    // particular stays open: under a placeholder, what `can_run` said, or a wait.
    let kind = subject["kind"].as_str()?;
    let record_path = record.is_some()
        && match kind {
            "operation" => matches!(
                text("op").as_str(),
                "get" | "update" | "delete" | "restore" | "force_delete"
            ),
            "action" => {
                text("step") == "run"
                    && res
                        .action(&text("action"))
                        .is_some_and(|action| action.target() != backroom::action::ActionTarget::Standalone)
            }
            "relation" => text("op") != "create",
            _ => false,
        };
    if case.hypothetical && record_path && decision.verdict == Verdict::Conditional {
        let controlling = decision.reason.and_then(|index| decision.checks.get(index as usize));
        let open = controlling.is_some_and(|check| {
            check.detail.contains("(needs a concrete actor)")
                || check.detail.contains("for a hypothetical actor")
                || check.kind == backroom::inspect::CheckKind::Approval
        });
        return (!open).then(|| {
            format!(
                "{}: conditional without an open reason: {}",
                key(&subject),
                shown(decision)
            )
        });
    }

    // Nor is a hook's answer definitive there: a record decision a hook took part in can't be
    // `allowed` for nobody in particular.
    if case.hypothetical
        && record_path
        && decision.verdict == Verdict::Allowed
        && decision
            .checks
            .iter()
            .any(|check| check.kind == backroom::inspect::CheckKind::AccessHook)
    {
        return Some(format!(
            "{}: a hook's answer for a hypothetical actor taken as definitive: {}",
            key(&subject),
            shown(decision)
        ));
    }

    let real = match (kind, record) {
        ("operation", _) => operation(rt, ctx, res, &text("op"), record).await?,
        ("field", _) => {
            let name = text("field");
            let grants = match text("access").as_str() {
                "read" => bridge::field_reads(rt, ctx, slug, &name).await,
                "create" => bridge::write_flags(rt, ctx, slug, &name).await.0,
                _ => bridge::write_flags(rt, ctx, slug, &name).await.1,
            };
            real(grants, false)
        }
        ("action", _) => {
            let name = text("action");
            let action = res.action(&name)?;
            let standalone = action.target() == backroom::action::ActionTarget::Standalone;
            let available = bridge::action_available(rt, ctx, slug, &name).await;
            if text("step") == "advertised" {
                real(available, false)
            } else if let (Some(id), false) = (record, standalone) {
                let grants = bridge::may_run_on(rt, ctx, slug, id, &name).await;
                let waits = bridge::waits(rt, ctx, slug, &name);
                real(grants, waits)
            } else {
                let waits = bridge::waits(rt, ctx, slug, &name);
                let scoped = !standalone
                    && (bridge::action_scoped(rt, ctx, slug, &name).await
                        || matches!(
                            enforce::authorize(res, &bridge::target_context(rt, ctx, slug, &name), Op::Get).await,
                            Ok(Some(_))
                        ));
                let per_record = !standalone && !action.can_run_columns().is_empty();
                real(available, waits || scoped || per_record)
            }
        }
        ("relation", None) => {
            let op = text("op");
            let grants = bridge::gate_open(rt, ctx, slug, &text("field"), &op).await;
            let scoped = op != "create" && matches!(enforce::authorize(res, ctx, Op::Update).await, Ok(Some(_)));
            real(grants, scoped)
        }
        ("relation", Some(id)) => {
            let op = text("op");
            if op == "create" {
                real(bridge::gate_open(rt, ctx, slug, &text("field"), &op).await, false)
            } else {
                let affordances = bridge::affordances(rt, ctx, slug, id).await;
                let flag = if op == "set" { "can_edit" } else { "can_attach" };
                let grants =
                    affordances.get(&text("field")).and_then(|entry| entry.get(flag)) == Some(&Value::Bool(true));
                real(grants, false)
            }
        }
        ("related", _) => {
            let tab = text("tab");
            let lists = enforce::related_lists(rt, ctx, res).await;
            real(lists.iter().any(|list| list.key == tab), false)
        }
        ("tool", _) => {
            let tools = bridge::tools(rt, ctx).await;
            real(tools.contains(&text("tool")), false)
        }
        _ => return Some(format!("{}: an unknown subject", key(&subject))),
    };
    let grants = decision.verdict.grants();
    let conditional = decision.verdict == Verdict::Conditional;
    if grants != real.grants || real.conditional.is_some_and(|expected| expected != conditional) {
        return Some(format!(
            "{}: the real code {} (conditional {:?}); explained {}",
            key(&subject),
            if real.grants { "grants" } else { "refuses" },
            real.conditional,
            shown(decision)
        ));
    }
    None
}

/// The real answer for an operation.
async fn operation(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    op: &str,
    record: Option<&str>,
) -> Option<Real> {
    let slug = res.slug();
    let real_record = |grants: bool| real(grants, false);
    let scoped = |result: &Result<Option<_>, BackroomError>| matches!(result, Ok(Some(_)));
    let abilities = enforce::abilities(res, ctx).await;
    Some(match (op, record) {
        ("list", _) => real(enforce::authorize(res, ctx, Op::List).await.is_ok(), false),
        ("export", _) => real(enforce::authorize(res, ctx, Op::Export).await.is_ok(), false),
        ("create", _) => real(abilities.create, false),
        ("get", None) => real(abilities.get, scoped(&enforce::authorize(res, ctx, Op::Get).await)),
        ("update", None) => real(
            abilities.update,
            scoped(&enforce::authorize(res, ctx, Op::Update).await),
        ),
        ("delete", None) => real(
            abilities.delete,
            scoped(&enforce::authorize(res, ctx, Op::Delete).await),
        ),
        ("duplicate", _) => real(
            abilities.duplicate,
            scoped(&enforce::authorize(res, ctx, Op::Get).await),
        ),
        // A restore or permanent delete runs as its built-in action: offered to the actor (its
        // gates and `Get` on the targets in the trash), then an approval or the owner's
        // confirmation leaves it waiting. Without the action, the policy's answer stands unless
        // the owner would have to confirm it.
        ("restore" | "force_delete", None) => {
            let (op, builtin) = if op == "restore" {
                (Op::Restore, "@restore")
            } else {
                (Op::ForceDelete, "@force_delete")
            };
            let found = enforce::authorize(res, ctx, op.clone()).await;
            if found.is_err() {
                real(false, false)
            } else if res.action(builtin).is_none() {
                let confirms = bridge::owner_confirms(ctx, matches!(op, Op::ForceDelete));
                real(!confirms, scoped(&found))
            } else {
                let available = bridge::action_available(rt, ctx, slug, builtin).await;
                let get_scoped = matches!(
                    enforce::authorize(res, &bridge::target_context(rt, ctx, slug, builtin), Op::Get).await,
                    Ok(Some(_))
                );
                real(
                    available,
                    scoped(&found)
                        || bridge::action_scoped(rt, ctx, slug, builtin).await
                        || get_scoped
                        || bridge::waits(rt, ctx, slug, builtin),
                )
            }
        }
        ("get", Some(id)) => real_record(enforce::get_unprojected(res, ctx, id).await.is_ok()),
        ("update", Some(id)) => {
            if !abilities.update {
                real(false, false)
            } else {
                let Ok(Some((row, version))) = bridge::stored_row(rt, ctx, slug, id).await else {
                    return Some(real(false, false));
                };
                let mut body = backroom::resource::Row::new();
                for field in res.fields() {
                    if matches!(field.kind, FieldType::Many(_)) || field.is_relation_derived() {
                        continue;
                    }
                    if bridge::write_flags(rt, ctx, slug, &field.name).await.1
                        && let Some(value) = row.get(&field.name)
                    {
                        body.insert(field.name.clone(), value.clone());
                        break;
                    }
                }
                match enforce::update_dry_run(rt, ctx, slug, id, body, Some(&version)).await {
                    Ok(_) => real_record(true),
                    Err(error) if error.is_forbidden() || matches!(error, BackroomError::NotFound) => {
                        real_record(false)
                    }
                    Err(error) => panic!("update_dry_run of `{slug}` `{id}`: {error}"),
                }
            }
        }
        ("delete", Some(id)) => {
            if !abilities.delete {
                real(false, false)
            } else {
                let Ok(Some((_, version))) = bridge::stored_row(rt, ctx, slug, id).await else {
                    return Some(real(false, false));
                };
                match enforce::delete_dry_run(rt, ctx, slug, id, Some(&version)).await {
                    Ok(_) => real_record(true),
                    Err(error) if error.is_forbidden() || matches!(error, BackroomError::NotFound) => {
                        real_record(false)
                    }
                    Err(error) => panic!("delete_dry_run of `{slug}` `{id}`: {error}"),
                }
            }
        }
        ("restore" | "force_delete", Some(id)) => {
            let builtin = if op == "restore" { "@restore" } else { "@force_delete" };
            let waits = res.action(builtin).is_some() && bridge::waits(rt, ctx, slug, builtin);
            real(bridge::may_run_on(rt, ctx, slug, id, builtin).await, waits)
        }
        _ => return None,
    })
}

/// Every listable row key of `slug` for `ctx`'s actor, first `limit`.
pub async fn first_keys(rt: &PanelRuntime, ctx: &AdminContext, slug: &str, limit: usize) -> Vec<String> {
    let page = enforce::list(rt, ctx, slug, enforce::ListRequest::default()).await;
    let Ok(page) = page else {
        return Vec::new();
    };
    let key = rt
        .resource(slug)
        .map_or_else(|| "id".to_owned(), |res| res.id_field().to_owned());
    page.page
        .data
        .iter()
        .filter_map(|row| match row.get(&key)? {
            Value::String(text) => Some(text.clone()),
            Value::Number(number) => Some(number.to_string()),
            _ => None,
        })
        .take(limit)
        .collect()
}

/// Where a documented detail is reached: one of the sweeps that must find it, or never (why).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reached {
    /// `backroom`'s fixture panel (`m46_fixtures`).
    Fixture,
    /// `backroom`'s tenant-bound fixture panel (`m46_tenant`).
    Tenant,
    /// The demo.
    Demo,
    /// No explanation shows it, for the reason given.
    Never(&'static str),
}

const UNSHOWN_FIELD: &str = "a field the actor neither reads nor writes isn't a subject, so its refusals never show";

/// Every detail `inspect --explain` writes, as `kind verdict: detail` patterns, and where it is
/// reached.
pub const DETAILS: &[(&str, Reached)] = &[
    (
        "store allowed: the store (create|update|delete)s records",
        Reached::Fixture,
    ),
    (
        "store denied: the store doesn't (create|update|delete) records",
        Reached::Fixture,
    ),
    (
        r"store denied: create is off: required column `[a-z_]+` has no writable field, default or server value \(.+\)",
        Reached::Fixture,
    ),
    (
        "store denied: writes are off: the model is on the named connection `[a-z_]+`",
        Reached::Fixture,
    ),
    (
        "store error: the store failed to read record `.+`: .+",
        Reached::Fixture,
    ),
    ("policy allowed: `allow` for .+ matches `.+`", Reached::Fixture),
    ("policy denied: `deny` for .+ matches `.+`", Reached::Fixture),
    ("policy conditional: `scope` for .+: .+", Reached::Fixture),
    (r"policy conditional: .+ \(needs a concrete actor\)", Reached::Fixture),
    ("policy conditional: (owner|tenant): .+ = .+", Reached::Fixture),
    ("policy denied: .+ matches no rows for this actor", Reached::Fixture),
    (
        r"policy denied: no rule matches `.+` for (human|agent|service) \[.*\]",
        Reached::Fixture,
    ),
    (
        "policy denied: `Create` on `.+` needs an owner key: the actor has none",
        Reached::Demo,
    ),
    (
        "policy denied: no declared import mode's operations are authorized for the actor",
        Reached::Fixture,
    ),
    (
        "access_hook (allowed|denied|conditional): `access` returned `(Allow|Deny|Scope)` for `.+`",
        Reached::Fixture,
    ),
    (
        r"access_hook (allowed|denied|conditional): `access` returned `(Allow|Deny|Scope)` for `.+` \(the policy decided `.+`\)",
        Reached::Fixture,
    ),
    ("access_hook error: `access` failed: .+", Reached::Fixture),
    (
        "access_hook conditional: `access` returned `.+` for `.+` for a hypothetical actor: the hook may depend on who the actor is; use `--user` or `--token` for a definitive answer",
        Reached::Fixture,
    ),
    ("tenancy conditional: tenancy: .+", Reached::Tenant),
    (
        "tenancy allowed: tenancy doesn't scope a standalone action",
        Reached::Tenant,
    ),
    ("tenancy denied: the actor has no tenant", Reached::Tenant),
    (
        "tenancy denied: an exempt actor without a tenant claim can't create",
        Reached::Tenant,
    ),
    (
        "tenancy denied: a tenant-bound actor only reads a global resource",
        Reached::Tenant,
    ),
    (
        "owner_ceiling (allowed|denied|conditional): the owner `.+` decides `.+` for `.+`",
        Reached::Fixture,
    ),
    ("owner_ceiling denied: the owner `.+` is read-only", Reached::Fixture),
    (
        "owner_ceiling denied: the owner `.+`'s roles don't admit .+",
        Reached::Fixture,
    ),
    (
        "owner_ceiling error: the owner `.+` can't be resolved: .+",
        Reached::Fixture,
    ),
    (
        r"owner_ceiling (allowed|denied|conditional): the hypothetical owner \(same roles\) decides `.+` for `.+`",
        Reached::Fixture,
    ),
    (
        r"owner_ceiling error: the hypothetical owner \(same roles\) can't be resolved: .+",
        Reached::Fixture,
    ),
    ("actor_mode denied: the actor is read-only", Reached::Fixture),
    (
        "actor_mode denied: the store can't hold a confirmation request",
        Reached::Fixture,
    ),
    (
        r"actor_kind denied: `.+` is for people \(`human_only`\)",
        Reached::Fixture,
    ),
    (
        r"actor_kind denied: the import is for people \(`human_only`\)",
        Reached::Fixture,
    ),
    ("roles allowed: `.+`'s roles admit the actor", Reached::Fixture),
    ("roles denied: `.+`'s roles don't admit the actor", Reached::Fixture),
    (
        r"roles denied: the import's roles \[.*\] don't admit the actor",
        Reached::Fixture,
    ),
    ("field allowed: readable", Reached::Fixture),
    ("field allowed: writable on (create|update)", Reached::Fixture),
    ("field denied: write-only", Reached::Fixture),
    ("field denied: human-only", Reached::Tenant),
    (r"field denied: needs one of roles \[.*\] to read", Reached::Demo),
    ("field denied: reads `.+`, which .+", Reached::Never(UNSHOWN_FIELD)),
    ("field denied: read-only", Reached::Fixture),
    (r"field denied: the server sets it \(`.+`\)", Reached::Tenant),
    (
        "field denied: write-only fields are written by people",
        Reached::Never(UNSHOWN_FIELD),
    ),
    ("field denied: the actor can't read it", Reached::Never(UNSHOWN_FIELD)),
    ("field denied: redacted fields are human-only", Reached::Fixture),
    (r"field denied: needs one of roles \[.*\] to write", Reached::Fixture),
    ("field denied: hidden on (create|update)", Reached::Fixture),
    ("field denied: written on create only", Reached::Demo),
    (
        "field denied: no field is writable on update and no many field may be set",
        Reached::Fixture,
    ),
    (r"inline allowed: its rows \(`.+`\) are within reach", Reached::Fixture),
    (
        r"inline denied: its rows \(`.+`\) aren't within reach: the actor can't list them",
        Reached::Never("an inline field is read through its rows' reach, so one out of reach isn't a subject"),
    ),
    (
        "required_fields allowed: every required field is writable or filled by the server",
        Reached::Fixture,
    ),
    (
        "required_fields denied: required field `.+` isn't writable on create and the server doesn't fill it",
        Reached::Tenant,
    ),
    (
        "required_fields denied: no field is writable on create and none is filled by the server",
        Reached::Fixture,
    ),
    (
        "row_scope denied: the store can't enforce this row scope",
        Reached::Never("every fixture's store applies row scopes; only a store without filter support refuses one"),
    ),
    (
        "row_scope denied: an access hook returned a relation predicate as a scope",
        Reached::Fixture,
    ),
    (
        "row_scope denied: an access hook returned a scope relative to today",
        Reached::Fixture,
    ),
    (
        "row_scope denied: this action needs records to check its scope",
        Reached::Demo,
    ),
    (
        "row_scope denied: the actor has no `Get` on the targets",
        Reached::Fixture,
    ),
    ("row_scope error: the scope is invalid: .+", Reached::Fixture),
    (
        "row_scope allowed: record `.+` is in the `.+` scope.*",
        Reached::Fixture,
    ),
    (
        "row_scope denied: record `.+` isn't in the `.+` scope.*",
        Reached::Fixture,
    ),
    (
        "row_scope denied: record `.+` isn't in the trash, or isn't in the `.+` scope and the action's",
        Reached::Fixture,
    ),
    (
        "row_scope allowed: record `.+` is in the trash, in the `Get` and lifecycle scopes",
        Reached::Fixture,
    ),
    (
        r"row_scope denied: record `.+` isn't in the trash in the `Get` and lifecycle scopes \(or doesn't exist\)",
        Reached::Fixture,
    ),
    (
        "row_scope denied: the actor can't see deleted records",
        Reached::Fixture,
    ),
    (
        r"row_scope denied: record `.+` is in the trash \(`--trashed` checks it there\)",
        Reached::Fixture,
    ),
    (
        "row_scope denied: record `.+` is in the trash",
        Reached::Never("the record is read live, as its route reads it; a trashed record never reaches its relations"),
    ),
    (
        r"row_scope conditional: record `.+` depends on .+ \(needs a concrete actor\)",
        Reached::Fixture,
    ),
    (
        "row_scope denied: the actor has no `Get`: a write with a version answers 404",
        Reached::Fixture,
    ),
    (
        r"row_scope denied: record `.+` isn't in the `.+` and `Get` scopes \(or doesn't exist\): a write with a version answers 404",
        Reached::Fixture,
    ),
    (
        r"can_run conditional: `can_run` decides per record \(reads .+\)",
        Reached::Fixture,
    ),
    (
        "can_run conditional: `can_run` said .+ for a hypothetical actor: use `--user` or `--token` for a definitive answer",
        Reached::Fixture,
    ),
    (
        "can_run denied: `can_run` reads `.+`, which the actor can't read",
        Reached::Fixture,
    ),
    ("can_run denied: `can_run` refused record `.+`: .+", Reached::Demo),
    (
        "can_run denied: record `.+` lacks a column `can_run` reads",
        Reached::Never("the run reads every column `can_run` declares; only a store that drops one reaches it"),
    ),
    (
        r"can_run denied: `can_run` refused record `.+` for (the owner `.+`|the hypothetical owner \(same roles\)): .+",
        Reached::Never("no fixture's `can_run` answers its owner differently from the agent"),
    ),
    ("can_run allowed: `can_run` allows record `.+`", Reached::Fixture),
    ("approval allowed: runs without approval", Reached::Fixture),
    (
        r"approval conditional: waits for approval by roles \[.*\] \(within \d+s\)",
        Reached::Fixture,
    ),
    (
        r"approval conditional: waits for the owner `.+` to confirm \(mode `.+`\)",
        Reached::Fixture,
    ),
    (
        r"approval conditional: waits for the hypothetical owner \(same roles\) to confirm \(mode `.+`\)",
        Reached::Fixture,
    ),
    (
        r"approval denied: needs (the owner `.+`|the hypothetical owner \(same roles\)) to confirm \(mode `.+`\), which this panel can't take",
        Reached::Never("the fixture panels have a web path"),
    ),
    (r"queue allowed: queued \(timeout \d+s\)", Reached::Fixture),
    ("queue allowed: runs in the request", Reached::Fixture),
    (
        "reveal denied: `.+` reveals a secret: people only, and never under approval",
        Reached::Fixture,
    ),
    (
        "input denied: `.+`'s input schema is invalid: .+",
        Reached::Never("boot refuses an action whose input schema is invalid"),
    ),
    (
        "impersonation denied: while viewing as someone, a run with the `.+` gate isn't offered",
        Reached::Never("`inspect` explains an actor, never a session viewing as someone"),
    ),
    ("relation allowed: plans through `.+`", Reached::Fixture),
    (
        "relation denied: the relation plan for `.+` gives the actor no path",
        Reached::Fixture,
    ),
    ("relation denied: the actor can't write `.+`.*", Reached::Fixture),
    ("relation allowed: may set the many field `.+`", Reached::Fixture),
    ("relation allowed: the through path is readable", Reached::Demo),
    ("relation denied: the through path isn't readable", Reached::Demo),
    (
        "relation denied: the actor can't read `.+` and `.+` on `.+`",
        Reached::Fixture,
    ),
    (
        "relation denied: the tab's filter isn't readable",
        Reached::Never("no fixture's through tab filters on a column its readers can't read"),
    ),
    ("relation allowed: the actor has a read plan for `.+`", Reached::Fixture),
    (
        "relation denied: the actor has no read plan for `.+`",
        Reached::Never(UNSHOWN_FIELD),
    ),
    (
        "relation allowed: the actor has a display plan for `.+`",
        Reached::Fixture,
    ),
    (
        "relation denied: the actor has no display plan for `.+`",
        Reached::Fixture,
    ),
    (
        "declaration allowed: the resource declares `duplicate`",
        Reached::Fixture,
    ),
    (
        "declaration denied: the resource declares no `duplicate`",
        Reached::Fixture,
    ),
    (
        "declaration (allowed|denied): the store has (a|no) soft-delete column",
        Reached::Never("soft delete isn't a subject: `delete` and `restore` are"),
    ),
    ("declaration allowed: `.+` has option inputs", Reached::Fixture),
    ("declaration allowed: the action runs on no records", Reached::Fixture),
    (
        "declaration denied: the resource has no record action `.+`",
        Reached::Fixture,
    ),
    ("tool allowed: `may_reorder` allows this list", Reached::Demo),
    ("tool denied: `may_reorder` refuses this list", Reached::Demo),
    ("tool allowed: `(attach|detach)` reaches .+", Reached::Fixture),
    (
        "tool denied: no `(attach|detach)` built-in is available to the actor",
        Reached::Fixture,
    ),
    ("tool allowed: its builder lists it for the actor", Reached::Fixture),
    ("tool allowed: prefills .+", Reached::Demo),
    (
        "tool denied: no action with a prefill is available to the actor",
        Reached::Demo,
    ),
    (
        "tool denied: no field of this resource offers options to the actor",
        Reached::Fixture,
    ),
    (
        "tool denied: no related list is published to the actor",
        Reached::Fixture,
    ),
    ("tool denied: no tab is published to the actor", Reached::Demo),
    (
        "tool denied: no record widget is discoverable to the actor",
        Reached::Demo,
    ),
    ("tool denied: no list widget is visible to the actor", Reached::Demo),
    ("tool denied: aggregates are off for the actor", Reached::Fixture),
    ("tool denied: no file field is readable to the actor", Reached::Demo),
];

/// Each check of `report` as `kind verdict: detail`, into `seen`.
pub fn detail_lines(report: &backroom::inspect::ExplainReport, seen: &mut BTreeSet<String>) {
    for decision in &report.decisions {
        for check in &decision.checks {
            let kind = serde_json::to_value(check.kind).expect("kind");
            let verdict = serde_json::to_value(check.verdict).expect("verdict");
            seen.insert(format!(
                "{} {}: {}",
                kind.as_str().unwrap_or_default(),
                verdict.as_str().unwrap_or_default(),
                check.detail
            ));
        }
    }
}

/// What a sweep of `suite` lacks: the rows it must reach that `seen` doesn't hold, and the lines
/// of `seen` no documented row matches.
///
/// # Panics
///
/// On a pattern that isn't a valid regular expression.
pub fn detail_gaps(seen: &BTreeSet<String>, suite: Reached) -> (Vec<&'static str>, Vec<String>) {
    let rows: Vec<(regex::Regex, &'static str, Reached)> = DETAILS
        .iter()
        .map(|(pattern, reached)| {
            let regex = regex::Regex::new(&format!("^(?:{pattern})$")).expect("pattern");
            (regex, *pattern, *reached)
        })
        .collect();
    let missing = rows
        .iter()
        .filter(|(regex, _, reached)| *reached == suite && !seen.iter().any(|line| regex.is_match(line)))
        .map(|(_, pattern, _)| *pattern)
        .collect();
    let undocumented = seen
        .iter()
        .filter(|line| !rows.iter().any(|(regex, ..)| regex.is_match(line)))
        .cloned()
        .collect();
    (missing, undocumented)
}
