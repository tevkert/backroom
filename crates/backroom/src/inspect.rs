//! What an actor gets from a resource: the data behind `backroom:inspect` and capability snapshot
//! tests.

use serde_json::{Value, json};

use crate::PanelRuntime;
use crate::action::ApprovalPolicy;
use crate::context::{Actor, ActorKind, AdminContext, BackroomError, BackroomResult, Surface};
use crate::schema::WriteOp;
use crate::security::{Op, can_write_field_on_traced};

// Capability snapshots.
pub(crate) mod snapshot;
pub use snapshot::{ActorSpec, diff, snapshot};

// Why each decision came out the way it did.
mod explain;
pub use crate::wire::explain::{
    ActionStep, CheckKind, ExplainActor, ExplainCheck, ExplainDecision, ExplainReport, FieldAccess, OperationName,
    RelationOp, Subject, SurfaceCell, SurfaceRow, SurfacesReport, Verdict,
};
pub(crate) use explain::SURFACES;
pub(crate) use explain::effective_default_surface;
pub use explain::{ExplainRequest, default_surface, explain, explain_surfaces, render_explain, render_surfaces};

// `inspect`'s lines about a field's value.
/// What `inspect` says about a field beyond its flags: a shape and its caps, or why a JSON column
/// stays raw JSON ("`variants`: raw JSON (`variants[].meta` is an untagged union)").
fn notes(field: &crate::schema::FieldDef) -> Vec<String> {
    let mut notes = Vec::new();
    if let Some(shape) = field.kind.shape() {
        let sentences = crate::fields::shape::sentences(shape).join(" ");
        let name = shape.shape().map_or("shaped", crate::fields::shape::Shape::name);
        notes.push(format!("`{}`: {name}. {sentences}", field.name).trim_end().to_owned());
    }
    if let Some(reason) = &field.raw_json_reason
        && field.kind == crate::schema::FieldType::RawJson
    {
        notes.push(format!("`{}`: raw JSON ({reason})", field.name));
    }
    // Markdown, the condition, the toggle.
    if field.display == Some(crate::schema::Display::Markdown) {
        notes.push(format!("`{}`: Markdown", field.name));
    }
    if let Some(when) = &field.visible_when {
        let mut note = format!("`{}`: shown when {}", field.name, crate::fields::when::plain(when));
        if field.clear_when_hidden {
            note.push_str("; cleared when hidden");
        }
        if field.required {
            note.push_str("; required then");
        }
        if let Some(hint) = crate::fields::when::ne_hint(when) {
            note.push(' ');
            note.push_str(&hint);
        }
        notes.push(note);
    }
    if let Some(when) = &field.readonly_when {
        notes.push(format!(
            "`{}`: read-only while {}",
            field.name,
            crate::fields::when::plain(when)
        ));
    }
    if let Some(when) = &field.required_when {
        notes.push(format!(
            "`{}`: required when {}",
            field.name,
            crate::fields::when::plain(when)
        ));
    }
    if let Some(relatable) = &field.relatable {
        if let Some(scope) = &relatable.scope {
            notes.push(format!(
                "`{}`: write targets where {}",
                field.name,
                crate::fields::when::plain(scope)
            ));
        }
        if let Some(scoped) = &relatable.scoped_by {
            notes.push(format!(
                "`{}`: scoped by `{}` (the target's `{}` equals it)",
                field.name, scoped.parent, scoped.child
            ));
        }
    }
    if field.create_inline {
        notes.push(format!("`{}`: creates a target inline", field.name));
    }
    if let crate::schema::FieldType::Inline(def) = &field.kind {
        let order = def
            .order_by
            .as_ref()
            .map(|column| format!(", ordered by `{column}`"))
            .unwrap_or_default();
        notes.push(format!(
            "`{}`: inline rows of `{}` by `{}`{order}, at most {}: {}",
            field.name,
            def.child,
            def.fk,
            def.max_items,
            def.fields.join(", ")
        ));
    }
    if field.toggle {
        notes.push(format!("`{}`: a toggle (on stamps now, off is null)", field.name));
    }
    if field.read_only_on_update {
        notes.push(format!("`{}`: written on create only", field.name));
    }
    if let Some(tag) = &field.element {
        notes.push(format!("`{}`: element {tag}", field.name));
    }
    if let Some(display) = &field.display_element {
        notes.push(format!("`{}`: display_element {}", field.name, display.tag));
    }
    notes
}

/// The panel's extensions (id, ABI, modules, stylesheets) and each declared element with
/// the sites that use it (`[]` when unused).
pub fn extensions(rt: &PanelRuntime) -> Value {
    let uses = crate::extension::uses(rt);
    let extensions: Vec<Value> = rt
        .extensions()
        .iter()
        .map(|extension| {
            let elements: Vec<Value> = extension
                .tags
                .iter()
                .map(|declared| {
                    let sites: Vec<String> = uses
                        .iter()
                        .filter(|(_, tag)| *tag == declared.tag)
                        .map(|(site, _)| site.short())
                        .collect();
                    let mut element = json!({ "tag": declared.tag, "uses": sites });
                    // A shell element, and who sees it (`null`: every signed-in human).
                    if let crate::extension::TagKind::Shell { roles } = &declared.kind {
                        element["shell"] = json!({ "roles": roles });
                    }
                    // The lazy module that defines it, loaded only for a form that binds it.
                    if let Some(path) = &declared.lazy {
                        element["lazy"] = json!(path);
                    }
                    element
                })
                .collect();
            let mut report = json!({
                "id": extension.id,
                "abi": extension.abi,
                "modules": extension.modules,
                "stylesheets": extension.stylesheets,
                "elements": elements,
            });
            if !extension.lazy_modules.is_empty() {
                let lazy: Vec<Value> = extension
                    .lazy_modules
                    .iter()
                    .map(|lazy| json!({ "path": lazy.path, "elements": lazy.tags }))
                    .collect();
                report["lazy_modules"] = json!(lazy);
            }
            report
        })
        .collect();
    json!({ "panel": rt.id(), "extensions": extensions })
}

