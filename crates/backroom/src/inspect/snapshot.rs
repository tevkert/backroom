//! Capability snapshots. What each of a set of actors may see and do, across every
//! resource, as deterministic JSON (objects sorted by key, set-valued arrays sorted), and the
//! difference between two snapshots, one line per change.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::str::FromStr;

use serde_json::{Map, Value, json};

use crate::AccessMode;
use crate::PanelRuntime;
use crate::action::{ActionTarget, ApprovalPolicy};
use crate::context::{Actor, ActorKind, AdminContext, BackroomError, BackroomResult, Surface};
use crate::i18n::msg;
use crate::resource::ErasedResource;
use crate::security::Op;

/// The snapshot format's version, and the one a snapshot with a `standard` agent takes
/// (its actor entries carry `access_mode`).
const VERSION: u64 = 2;
const MODED_VERSION: u64 = 3;

/// The surfaces an actor spec may name.
pub(crate) const SURFACES: [Surface; 5] = [Surface::Web, Surface::Api, Surface::Mcp, Surface::Cli, Surface::App];

/// One hypothetical actor of a snapshot: a kind, roles, an access mode, on a surface.
///
/// Written `kind:roles[:ro|:standard][@surface]` (`agent:moderator`,
/// `human:admin,editor:ro@api`, `agent:editor:standard`): roles are comma-separated, then sorted and
/// de-duplicated; a trailing `:ro` makes it read-only, and `:standard` an agent in that
/// mode acting for a hypothetical owner who holds the same roles (so a role named `ro` alone is
/// `human:ro`, and a role-less read-only human `human::ro`); the surface is `web`, `api`, `mcp`,
/// `cli` or `app`, by default `web` for humans, `mcp` for agents and `api` for services. Parsed, a
/// role can't contain `:`, `,` or `@`; built with [`ActorSpec::new`], it can be anything.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ActorSpec {
    kind: ActorKind,
    roles: Vec<String>,
    mode: AccessMode,
    surface: Surface,
}

impl ActorSpec {
    /// An actor of `kind` holding `roles`, on its kind's default surface.
    pub fn new<S: Into<String>>(kind: ActorKind, roles: impl IntoIterator<Item = S>, read_only: bool) -> Self {
        let roles: BTreeSet<String> = roles.into_iter().map(Into::into).collect();
        Self {
            kind,
            roles: roles.into_iter().collect(),
            mode: AccessMode::from_read_only(read_only),
            surface: Self::default_surface(kind),
        }
    }

    /// The same actor in `mode` (`standard` only for an agent: [`snapshot`] refuses
    /// another kind).
    #[must_use]
    pub const fn mode(mut self, mode: AccessMode) -> Self {
        self.mode = mode;
        self
    }

    /// The same actor on `surface`.
    #[must_use]
    pub const fn on(mut self, surface: Surface) -> Self {
        self.surface = surface;
        self
    }

    /// `web` for humans, `mcp` for agents, `api` for services.
    pub const fn default_surface(kind: ActorKind) -> Surface {
        match kind {
            ActorKind::Human => Surface::Web,
            ActorKind::Agent => Surface::Mcp,
            ActorKind::Service => Surface::Api,
        }
    }

    /// The kind.
    pub const fn kind(&self) -> ActorKind {
        self.kind
    }

    /// The roles, sorted and de-duplicated.
    pub fn roles(&self) -> &[String] {
        &self.roles
    }

    /// Whether it is read-only.
    pub const fn read_only(&self) -> bool {
        matches!(self.mode, AccessMode::ReadOnly)
    }

    /// Its access mode.
    pub const fn access_mode(&self) -> AccessMode {
        self.mode
    }

    /// The surface it acts on.
    pub const fn surface(&self) -> Surface {
        self.surface
    }

    /// The canonical spelling, such as `human:admin,editor:ro@web` (for display: actors are
    /// matched by their parts, never by this text).
    pub fn key(&self) -> String {
        format!(
            "{}:{}{}@{}",
            self.kind,
            self.roles.join(","),
            match self.mode {
                AccessMode::ReadOnly => ":ro",
                AccessMode::Standard => ":standard",
                _ => "",
            },
            self.surface.as_str()
        )
    }

    /// Whether it acts for an owner: only a version 3 snapshot holds it.
    const fn delegated(&self) -> bool {
        matches!(self.mode, AccessMode::Standard)
    }

    /// Where its mode sorts: full, read-only, standard (so a snapshot without the last
    /// keeps its order).
    const fn rank(&self) -> u8 {
        match self.mode {
            AccessMode::ReadOnly => 1,
            AccessMode::Standard => 2,
            _ => 0,
        }
    }

    /// The parts actors are matched by.
    fn tuple(&self) -> (ActorKind, &[String], u8, Surface) {
        (self.kind, &self.roles, self.rank(), self.surface)
    }

