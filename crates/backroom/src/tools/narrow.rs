//! Narrowing a toolset. `.read_only()` is a ceiling on tools (the actor is unchanged);
//! `.resources(S)` chooses the tools of `S`. Neither is a data boundary: a tool that is offered
//! behaves as on MCP, under the kernel's checks.

use std::collections::BTreeSet;

use super::*;
use crate::action::ApprovalPolicy;
use crate::i18n::msg;

/// The panel tools that write.
const WRITING_PANEL_TOOLS: [&str; 5] = [
    PAGES_UPDATE,
    "uploads_create",
    "notify",
    "runs_cancel",
    "approvals_withdraw",
];

/// The panel tools that span the whole panel: left out under `.resources(..)`.
const PANEL_WIDE_TOOLS: [&str; 5] = ["widgets", PAGES_LIST, PAGES_GET, PAGES_UPDATE, "notify"];

/// The list tools whose `resource` argument the narrowing fills or checks.
const RESOURCE_LISTS: [&str; 3] = ["approvals_list", "runs_list", "audit_list"];

/// A toolset's narrowing.
#[derive(Clone, Debug, Default)]
pub(crate) struct Narrowing {
    /// Every slug any `.resources(..)` named (each must name a resource).
    named: BTreeSet<String>,
    /// The chosen resources (`None`: all of them).
    resources: Option<BTreeSet<String>>,
    /// `.read_only()`.
    read_only: bool,
    /// Every tool name any `.only(..)` named (each must name a tool of the panel).
    named_tools: BTreeSet<String>,
    /// The chosen tools (`None`: all of them).
    tools: Option<BTreeSet<String>>,
    /// Asked for by the caller of an MCP request, not by the app ([`Asked::narrowing`]): what it
    /// names that isn't there for this caller is left out without a word, never a `422`.
    by_caller: bool,
}

/// The narrowing an MCP request asks for in its headers, before it is held against what its caller
/// sees.
#[derive(Clone, Debug, Default)]
pub(crate) struct Asked {
    /// The slugs named (`None`: no resource narrowing).
    pub(crate) resources: Option<BTreeSet<String>>,
    /// Only the tools that neither write nor defer.
    pub(crate) read_only: bool,
}

impl Asked {
    /// The narrowing for `admin`'s caller: the slugs it named that have a tool for it. A resource
    /// hidden from the caller is dropped here as one the panel doesn't have, so nothing after this
    /// (the run tools, the `resource` enums, a refusal) can tell the two apart. With none left the
    /// caller keeps `whoami` alone.
    pub(crate) async fn narrowing(&self, rt: &PanelRuntime, admin: &AdminContext) -> BackroomResult<Narrowing> {
        let mut narrowing = Narrowing {
            read_only: self.read_only,
            by_caller: true,
            ..Narrowing::default()
        };
        let Some(asked) = &self.resources else {
            return Ok(narrowing);
        };
        let admin = &admin.fresh_form();
        let mut seen = BTreeSet::new();
        for res in rt.resources().iter().filter(|res| asked.contains(res.slug())) {
            if has_tools(rt, res.as_ref(), admin).await? {
                seen.insert(res.slug().to_owned());
            }
        }
        for owner in rt.page_owners().iter().filter(|owner| asked.contains(owner.slug())) {
            let mut tools = Vec::new();
            page_action_tools(rt, owner.as_ref(), admin, &mut tools).await?;
            if !tools.is_empty() {
                seen.insert(owner.slug().to_owned());
            }
        }
        if seen.is_empty() {
            narrowing.tools = Some(BTreeSet::from(["whoami".to_owned()]));
        }
        narrowing.resources = Some(seen);
        Ok(narrowing)
    }
}

/// Whether `admin`'s caller has a tool of `res`. Whoever may list it has that one, which spares every
/// call of a narrowed connection the schemas of all its tools; only without it are they worked out.
async fn has_tools(rt: &PanelRuntime, res: &dyn ErasedResource, admin: &AdminContext) -> BackroomResult<bool> {
    if enforce::authorize(res, admin, Op::List).await.is_ok() {
        return Ok(true);
    }
    let mut tools = Vec::new();
    resource_tools(rt, res, admin, &mut tools).await?;
    Ok(!tools.is_empty())
}