/// [`extensions`] as text: one line per extension, then one line per declared tag (a shell
/// element's line says who sees it).
pub fn render_extensions(report: &Value) -> String {
    use std::fmt::Write;

    let strings = |value: &Value| -> String {
        value
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut out = String::new();
    let _ = writeln!(
        out,
        "Extensions of panel `{}`",
        report["panel"].as_str().unwrap_or_default()
    );
    let extensions = report["extensions"].as_array().map_or(&[][..], Vec::as_slice);
    if extensions.is_empty() {
        out.push_str("  none\n");
    }
    for extension in extensions {
        let mut parts = Vec::new();
        let modules = strings(&extension["modules"]);
        if !modules.is_empty() {
            parts.push(format!("modules {modules}"));
        }
        for lazy in extension["lazy_modules"].as_array().into_iter().flatten() {
            parts.push(format!(
                "lazy {}: {}",
                lazy["path"].as_str().unwrap_or_default(),
                strings(&lazy["elements"])
            ));
        }
        let stylesheets = strings(&extension["stylesheets"]);
        if !stylesheets.is_empty() {
            parts.push(format!("stylesheets {stylesheets}"));
        }
        let _ = writeln!(
            out,
            "{} (ABI {}): {}",
            extension["id"].as_str().unwrap_or_default(),
            extension["abi"],
            parts.join("; ")
        );
        for element in extension["elements"].as_array().into_iter().flatten() {
            let uses = strings(&element["uses"]);
            let uses = if let Some(shell) = element.get("shell") {
                match shell["roles"].as_array() {
                    Some(_) => format!("shell, roles {}", strings(&shell["roles"])),
                    None => "shell, every viewer".to_owned(),
                }
            } else if uses.is_empty() {
                "unused".to_owned()
            } else {
                uses
            };
            let _ = writeln!(out, "  element {}: {uses}", element["tag"].as_str().unwrap_or_default());
        }
    }
    out
}

// Where `fields` sit, by tab and aside, when the resource declares either; each panel that sets
// its columns or starts collapsed, so default panels add nothing; and the rows and groups as
// this actor sees them, from the manifest's own projection.
fn layout_report(layout: &crate::fields::layout::FormLayout, fields: &[&crate::schema::FieldDef]) -> Value {
    use crate::fields::layout::{DEFAULT_COLUMNS, FormPanel};

    let has_settings =
        |panel: &FormPanel| !panel.aside && (panel.columns != DEFAULT_COLUMNS || panel.collapsed || panel.collapsible);
    let declared = layout
        .panels
        .iter()
        .any(|panel| panel.aside || panel.group || panel.row.is_some() || has_settings(panel));
    if layout.tabs.is_empty() && !declared {
        return Value::Null;
    }
    let projected = crate::fields::layout::projected(layout, fields);
    let names = |keep: &dyn Fn(&crate::schema::FieldDef) -> bool| -> Vec<&str> {
        fields
            .iter()
            .filter(|field| keep(field))
            .map(|field| field.name.as_str())
            .collect()
    };
    let in_aside = |field: &crate::schema::FieldDef| {
        field
            .panel
            .as_deref()
            .and_then(|name| layout.panel(name))
            .is_some_and(|panel| panel.aside)
    };
    let mut groups = Vec::new();
    for tab in &layout.tabs {
        let held = names(&|field| !in_aside(field) && layout.tab_of(field) == Some(tab.key.as_str()));
        if !held.is_empty() {
            groups.push(json!({ "tab": tab.label, "fields": held }));
        }
    }
    // Rows the actor sees side by side: a row left with one stack is plain panels to them.
    let mut index = 0;
    while index < projected.panels.len() {
        let Some(key) = projected.panels[index].row.as_ref().map(|row| row.key.clone()) else {
            index += 1;
            continue;
        };
        let mut stacks: Vec<(u8, u8, Vec<&str>)> = Vec::new();
        let start = index;
        while let Some(panel) = projected.panels.get(index) {
            let Some(row) = panel.row.as_ref().filter(|row| row.key == key) else {
                break;
            };
            match stacks.last_mut() {
                Some((stack, _, names)) if *stack == row.stack => names.push(&panel.name),
                _ => stacks.push((row.stack, row.weight, vec![panel.name.as_str()])),
            }
            index += 1;
        }
        let weights: Vec<u8> = stacks.iter().map(|(_, weight, _)| *weight).collect();
        let mut row = json!({
            "row": key,
            "threshold_rem": crate::fields::layout::threshold_rem(&weights),
            "stacks": stacks
                .iter()
                .map(|(_, weight, names)| json!({ "weight": weight, "panels": names }))
                .collect::<Vec<_>>(),
        });
        // A row with no tab of its own sits on the first tab, as its fields do.
        if let Some(tab) = projected.panels[start]
            .tab
            .as_deref()
            .or_else(|| layout.tabs.first().map(|tab| tab.key.as_str()))
            .and_then(|key| layout.tabs.iter().find(|tab| tab.key == key))
        {
            row["tab"] = tab.label.clone().into();
        }
        groups.push(row);
    }
    for panel in projected.panels.iter().filter(|panel| panel.aside) {
        let held = names(&|field| field.panel.as_deref() == Some(panel.name.as_str()));
        if !held.is_empty() {
            // An aside's own settings are on its entry.
            let mut group = json!({ "aside": panel.name, "fields": held });
            if panel.columns != DEFAULT_COLUMNS || panel.collapsed {
                group["columns"] = panel.columns.into();
                group["collapsed"] = panel.collapsed.into();
            }
            if panel.collapsible {
                group["collapsible"] = true.into();
            }
            groups.push(group);
        }
    }
    for panel in projected
        .panels
        .iter()
        .filter(|panel| panel.group || has_settings(panel))
    {
        let held = names(&|field| field.panel.as_deref() == Some(panel.name.as_str()));
        if held.is_empty() {
            continue;
        }
        if panel.group {
            let mut group = json!({ "group": panel.name, "fields": held });
            if panel.columns != DEFAULT_COLUMNS {
                group["columns"] = panel.columns.into();
            }
            groups.push(group);
            continue;
        }
        let mut group = json!({
            "panel": panel.name,
            "columns": panel.columns,
            "collapsed": panel.collapsed,
            "fields": held,
        });
        if panel.collapsible {
            group["collapsible"] = true.into();
        }
        groups.push(group);
    }
    if groups.is_empty() {
        return Value::Null;
    }
    Value::Array(groups)
}

/// Parses `agent:moderator` or `human:admin,editor` into an actor (`kind:role[,role..]`).
///
/// # Errors
///
/// Fails for an unknown kind.
pub fn parse_actor(spec: &str) -> Result<Actor, String> {
    let (kind, roles) = spec.split_once(':').unwrap_or((spec, ""));
    let kind = ActorKind::parse(kind).ok_or_else(|| format!("`{kind}` isn't `human`, `agent`, or `service`"))?;
    Ok(Actor {
        id: format!("inspect:{spec}"),
        kind,
        roles: roles
            .split(',')
            .map(str::trim)
            .filter(|role| !role.is_empty())
            .map(str::to_owned)
            .collect(),
        token_id: None,
        on_behalf_of: None,
        access_mode: crate::AccessMode::Full,
        claims: Default::default(),
    })
}

/// Who `backroom:inspect` reports for.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum InspectAs {
    /// Any actor of `kind` holding `roles` (`--kind agent --role moderator [--read-only]`).
    Hypothetical {
        /// The kind.
        kind: ActorKind,
        /// The roles.
        roles: Vec<String>,
        /// Read-only.
        read_only: bool,
        /// Claims that make a dynamic rule concrete (`--claim team_id=7`); without
        /// them a tenant or claim rule prints symbolically.
        claims: crate::claims::Claims,
    },
    /// The live identity of a token (`--token <id>`).
    Token(String),
    /// A session user through the actor resolver (`--user <id>`).
    User(Value),
    /// A modeled actor: any access mode, and an agent acting for a person
    /// (`--kind agent --role editor --mode standard --on-behalf-of user:42`).
    Modeled(ModeledActor),
}

/// An actor to inspect, described rather than looked up: a kind, roles, an access mode, the
/// person an agent acts for, and claims.
///
/// Without an owner, a `standard` agent is a hypothetical delegated agent whose owner
/// holds the same roles. With [`ModeledActor::on_behalf_of`], the owner is a real person resolved
/// through the actor resolver, and the agent gets what a delegated token of theirs would: only the
/// roles the owner holds, the owner's claims, and read-only while the owner is.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ModeledActor {
    kind: ActorKind,
    roles: Vec<String>,
    mode: crate::AccessMode,
    on_behalf_of: Option<String>,
    claims: crate::claims::Claims,
}

impl ModeledActor {
    /// An actor of `kind` in `full` mode, with no roles, no owner and no claims.
    pub fn new(kind: ActorKind) -> Self {
        Self {
            kind,
            roles: Vec::new(),
            mode: crate::AccessMode::Full,
            on_behalf_of: None,
            claims: crate::claims::Claims::default(),
        }
    }

    /// Its roles.
    #[must_use]
    pub fn roles<S: Into<String>>(mut self, roles: impl IntoIterator<Item = S>) -> Self {
        self.roles = roles.into_iter().map(Into::into).collect();
        self
    }

    /// Its access mode (`standard` only for an agent).
    #[must_use]
    pub const fn mode(mut self, mode: crate::AccessMode) -> Self {
        self.mode = mode;
        self
    }

    /// The person an agent acts for (`user:42`).
    #[must_use]
    pub fn on_behalf_of(mut self, owner: impl Into<String>) -> Self {
        self.on_behalf_of = Some(owner.into());
        self
    }

    /// Claims that make a dynamic rule concrete (not with an owner: a delegated agent acts with
    /// its owner's claims).
    #[must_use]
    pub fn claims(mut self, claims: crate::claims::Claims) -> Self {
        self.claims = claims;
        self
    }

    /// Whether it is reported as a hypothetical actor: every modeled actor but one acting for a
    /// real person.
    pub(crate) const fn is_hypothetical(&self) -> bool {
        self.on_behalf_of.is_none()
    }