    fn actor(&self) -> Actor {
        Actor {
            id: format!("inspect:{}", self.key()),
            kind: self.kind,
            roles: self.roles.clone(),
            token_id: None,
            on_behalf_of: self.delegated().then(|| crate::context::HYPOTHETICAL_OWNER.to_owned()),
            access_mode: self.mode,
            claims: Default::default(),
        }
    }

    /// The entry's actor keys; a version 3 entry names its mode too.
    fn header(&self, moded: bool) -> Map<String, Value> {
        let mut map = Map::new();
        if moded {
            map.insert("access_mode".to_owned(), json!(self.mode));
        }
        map.insert("kind".to_owned(), json!(self.kind));
        map.insert("read_only".to_owned(), json!(self.read_only()));
        map.insert("roles".to_owned(), json!(self.roles));
        map.insert("surface".to_owned(), json!(self.surface));
        map
    }

    /// The actor a snapshot's entry describes: in a version 2 snapshot read from `read_only` (an
    /// entry with `access_mode` isn't one), in a version 3 one from `access_mode`, which must agree
    /// with `read_only`.
    fn from_entry(entry: &Value, version: u64) -> Option<Self> {
        let kind = ActorKind::parse(entry.get("kind")?.as_str()?)?;
        let roles = entry
            .get("roles")?
            .as_array()?
            .iter()
            .map(|role| role.as_str().map(str::to_owned))
            .collect::<Option<Vec<String>>>()?;
        let surface = serde_json::from_value::<Surface>(entry.get("surface")?.clone()).ok()?;
        SURFACES.contains(&surface).then_some(())?;
        let read_only = entry.get("read_only")?.as_bool()?;
        let spec = Self::new(kind, roles, read_only).on(surface);
        match (version, entry.get("access_mode")) {
            (VERSION, None) => Some(spec),
            (MODED_VERSION, Some(mode)) => {
                let mode = AccessMode::parse(mode.as_str()?)?;
                (matches!(mode, AccessMode::ReadOnly) == read_only).then_some(())?;
                let spec = spec.mode(mode);
                (!spec.delegated() || kind == ActorKind::Agent).then_some(spec)
            }
            _ => None,
        }
    }
}

impl fmt::Display for ActorSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.key())
    }
}

impl FromStr for ActorSpec {
    type Err = String;

    fn from_str(spec: &str) -> Result<Self, String> {
        let (body, surface) = match spec.rsplit_once('@') {
            Some((body, surface)) => {
                let found = SURFACES
                    .into_iter()
                    .find(|known| known.as_str() == surface)
                    .ok_or_else(|| {
                        format!("`{spec}`: the surface `{surface}` isn't `web`, `api`, `mcp`, `cli` or `app`")
                    })?;
                (body, Some(found))
            }
            None => (spec, None),
        };
        let (kind, rest) = body.split_once(':').unwrap_or((body, ""));
        let kind = ActorKind::parse(kind)
            .ok_or_else(|| format!("`{spec}`: the kind `{kind}` isn't `human`, `agent` or `service`"))?;
        let (rest, mode) = [(":ro", AccessMode::ReadOnly), (":standard", AccessMode::Standard)]
            .into_iter()
            .find_map(|(suffix, mode)| rest.strip_suffix(suffix).map(|rest| (rest, mode)))
            .unwrap_or((rest, AccessMode::Full));
        if mode == AccessMode::Standard && kind != ActorKind::Agent {
            return Err(format!(
                "`{spec}`: only an agent acts for a person, so only an agent can be `standard`"
            ));
        }
        let mut roles = Vec::new();
        for role in rest.split(',').filter(|role| !role.is_empty()) {
            if role.contains([':', '@']) {
                return Err(format!("`{spec}`: the role `{role}` can't contain `:`, `,` or `@`"));
            }
            roles.push(role.to_owned());
        }
        let parsed = Self::new(kind, roles, false).mode(mode);
        Ok(match surface {
            Some(surface) => parsed.on(surface),
            None => parsed,
        })
    }
}