/// Who a tool name belongs to.
enum Owner<'r> {
    Resource(&'r dyn ErasedResource, ToolOp),
    Panel,
    Unknown,
}

impl Narrowing {
    /// Narrows to `slugs`, within any earlier choice.
    pub(crate) fn resources(&mut self, slugs: impl IntoIterator<Item = String>) {
        let given: BTreeSet<String> = slugs.into_iter().collect();
        self.named.extend(given.iter().cloned());
        self.resources = Some(match self.resources.take() {
            Some(chosen) => chosen.intersection(&given).cloned().collect(),
            None => given,
        });
    }

    /// Leaves out the tools that write or defer.
    pub(crate) fn read_only(&mut self) {
        self.read_only = true;
    }

    /// Narrows to the tools `names`, within any earlier choice.
    pub(crate) fn only(&mut self, names: impl IntoIterator<Item = String>) {
        let given: BTreeSet<String> = names.into_iter().collect();
        self.named_tools.extend(given.iter().cloned());
        self.tools = Some(match self.tools.take() {
            Some(chosen) => chosen.intersection(&given).cloned().collect(),
            None => given,
        });
    }

    /// Whether the tool `name` is chosen by name (always, without `.only(..)`).
    pub(crate) fn selects(&self, name: &str) -> bool {
        self.tools.as_ref().is_none_or(|tools| tools.contains(name))
    }

    /// Whether nothing is narrowed.
    pub(crate) fn is_open(&self) -> bool {
        !self.read_only && self.resources.is_none() && self.tools.is_none()
    }

    pub(crate) const fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// The chosen resources, when narrowed by resource.
    pub(crate) fn chosen(&self) -> Option<&BTreeSet<String>> {
        self.resources.as_ref()
    }

    /// `422` for a slug that names no resource or a name that names no tool of the panel, or
    /// nothing left to choose. Decided from the panel alone, never from who asks.
    pub(crate) fn check(&self, rt: &PanelRuntime) -> BackroomResult<()> {
        if self.by_caller {
            return Ok(());
        }
        if let Some(slug) = self.named.iter().find(|slug| rt.resource(slug).is_none()) {
            return Err(BackroomError::invalid_field(
                "resources",
                msg!("tools.unknown_resource", resource = slug),
            ));
        }
        if let Some(name) = self
            .named_tools
            .iter()
            .find(|name| !BUILTIN_TOOLS.contains(&name.as_str()) && rt.tools().get(name).is_none())
        {
            return Err(BackroomError::invalid_field(
                "tools",
                msg!("tools.unknown_tool", tool = name),
            ));
        }
        if self.resources.as_ref().is_some_and(BTreeSet::is_empty) {
            return Err(BackroomError::invalid_field("resources", msg!("tools.no_resources")));
        }
        let Some(tools) = &self.tools else {
            return Ok(());
        };
        if tools.is_empty() {
            return Err(BackroomError::invalid_field("tools", msg!("tools.no_tools")));
        }
        // A chosen tool the chosen resources leave out wholesale: another resource's or page's
        // tool, or a panel-wide one. Whatever else leaves a tool out depends on who asks.
        if let Some(chosen) = &self.resources {
            let survives = |name: &String| {
                if BUILTIN_TOOLS.contains(&name.as_str()) {
                    !PANEL_WIDE_TOOLS.contains(&name.as_str())
                } else {
                    rt.tools().get(name).is_some_and(|tool| chosen.contains(&tool.owner))
                }
            };
            if !tools.iter().any(survives) {
                return Err(BackroomError::invalid_field("tools", msg!("tools.none_left")));
            }
        }
        Ok(())
    }

    /// Whether `slug`'s resource is chosen.
    pub(crate) fn keeps(&self, slug: &str) -> bool {
        self.resources.as_ref().is_none_or(|chosen| chosen.contains(slug))
    }