    /// The actor it models; see [`resolve`].
    async fn actor(self, rt: &PanelRuntime) -> BackroomResult<Actor> {
        use crate::AccessMode;
        use crate::i18n::msg;

        let delegating = self.mode == AccessMode::Standard;
        if delegating && self.kind != ActorKind::Agent {
            return Err(BackroomError::invalid_field(
                "access_mode",
                msg!("rule.inspect_mode_agent"),
            ));
        }
        let Some(owner) = self.on_behalf_of else {
            // A mode that delegates models an agent of a hypothetical owner with the same roles.
            if !delegating
                && let Some(role) =
                    crate::security::tokens::bot_admin_role(self.kind, None, &self.roles, rt.admin_roles())
            {
                return Err(BackroomError::invalid_field(
                    "roles",
                    msg!("rule.bot_admin_role", role = role),
                ));
            }
            return Ok(Actor {
                id: format!("inspect:{}", self.kind),
                kind: self.kind,
                roles: self.roles,
                token_id: None,
                on_behalf_of: delegating.then(|| crate::context::HYPOTHETICAL_OWNER.to_owned()),
                access_mode: self.mode,
                claims: self.claims,
            });
        };
        if self.kind != ActorKind::Agent {
            return Err(BackroomError::invalid_field(
                "actor_kind",
                msg!("rule.inspect_owner_agent"),
            ));
        }
        if !crate::security::tokens::is_plain_human_id(&owner) {
            return Err(BackroomError::invalid_field(
                "on_behalf_of",
                msg!("rule.inspect_owner_id", owner = owner),
            ));
        }
        if !self.claims.is_empty() {
            return Err(BackroomError::invalid_field(
                "claims",
                msg!("rule.inspect_owner_claims"),
            ));
        }
        let id = format!("agent:{owner}/inspect");
        crate::security::tokens::delegated_actor(rt, id, &owner, &self.roles, None, self.mode)
            .await
            .map_err(|_| {
                BackroomError::invalid_field("on_behalf_of", msg!("rule.inspect_owner_unknown", owner = owner))
            })
    }
}

/// Who an [`InspectAs`] turned out to be.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum Inspected {
    /// An actor to report on.
    Actor(Actor),
    /// A revoked or expired token: its requests get `401`, so it has no abilities.
    Inactive(crate::security::tokens::TokenRecord),
    /// An active token whose requests get `401` too: its user (or the one it acts for) is refused
    /// by the actor resolver or has an id that doesn't round-trip, or it acts for nobody and holds
    /// an admin role.
    Refused(crate::security::tokens::TokenRecord),
}

/// Resolves who to inspect.
///
/// # Errors
///
/// `422` for an unknown token, the actor resolver's refusal for a user, or a modeled actor that
/// can't be: `standard` for a non-agent (`access_mode`), or an owner given to a
/// non-agent (`actor_kind`), that isn't a person's id or that the resolver refuses
/// (`on_behalf_of`), or with claims (`claims`).
pub async fn resolve(rt: &PanelRuntime, who: InspectAs) -> BackroomResult<Inspected> {
    Ok(match who {
        InspectAs::Hypothetical {
            kind,
            roles,
            read_only,
            claims,
        } => Inspected::Actor(
            ModeledActor::new(kind)
                .roles(roles)
                .mode(crate::AccessMode::from_read_only(read_only))
                .claims(claims)
                .actor(rt)
                .await?,
        ),
        InspectAs::Modeled(modeled) => Inspected::Actor(modeled.actor(rt).await?),
        InspectAs::Token(id) => {
            let token = crate::security::tokens::find_on(rt.id(), &id)
                .await?
                .ok_or_else(|| BackroomError::invalid_field("token", "Unknown token."))?;
            if !token.is_active(crate::clock::timestamp()) {
                Inspected::Inactive(token)
            } else {
                // A human token whose user is refused acts as no one.
                match crate::security::tokens::live_actor(rt, &token).await {
                    Ok(actor) => Inspected::Actor(actor),
                    Err(BackroomError::Unauthenticated) => Inspected::Refused(token),
                    Err(error) => return Err(error),
                }
            }
        }
        InspectAs::User(user_id) => Inspected::Actor(rt.resolve_human(user_id).await?),
    })
}

/// Everything `actor` gets from the resource `slug`, as JSON: the policy outcome per operation,
/// the readable fields with their write flags, the actions with their approval policies, the
/// related lists, and the MCP tools with their input schemas.
///
/// # Errors
///
/// Returns `NotFound` for an unknown slug.
///
/// The decisions are made on the surface the actor's requests arrive through
/// ([`default_surface`], or `api` for a person on a panel without a web path); [`inspect_on`]
/// picks another.
pub async fn inspect(rt: &PanelRuntime, slug: &str, actor: Actor) -> BackroomResult<Value> {
    let surface = explain::effective_default_surface(rt, &actor);
    inspect_on(rt, slug, actor, surface).await
}

/// [`inspect`] on `surface`.
///
/// # Errors
///
/// Returns `NotFound` for an unknown slug.
pub async fn inspect_on(rt: &PanelRuntime, slug: &str, actor: Actor, surface: Surface) -> BackroomResult<Value> {
    report(rt, slug, rt.context(actor, surface, "inspect")).await
}

/// [`inspect`] for a hypothetical actor (`--kind` / `--role`): a dynamic rule that would apply
/// counts as granted and prints symbolically (`owner: author_id = user key`), since there is no
/// user key or claim to resolve.
///
/// # Errors
///
/// Returns `NotFound` for an unknown slug.
pub async fn inspect_hypothetical(rt: &PanelRuntime, slug: &str, actor: Actor) -> BackroomResult<Value> {
    let surface = explain::effective_default_surface(rt, &actor);
    inspect_hypothetical_on(rt, slug, actor, surface).await
}

/// [`inspect_hypothetical`] on `surface`.
///
/// # Errors
///
/// Returns `NotFound` for an unknown slug.
pub async fn inspect_hypothetical_on(
    rt: &PanelRuntime,
    slug: &str,
    actor: Actor,
    surface: Surface,
) -> BackroomResult<Value> {
    report(rt, slug, rt.context(actor, surface, "inspect").symbolic()).await
}