/// What each of `actors` may see and do across every resource: operations (a scope as its
/// description), the fields it reads or writes and their flags, actions (access, availability,
/// approvers, input schema and target shape), MCP tool names, related lists, metrics, record
/// widgets and links, file uploads, and the dashboard widgets it sees. Exposure only: no labels,
/// layout or hooks. Deterministic: the same panel gives the same bytes whatever the actors'
/// order.
///
/// # Errors
///
/// `422` for no actors, two with the same kind, roles, mode and surface, a `standard`
/// actor that isn't an agent, or an agent or service acting for nobody with an admin role.
pub async fn snapshot(rt: &PanelRuntime, actors: &[ActorSpec]) -> BackroomResult<Value> {
    if actors.is_empty() {
        return Err(BackroomError::invalid_field("actor", msg!("rule.snapshot_no_actors")));
    }
    if actors
        .iter()
        .any(|spec| spec.delegated() && spec.kind != ActorKind::Agent)
    {
        return Err(BackroomError::invalid_field("actor", msg!("rule.inspect_mode_agent")));
    }
    // No token can be such an actor, so a snapshot of one would describe nobody.
    if let Some(role) = actors
        .iter()
        .filter(|spec| !spec.delegated())
        .find_map(|spec| crate::security::tokens::bot_admin_role(spec.kind, None, &spec.roles, rt.admin_roles()))
    {
        return Err(BackroomError::invalid_field(
            "actor",
            msg!("rule.bot_admin_role", role = role),
        ));
    }
    let mut sorted: Vec<&ActorSpec> = actors.iter().collect();
    sorted.sort_by(|a, b| {
        let key = |spec: &ActorSpec| {
            (
                spec.kind.as_str(),
                spec.roles.clone(),
                spec.rank(),
                spec.surface.as_str(),
            )
        };
        key(a).cmp(&key(b))
    });
    let moded = actors.iter().any(ActorSpec::delegated);
    if let Some(pair) = sorted.windows(2).find(|pair| pair[0].tuple() == pair[1].tuple()) {
        return Err(BackroomError::invalid_field(
            "actor",
            msg!("rule.snapshot_duplicate_actor", actor = pair[0].key()),
        ));
    }
    let mut entries = Vec::with_capacity(sorted.len());
    for spec in sorted {
        let ctx = rt.context(spec.actor(), spec.surface, "snapshot").symbolic();
        let mut resources = BTreeMap::new();
        for res in rt.resources() {
            resources.insert(res.slug().to_owned(), resource(rt, &ctx, res.as_ref()).await?);
        }
        let mut widgets = BTreeSet::new();
        for widget in rt.widgets() {
            if crate::widget::visible(rt, &ctx, widget.as_ref()).await {
                widgets.insert(widget.id().to_owned());
            }
        }
        // Each page's own actions, by page id (version 2).
        let mut pages = BTreeMap::new();
        for owner in rt.page_owners() {
            pages.insert(
                owner.page_owner().unwrap_or_default().to_owned(),
                page_actions(rt, &ctx, owner.as_ref()).await,
            );
        }
        let mut entry = spec.header(moded);
        entry.insert("resources".to_owned(), object(resources));
        entry.insert("page_actions".to_owned(), object(pages));
        entry.insert("widgets".to_owned(), json!(widgets));
        entries.push(Value::Object(entry));
    }
    let version = if moded { MODED_VERSION } else { VERSION };
    Ok(canonical(json!({ "version": version, "actors": entries })))
}

fn object(map: BTreeMap<String, Value>) -> Value {
    Value::Object(map.into_iter().collect())
}

/// Every object's keys in order, recursively (`serde_json`'s `preserve_order` keeps insertion
/// order otherwise).
fn canonical(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let sorted: BTreeMap<String, Value> = map.into_iter().map(|(key, value)| (key, canonical(value))).collect();
            object(sorted)
        }
        Value::Array(items) => Value::Array(items.into_iter().map(canonical).collect()),
        other => other,
    }
}

async fn outcome(res: &dyn ErasedResource, ctx: &AdminContext, op: Op) -> Value {
    super::outcome(res, ctx, op, |scope| json!(super::describe(scope))).await
}

/// A page owner's actions as `ctx`'s actor gets them: `{name: {access, approval, input}}`.
async fn page_actions(rt: &PanelRuntime, ctx: &AdminContext, owner: &dyn ErasedResource) -> Value {
    let mut actions = BTreeMap::new();
    for action in owner.actions() {
        let approval = match crate::approvals::approval_for(action.as_ref(), ctx) {
            ApprovalPolicy::None => Value::Null,
            ApprovalPolicy::Required { approver_roles, .. } => {
                json!(approver_roles.into_iter().collect::<BTreeSet<String>>())
            }
        };
        let access = super::outcome_as(owner, ctx, Op::Action(action.name().to_owned()), true, |scope| {
            json!(super::describe(scope))
        })
        .await;
        let (mut access, confirmation) = super::effective_action(rt, owner, action.as_ref(), ctx, access).await;
        // As for a resource's actions: the read-only, `reveals` and owner ceilings fold in.
        if access != "deny" && !crate::approvals::action_available(owner, action.as_ref(), ctx).await {
            access = json!({ "unavailable": access });
        }
        let mut entry = json!({
            "access": access,
            "approval": approval,
            "input": action.input_schema().ok().map(exposure_schema),
        });
        if confirmation.is_some() {
            entry["confirmation"] = json!("owner");
        }
        actions.insert(action.name().to_owned(), entry);
    }
    object(actions)
}