    /// The listing, narrowed after [`list::list`] (which already left out what the narrowing
    /// excludes wholesale): the same gates as [`Narrowing::admit_name`], `search` only when a chosen
    /// resource is searchable, and the list tools' `resource` schema.
    pub(crate) fn list(&self, rt: &PanelRuntime, ctx: &AdminContext, tools: Vec<ToolSpec>) -> Vec<ToolSpec> {
        let chosen = self.resources.as_ref();
        let searchable = chosen.is_none_or(|chosen| {
            rt.resources()
                .iter()
                .any(|res| chosen.contains(res.slug()) && enforce::searchable_for(res.as_ref(), &ctx.actor))
        });
        let mut kept = Vec::with_capacity(tools.len());
        for mut tool in tools {
            if !self.selects(&tool.name) {
                continue;
            }
            let keep = match owner(rt, &tool.name, |slug| self.keeps(slug)) {
                Owner::Resource(res, op) => {
                    self.keeps(res.slug()) && !(self.read_only && writes_or_defers(res, op, ctx))
                }
                Owner::Panel => {
                    let name = tool.name.as_str();
                    if self.read_only && WRITING_PANEL_TOOLS.contains(&name) {
                        false
                    } else if let Some(chosen) = chosen {
                        if RESOURCE_LISTS.contains(&name) {
                            resource_schema(&mut tool.input_schema, chosen);
                        }
                        !PANEL_WIDE_TOOLS.contains(&name) && (name != "search" || searchable)
                    } else {
                        true
                    }
                }
                // As `admit` answers it: a tool no table owns is not offered under a narrowing.
                Owner::Unknown => false,
            };
            if keep {
                kept.push(tool);
            }
        }
        kept
    }

    /// Admits a call to `name` by its name alone, or answers `404` as for an unknown tool, before
    /// the tool's own work (authorization, a query, a wait, a side effect or an audit row) and
    /// before any of its arguments is read.
    pub(crate) fn admit_name(&self, rt: &PanelRuntime, ctx: &AdminContext, name: &str) -> BackroomResult<()> {
        self.check(rt)?;
        if !self.selects(name) {
            return Err(BackroomError::NotFound);
        }
        match owner(rt, name, |slug| self.keeps(slug)) {
            Owner::Unknown => Err(BackroomError::NotFound),
            Owner::Resource(res, op) => {
                if !self.keeps(res.slug()) || (self.read_only && writes_or_defers(res, op, ctx)) {
                    Err(BackroomError::NotFound)
                } else {
                    Ok(())
                }
            }
            Owner::Panel => {
                if self.read_only && WRITING_PANEL_TOOLS.contains(&name) {
                    return Err(BackroomError::NotFound);
                }
                if self.resources.is_some() && PANEL_WIDE_TOOLS.contains(&name) {
                    return Err(BackroomError::NotFound);
                }
                Ok(())
            }
        }
    }

    /// Whether `uploads_create` called with `args` names a resource the narrowing leaves out (a
    /// `404` whatever else the call would answer).
    pub(crate) fn excludes_named_resource(&self, args: &JsonObject) -> bool {
        match (&self.resources, args.get("resource")) {
            (Some(chosen), Some(Value::String(slug))) => !chosen.contains(slug),
            _ => false,
        }
    }

    /// Admits a call to a built-in by its arguments, once [`Narrowing::admit_name`] has: a list
    /// tool's `resource` is filled when one resource is chosen, and a record it names must belong
    /// to a chosen resource (`404` otherwise).
    pub(crate) async fn admit_args(&self, rt: &PanelRuntime, name: &str, args: &mut JsonObject) -> BackroomResult<()> {
        let Some(chosen) = &self.resources else {
            return Ok(());
        };
        if !BUILTIN_TOOLS.contains(&name) {
            return Ok(());
        }
        if RESOURCE_LISTS.contains(&name) {
            return fill_resource(args, chosen);
        }
        let stored = match name {
            "metrics" | "uploads_create" => {
                return if self.excludes_named_resource(args) {
                    Err(BackroomError::NotFound)
                } else {
                    Ok(())
                };
            }
            "approvals_get" | "approvals_withdraw" => approvals::slug_of(rt.id(), &id(args)?).await?,
            "runs_get" | "runs_cancel" => crate::runs::slug_of(rt.id(), &text_arg(args, "id")?).await?,
            _ => return Ok(()),
        };
        match stored {
            Some(slug) if chosen.contains(&slug) => Ok(()),
            _ => Err(BackroomError::NotFound),
        }
    }
}