async fn report(rt: &PanelRuntime, slug: &str, ctx: AdminContext) -> BackroomResult<Value> {
    let res = rt.resource(slug).ok_or(BackroomError::NotFound)?.as_ref();
    // A page's own actions are all its owner has.
    if let Some(page) = res.page_owner() {
        let _ = ctx.owner_context().await;
        let mut report = json!({
            "resource": res.slug(),
            "page": page,
            "actor": { "kind": ctx.actor.kind, "roles": ctx.actor.roles },
            "surface": ctx.surface,
            "page_actions": page_actions(rt, &ctx, res).await,
        });
        if !ctx.actor.claims.is_empty() {
            report["actor"]["claims"] = serde_json::to_value(&ctx.actor.claims).unwrap_or_default();
        }
        report_mode(&mut report, &ctx);
        // The page's action upload inputs.
        let inputs = crate::files::input_lines(rt, &ctx, res).await;
        if !inputs.is_empty() {
            report["upload_inputs"] = inputs.into();
        }
        return Ok(report);
    }

    // The owner, resolved once, so each action's approval asks it too.
    let _ = ctx.owner_context().await;
    let mut operations = serde_json::Map::new();
    let mut confirmations = serde_json::Map::new();
    for (name, op) in [
        ("list", Op::List),
        ("get", Op::Get),
        ("create", Op::Create),
        ("update", Op::Update),
        ("delete", Op::Delete),
        ("export", Op::Export),
        ("restore", Op::Restore),
        ("force_delete", Op::ForceDelete),
    ] {
        let policy = outcome(res, &ctx, op.clone(), scope_json).await;
        let (decided, owner) = effective_operation(rt, res, &ctx, &op, policy).await;
        if let Some(owner) = owner {
            confirmations.insert(name.to_owned(), json!({ "owner": owner }));
        }
        operations.insert(name.to_owned(), decided);
    }

    // Relation-derived fields show only when the actor can use them.
    let availability = crate::relations::availability_or_none(rt, &ctx, res)
        .await
        .with_inline(crate::security::enforce::readable_inline(rt, &ctx, res).await);
    let mut fields: Vec<Value> = Vec::new();
    let visible = crate::security::enforce::visible_fields_with(res, &ctx, &availability).await;
    let layout = layout_report(&res.layout(), &visible);
    for field in visible {
        let searchable = if field.is_relation_derived() {
            availability.searches(&field.name)
        } else if field.by_title.title_search() {
            availability.searches(&field.name) || availability.searches_own(field)
        } else {
            field.searchable
        };
        let (write_on_create, write_on_update) = write_flags(rt, &ctx, res, field).await;
        let mut entry = json!({
            "name": field.name,
            "kind": serde_json::to_value(&field.kind).unwrap_or_default()["type"],
            "write_on_create": write_on_create,
            "write_on_update": write_on_update,
            "required": field.required,
            "filterable": field.filterable,
            "sortable": availability.can_sort(res, &ctx.actor, &field.name),
            "searchable": searchable,
            "server_value": field.server.as_ref().map(crate::schema::ServerValue::name),
        });
        // A belongs-to declared sortable or searchable: whether it reads its target's title or
        // (boot found no title to read) its key.
        if field.by_title.any() {
            let by = if crate::relations::title_decl(rt, res, &field.name).is_some() {
                "title"
            } else {
                "key"
            };
            entry["by"] = by.into();
        }
        if let Some(nulls) = field.nulls {
            entry["nulls"] = serde_json::to_value(nulls).unwrap_or_default();
        }
        // A shaped or raw JSON field's notes; the key is left out when there are none.
        let notes = notes(field);
        if !notes.is_empty() {
            entry["notes"] = notes.into();
        }
        fields.push(entry);
    }

    let mut actions = Vec::new();
    for action in res.actions() {
        let approval = match crate::approvals::approval_for(action.as_ref(), &ctx) {
            ApprovalPolicy::None => Value::Null,
            ApprovalPolicy::Required {
                approver_roles,
                ttl_seconds,
            } => json!({ "by": approver_roles, "ttl_seconds": ttl_seconds }),
        };
        let op = action
            .builtin()
            .map_or_else(|| Op::Action(action.name().to_owned()), |builtin| builtin.op.op());
        let standalone = action.target() == crate::action::ActionTarget::Standalone;
        // An import authorizes through its own roles and its modes' operations, never
        // `Op::Action`: it is allowed exactly when it is available.
        let access = if action.import_stage().is_some() {
            let available = crate::approvals::action_available(res, action.as_ref(), &ctx).await;
            json!(if available { "allow" } else { "deny" })
        } else {
            outcome_as(res, &ctx, op, standalone, scope_json).await
        };
        let (access, confirmation) = effective_action(rt, res, action.as_ref(), &ctx, access).await;
        let mut entry = json!({
            "name": action.name(),
            "builtin": action.builtin().is_some(),
            "access": access,
            "side_effect": action.side_effect(),
            "roles": action.allowed_roles(),
            "available": crate::approvals::action_available(res, action.as_ref(), &ctx).await,
            "approval": approval,
            "may_require_approval": action.may_require_approval(),
            "warning": approval_warning(action.as_ref(), &ctx, !approval.is_null()),
            "input_schema": action.input_schema().ok(),
            // Whether a caller sends the targets' versions, what a refused target does to the
            // rest, and whether it suggests its input for one record.
            "freshness": action.freshness(),
            "on_refusal": action.on_refusal(),
            "prefill": action.has_prefill(),
            // How the panel offers it: one click, a side sheet, left out where refused.
            "instant": action.instant(),
            "sheet": action.sheet(),
            "icon": action.icon(),
            "hide_when_refused": action.hide_when_refused(),
        });
        if let Some(owner) = confirmation {
            entry["confirmation"] = json!({ "owner": owner });
        }
        actions.push(entry);
    }

    let mut tools = Vec::new();
    let _listed = crate::tools::resource_tools(rt, res, &ctx, &mut tools).await?;
    let tools: Vec<Value> = tools
        .iter()
        .map(|tool| json!({ "name": tool.name, "input_schema": tool.input_schema }))
        .collect();

    let mut report = json!({
        "resource": res.slug(),
        // The clock periods, days and hours are on.
        "timezone": rt.timezone_name(),
        "actor": { "kind": ctx.actor.kind, "roles": ctx.actor.roles },
        "surface": ctx.surface,
        "operations": operations,
        "fields": fields,
        "actions": actions,
        "related": crate::security::enforce::related_lists(rt, &ctx, res).await,
        "metrics": crate::metric::visible(res, &ctx)
            .await
            .into_iter()
            .map(|def| {
                // What the metric computes (its operation and column, a trend's
                // buckets, its split or partition column) and whether it follows the list.
                json!({
                    "name": def.name,
                    "kind": def.kind,
                    "op": def.op,
                    "column": def.column,
                    "bucket": (def.kind == crate::metric::MetricKind::Trend).then_some(def.bucket),
                    "split": def.split,
                    "top": def.top,
                    "sync": def.sync_list,
                    "ranges": def.ranges,
                    "dashboard": rt.metric_on_dashboard(res.slug(), &def.name),
                })
            })
            .collect::<Vec<_>>(),
        "tools": tools,
        "lists": lists(&ctx, res, &availability).await,
        "hooks": res.hooks().names(),
        "soft_deletes": res.store().soft_delete_column(),
        "duplicate": res.duplicate(),
    });
    if !confirmations.is_empty() {
        report["confirmations"] = Value::Object(confirmations);
    }
    // A token's or a person's claims, when there are any.
    if !ctx.actor.claims.is_empty() {
        report["actor"]["claims"] = serde_json::to_value(&ctx.actor.claims).unwrap_or_default();
    }
    report_mode(&mut report, &ctx);
    // Under panel tenancy, the resource's tenancy and how this actor stands in it.
    if let Some(settled) = res.tenancy_cell().and_then(std::sync::OnceLock::get) {
        report["tenancy"] = match res.declared_tenancy().column() {
            Some(column) => {
                let actor = match settled.of(&ctx) {
                    crate::tenancy::ActorTenant::Exempt(_) => "exempt: every tenant".to_owned(),
                    crate::tenancy::ActorTenant::Bound(Some(key)) => format!("tenant {}", key.display()),
                    crate::tenancy::ActorTenant::Bound(None) if ctx.is_symbolic() => {
                        format!("claim {}", settled.tenancy.claim_name())
                    }
                    crate::tenancy::ActorTenant::Bound(None) => "no tenant: refused".to_owned(),
                    crate::tenancy::ActorTenant::Off | crate::tenancy::ActorTenant::Kernel => "unbound".to_owned(),
                };
                json!({ "tenant": column, "actor": actor })
            }
            None => json!("global"),
        };
    }
    // The relation lines, only on a resource that declares relation-derived fields.
    let relations = crate::relations::inspect_lines(rt, &ctx, res).await;
    if !relations.is_empty() {
        report["relations"] = relations.into();
    }
    // Only on a resource with tabs or an aside.
    if !layout.is_null() {
        report["layout"] = layout;
    }
    // The custom bodies this actor gets, or why not, only on a resource that declares one.
    if let Some(screens) = crate::screens::inspect(rt, &ctx, res, &availability).await {
        report["screens"] = screens;
    }
    // The record widgets, whether this actor discovers each, and what each reads.
    if !res.record_widgets().is_empty() {
        let mut lines = Vec::new();
        for record_widget in res.record_widgets() {
            let reads: Vec<String> = record_widget
                .reads()
                .iter()
                .map(|read| format!("{}({})", read.model_name, read.columns.join(", ")))
                .collect();
            lines.push(json!({
                "id": record_widget.id(),
                "record": record_widget.record(),
                "reads": reads,
                "discoverable": crate::record_widget::discoverable(rt, &ctx, res, record_widget.as_ref()).await,
            }));
        }
        report["record_widgets"] = lines.into();
    }
    // The list widgets, whether each is synced, what each reads, and whether this actor
    // sees it.
    if !res.list_widgets().is_empty() {
        let mut lines = Vec::new();
        for placed in res.list_widgets() {
            let reads: Vec<String> = placed
                .widget()
                .reads()
                .iter()
                .map(|read| format!("{}({})", read.model_name, read.columns.join(", ")))
                .collect();
            lines.push(json!({
                "id": placed.widget().id(),
                "sync": placed.synced(),
                "reads": reads,
                "visible": crate::list_widget::visible(rt, &ctx, res, placed).await,
            }));
        }
        report["list_widgets"] = lines.into();
    }
    // The record links, what each reads, and whether this actor gets it.
    if !res.record_links().is_empty() {
        let visible = crate::link::record_links_manifest(&ctx, res);
        let lines: Vec<Value> = res
            .record_links()
            .iter()
            .map(|link| {
                json!({
                    "name": link.name(),
                    "label": link.label(),
                    "columns": link.columns(),
                    "placement": link.placement(),
                    "primary": link.is_primary(),
                    "visible": visible.iter().any(|shown| shown.name == link.name()),
                })
            })
            .collect();
        report["record_links"] = lines.into();
    }
    // The file fields, only on a resource that has them.
    let files = crate::files::inspect_lines(rt, &ctx, res).await;
    if !files.is_empty() {
        report["files"] = files.into();
    }
    // Action upload inputs, only on a resource whose actions have them.
    let inputs = crate::files::input_lines(rt, &ctx, res).await;
    if !inputs.is_empty() {
        report["upload_inputs"] = inputs.into();
    }
    Ok(report)
}