/// One resource as `ctx`'s actor gets it.
async fn resource(rt: &PanelRuntime, ctx: &AdminContext, res: &dyn ErasedResource) -> BackroomResult<Value> {
    let mut operations = BTreeMap::new();
    let mut confirmations = BTreeMap::new();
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
        let policy = outcome(res, ctx, op.clone()).await;
        // A snapshot's owner is always the hypothetical one, so only that one confirms.
        let (decided, owner) = super::effective_operation(rt, res, ctx, &op, policy).await;
        if owner.is_some() {
            confirmations.insert(name.to_owned(), json!("owner"));
        }
        operations.insert(name.to_owned(), decided);
    }

    // A field shows when the actor reads it or writes it on create or update.
    let availability = crate::relations::availability_or_none(rt, ctx, res)
        .await
        .with_inline(crate::security::enforce::readable_inline(rt, ctx, res).await);
    let readable: BTreeSet<String> = crate::security::enforce::visible_fields_with(res, ctx, &availability)
        .await
        .into_iter()
        .map(|field| field.name.clone())
        .collect();
    let mut fields = BTreeMap::new();
    for field in res.fields() {
        let read = readable.contains(&field.name);
        // A relation-derived field the actor can't use isn't there for them.
        if !read && field.is_relation_derived() {
            continue;
        }
        let (create, update) = super::write_flags(rt, ctx, res, field).await;
        if !(read || create || update) {
            continue;
        }
        let search = if field.is_relation_derived() {
            availability.searches(&field.name)
        } else {
            field.searchable
        };
        fields.insert(
            field.name.clone(),
            json!({
                "read": read,
                "create": create,
                "update": update,
                "filter": read && field.filterable,
                "sort": read && availability.can_sort(res, &ctx.actor, &field.name),
                "search": read && search,
            }),
        );
    }

    let mut actions = BTreeMap::new();
    for action in res.actions() {
        let approval = match crate::approvals::approval_for(action.as_ref(), ctx) {
            ApprovalPolicy::None => Value::Null,
            ApprovalPolicy::Required { approver_roles, .. } => {
                json!(approver_roles.into_iter().collect::<BTreeSet<String>>())
            }
        };
        let op = action
            .builtin()
            .map_or_else(|| Op::Action(action.name().to_owned()), |builtin| builtin.op.op());
        // One value, so a single-record action turning bulk is one line.
        let targets = match action.target() {
            ActionTarget::Records if action.max_targets() > crate::approvals::MAX_TARGETS => {
                format!("many, up to {}, or all matching", action.max_targets())
            }
            ActionTarget::Records => format!("many, up to {}", action.max_targets()),
            ActionTarget::Single => "one".to_owned(),
            ActionTarget::Standalone => "none".to_owned(),
        };
        // Availability only matters where access allows: folded in, so losing access is one line.
        let standalone = action.target() == ActionTarget::Standalone;
        let mut access = if action.import_stage().is_some() {
            // An import authorizes through its own roles and its modes' operations, never
            // `Op::Action`: it is allowed exactly when it is available.
            let available = crate::approvals::action_available(res, action.as_ref(), ctx).await;
            json!(if available { "allow" } else { "deny" })
        } else {
            super::outcome_as(res, ctx, op, standalone, |scope| json!(super::describe(scope))).await
        };
        let confirmation;
        (access, confirmation) = super::effective_action(rt, res, action.as_ref(), ctx, access).await;
        if access != "deny" && !crate::approvals::action_available(res, action.as_ref(), ctx).await {
            access = json!({ "unavailable": access });
        }
        let mut entry = json!({
            "access": access,
            "approval": approval,
            "input": action.input_schema().ok().map(exposure_schema),
            "targets": targets,
        });
        if confirmation.is_some() {
            entry["confirmation"] = json!("owner");
        }
        actions.insert(action.name().to_owned(), entry);
    }

    let mut tools = Vec::new();
    crate::tools::resource_tools(rt, res, ctx, &mut tools).await?;
    let tools: BTreeSet<String> = tools.iter().map(|tool| tool.name.to_string()).collect();
    let related: BTreeSet<String> = crate::security::enforce::related_lists(rt, ctx, res)
        .await
        .into_iter()
        .map(|list| format!("{}.{}", list.resource, list.field))
        .collect();
    let metrics: BTreeSet<String> = crate::metric::visible(res, ctx)
        .await
        .into_iter()
        .map(|def| def.name.clone())
        .collect();
    let mut record_widgets = BTreeSet::new();
    for record_widget in res.record_widgets() {
        if crate::record_widget::discoverable(rt, ctx, res, record_widget.as_ref()).await {
            record_widgets.insert(record_widget.id().to_string());
        }
    }
    let record_links: BTreeSet<String> = crate::link::record_links_manifest(ctx, res)
        .iter()
        .map(|shown| shown.name.clone())
        .collect();
    let files: BTreeMap<String, Value> = crate::files::inspect_lines(rt, ctx, res)
        .await
        .into_iter()
        .filter_map(|line| {
            let field = line["field"].as_str()?.to_owned();
            Some((field, json!({ "upload": line["upload"] })))
        })
        .collect();

    let mut entry = json!({
        "operations": object(operations),
        "fields": object(fields),
        "actions": object(actions),
        "tools": tools,
        "related": related,
        "metrics": metrics,
        "record_widgets": record_widgets,
        "record_links": record_links,
        "files": object(files),
    });
    if !confirmations.is_empty() {
        entry["confirmations"] = object(confirmations);
    }
    // Under panel tenancy, each resource's tenancy (`tenant: team_id` or `global`).
    if res.tenancy_cell().and_then(std::sync::OnceLock::get).is_some() {
        let tenancy = match res.declared_tenancy().column() {
            Some(column) => format!("tenant: {column}"),
            None => "global".to_owned(),
        };
        entry["tenancy"] = Value::String(tenancy);
    }
    Ok(entry)
}