/// The tool's owner: a panel tool, a kept resource's tool, or nothing (a narrowed-out resource's
/// tool is nobody's: its store isn't asked).
fn owner<'r>(rt: &'r PanelRuntime, name: &str, keeps: impl Fn(&str) -> bool) -> Owner<'r> {
    if BUILTIN_TOOLS.contains(&name) {
        return Owner::Panel;
    }
    let Some(tool) = rt.tools().get(name) else {
        return Owner::Unknown;
    };
    if !keeps(&tool.owner) {
        return Owner::Unknown;
    }
    rt.resources()
        .iter()
        .chain(rt.page_owners())
        .find(|res| res.slug() == tool.owner)
        .map_or(Owner::Unknown, |res| Owner::Resource(res.as_ref(), tool.op))
}

/// Whether a resource tool writes or defers its run (a queued action, or one that needs approval
/// for this actor). The kernel checks the action again where it decides (`RequestChecks`).
fn writes_or_defers(res: &dyn ErasedResource, op: ToolOp, ctx: &AdminContext) -> bool {
    match op {
        ToolOp::List
        | ToolOp::Get
        | ToolOp::Evaluate
        | ToolOp::Options
        | ToolOp::Prefill
        | ToolOp::Related
        | ToolOp::Tab
        | ToolOp::Duplicate
        | ToolOp::Widgets
        | ToolOp::ListWidgets
        | ToolOp::Aggregate
        | ToolOp::File
        | ToolOp::PageOptions(_) => false,
        ToolOp::Create | ToolOp::Update | ToolOp::Delete | ToolOp::Reorder | ToolOp::Attach | ToolOp::Detach => true,
        ToolOp::Action(name) => res.action(name).is_none_or(|action| {
            action.side_effect() != SideEffect::ReadOnly
                || (action.builtin().is_none() && action.queue().is_some())
                || matches!(
                    crate::approvals::approval_for(action.as_ref(), ctx),
                    ApprovalPolicy::Required { .. }
                )
        }),
    }
}

/// A list tool's `resource` argument, checked against the chosen resources: absent with one
/// chosen means it, absent with several is `422`, another slug is `404`.
fn fill_resource(args: &mut JsonObject, chosen: &BTreeSet<String>) -> BackroomResult<()> {
    match args.get("resource") {
        None | Some(Value::Null) => match chosen.iter().next() {
            Some(only) if chosen.len() == 1 => {
                args.insert("resource".to_owned(), Value::String(only.clone()));
                Ok(())
            }
            _ => Err(BackroomError::invalid_field(
                "resource",
                msg!(
                    "tools.resource_required",
                    resources = chosen.iter().cloned().collect::<Vec<_>>().join(", ")
                ),
            )),
        },
        Some(Value::String(slug)) if !chosen.contains(slug) => Err(BackroomError::NotFound),
        // A malformed `resource` is the tool's own `422`.
        Some(_) => Ok(()),
    }
}

/// A list tool's `resource` schema: one of the chosen slugs, required when there are several.
fn resource_schema(schema: &mut Value, chosen: &BTreeSet<String>) {
    let slugs: Vec<&String> = chosen.iter().collect();
    if let Some(resource) = schema
        .get_mut("properties")
        .and_then(|properties| properties.get_mut("resource"))
        .and_then(Value::as_object_mut)
    {
        resource.insert("enum".to_owned(), json!(slugs));
    }
    if chosen.len() > 1
        && let Some(object) = schema.as_object_mut()
    {
        let required = object.entry("required").or_insert_with(|| json!([]));
        if let Some(required) = required.as_array_mut()
            && !required.iter().any(|name| name == "resource")
        {
            required.push(json!("resource"));
        }
    }
}