/// A person's request this action holds for approval without
/// [`may_require_approval`](crate::Action::may_require_approval), which keeps the panel's
/// `Approvals` link in the navigation: a warning for `inspect`.
fn approval_warning(action: &dyn crate::ErasedAction, ctx: &AdminContext, required: bool) -> Value {
    if required && ctx.actor.is_human() && !action.may_require_approval() {
        json!(
            "approval() holds people's requests but may_require_approval() is false: the Approvals link may stay hidden until a request exists"
        )
    } else {
        Value::Null
    }
}

/// A page owner's actions as `ctx`'s actor gets them: `{name: {access, approval,
/// input, roles, side_effect, tool}}`.
async fn page_actions(rt: &PanelRuntime, ctx: &AdminContext, owner: &dyn crate::resource::ErasedResource) -> Value {
    let mut actions = serde_json::Map::new();
    for action in owner.actions() {
        let approval = match crate::approvals::approval_for(action.as_ref(), ctx) {
            ApprovalPolicy::None => Value::Null,
            ApprovalPolicy::Required {
                approver_roles,
                ttl_seconds,
            } => json!({ "by": approver_roles, "ttl_seconds": ttl_seconds }),
        };
        let access = outcome_as(owner, ctx, Op::Action(action.name().to_owned()), true, scope_json).await;
        let (access, confirmation) = effective_action(rt, owner, action.as_ref(), ctx, access).await;
        let mut entry = json!({
                "access": access,
                "available": crate::approvals::action_available(owner, action.as_ref(), ctx).await,
                "may_require_approval": action.may_require_approval(),
                "warning": approval_warning(action.as_ref(), ctx, !approval.is_null()),
                "approval": approval,
                "input": action.input_schema().ok(),
                "roles": action.allowed_roles(),
                "human_only": action.human_only(),
                "side_effect": action.side_effect(),
                "tool": rt.tools().action(owner.slug(), action.name()),
        });
        if let Some(owner) = confirmation {
            entry["confirmation"] = json!({ "owner": owner });
        }
        actions.insert(action.name().to_owned(), entry);
    }
    Value::Object(actions)
}

/// The actor's mode in a report, when it isn't `full`, and the person a concrete delegated agent
/// acts for.
fn report_mode(report: &mut Value, ctx: &AdminContext) {
    if ctx.actor.access_mode != crate::AccessMode::Full {
        report["actor"]["access_mode"] = json!(ctx.actor.access_mode);
    }
    if !ctx.is_symbolic()
        && let Some(owner) = &ctx.actor.on_behalf_of
    {
        report["actor"]["on_behalf_of"] = json!(owner);
    }
}

/// An operation's decision under the actor's access mode, from the policy's `decided`, and the
/// owner who confirms it, in the order enforcement decides.
///
/// A policy's denial stands. A delete,
/// restore or permanent delete the actor's owner must confirm (the mode has them confirm it and
/// no organization approval applies first) is refused where nothing can be confirmed: a store
/// that can't do it, a restore or permanent delete the actor isn't offered (its built-in action
/// unavailable, say without `Get`), a panel that can't take a confirmation, or for a delete, a
/// store off the default connection, which can't hold the request with the write. Otherwise it keeps its value
/// and names the owner. An actor nobody confirms for keeps the policy's value: the store's own
/// abilities aren't folded in here.
pub(crate) async fn effective_operation(
    rt: &PanelRuntime,
    res: &dyn crate::resource::ErasedResource,
    ctx: &AdminContext,
    op: &Op,
    decided: Value,
) -> (Value, Option<String>) {
    use crate::action::SideEffect;
    use crate::approvals::{
        approval_for, confirmation_owner, delete_confirmer, holds_delete_request, takes_confirmations,
    };

    if decided == "deny" {
        return (decided, None);
    }
    let refused = || (json!("deny"), None);
    match op {
        Op::Delete => match delete_confirmer(res, &ctx.actor) {
            None => (decided, None),
            Some(_) if !res.store().capabilities().delete || !takes_confirmations(rt) || !holds_delete_request(res) => {
                refused()
            }
            Some(owner) => (decided, Some(owner.to_owned())),
        },
        Op::Restore | Op::ForceDelete => {
            let (name, effect) = if matches!(op, Op::Restore) {
                (crate::lifecycle::RESTORE, SideEffect::Mutating)
            } else {
                (crate::lifecycle::FORCE_DELETE, SideEffect::Destructive)
            };
            match res.action(name) {
                Some(action) => match confirmation_owner(&approval_for(action.as_ref(), ctx), &ctx.actor, effect) {
                    None => (decided, None),
                    Some(_) if !takes_confirmations(rt) => refused(),
                    Some(_) if !crate::approvals::action_available(res, action.as_ref(), ctx).await => refused(),
                    Some(owner) => (decided, Some(owner)),
                },
                // No trash to act on: nothing to confirm.
                None if confirmation_owner(&ApprovalPolicy::None, &ctx.actor, effect).is_some() => refused(),
                None => (decided, None),
            }
        }
        _ => (decided, None),
    }
}

/// An action's access under the actor's access mode, from the policy's `access`, and the owner
/// who confirms its run: refused on a panel that can't take the confirmation. An action the actor
/// isn't offered (`res`'s own availability) has nothing to confirm, so it keeps the policy's value
/// and names no owner.
pub(crate) async fn effective_action(
    rt: &PanelRuntime,
    res: &dyn crate::resource::ErasedResource,
    action: &dyn crate::action::ErasedAction,
    ctx: &AdminContext,
    access: Value,
) -> (Value, Option<String>) {
    if access == "deny" {
        return (access, None);
    }
    let policy = crate::approvals::approval_for(action, ctx);
    match crate::approvals::confirmation_owner(&policy, &ctx.actor, action.side_effect()) {
        None => (access, None),
        Some(_) if !crate::approvals::action_available(res, action, ctx).await => (access, None),
        Some(_) if !crate::approvals::takes_confirmations(rt) => (json!("deny"), None),
        Some(owner) => (access, Some(owner)),
    }
}

/// Whether `ctx`'s actor may write `field` on create and on update.
pub(crate) async fn write_flags(
    rt: &PanelRuntime,
    ctx: &crate::AdminContext,
    res: &dyn crate::ErasedResource,
    field: &crate::schema::FieldDef,
) -> (bool, bool) {
    use crate::explain::NoTrace;
    write_flags_traced(rt, ctx, res, field, &mut NoTrace, &mut NoTrace).await
}

/// [`write_flags`], recording each answer's checks in `create` and `update`.
pub(crate) async fn write_flags_traced<T: crate::explain::Trace>(
    rt: &PanelRuntime,
    ctx: &crate::AdminContext,
    res: &dyn crate::ErasedResource,
    field: &crate::schema::FieldDef,
    create: &mut T,
    update: &mut T,
) -> (bool, bool) {
    // A many field is written only through the write gate.
    if matches!(field.kind, crate::schema::FieldType::Many(_)) {
        use crate::relations::{EligibleOp, gate_open_traced};
        (
            gate_open_traced(rt, ctx, res, &field.name, EligibleOp::Create, create).await,
            gate_open_traced(rt, ctx, res, &field.name, EligibleOp::Set, update).await,
        )
    } else {
        (
            can_write_field_on_traced(&ctx.actor, field, WriteOp::Create, create),
            can_write_field_on_traced(&ctx.actor, field, WriteOp::Update, update),
        )
    }
}