// --- The diff -----------------------------------------------------------------------------------

/// The differences between two snapshots, one line per change, sorted: objects recurse, arrays of
/// plain values compare as sets (`… › tools › articles_create: added`), and anything else prints
/// `old → new`. A whole actor, resource or action that appears or goes prints `added` or
/// `removed` with a short summary. Actors match by kind, roles, mode and surface, so a version 2
/// and a version 3 snapshot compare their `full` and read-only actors.
pub fn diff(old: &Value, new: &Value) -> Vec<String> {
    let index = |snapshot: &Value| -> BTreeMap<String, (String, Value)> {
        snapshot["actors"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(|entry| {
                let spec = ActorSpec::from_entry(entry, entries_version(snapshot))?;
                let (kind, roles, rank, surface) = spec.tuple();
                let tuple = json!([kind, roles, rank, surface]).to_string();
                let body = json!({
                    "resources": entry["resources"],
                    "widgets": entry["widgets"],
                    "page_actions": entry["page_actions"],
                });
                Some((tuple, (spec.key(), body)))
            })
            .collect()
    };
    let (before, after) = (index(old), index(new));
    let mut lines = Vec::new();
    let tuples: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
    for tuple in tuples {
        match (before.get(tuple), after.get(tuple)) {
            (Some((key, old)), Some((_, new))) => {
                // Resources sit right under the actor; its dashboard widgets under `dashboard`.
                compare(key, Some(&[]), &old["resources"], &new["resources"], &mut lines);
                // A page's own actions under `page_actions › {page}`.
                compare(
                    &format!("{key} › page_actions"),
                    Some(&["page_actions"]),
                    &old["page_actions"],
                    &new["page_actions"],
                    &mut lines,
                );
                compare(
                    &format!("{key} › dashboard"),
                    None,
                    &old["widgets"],
                    &new["widgets"],
                    &mut lines,
                );
            }
            (None, Some((key, new))) => lines.push(format!("{key}: added{}", summary(new))),
            (Some((key, old)), None) => lines.push(format!("{key}: removed{}", summary(old))),
            (None, None) => {}
        }
    }
    lines.sort();
    lines
}

/// How a snapshot's actor entries read for a diff or a table: with `access_mode` in version 3, as
/// before it in any other.
fn entries_version(snapshot: &Value) -> u64 {
    if snapshot["version"] == json!(MODED_VERSION) {
        MODED_VERSION
    } else {
        VERSION
    }
}

/// `trail` is the keys below an actor's resources (`None` under its dashboard), so an action is
/// known by its place, never by parsing the printed path (an actor role may hold ` › `).
fn compare(path: &str, trail: Option<&[&str]>, old: &Value, new: &Value, lines: &mut Vec<String>) {
    match (old, new) {
        (Value::Object(old), Value::Object(new)) => {
            let keys: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
            for key in keys {
                let at = format!("{path} › {key}");
                match (old.get(key), new.get(key)) {
                    // An action's input schema is one value: a wider input is one line.
                    (Some(old), Some(new)) if key == "input" && is_action(trail) => {
                        if old != new {
                            lines.push(format!("{at}: {} → {}", show(old), show(new)));
                        }
                    }
                    (Some(old), Some(new)) => {
                        let below: Option<Vec<&str>> = trail.map(|trail| {
                            let mut below = trail.to_vec();
                            below.push(key.as_str());
                            below
                        });
                        compare(&at, below.as_deref(), old, new, lines);
                    }
                    (None, Some(new)) => lines.push(format!("{at}: added{}", summary(new))),
                    (Some(old), None) => lines.push(format!("{at}: removed{}", summary(old))),
                    (None, None) => {}
                }
            }
        }
        (Value::Array(old_items), Value::Array(new_items)) if plain(old_items) && plain(new_items) => {
            let before: BTreeSet<String> = old_items.iter().map(show).collect();
            let after: BTreeSet<String> = new_items.iter().map(show).collect();
            for item in after.difference(&before) {
                lines.push(format!("{path} › {item}: added"));
            }
            for item in before.difference(&after) {
                lines.push(format!("{path} › {item}: removed"));
            }
        }
        _ if old != new => lines.push(format!("{path}: {} → {}", show(old), show(new))),
        _ => {}
    }
}

/// An input schema as exposure: no `title`, `description` or `examples` (wording, not shape), and
/// `required` sorted, so rewording a doc comment or reordering fields changes nothing.
/// Only schema-valued keywords are walked: property maps keep their keys (a property may
/// be called `description`), and literal values (`default`, `const`, `enum`) stay intact.
fn exposure_schema(input: &Value) -> Value {
    /// A keyword whose value is one schema, an array of schemas, or a map of them.
    fn schema_keyword(key: &str) -> Option<bool> {
        match key {
            "items"
            | "additionalProperties"
            | "additionalItems"
            | "not"
            | "if"
            | "then"
            | "else"
            | "contains"
            | "propertyNames"
            | "unevaluatedProperties"
            | "unevaluatedItems"
            | "anyOf"
            | "oneOf"
            | "allOf"
            | "prefixItems" => Some(false),
            "properties" | "$defs" | "definitions" | "patternProperties" | "dependentSchemas" => Some(true),
            _ => None,
        }
    }
    fn schema(value: &Value) -> Value {
        let Value::Object(object) = value else {
            return match value {
                Value::Array(items) => Value::Array(items.iter().map(schema).collect()),
                other => other.clone(),
            };
        };
        let mut out = Map::new();
        for (key, item) in object {
            let item = match (key.as_str(), schema_keyword(key)) {
                ("title" | "description" | "examples", _) => continue,
                ("required", _) => {
                    let mut names: Vec<Value> = item.as_array().cloned().unwrap_or_default();
                    names.sort_by_key(ToString::to_string);
                    Value::Array(names)
                }
                (_, Some(true)) => match item {
                    Value::Object(map) => {
                        Value::Object(map.iter().map(|(name, item)| (name.clone(), schema(item))).collect())
                    }
                    other => other.clone(),
                },
                (_, Some(false)) => schema(item),
                // A literal (`default`, `const`, `enum`, `type`, …): as written.
                (_, None) => item.clone(),
            };
            out.insert(key.clone(), item);
        }
        Value::Object(out)
    }
    schema(input)
}

/// Whether `trail` is an action's (`<resource> › actions › <action>`), so that only an action's
/// `input` compares whole, never a field or tool named `input`.
fn is_action(trail: Option<&[&str]>) -> bool {
    matches!(trail, Some([_, "actions", _] | ["page_actions", _, _]))
}

fn plain(items: &[Value]) -> bool {
    items.iter().all(|item| !item.is_object() && !item.is_array())
}

/// A value on one line: strings bare, arrays of plain values as `[a, b]`, the rest as JSON.
fn show(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(items) if plain(items) => format!("[{}]", items.iter().map(show).collect::<Vec<_>>().join(", ")),
        other => other.to_string(),
    }
}