/// The Files block: each file field's extensions, maximum size, disk and destination
/// fingerprint, `public` / `keep_files`, and whether the actor may upload.
fn render_files(out: &mut String, lines: &Value) {
    use std::fmt::Write;

    let Some(lines) = lines.as_array().filter(|lines| !lines.is_empty()) else {
        return;
    };
    out.push_str("\nFiles (accepts, max bytes, disk and destination)\n");
    for line in lines {
        let extensions: Vec<&str> = line["extensions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let mut text = format!(
            "  {:<24} {} ≤{} {} {}",
            line["field"].as_str().unwrap_or_default(),
            extensions.join(","),
            line["max_size"],
            line["disk"].as_str().unwrap_or_default(),
            line["destination"].as_str().unwrap_or("(none)"),
        );
        if line["public"] == true {
            text.push_str("; public");
        }
        if line["keep_files"] == true {
            text.push_str("; keep_files");
        }
        let _ = write!(
            text,
            "; {}",
            if line["upload"] == true {
                "may upload"
            } else {
                "can't upload"
            }
        );
        let _ = writeln!(out, "{text}");
    }
}

/// An operation's access for `ctx`'s actor: `"allow"`, `"deny"`, or `{"scope": ..}` with the scope
/// as `scope` renders it. For a hypothetical actor a scope prints as text, with each
/// dynamic rule's placeholder as the rule, so an access hook's narrowing, replacement or override
/// shows as it is.
pub(crate) async fn outcome(
    res: &dyn crate::resource::ErasedResource,
    ctx: &AdminContext,
    op: Op,
    scope: fn(&crate::security::FilterExpr) -> Value,
) -> Value {
    outcome_as(res, ctx, op, false, scope).await
}

/// [`outcome`] for an action, standalone (no records) or not: a standalone action runs only
/// unscoped (tenancy never scopes it; a policy scope refuses it).
pub(crate) async fn outcome_as(
    res: &dyn crate::resource::ErasedResource,
    ctx: &AdminContext,
    op: Op,
    standalone: bool,
    scope: fn(&crate::security::FilterExpr) -> Value,
) -> Value {
    match crate::security::enforce::authorize_as(res, ctx, op, standalone).await {
        Err(_) => json!("deny"),
        Ok(Some(_)) if standalone => json!("deny"),
        Ok(None) => json!("allow"),
        Ok(Some(found)) if ctx.is_symbolic() => json!({ "scope": describe(&found) }),
        Ok(Some(found)) => json!({ "scope": scope(&found) }),
    }
}

/// A scope as JSON, as `inspect` prints it.
fn scope_json(expr: &crate::security::FilterExpr) -> Value {
    serde_json::to_value(expr).unwrap_or_default()
}

/// A clause as `inspect` prints it: comparisons, `and` / `or`, and "opaque (reads …)".
pub fn describe(expr: &crate::security::FilterExpr) -> String {
    use crate::security::{FilterExpr, FilterValue};

    let value = |value: &FilterValue| serde_json::to_string(value).unwrap_or_default();
    match expr {
        FilterExpr::Eq { col, val } => format!("{col} = {}", value(val)),
        FilterExpr::Ne { col, val } => format!("{col} != {}", value(val)),
        FilterExpr::In { col, vals } => {
            format!("{col} in [{}]", vals.iter().map(value).collect::<Vec<_>>().join(", "))
        }
        FilterExpr::Gt { col, val } => format!("{col} > {}", value(val)),
        FilterExpr::Gte { col, val } => format!("{col} >= {}", value(val)),
        FilterExpr::Lt { col, val } => format!("{col} < {}", value(val)),
        FilterExpr::Lte { col, val } => format!("{col} <= {}", value(val)),
        FilterExpr::Contains { col, val } => format!("{col} contains {val:?}"),
        FilterExpr::IsNull { col, is_null: true } => format!("{col} is null"),
        FilterExpr::IsNull { col, is_null: false } => format!("{col} is not null"),
        FilterExpr::And(items) => format!("({})", items.iter().map(describe).collect::<Vec<_>>().join(" and ")),
        FilterExpr::Or(items) => format!("({})", items.iter().map(describe).collect::<Vec<_>>().join(" or ")),
        FilterExpr::Sql(sql) => sql
            .symbolic_rule()
            .map_or_else(|| format!("opaque (reads {})", sql.reads().join(", ")), str::to_owned),
        FilterExpr::Columns { left, op, right } => format!("{left} {} {right}", op.symbol()),
        FilterExpr::Related { decl, negate, inner } => {
            let verb = if *negate { "doesn't have" } else { "has" };
            match inner {
                Some(inner) => format!("{verb} {decl} where {}", describe(inner)),
                None => format!("{verb} {decl}"),
            }
        }
    }
}

/// The list settings `ctx`'s actor gets: the base query, totals, export limit, list columns,
/// each readable field's list state, search mode, sort columns, and computed sources, and the
/// named filters, views, and home link.
async fn lists(
    ctx: &crate::context::AdminContext,
    res: &dyn crate::resource::ErasedResource,
    availability: &crate::relations::Availability,
) -> Value {
    let actor = &ctx.actor;
    let fields: Vec<Value> = crate::security::enforce::readable_fields_with(res, actor, availability)
        .map(|field| {
            let state = if field.show_in_list {
                "shown"
            } else if field.list_optional {
                "optional"
            } else {
                "hidden"
            };
            let mut entry = json!({ "name": field.name, "list": state });
            // A belongs-to that searches its target's title has a mode only where the actor's
            // plan reads that title, and it is the title's mode, as the list tool names it.
            let mode = if field.by_title.title_search() {
                availability.title_mode(&field.name)
            } else {
                field.searchable.then(|| field.search_mode.as_str())
            };
            if let Some(mode) = mode {
                entry["search_mode"] = mode.into();
            }
            // A sort's columns show only when the actor may use it (every one readable).
            if !field.sort_order.is_empty() && availability.can_sort(res, actor, &field.name) {
                entry["sort_by"] = json!(field.sort_order);
            }
            if field.computed {
                entry["computed_from"] = json!(
                    field
                        .read_gates
                        .iter()
                        .map(|gate| gate.column.clone())
                        .collect::<Vec<_>>()
                );
            }
            entry
        })
        .collect();
    let mut keys = json!({
        "base_query": res.base_query().as_ref().map(describe),
        "totals": res.totals().manifest(),
        "export_limit": if actor.is_human() { None } else { res.agent_export_limit() },
        // Like the manifest: only the columns this actor reads.
        "list_columns": res.list_columns().map(|columns| {
            columns
                .iter()
                .filter(|name| crate::security::enforce::readable_fields(res, actor).any(|field| &field.name == *name))
                .cloned()
                .collect::<Vec<_>>()
        }),
        "fields": fields,
        // The row buttons as declared (the manifest keeps the ones each viewer gets).
        "row_buttons": res.row_buttons().iter().map(crate::row_buttons::RowSlot::items).collect::<Vec<_>>(),
        "row_button_look": res.row_button_look(),
    });
    // The default export columns this actor gets, only when the resource names them.
    if let Some(columns) = res.export_columns() {
        let readable: Vec<&str> = crate::security::enforce::readable_fields_with(res, actor, availability)
            .map(|field| field.name.as_str())
            .collect();
        keys["export_columns"] = json!(
            columns
                .iter()
                .filter(|name| readable.contains(&name.as_str()))
                .collect::<Vec<_>>()
        );
    }
    crate::filters::manifest_keys(ctx, res, availability)
        .await
        .write_into(&mut keys);
    let (_, inferred) = crate::filters::quick::of(res);
    keys["quick_filters"] = json!(
        crate::filters::quick::for_actor(res, actor, availability, &keys["filters"])
            .into_iter()
            .map(|name| json!({ "name": name, "inferred": inferred }))
            .collect::<Vec<_>>()
    );
    // Opaque named filters say what they read.
    for filter in keys["filters"].as_array_mut().into_iter().flatten() {
        let def = res
            .named_filters()
            .iter()
            .find(|def| filter["name"] == def.name.as_str());
        if let Some(def) = def.filter(|def| def.is_opaque()) {
            filter["opaque_reads"] = json!(def.reads_declared());
        }
    }
    keys
}

/// A plain-text rendering of [`inspect`]'s JSON for the console.
pub fn render(report: &Value) -> String {
    use std::fmt::Write;

    let mut out = String::new();
    let _ = write!(
        out,
        "{} as {} {}",
        report["resource"].as_str().unwrap_or_default(),
        report["actor"]["kind"].as_str().unwrap_or_default(),
        report["actor"]["roles"]
    );
    if report["actor"]["access_mode"] == "standard" {
        out.push_str(" (standard)");
    }
    if let Some(owner) = report["actor"]["on_behalf_of"].as_str() {
        let _ = write!(out, " for {owner}");
    }
    match report["surface"].as_str() {
        Some(surface) => {
            let _ = writeln!(out, " on {surface}");
        }
        None => out.push('\n'),
    }
    if let Some(claims) = report["actor"].get("claims") {
        let _ = writeln!(out, "claims {claims}");
    }
    if let Some(timezone) = report["timezone"].as_str() {
        let _ = writeln!(out, "panel clock {timezone}");
    }
    // A page's own actions, and nothing else.
    if let Some(actions) = report["page_actions"].as_object() {
        let _ = writeln!(
            out,
            "\nPage actions of page `{}`",
            report["page"].as_str().unwrap_or_default()
        );
        for (name, action) in actions {
            let access = match &action["access"] {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            let mut approval = match &action["approval"] {
                Value::Null => String::new(),
                approval => format!("; approved by {}", approval["by"]),
            };
            if let Some(owner) = action["confirmation"]["owner"].as_str() {
                approval.push_str(&format!(", the owner {owner} confirms"));
            }
            let _ = writeln!(
                out,
                "  {name:<24} {access}; {} {}{approval}; MCP {}",
                if action["available"] == true {
                    "available"
                } else {
                    "unavailable"
                },
                action["side_effect"].as_str().unwrap_or_default(),
                action["tool"].as_str().unwrap_or_default()
            );
            if let Some(warning) = action["warning"].as_str() {
                let _ = writeln!(out, "    warning: {warning}");
            }
        }
        return out;
    }
    match &report["tenancy"] {
        Value::String(text) => {
            let _ = writeln!(out, "tenancy {text}");
        }
        Value::Object(tenancy) => {
            let _ = writeln!(
                out,
                "tenancy tenant column {}; actor {}",
                tenancy.get("tenant").and_then(Value::as_str).unwrap_or_default(),
                tenancy.get("actor").and_then(Value::as_str).unwrap_or_default()
            );
        }
        _ => {}
    }
    out.push_str("\nOperations\n");
    if let Some(operations) = report["operations"].as_object() {
        for (name, outcome) in operations {
            let mut outcome = match outcome {
                Value::String(text) => text.clone(),
                other => format!("scope {}", other["scope"]),
            };
            if let Some(owner) = report["confirmations"][name]["owner"].as_str() {
                outcome.push_str(&format!("; the owner {owner} confirms"));
            }
            let _ = writeln!(out, "  {name:<8} {outcome}");
        }
    }
    out.push_str("\nFields (read; c = writable on create, u = on update, f/s/q = filter/sort/search)\n");
    for field in report["fields"].as_array().into_iter().flatten() {
        let flag = |key: &str, letter: char| if field[key] == true { letter } else { '-' };
        let _ = writeln!(
            out,
            "  {:<24} {:<10} {}{} {}{}{}",
            field["name"].as_str().unwrap_or_default(),
            field["kind"].as_str().unwrap_or_default(),
            flag("write_on_create", 'c'),
            flag("write_on_update", 'u'),
            flag("filterable", 'f'),
            flag("sortable", 's'),
            flag("searchable", 'q'),
        );
        // A shape's caps, or why a JSON column stays raw JSON.
        for note in field["notes"].as_array().into_iter().flatten() {
            let _ = writeln!(out, "    {}", note.as_str().unwrap_or_default());
        }
    }
    // By tab and aside, then the panels with settings.
    if let Some(groups) = report["layout"].as_array() {
        out.push_str("\nLayout\n");
        // A panel's or an aside's settings, as `Name (1 column, collapsed)` or `Name (collapsible)`; just the
        // name without any.
        let with_settings = |group: &Value, name: &str| {
            let mut parts = Vec::new();
            if let Some(columns) = group["columns"].as_u64()
                && columns != u64::from(crate::fields::layout::DEFAULT_COLUMNS)
            {
                parts.push(format!("{columns} column{}", if columns == 1 { "" } else { "s" }));
            }
            if group["collapsed"] == true {
                parts.push("collapsed".to_owned());
            }
            if group["collapsible"] == true {
                parts.push("collapsible".to_owned());
            }
            if parts.is_empty() {
                name.to_owned()
            } else {
                format!("{name} ({})", parts.join(", "))
            }
        };
        // A row names its groups with the word, so a key isn't read as a panel's title.
        let group_keys: Vec<&str> = groups.iter().filter_map(|group| group["group"].as_str()).collect();
        for group in groups {
            if let Some(key) = group["row"].as_str() {
                let place = group["tab"].as_str().map(|tab| format!(" ({tab})")).unwrap_or_default();
                let stacks: Vec<String> = group["stacks"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|stack| {
                        stack["panels"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                            .map(|name| {
                                if group_keys.contains(&name) {
                                    format!("group {name}")
                                } else {
                                    name.to_owned()
                                }
                            })
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .collect();
                let weights: Vec<String> = group["stacks"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|stack| stack["weight"].to_string())
                    .collect();
                let _ = writeln!(
                    out,
                    "  row {key}{place}: {}  [{}, side by side from {} rem]",
                    stacks.join(" | "),
                    weights.join(":"),
                    group["threshold_rem"]
                );
                continue;
            }
            let settings;
            let (what, name) = if let Some(tab) = group["tab"].as_str() {
                ("tab", tab)
            } else if let Some(key) = group["group"].as_str() {
                settings = with_settings(group, key);
                ("group", settings.as_str())
            } else if let Some(aside) = group["aside"].as_str() {
                settings = with_settings(group, aside);
                ("aside", settings.as_str())
            } else {
                settings = with_settings(group, group["panel"].as_str().unwrap_or_default());
                ("panel", settings.as_str())
            };
            let fields: Vec<&str> = group["fields"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            let _ = writeln!(out, "  {what} {name}: {}", fields.join(", "));
        }
    }
    render_lists(&mut out, &report["lists"]);
    render_relations(&mut out, &report["relations"]);
    render_files(&mut out, &report["files"]);
    out.push_str("\nActions\n");
    for action in report["actions"].as_array().into_iter().flatten() {
        let mut approval = if action["approval"].is_null() {
            "no approval".to_owned()
        } else {
            format!(
                "approval by {} within {}s",
                action["approval"]["by"], action["approval"]["ttl_seconds"]
            )
        };
        if let Some(owner) = action["confirmation"]["owner"].as_str() {
            approval.push_str(&format!(", the owner {owner} confirms"));
        }
        let access = match &action["access"] {
            Value::String(text) => text.clone(),
            other => format!("scope {}", other["scope"]),
        };
        let _ = writeln!(
            out,
            "  {:<24} {access}; {} {}, roles {}, {approval}",
            action["name"].as_str().unwrap_or_default(),
            if action["available"] == true {
                "available"
            } else {
                "unavailable"
            },
            action["side_effect"].as_str().unwrap_or_default(),
            action["roles"],
        );
        if let Some(warning) = action["warning"].as_str() {
            let _ = writeln!(out, "    warning: {warning}");
        }
    }
    let related = report["related"].as_array().into_iter().flatten().collect::<Vec<_>>();
    if !related.is_empty() {
        out.push_str("\nRelated lists\n");
        for list in related {
            let _ = writeln!(
                out,
                "  {:<24} {}.{}",
                list["label"].as_str().unwrap_or_default(),
                list["resource"].as_str().unwrap_or_default(),
                list["field"].as_str().unwrap_or_default(),
            );
            // A latest panel's query, with `{key}` for the parent's key.
            if let Some(template) = list["query_template"].as_str() {
                let _ = writeln!(out, "  {:<24} latest: {template}", "");
            }
        }
    }
    // One line per declared screen mode: its element and fields, or why this actor gets none.
    if let Some(screens) = report["screens"].as_object() {
        out.push_str("\nScreens\n");
        let names = |value: &Value| {
            value
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        };
        for (mode, screen) in screens {
            if let Some(why) = screen["omitted"].as_str() {
                let _ = writeln!(out, "  {mode} omitted: {why}");
                continue;
            }
            let mut line = format!("  {mode} {}", screen["tag"].as_str().unwrap_or_default());
            if screen["fields"].is_array() {
                line.push_str(&format!(": {}", names(&screen["fields"])));
            }
            if screen["dropped"].is_array() {
                line.push_str(&format!(" (dropped: {})", names(&screen["dropped"])));
            }
            if screen["native"].is_array() {
                line.push_str(&format!("; native: {}", names(&screen["native"])));
            }
            let _ = writeln!(out, "{line}");
        }
    }
    let record_widgets = report["record_widgets"]
        .as_array()
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    if !record_widgets.is_empty() {
        out.push_str("\nRecord widgets\n");
        for line in record_widgets {
            let _ = writeln!(
                out,
                "  {:<24} {}; record {}; reads {}",
                line["id"].as_str().unwrap_or_default(),
                if line["discoverable"] == true {
                    "shown"
                } else {
                    "hidden"
                },
                line["record"],
                line["reads"],
            );
        }
    }
    let list_widgets = report["list_widgets"]
        .as_array()
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    if !list_widgets.is_empty() {
        out.push_str("\nList widgets\n");
        for line in list_widgets {
            let _ = writeln!(
                out,
                "  {:<24} {}; {}; reads {}",
                line["id"].as_str().unwrap_or_default(),
                if line["visible"] == true { "shown" } else { "hidden" },
                if line["sync"] == true {
                    "synced to the list"
                } else {
                    "unsynced"
                },
                line["reads"],
            );
        }
    }
    let metrics = report["metrics"].as_array().into_iter().flatten().collect::<Vec<_>>();
    if !metrics.is_empty() {
        out.push_str("\nMetrics\n");
        for metric in metrics {
            let ranges: Vec<&str> = metric["ranges"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            // `count_distinct(visitor)`, `hourly`, `split by path top 5`, `synced`.
            let mut notes = Vec::new();
            match (metric["op"].as_str(), metric["column"].as_str()) {
                (Some(op), Some(column)) => notes.push(format!("{op}({column})")),
                (Some(op), None) => notes.push(op.to_owned()),
                _ => {}
            }
            if let Some(bucket) = metric["bucket"].as_str() {
                notes.push(if bucket == "hour" {
                    "hourly".to_owned()
                } else {
                    format!("by {bucket}")
                });
            }
            if let Some(split) = metric["split"].as_str() {
                let by = if metric["kind"] == "partition" {
                    "by"
                } else {
                    "split by"
                };
                notes.push(match metric["top"].as_u64() {
                    Some(top) => format!("{by} {split} top {top}"),
                    None => format!("{by} {split}"),
                });
            }
            if metric["sync"] == true {
                notes.push("synced to the list".to_owned());
            }
            if metric["dashboard"] == true {
                notes.push("on the dashboard".to_owned());
            }
            let _ = writeln!(
                out,
                "  {:<24} {:<9} {}; {}",
                metric["name"].as_str().unwrap_or_default(),
                metric["kind"].as_str().unwrap_or_default(),
                ranges.join(", "),
                notes.join("; "),
            );
        }
    }
    out.push_str("\nMCP tools\n");
    for tool in report["tools"].as_array().into_iter().flatten() {
        let _ = writeln!(out, "  {}", tool["name"].as_str().unwrap_or_default());
        let _ = writeln!(out, "    {}", tool["input_schema"]);
    }
    out
}

/// The list section of [`render`].
/// The relation lines: per relation-derived field, the plan's verdict for the actor,
/// whether it sorts and searches, "opaque (isolated)", a pivot's readiness, and a many field's write-gate verdict
/// per operation and approval rule.
fn render_relations(out: &mut String, lines: &Value) {
    use std::fmt::Write;

    let Some(lines) = lines.as_array().filter(|lines| !lines.is_empty()) else {
        return;
    };
    out.push_str("\nRelations (s/q = sort/search)\n");
    for line in lines {
        let flag = |key: &str, letter: char| if line[key] == true { letter } else { '-' };
        let mut text = format!(
            "  {:<24} {}{} {}",
            line["field"].as_str().unwrap_or_default(),
            flag("sortable", 's'),
            flag("searchable", 'q'),
            line["verdict"].as_str().unwrap_or_default(),
        );
        if let Some(reads) = line["reads"].as_str() {
            let _ = write!(text, "; reads {reads}");
        }
        if let Some(opaque) = line["opaque"].as_str() {
            let _ = write!(text, "; {opaque}");
        }
        if let Some(pivot) = line["pivot"].as_str() {
            let _ = write!(text, "; pivot {pivot}");
        }
        // A many field's write-gate verdict per operation and its approval rule.
        if let Some(writes) = line["writes"].as_object() {
            let open: Vec<&str> = [("create", "create"), ("set", "set"), ("attach", "attach/detach")]
                .into_iter()
                .filter(|(key, _)| writes.get(*key) == Some(&Value::Bool(true)))
                .map(|(_, label)| label)
                .collect();
            if open.is_empty() {
                text.push_str("; writes nothing");
            } else {
                let _ = write!(text, "; writes {}", open.join(", "));
            }
            let approval = &line["approval"];
            if approval.is_null() {
                text.push_str("; no approval");
            } else {
                let _ = write!(
                    text,
                    "; approval of {} by {} within {}s",
                    approval["for"].as_str().unwrap_or("all"),
                    approval["by"],
                    approval["ttl_seconds"]
                );
            }
        }
        let _ = writeln!(out, "{text}");
    }
}

fn render_lists(out: &mut String, lists: &Value) {
    use std::fmt::Write;

    if lists.is_null() {
        return;
    }
    out.push_str("\nLists\n");
    if let Some(base) = lists["base_query"].as_str() {
        let _ = writeln!(out, "  base query    {base}");
    }
    let _ = writeln!(out, "  totals        {}", lists["totals"]);
    if !lists["export_limit"].is_null() {
        let _ = writeln!(out, "  export limit  {}", lists["export_limit"]);
    }
    if let Some(columns) = lists["export_columns"].as_array() {
        let columns: Vec<&str> = columns.iter().filter_map(Value::as_str).collect();
        let _ = writeln!(out, "  export        {}", columns.join(", "));
    }
    if let Some(home) = lists["home"].as_str().filter(|home| !home.is_empty()) {
        let _ = writeln!(out, "  home          {home}");
    }
    for field in lists["fields"].as_array().into_iter().flatten() {
        let mut notes = vec![field["list"].as_str().unwrap_or_default().to_owned()];
        if let Some(mode) = field["search_mode"].as_str() {
            notes.push(format!("search {mode}"));
        }
        if let Some(sort) = field["sort_by"].as_array() {
            let sort: Vec<&str> = sort.iter().filter_map(Value::as_str).collect();
            notes.push(format!("sorts by {}", sort.join(", ")));
        }
        if let Some(reads) = field["computed_from"].as_array() {
            let reads: Vec<&str> = reads.iter().filter_map(Value::as_str).collect();
            notes.push(format!("computed from {}", reads.join(", ")));
        }
        let _ = writeln!(
            out,
            "  {:<24} {}",
            field["name"].as_str().unwrap_or_default(),
            notes.join("; ")
        );
    }
    let quick: Vec<String> = lists["quick_filters"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|quick| {
            let name = quick["name"].as_str().unwrap_or_default();
            if quick["inferred"] == true {
                format!("{name} (inferred)")
            } else {
                name.to_owned()
            }
        })
        .collect();
    if lists["quick_filters"].is_array() {
        let shown = if quick.is_empty() {
            "none".to_owned()
        } else {
            quick.join(", ")
        };
        let _ = writeln!(out, "  quick filters {shown}");
    }
    for filter in lists["filters"].as_array().into_iter().flatten() {
        let _ = writeln!(
            out,
            "  filter {:<17} {}{}",
            filter["name"].as_str().unwrap_or_default(),
            filter["label"].as_str().unwrap_or_default(),
            filter["opaque_reads"].as_array().map_or_else(String::new, |reads| {
                let reads: Vec<&str> = reads.iter().filter_map(Value::as_str).collect();
                format!(" — opaque (reads {})", reads.join(", "))
            }),
        );
    }
    for view in lists["views"].as_array().into_iter().flatten() {
        let _ = writeln!(
            out,
            "  view {:<19} {}{}",
            view["name"].as_str().unwrap_or_default(),
            view["label"].as_str().unwrap_or_default(),
            if view["per_viewer"] == true {
                " — per viewer"
            } else {
                ""
            }
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actors_parse() {
        let actor = parse_actor("agent:moderator, editor").expect("actor");
        assert_eq!(actor.kind, ActorKind::Agent);
        assert_eq!(actor.roles, ["moderator", "editor"]);
        assert!(parse_actor("robot:x").is_err());
        assert!(parse_actor("human").expect("no roles").roles.is_empty());
    }
}