/// A short summary of an actor, resource or action that appeared or went.
fn summary(value: &Value) -> String {
    let count = |key: &str| value[key].as_object().map_or(0, Map::len);
    if value.get("access").is_some() {
        let approval = if value["approval"].is_null() {
            "none".to_owned()
        } else {
            show(&value["approval"])
        };
        format!(" (access {}, approval {approval})", show(&value["access"]))
    } else if value.get("operations").is_some() {
        format!(
            " ({} fields, {} actions, {} tools)",
            count("fields"),
            count("actions"),
            value["tools"].as_array().map_or(0, Vec::len)
        )
    } else if value.get("resources").is_some() {
        format!(" ({} resources)", count("resources"))
    } else {
        String::new()
    }
}

/// The actors a snapshot names, in its order (for `--check`, which rebuilds it).
///
/// # Errors
///
/// A message naming what is wrong: no `actors`, a `version` other than 2 or 3, or an actor entry
/// that isn't `{ kind, roles, read_only, surface }` (and `access_mode`, in version 3, agreeing
/// with `read_only`).
pub(crate) fn actors_of(snapshot: &Value) -> Result<Vec<ActorSpec>, String> {
    let version = snapshot["version"]
        .as_u64()
        .filter(|version| [VERSION, MODED_VERSION].contains(version))
        .ok_or_else(|| {
            format!(
                "the snapshot's version is {}, not {VERSION} or {MODED_VERSION}",
                snapshot["version"]
            )
        })?;
    let entries = snapshot["actors"]
        .as_array()
        .ok_or_else(|| "the snapshot has no `actors`".to_owned())?;
    entries
        .iter()
        .map(|entry| {
            ActorSpec::from_entry(entry, version).ok_or_else(|| format!("an actor entry isn't readable: {entry}"))
        })
        .collect()
}

/// A short table per actor: each resource's allowed operations and its counts.
pub(crate) fn render(snapshot: &Value) -> String {
    let mut out = String::new();
    for entry in snapshot["actors"].as_array().map(Vec::as_slice).unwrap_or_default() {
        let key = ActorSpec::from_entry(entry, entries_version(snapshot)).map_or_else(String::new, |spec| spec.key());
        out.push_str(&key);
        out.push('\n');
        for (slug, res) in entry["resources"].as_object().into_iter().flatten() {
            let allowed: Vec<String> = res["operations"]
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(_, outcome)| *outcome != "deny")
                .map(|(name, outcome)| {
                    if outcome.is_object() {
                        format!("{name} (scoped)")
                    } else {
                        name.clone()
                    }
                })
                .collect();
            let fields = res["fields"].as_object().map_or(0, Map::len);
            let actions: Vec<&String> = res["actions"]
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(_, action)| action["access"] != "deny")
                .map(|(name, _)| name)
                .collect();
            let tools = res["tools"].as_array().map_or(0, Vec::len);
            out.push_str(&format!(
                "  {slug}: {}; {fields} fields; actions {}; {tools} tools\n",
                if allowed.is_empty() {
                    "no access".to_owned()
                } else {
                    allowed.join(", ")
                },
                if actions.is_empty() {
                    "none".to_owned()
                } else {
                    actions.iter().map(|name| name.as_str()).collect::<Vec<_>>().join(", ")
                },
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn specs_parse_and_print_canonically() {
        let spec: ActorSpec = "human:editor,admin,editor:ro@api".parse().expect("spec");
        assert_eq!(spec.key(), "human:admin,editor:ro@api");
        let role: ActorSpec = "human:ro".parse().expect("spec");
        assert_eq!((role.roles(), role.read_only()), (&["ro".to_owned()][..], false));
        let bare: ActorSpec = "human::ro".parse().expect("spec");
        assert_eq!((bare.roles().len(), bare.read_only()), (0, true));
        assert_eq!(
            "agent:moderator".parse::<ActorSpec>().expect("spec").surface(),
            Surface::Mcp
        );
        assert_eq!(
            "service:feed".parse::<ActorSpec>().expect("spec").surface(),
            Surface::Api
        );
        assert!("human:a:b".parse::<ActorSpec>().unwrap_err().contains("`a:b`"));
        assert!("human:a@web@api".parse::<ActorSpec>().is_err());
        assert!("robot:a".parse::<ActorSpec>().is_err());
        assert!("human:a@system".parse::<ActorSpec>().is_err());
    }

    #[test]
    fn modes_are_spelled_like_read_only() {
        for (spec, mode, roles) in [
            ("agent:editor:standard", AccessMode::Standard, vec!["editor"]),
            ("agent:editor:standard@api", AccessMode::Standard, vec!["editor"]),
            ("agent::standard", AccessMode::Standard, vec![]),
            ("agent:standard", AccessMode::Full, vec!["standard"]),
        ] {
            let parsed: ActorSpec = spec.parse().expect(spec);
            assert_eq!(parsed.access_mode(), mode, "{spec}");
            assert_eq!(parsed.roles(), roles.as_slice(), "{spec}");
            assert_eq!(parsed.key().parse::<ActorSpec>().expect("key"), parsed, "{spec}");
        }
        assert_eq!(
            "agent:editor:standard".parse::<ActorSpec>().expect("spec").key(),
            "agent:editor:standard@mcp"
        );
        for refused in [
            "human:x:standard",
            "service:x:standard",
            "human::standard",
            "agent:x:auto",
            "agent:x:supervised",
        ] {
            assert!(refused.parse::<ActorSpec>().is_err(), "{refused}");
        }
    }

    /// The authorization guide's example spelling is one the parser reads as it says.
    #[test]
    fn the_guides_spelling_parses() {
        let guide = include_str!("../../docs/authorization.md");
        let paragraph = guide
            .lines()
            .find(|line| line.starts_with("**Capability snapshots.**"))
            .expect("the paragraph");
        assert!(
            paragraph.contains("`kind:roles[:ro|:standard][@surface]`"),
            "{paragraph}"
        );
        let example = paragraph
            .split_once("such as `")
            .and_then(|(_, rest)| rest.split_once('`'))
            .map(|(example, _)| example)
            .expect("an example");
        let parsed: ActorSpec = example.parse().expect(example);
        assert_eq!(parsed.access_mode(), AccessMode::Standard, "{example}");
        assert_eq!(parsed.roles(), ["clerk", "editor"].as_slice(), "{example}");
        assert_eq!(parsed.key(), example);
    }

    #[test]
    fn version_3_entries_carry_their_mode() {
        let entry = |mode: Option<&str>, read_only: bool| {
            let mut entry = json!({ "kind": "agent", "roles": ["editor"], "read_only": read_only, "surface": "mcp" });
            if let Some(mode) = mode {
                entry["access_mode"] = json!(mode);
            }
            entry
        };
        let snapshot = |version: u64, actors: Vec<Value>| json!({ "version": version, "actors": actors });
        assert!(actors_of(&snapshot(2, vec![entry(None, true)])).is_ok());
        assert!(actors_of(&snapshot(2, vec![entry(Some("read_only"), true)])).is_err());
        assert!(actors_of(&snapshot(3, vec![entry(None, false)])).is_err());
        assert!(actors_of(&snapshot(3, vec![entry(Some("standard"), true)])).is_err());
        assert!(actors_of(&snapshot(3, vec![entry(Some("read_only"), false)])).is_err());
        assert!(actors_of(&snapshot(3, vec![entry(Some("bogus"), false)])).is_err());
        let human =
            json!({ "kind": "human", "roles": [], "read_only": false, "surface": "web", "access_mode": "standard" });
        assert!(actors_of(&snapshot(3, vec![human])).is_err());
        let read = actors_of(&snapshot(
            3,
            vec![entry(Some("standard"), false), entry(Some("read_only"), true)],
        ))
        .expect("read");
        assert_eq!(
            read.iter().map(ActorSpec::access_mode).collect::<Vec<_>>(),
            [AccessMode::Standard, AccessMode::ReadOnly]
        );
        assert!(
            actors_of(&snapshot(4, vec![entry(None, false)]))
                .unwrap_err()
                .contains("not 2 or 3")
        );
    }

    /// A version 2 and a version 3 snapshot compare the actors they share.
    #[test]
    fn a_version_2_and_a_version_3_snapshot_compare_their_shared_actors() {
        let body = json!({ "resources": { "posts": { "tools": ["p_list"] } }, "widgets": [] });
        let with = |entry: Value| {
            let mut entry = entry;
            entry["resources"] = body["resources"].clone();
            entry["widgets"] = body["widgets"].clone();
            entry
        };
        let old = json!({ "version": 2, "actors": [
            with(json!({ "kind": "agent", "roles": ["editor"], "read_only": false, "surface": "mcp" })),
            with(json!({ "kind": "agent", "roles": ["editor"], "read_only": true, "surface": "mcp" })),
        ] });
        let new = json!({ "version": 3, "actors": [
            with(json!({ "kind": "agent", "roles": ["editor"], "read_only": false, "surface": "mcp", "access_mode": "full" })),
            with(json!({ "kind": "agent", "roles": ["editor"], "read_only": true, "surface": "mcp", "access_mode": "read_only" })),
            with(json!({ "kind": "agent", "roles": ["editor"], "read_only": false, "surface": "mcp", "access_mode": "standard" })),
        ] });
        assert_eq!(diff(&old, &new), ["agent:editor:standard@mcp: added (1 resources)"]);
    }

    #[test]
    fn diffs_name_one_path_per_change() {
        let snap = |tools: Value, update: bool| {
            json!({ "version": 1, "actors": [{
                "kind": "agent", "roles": ["moderator"], "read_only": false, "surface": "mcp",
                "resources": { "articles": { "fields": { "body": { "update": update } }, "tools": tools } },
                "widgets": []
            }] })
        };
        let old = snap(json!(["a_create", "a_list"]), false);
        let new = snap(json!(["a_create", "a_get", "a_list"]), true);
        assert_eq!(
            diff(&old, &new),
            [
                "agent:moderator@mcp › articles › fields › body › update: false → true",
                "agent:moderator@mcp › articles › tools › a_get: added",
            ]
        );
        assert!(diff(&old, &old).is_empty());
    }

    /// Only an action's `input` compares whole; a field called `input` recurses.
    #[test]
    fn only_an_actions_input_is_one_value() {
        let snap = |read: bool, note: &str| {
            json!({ "version": 1, "actors": [{
                "kind": "human", "roles": ["editor"], "read_only": false, "surface": "web",
                "resources": { "posts": {
                    "fields": { "input": { "read": read, "update": false } },
                    "actions": { "tag": { "input": { "properties": { note: {} } } } }
                } },
                "widgets": []
            }] })
        };
        assert_eq!(
            diff(&snap(false, "a"), &snap(true, "b")),
            [
                r#"human:editor@web › posts › actions › tag › input: {"properties":{"a":{}}} → {"properties":{"b":{}}}"#,
                "human:editor@web › posts › fields › input › read: false → true",
            ]
        );
    }

    #[test]
    fn an_action_is_known_by_its_place_not_its_printed_path() {
        let snap = |note: &str| {
            json!({ "version": 1, "actors": [{
                "kind": "human", "roles": ["ops › east"], "read_only": false, "surface": "web",
                "resources": { "posts": { "actions": { "tag": { "input": { "properties": { note: {} } } } } } },
                "widgets": []
            }] })
        };
        assert_eq!(diff(&snap("a"), &snap("b")).len(), 1);
    }

    #[test]
    fn input_schemas_keep_literal_values() {
        let schema = json!({
            "properties": { "meta": { "default": { "description": "draft" }, "enum": [{ "title": "x" }] } }
        });
        assert_eq!(exposure_schema(&schema), schema);
    }

    #[test]
    fn input_schemas_drop_wording_and_sort_required() {
        let schema = json!({
            "title": "Wide", "description": "Words.", "required": ["b", "a"],
            "properties": {
                "description": { "type": "string", "description": "A property called description." },
                "a": { "type": "integer", "examples": [1] }
            }
        });
        assert_eq!(
            exposure_schema(&schema),
            json!({
                "required": ["a", "b"],
                "properties": { "description": { "type": "string" }, "a": { "type": "integer" } }
            })
        );
    }
}
